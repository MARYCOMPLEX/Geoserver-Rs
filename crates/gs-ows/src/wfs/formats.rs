//! WFS 1.1.0 & 2.0.0 streaming & binary output format encoders (`WFS-07`, `WFS-08`, `ENC-12`..`ENC-17`).
//!
//! Supported formats:
//! - GeoJSON (`application/json`, `application/geo+json`) — true streaming
//! - GML 3.2 (`application/gml+xml; version=3.2`) — true streaming
//! - GML 3.1.1 (`text/xml; subtype=gml/3.1.1`) — true streaming
//! - GML 2.1.2 (`text/xml; subtype=gml/2.1.2`) — true streaming
//! - CSV (`text/csv`) — true streaming
//! - SHAPE-ZIP (`shape-zip`) — real `.shp`/`.shx`/`.dbf`/`.prj`/`.cpg` ZIP
//! - GeoPackage (`application/geopackage+sqlite3`) — real OGC GeoPackage 1.3 SQLite + GP WKB
//! - FlatGeobuf (`application/flatgeobuf`) — real FlatGeobuf v3 binary stream

use crate::axis::{format_crs_urn, swap_geometry_axes, transform_geometry};
use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::Utc;
use flatgeobuf::geozero::{ColumnValue, FeatureProcessor, GeomProcessor, PropertyProcessor};
use flatgeobuf::{
    ColumnType as FgbColumnType, FgbCrs, FgbWriter, FgbWriterOptions, GeometryType as FgbGeomType,
};
use futures::StreamExt;
use geo_types::Geometry;
use gs_crs::{CrsRef, CrsRegistry};
use gs_geo::{to_wkt, GeometryType};
use gs_kernel::{xml_escape, GsError, GsResult, RequestContext};
use gs_store_api::{Feature, FeatureSchema, FeatureStream, FieldType, PropertyValue};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Cursor, Write as IoWrite};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

/// Normalized WFS `outputFormat` variants (`WFS-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WfsOutputFormat {
    GeoJson,
    Gml32,
    Gml31,
    Gml2,
    Csv,
    ShapeZip,
    GeoPackage,
    FlatGeobuf,
}

impl WfsOutputFormat {
    /// Parse a WFS `OUTPUTFORMAT` KVP or XML attribute value.
    pub fn parse(raw: Option<&str>, wfs_version: &str) -> GsResult<Self> {
        let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(if wfs_version.starts_with("2.") {
                Self::Gml32
            } else {
                Self::Gml31
            });
        };
        let lower = s.to_ascii_lowercase();
        if lower.contains("json") {
            return Ok(Self::GeoJson);
        }
        if lower == "csv" || lower.contains("text/csv") {
            return Ok(Self::Csv);
        }
        if lower == "shape-zip" || lower.contains("shapefile") || lower == "application/zip" {
            return Ok(Self::ShapeZip);
        }
        if lower.contains("geopackage") || lower == "gpkg" {
            return Ok(Self::GeoPackage);
        }
        if lower.contains("flatgeobuf") || lower == "fgb" {
            return Ok(Self::FlatGeobuf);
        }
        if lower.contains("3.2") || lower == "gml32" {
            return Ok(Self::Gml32);
        }
        if lower.contains("3.1") || lower == "gml3" {
            return Ok(Self::Gml31);
        }
        if lower.contains("2.1") || lower == "gml2" {
            return Ok(Self::Gml2);
        }
        if lower.contains("gml") || lower.contains("xml") {
            return Ok(if wfs_version.starts_with("2.") {
                Self::Gml32
            } else {
                Self::Gml31
            });
        }
        Err(GsError::UnsupportedFormat {
            format: s.to_owned(),
            message: format!("unsupported WFS outputFormat '{s}'"),
        })
    }

    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::GeoJson => "application/json; charset=utf-8",
            Self::Gml32 => "application/gml+xml; version=3.2; charset=utf-8",
            Self::Gml31 => "text/xml; subtype=gml/3.1.1; charset=utf-8",
            Self::Gml2 => "text/xml; subtype=gml/2.1.2; charset=utf-8",
            Self::Csv => "text/csv; charset=utf-8",
            Self::ShapeZip => "application/zip",
            Self::GeoPackage => "application/geopackage+sqlite3",
            Self::FlatGeobuf => "application/flatgeobuf",
        }
    }
}

/// Metadata attached to one feature stream inside a (possibly multi-type) `GetFeature` execution.
pub struct ExecutedFeatureSource {
    pub workspace_name: String,
    pub namespace_uri: String,
    pub layer_name: String,
    pub native_crs: CrsRef,
    pub target_crs: CrsRef,
    pub flip_gml_axes: bool,
    pub schema: Arc<FeatureSchema>,
    pub stream: FeatureStream,
}

impl std::fmt::Debug for ExecutedFeatureSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExecutedFeatureSource")
            .field("workspace_name", &self.workspace_name)
            .field("layer_name", &self.layer_name)
            .field("target_crs", &self.target_crs)
            .finish()
    }
}

/// Shared collection header/pagination metadata passed to all WFS encoders.
#[derive(Debug, Clone)]
pub struct CollectionEncodingMeta {
    pub wfs_version: String,
    pub number_matched: u64,
    pub count_limit: u64,
    pub next_url: Option<String>,
    pub previous_url: Option<String>,
    pub raw_srs_name: Option<String>,
}

/// Encode one or more [`ExecutedFeatureSource`] streams into the requested [`WfsOutputFormat`].
pub async fn encode_feature_collection(
    ctx: RequestContext,
    format: WfsOutputFormat,
    meta: CollectionEncodingMeta,
    sources: Vec<ExecutedFeatureSource>,
    crs_registry: Option<Arc<dyn CrsRegistry>>,
) -> GsResult<Response> {
    match format {
        WfsOutputFormat::GeoJson => Ok(stream_geojson(ctx, meta, sources, crs_registry)),
        WfsOutputFormat::Gml32 | WfsOutputFormat::Gml31 | WfsOutputFormat::Gml2 => {
            Ok(stream_gml(ctx, format, meta, sources, crs_registry))
        }
        WfsOutputFormat::Csv => Ok(stream_csv(ctx, meta, sources, crs_registry)),
        WfsOutputFormat::ShapeZip => {
            encode_shape_zip(&ctx, &meta, sources, crs_registry.as_deref()).await
        }
        WfsOutputFormat::GeoPackage => {
            encode_geopackage(&ctx, &meta, sources, crs_registry.as_deref()).await
        }
        WfsOutputFormat::FlatGeobuf => {
            encode_flatgeobuf(&ctx, &meta, sources, crs_registry.as_deref()).await
        }
    }
}

/// True streaming GeoJSON RFC 7946 `FeatureCollection` encoder (`WFS-08`).
fn stream_geojson(
    ctx: RequestContext,
    meta: CollectionEncodingMeta,
    sources: Vec<ExecutedFeatureSource>,
    crs_registry: Option<Arc<dyn CrsRegistry>>,
) -> Response {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    tokio::spawn(async move {
        let ts = Utc::now().to_rfc3339();
        let header = format!(
            "{{\"type\":\"FeatureCollection\",\"timeStamp\":\"{ts}\",\"totalFeatures\":{},\"numberMatched\":{},\"features\":[",
            meta.number_matched, meta.number_matched
        );
        if tx.send(Ok(Bytes::from(header))).await.is_err() {
            return;
        }

        let mut emitted: u64 = 0;
        let mut first = true;
        'outer: for mut src in sources {
            while let Some(batch_res) = src.stream.next().await {
                if ctx.is_cancelled() {
                    break 'outer;
                }
                let Ok(batch) = batch_res else {
                    break 'outer;
                };
                let mut chunk = String::with_capacity(4096);
                for feat in batch.features {
                    if emitted >= meta.count_limit {
                        break;
                    }
                    let geom_reproj = feat.geometry.as_ref().and_then(|g| {
                        transform_geometry(
                            g,
                            &src.native_crs,
                            &src.target_crs,
                            crs_registry.as_deref(),
                        )
                        .ok()
                        .or_else(|| Some(g.clone()))
                    });
                    if !first {
                        chunk.push(',');
                    }
                    first = false;
                    let json_feat = feature_to_geojson_value(&feat, geom_reproj.as_ref());
                    if let Ok(s) = serde_json::to_string(&json_feat) {
                        chunk.push_str(&s);
                    }
                    emitted += 1;
                }
                if !chunk.is_empty() && tx.send(Ok(Bytes::from(chunk))).await.is_err() {
                    return;
                }
                if emitted >= meta.count_limit {
                    break 'outer;
                }
            }
        }

        let mut links = Vec::new();
        if let Some(ref prev) = meta.previous_url {
            links.push(serde_json::json!({
                "href": prev,
                "rel": "previous",
                "type": "application/json"
            }));
        }
        if let Some(ref next) = meta.next_url {
            links.push(serde_json::json!({
                "href": next,
                "rel": "next",
                "type": "application/json"
            }));
        }
        let links_part = if links.is_empty() {
            String::new()
        } else {
            format!(
                ",\"links\":{}",
                serde_json::to_string(&links).unwrap_or_else(|_| "[]".to_owned())
            )
        };
        let footer = format!("],\"numberReturned\":{emitted}{links_part}}}");
        let _ = tx.send(Ok(Bytes::from(footer))).await;
    });

    let body = Body::from_stream(ReceiverStream::new(rx));
    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            WfsOutputFormat::GeoJson.content_type(),
        )
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// True streaming GML 3.2 / GML 3.1.1 / GML 2.1.2 `FeatureCollection` encoder (`WFS-07`, `WFS-08`).
fn stream_gml(
    ctx: RequestContext,
    format: WfsOutputFormat,
    meta: CollectionEncodingMeta,
    sources: Vec<ExecutedFeatureSource>,
    crs_registry: Option<Arc<dyn CrsRegistry>>,
) -> Response {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    tokio::spawn(async move {
        let ts = Utc::now().to_rfc3339();
        let mut ns_decls = String::new();
        let mut seen_ns = BTreeMap::new();
        for src in &sources {
            seen_ns.insert(src.workspace_name.clone(), src.namespace_uri.clone());
        }
        for (prefix, uri) in &seen_ns {
            let _ = write!(
                ns_decls,
                " xmlns:{}=\"{}\"",
                xml_escape(prefix),
                xml_escape(uri)
            );
        }

        let opening = match format {
            WfsOutputFormat::Gml32 => {
                let next_attr = meta
                    .next_url
                    .as_deref()
                    .map(|u| format!(" next=\"{}\"", xml_escape(u)))
                    .unwrap_or_default();
                let prev_attr = meta
                    .previous_url
                    .as_deref()
                    .map(|u| format!(" previous=\"{}\"", xml_escape(u)))
                    .unwrap_or_default();
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                     <wfs:FeatureCollection xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" \
                     xmlns:gml=\"http://www.opengis.net/gml/3.2\"{ns_decls} \
                     timeStamp=\"{ts}\" numberMatched=\"{}\" numberReturned=\"{}\"{next_attr}{prev_attr}>\n",
                    meta.number_matched,
                    meta.number_matched.min(meta.count_limit)
                )
            }
            _ => format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <wfs:FeatureCollection xmlns:wfs=\"http://www.opengis.net/wfs\" \
                 xmlns:gml=\"http://www.opengis.net/gml\"{ns_decls} \
                 timeStamp=\"{ts}\" numberOfFeatures=\"{}\">\n",
                meta.number_matched.min(meta.count_limit)
            ),
        };
        if tx.send(Ok(Bytes::from(opening))).await.is_err() {
            return;
        }

        let mut emitted: u64 = 0;
        'outer: for mut src in sources {
            let srs_str = meta
                .raw_srs_name
                .clone()
                .unwrap_or_else(|| format_crs_urn(&src.target_crs));
            let geom_col = src
                .schema
                .geometry_column
                .clone()
                .unwrap_or_else(|| "geom".to_owned());

            while let Some(batch_res) = src.stream.next().await {
                if ctx.is_cancelled() {
                    break 'outer;
                }
                let Ok(batch) = batch_res else {
                    break 'outer;
                };
                let mut chunk = String::with_capacity(4096);
                for feat in batch.features {
                    if emitted >= meta.count_limit {
                        break;
                    }
                    let geom_out = feat.geometry.as_ref().map(|g| {
                        let reproj = transform_geometry(
                            g,
                            &src.native_crs,
                            &src.target_crs,
                            crs_registry.as_deref(),
                        )
                        .unwrap_or_else(|_| g.clone());
                        if src.flip_gml_axes {
                            swap_geometry_axes(&reproj)
                        } else {
                            reproj
                        }
                    });
                    write_gml_member(
                        &mut chunk,
                        format,
                        &src.workspace_name,
                        &src.layer_name,
                        &geom_col,
                        &srs_str,
                        &feat,
                        geom_out.as_ref(),
                    );
                    emitted += 1;
                }
                if !chunk.is_empty() && tx.send(Ok(Bytes::from(chunk))).await.is_err() {
                    return;
                }
                if emitted >= meta.count_limit {
                    break 'outer;
                }
            }
        }

        let _ = tx.send(Ok(Bytes::from("</wfs:FeatureCollection>\n"))).await;
    });

    let body = Body::from_stream(ReceiverStream::new(rx));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, format.content_type())
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// True streaming CSV encoder (`WFS-07`, `WFS-08`, `ENC-14`).
fn stream_csv(
    ctx: RequestContext,
    meta: CollectionEncodingMeta,
    sources: Vec<ExecutedFeatureSource>,
    crs_registry: Option<Arc<dyn CrsRegistry>>,
) -> Response {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    tokio::spawn(async move {
        let mut emitted: u64 = 0;
        let mut header_written = false;
        let mut col_names: Vec<String> = Vec::new();

        'outer: for mut src in sources {
            if !header_written {
                col_names = src
                    .schema
                    .fields
                    .iter()
                    .filter(|f| !f.field_type.is_geometry())
                    .map(|f| f.name.clone())
                    .collect();
                let mut hdr_row = Vec::with_capacity(col_names.len() + 2);
                hdr_row.push("FID".to_owned());
                hdr_row.push("geom".to_owned());
                hdr_row.extend(col_names.iter().cloned());
                let mut buf = Vec::new();
                {
                    let mut wtr = csv::Writer::from_writer(&mut buf);
                    let _ = wtr.write_record(&hdr_row);
                    let _ = wtr.flush();
                }
                if tx.send(Ok(Bytes::from(buf))).await.is_err() {
                    return;
                }
                header_written = true;
            }

            while let Some(batch_res) = src.stream.next().await {
                if ctx.is_cancelled() {
                    break 'outer;
                }
                let Ok(batch) = batch_res else {
                    break 'outer;
                };
                let mut buf = Vec::with_capacity(2048);
                {
                    let mut wtr = csv::Writer::from_writer(&mut buf);
                    for feat in batch.features {
                        if emitted >= meta.count_limit {
                            break;
                        }
                        let wkt_str = feat
                            .geometry
                            .as_ref()
                            .map(|g| {
                                let reproj = transform_geometry(
                                    g,
                                    &src.native_crs,
                                    &src.target_crs,
                                    crs_registry.as_deref(),
                                )
                                .unwrap_or_else(|_| g.clone());
                                to_wkt(&reproj)
                            })
                            .unwrap_or_default();
                        let mut row = Vec::with_capacity(col_names.len() + 2);
                        row.push(feat.id.clone());
                        row.push(wkt_str);
                        for col in &col_names {
                            let val = feat
                                .properties
                                .get(col)
                                .map(property_to_plain_string)
                                .unwrap_or_default();
                            row.push(val);
                        }
                        let _ = wtr.write_record(&row);
                        emitted += 1;
                    }
                    let _ = wtr.flush();
                }
                if !buf.is_empty() && tx.send(Ok(Bytes::from(buf))).await.is_err() {
                    return;
                }
                if emitted >= meta.count_limit {
                    break 'outer;
                }
            }
        }
    });

    let body = Body::from_stream(ReceiverStream::new(rx));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, WfsOutputFormat::Csv.content_type())
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"features.csv\"",
        )
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Real SHAPE-ZIP archive encoder (`.shp`, `.shx`, `.dbf`, `.prj`, `.cpg`) (`WFS-07`, `ENC-15`).
async fn encode_shape_zip(
    ctx: &RequestContext,
    meta: &CollectionEncodingMeta,
    mut sources: Vec<ExecutedFeatureSource>,
    crs_registry: Option<&dyn CrsRegistry>,
) -> GsResult<Response> {
    let Some(mut src) = sources.pop() else {
        return Err(GsError::invalid_param("TYPENAMES", "no feature source"));
    };
    let mut features = collect_features(ctx, &mut src, meta.count_limit, crs_registry).await?;
    let layer_stem = sanitize_filename(&src.layer_name);

    let non_geom_fields: Vec<(String, String)> = src
        .schema
        .fields
        .iter()
        .filter(|f| !f.field_type.is_geometry())
        .enumerate()
        .map(|(i, f)| (f.name.clone(), truncate_dbf_field_name(&f.name, i)))
        .collect();

    let mut table_builder = shapefile::dbase::TableWriterBuilder::new();
    let fid_name: shapefile::dbase::FieldName = "FID"
        .try_into()
        .map_err(|e| GsError::internal(format!("invalid dbf field: {e}")))?;
    table_builder = table_builder.add_character_field(fid_name, 64);
    for (_, dbf_name) in &non_geom_fields {
        let fname: shapefile::dbase::FieldName = dbf_name
            .as_str()
            .try_into()
            .map_err(|e| GsError::internal(format!("invalid dbf field '{dbf_name}': {e}")))?;
        table_builder = table_builder.add_character_field(fname, 128);
    }

    let mut shp_buf = Cursor::new(Vec::<u8>::new());
    let mut shx_buf = Cursor::new(Vec::<u8>::new());
    let mut dbf_buf = Cursor::new(Vec::<u8>::new());
    {
        let shape_writer = shapefile::ShapeWriter::with_shx(&mut shp_buf, &mut shx_buf);
        let dbase_writer = table_builder.build_with_dest(&mut dbf_buf);
        let mut writer = shapefile::Writer::new(shape_writer, dbase_writer);

        if features.is_empty() {
            // Ensure valid empty header if zero features matched
            drop(writer);
        } else {
            let geom_kind = detect_dominant_geom_type(&features, src.schema.geometry_type);
            for feat in features.drain(..) {
                let mut rec = shapefile::dbase::Record::default();
                rec.insert(
                    "FID".to_owned(),
                    shapefile::dbase::FieldValue::Character(Some(feat.id.clone())),
                );
                for (orig, dbf_name) in &non_geom_fields {
                    let s = feat
                        .properties
                        .get(orig)
                        .map(property_to_plain_string)
                        .unwrap_or_default();
                    rec.insert(
                        dbf_name.clone(),
                        shapefile::dbase::FieldValue::Character(Some(s)),
                    );
                }
                write_shapefile_record(&mut writer, geom_kind, feat.geometry.as_ref(), &rec)?;
            }
        }
    }

    let mut zip_cursor = Cursor::new(Vec::<u8>::new());
    {
        let mut zip = zip::ZipWriter::new(&mut zip_cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(format!("{layer_stem}.shp"), opts)
            .map_err(|e| GsError::internal(format!("zip error: {e}")))?;
        zip.write_all(shp_buf.get_ref())
            .map_err(|e| GsError::internal(format!("zip write error: {e}")))?;

        zip.start_file(format!("{layer_stem}.shx"), opts)
            .map_err(|e| GsError::internal(format!("zip error: {e}")))?;
        zip.write_all(shx_buf.get_ref())
            .map_err(|e| GsError::internal(format!("zip write error: {e}")))?;

        zip.start_file(format!("{layer_stem}.dbf"), opts)
            .map_err(|e| GsError::internal(format!("zip error: {e}")))?;
        zip.write_all(dbf_buf.get_ref())
            .map_err(|e| GsError::internal(format!("zip write error: {e}")))?;

        zip.start_file(format!("{layer_stem}.cpg"), opts)
            .map_err(|e| GsError::internal(format!("zip error: {e}")))?;
        zip.write_all(b"UTF-8")
            .map_err(|e| GsError::internal(format!("zip write error: {e}")))?;

        zip.start_file(format!("{layer_stem}.prj"), opts)
            .map_err(|e| GsError::internal(format!("zip error: {e}")))?;
        zip.write_all(crs_to_wkt1(&src.target_crs).as_bytes())
            .map_err(|e| GsError::internal(format!("zip write error: {e}")))?;

        zip.finish()
            .map_err(|e| GsError::internal(format!("zip finish error: {e}")))?;
    }

    let disposition = format!("attachment; filename=\"{layer_stem}.zip\"");
    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                WfsOutputFormat::ShapeZip.content_type(),
            ),
            (header::CONTENT_DISPOSITION, disposition.as_str()),
        ],
        zip_cursor.into_inner(),
    )
        .into_response())
}

/// Real OGC GeoPackage 1.3 SQLite encoder (`WFS-07`, `ENC-16`).
async fn encode_geopackage(
    ctx: &RequestContext,
    meta: &CollectionEncodingMeta,
    mut sources: Vec<ExecutedFeatureSource>,
    crs_registry: Option<&dyn CrsRegistry>,
) -> GsResult<Response> {
    let Some(mut src) = sources.pop() else {
        return Err(GsError::invalid_param("TYPENAMES", "no feature source"));
    };
    let features = collect_features(ctx, &mut src, meta.count_limit, crs_registry).await?;
    let table_name = sanitize_sql_ident(&src.layer_name);
    let srid = src.target_crs.epsg_code().unwrap_or(4326) as i32;

    let tmp_file = tempfile::NamedTempFile::new()
        .map_err(|e| GsError::internal(format!("failed to create temp gpkg: {e}")))?;
    let db_path = tmp_file.path().to_path_buf();
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .map_err(|e| GsError::internal(format!("gpkg sqlite open failed: {e}")))?;

    // Set GeoPackage 1.3 application_id (0x47504B47 = 'GPKG') & user_version (10300)
    sqlx::query("PRAGMA application_id = 1196444487;")
        .execute(&pool)
        .await
        .map_err(|e| GsError::internal(format!("gpkg pragma failed: {e}")))?;
    sqlx::query("PRAGMA user_version = 10300;")
        .execute(&pool)
        .await
        .map_err(|e| GsError::internal(format!("gpkg pragma failed: {e}")))?;

    // Create standard GeoPackage metadata tables
    for ddl in [
        "CREATE TABLE gpkg_spatial_ref_sys (srs_name TEXT NOT NULL, srs_id INTEGER NOT NULL PRIMARY KEY, organization TEXT NOT NULL, organization_coordsys_id INTEGER NOT NULL, definition TEXT NOT NULL, description TEXT);",
        "CREATE TABLE gpkg_contents (table_name TEXT NOT NULL PRIMARY KEY, data_type TEXT NOT NULL, identifier TEXT UNIQUE, description TEXT DEFAULT '', last_change DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')), min_x DOUBLE, min_y DOUBLE, max_x DOUBLE, max_y DOUBLE, srs_id INTEGER);",
        "CREATE TABLE gpkg_geometry_columns (table_name TEXT NOT NULL, column_name TEXT NOT NULL, geometry_type_name TEXT NOT NULL, srs_id INTEGER NOT NULL, z TINYINT NOT NULL, m TINYINT NOT NULL, CONSTRAINT pk_geom_cols PRIMARY KEY (table_name, column_name));",
    ] {
        sqlx::query(ddl)
            .execute(&pool)
            .await
            .map_err(|e| GsError::internal(format!("gpkg ddl failed: {e}")))?;
    }

    sqlx::query("INSERT INTO gpkg_spatial_ref_sys VALUES (?, ?, 'EPSG', ?, ?, '')")
        .bind(src.target_crs.as_auth_code())
        .bind(srid)
        .bind(srid)
        .bind(crs_to_wkt1(&src.target_crs))
        .execute(&pool)
        .await
        .map_err(|e| GsError::internal(format!("gpkg srs insert failed: {e}")))?;

    let non_geom_fields: Vec<(String, &FieldType)> = src
        .schema
        .fields
        .iter()
        .filter(|f| !f.field_type.is_geometry())
        .map(|f| (sanitize_sql_ident(&f.name), &f.field_type))
        .collect();

    let mut create_cols = vec![
        "fid INTEGER PRIMARY KEY AUTOINCREMENT".to_owned(),
        "feature_id TEXT".to_owned(),
        "geom BLOB".to_owned(),
    ];
    for (col_ident, ft) in &non_geom_fields {
        let sql_ty = match ft {
            FieldType::Boolean | FieldType::Int32 | FieldType::Int64 => "INTEGER",
            FieldType::Float32 | FieldType::Float64 | FieldType::Decimal => "REAL",
            FieldType::Binary => "BLOB",
            _ => "TEXT",
        };
        create_cols.push(format!("\"{col_ident}\" {sql_ty}"));
    }
    let create_sql = format!(
        "CREATE TABLE \"{table_name}\" ({});",
        create_cols.join(", ")
    );
    sqlx::query(&create_sql)
        .execute(&pool)
        .await
        .map_err(|e| GsError::internal(format!("gpkg feature table failed: {e}")))?;

    let gtype_name = match src.schema.geometry_type {
        Some(GeometryType::Point) => "POINT",
        Some(GeometryType::LineString) => "LINESTRING",
        Some(GeometryType::Polygon) => "POLYGON",
        Some(GeometryType::MultiPoint) => "MULTIPOINT",
        Some(GeometryType::MultiLineString) => "MULTILINESTRING",
        Some(GeometryType::MultiPolygon) => "MULTIPOLYGON",
        _ => "GEOMETRY",
    };
    sqlx::query("INSERT INTO gpkg_contents (table_name, data_type, identifier, srs_id) VALUES (?, 'features', ?, ?)")
        .bind(&table_name)
        .bind(&src.layer_name)
        .bind(srid)
        .execute(&pool)
        .await
        .map_err(|e| GsError::internal(format!("gpkg contents failed: {e}")))?;
    sqlx::query("INSERT INTO gpkg_geometry_columns VALUES (?, 'geom', ?, ?, 0, 0)")
        .bind(&table_name)
        .bind(gtype_name)
        .bind(srid)
        .execute(&pool)
        .await
        .map_err(|e| GsError::internal(format!("gpkg geom_cols failed: {e}")))?;

    let mut col_list = vec!["feature_id".to_owned(), "geom".to_owned()];
    let mut placeholders = vec!["?".to_owned(), "?".to_owned()];
    for (col_ident, _) in &non_geom_fields {
        col_list.push(format!("\"{col_ident}\""));
        placeholders.push("?".to_owned());
    }
    let insert_sql = format!(
        "INSERT INTO \"{table_name}\" ({}) VALUES ({})",
        col_list.join(", "),
        placeholders.join(", ")
    );

    let orig_field_names: Vec<String> = src
        .schema
        .fields
        .iter()
        .filter(|f| !f.field_type.is_geometry())
        .map(|f| f.name.clone())
        .collect();

    for feat in &features {
        let gp_blob = feat.geometry.as_ref().map(|g| encode_gpkg_binary(g, srid));
        let mut q = sqlx::query(&insert_sql).bind(&feat.id).bind(gp_blob);
        for fname in &orig_field_names {
            let val = feat.properties.get(fname);
            q = match val {
                Some(PropertyValue::Int(i)) => q.bind(*i),
                Some(PropertyValue::Float(f)) => q.bind(*f),
                Some(PropertyValue::Bool(b)) => q.bind(i64::from(*b)),
                Some(PropertyValue::Null) | None => q.bind(Option::<String>::None),
                Some(other) => q.bind(property_to_plain_string(other)),
            };
        }
        q.execute(&pool)
            .await
            .map_err(|e| GsError::internal(format!("gpkg row insert failed: {e}")))?;
    }

    pool.close().await;
    let bytes = std::fs::read(&db_path)
        .map_err(|e| GsError::internal(format!("failed to read gpkg output: {e}")))?;
    let disposition = format!(
        "attachment; filename=\"{}.gpkg\"",
        sanitize_filename(&src.layer_name)
    );
    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                WfsOutputFormat::GeoPackage.content_type(),
            ),
            (header::CONTENT_DISPOSITION, disposition.as_str()),
        ],
        bytes,
    )
        .into_response())
}

/// Real FlatGeobuf v3 binary encoder with Hilbert R-tree spatial index (`WFS-07`, `ENC-17`).
async fn encode_flatgeobuf(
    ctx: &RequestContext,
    meta: &CollectionEncodingMeta,
    mut sources: Vec<ExecutedFeatureSource>,
    crs_registry: Option<&dyn CrsRegistry>,
) -> GsResult<Response> {
    let Some(mut src) = sources.pop() else {
        return Err(GsError::invalid_param("TYPENAMES", "no feature source"));
    };
    let features = collect_features(ctx, &mut src, meta.count_limit, crs_registry).await?;
    let epsg = src.target_crs.epsg_code().unwrap_or(4326) as i32;
    let fgb_geom_type = match src.schema.geometry_type {
        Some(GeometryType::Point) => FgbGeomType::Point,
        Some(GeometryType::LineString) => FgbGeomType::LineString,
        Some(GeometryType::Polygon) => FgbGeomType::Polygon,
        Some(GeometryType::MultiPoint) => FgbGeomType::MultiPoint,
        Some(GeometryType::MultiLineString) => FgbGeomType::MultiLineString,
        Some(GeometryType::MultiPolygon) => FgbGeomType::MultiPolygon,
        _ => FgbGeomType::Unknown,
    };

    let options = FgbWriterOptions {
        write_index: !features.is_empty(),
        detect_type: true,
        promote_to_multi: true,
        crs: FgbCrs {
            org: Some(&src.target_crs.authority),
            code: epsg,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut fgb = FgbWriter::create_with_options(&src.layer_name, fgb_geom_type, options)
        .map_err(|e| GsError::internal(format!("failed to create FlatGeobuf writer: {e}")))?;

    let non_geom_fields: Vec<(String, FgbColumnType)> = src
        .schema
        .fields
        .iter()
        .filter(|f| !f.field_type.is_geometry())
        .map(|f| {
            let ct = match f.field_type {
                FieldType::Boolean => FgbColumnType::Bool,
                FieldType::Int32 => FgbColumnType::Int,
                FieldType::Int64 => FgbColumnType::Long,
                FieldType::Float32 => FgbColumnType::Float,
                FieldType::Float64 | FieldType::Decimal => FgbColumnType::Double,
                FieldType::DateTime => FgbColumnType::DateTime,
                FieldType::Binary => FgbColumnType::Binary,
                _ => FgbColumnType::String,
            };
            (f.name.clone(), ct)
        })
        .collect();

    fgb.add_column("fid", FgbColumnType::String, |_, col| {
        col.nullable = false;
    });
    for (col_name, col_type) in &non_geom_fields {
        fgb.add_column(col_name, *col_type, |_, col| {
            col.nullable = true;
        });
    }

    for (feat_idx, feat) in features.iter().enumerate() {
        let Some(ref geom) = feat.geometry else {
            continue;
        };
        feed_feature_to_fgb(&mut fgb, feat_idx as u64, feat, geom, &non_geom_fields)
            .map_err(|e| GsError::internal(format!("FlatGeobuf feature write error: {e}")))?;
    }

    let mut out = Vec::new();
    fgb.write(&mut out)
        .map_err(|e| GsError::internal(format!("FlatGeobuf finalize error: {e}")))?;

    let disposition = format!(
        "attachment; filename=\"{}.fgb\"",
        sanitize_filename(&src.layer_name)
    );
    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                WfsOutputFormat::FlatGeobuf.content_type(),
            ),
            (header::CONTENT_DISPOSITION, disposition.as_str()),
        ],
        out,
    )
        .into_response())
}

fn feed_feature_to_fgb(
    fgb: &mut FgbWriter<'_>,
    idx: u64,
    feat: &Feature,
    geom: &Geometry<f64>,
    fields: &[(String, FgbColumnType)],
) -> flatgeobuf::geozero::error::Result<()> {
    fgb.feature_begin(idx)?;
    fgb.geometry_begin()?;
    feed_geom_to_geozero(fgb, geom, 0)?;
    fgb.geometry_end()?;
    fgb.properties_begin()?;
    fgb.property(0, "fid", &ColumnValue::String(&feat.id))?;
    for (col_i, (col_name, _)) in fields.iter().enumerate() {
        let Some(pv) = feat.properties.get(col_name) else {
            continue;
        };
        let prop_idx = col_i + 1;
        match pv {
            PropertyValue::Null => {}
            PropertyValue::Bool(b) => {
                fgb.property(prop_idx, col_name, &ColumnValue::Bool(*b))?;
            }
            PropertyValue::Int(i) => {
                fgb.property(prop_idx, col_name, &ColumnValue::Long(*i))?;
            }
            PropertyValue::Float(f) => {
                fgb.property(prop_idx, col_name, &ColumnValue::Double(*f))?;
            }
            PropertyValue::Bytes(b) => {
                fgb.property(prop_idx, col_name, &ColumnValue::Binary(b.as_slice()))?;
            }
            other => {
                let s = property_to_plain_string(other);
                fgb.property(prop_idx, col_name, &ColumnValue::String(&s))?;
            }
        }
    }
    fgb.properties_end()?;
    fgb.feature_end(idx)?;
    Ok(())
}

fn feed_geom_to_geozero<P: GeomProcessor>(
    proc: &mut P,
    geom: &Geometry<f64>,
    idx: usize,
) -> flatgeobuf::geozero::error::Result<()> {
    match geom {
        Geometry::Point(p) => {
            proc.point_begin(idx)?;
            proc.xy(p.x(), p.y(), 0)?;
            proc.point_end(idx)?;
        }
        Geometry::Line(l) => {
            proc.linestring_begin(true, 2, idx)?;
            proc.xy(l.start.x, l.start.y, 0)?;
            proc.xy(l.end.x, l.end.y, 1)?;
            proc.linestring_end(true, idx)?;
        }
        Geometry::LineString(ls) => {
            proc.linestring_begin(true, ls.0.len(), idx)?;
            for (ci, c) in ls.0.iter().enumerate() {
                proc.xy(c.x, c.y, ci)?;
            }
            proc.linestring_end(true, idx)?;
        }
        Geometry::Polygon(poly) => {
            let ring_count = 1 + poly.interiors().len();
            proc.polygon_begin(true, ring_count, idx)?;
            proc.linestring_begin(false, poly.exterior().0.len(), 0)?;
            for (ci, c) in poly.exterior().0.iter().enumerate() {
                proc.xy(c.x, c.y, ci)?;
            }
            proc.linestring_end(false, 0)?;
            for (ri, hole) in poly.interiors().iter().enumerate() {
                proc.linestring_begin(false, hole.0.len(), ri + 1)?;
                for (ci, c) in hole.0.iter().enumerate() {
                    proc.xy(c.x, c.y, ci)?;
                }
                proc.linestring_end(false, ri + 1)?;
            }
            proc.polygon_end(true, idx)?;
        }
        Geometry::MultiPoint(mp) => {
            proc.multipoint_begin(mp.0.len(), idx)?;
            for (pi, p) in mp.0.iter().enumerate() {
                proc.xy(p.x(), p.y(), pi)?;
            }
            proc.multipoint_end(idx)?;
        }
        Geometry::MultiLineString(mls) => {
            proc.multilinestring_begin(mls.0.len(), idx)?;
            for (li, ls) in mls.0.iter().enumerate() {
                proc.linestring_begin(false, ls.0.len(), li)?;
                for (ci, c) in ls.0.iter().enumerate() {
                    proc.xy(c.x, c.y, ci)?;
                }
                proc.linestring_end(false, li)?;
            }
            proc.multilinestring_end(idx)?;
        }
        Geometry::MultiPolygon(mpoly) => {
            proc.multipolygon_begin(mpoly.0.len(), idx)?;
            for (pi, poly) in mpoly.0.iter().enumerate() {
                let ring_count = 1 + poly.interiors().len();
                proc.polygon_begin(false, ring_count, pi)?;
                proc.linestring_begin(false, poly.exterior().0.len(), 0)?;
                for (ci, c) in poly.exterior().0.iter().enumerate() {
                    proc.xy(c.x, c.y, ci)?;
                }
                proc.linestring_end(false, 0)?;
                for (ri, hole) in poly.interiors().iter().enumerate() {
                    proc.linestring_begin(false, hole.0.len(), ri + 1)?;
                    for (ci, c) in hole.0.iter().enumerate() {
                        proc.xy(c.x, c.y, ci)?;
                    }
                    proc.linestring_end(false, ri + 1)?;
                }
                proc.polygon_end(false, pi)?;
            }
            proc.multipolygon_end(idx)?;
        }
        Geometry::Rect(r) => {
            let min = r.min();
            let max = r.max();
            proc.polygon_begin(true, 1, idx)?;
            proc.linestring_begin(false, 5, 0)?;
            proc.xy(min.x, min.y, 0)?;
            proc.xy(max.x, min.y, 1)?;
            proc.xy(max.x, max.y, 2)?;
            proc.xy(min.x, max.y, 3)?;
            proc.xy(min.x, min.y, 4)?;
            proc.linestring_end(false, 0)?;
            proc.polygon_end(true, idx)?;
        }
        Geometry::Triangle(t) => {
            let (v1, v2, v3) = (t.v1(), t.v2(), t.v3());
            proc.polygon_begin(true, 1, idx)?;
            proc.linestring_begin(false, 4, 0)?;
            proc.xy(v1.x, v1.y, 0)?;
            proc.xy(v2.x, v2.y, 1)?;
            proc.xy(v3.x, v3.y, 2)?;
            proc.xy(v1.x, v1.y, 3)?;
            proc.linestring_end(false, 0)?;
            proc.polygon_end(true, idx)?;
        }
        Geometry::GeometryCollection(gc) => {
            proc.geometrycollection_begin(gc.0.len(), idx)?;
            for (gi, sub) in gc.0.iter().enumerate() {
                feed_geom_to_geozero(proc, sub, gi)?;
            }
            proc.geometrycollection_end(idx)?;
        }
    }
    Ok(())
}

async fn collect_features(
    ctx: &RequestContext,
    src: &mut ExecutedFeatureSource,
    limit: u64,
    crs_registry: Option<&dyn CrsRegistry>,
) -> GsResult<Vec<Feature>> {
    let mut out = Vec::new();
    while let Some(batch_res) = src.stream.next().await {
        ctx.check_cancelled()?;
        let batch = batch_res?;
        for mut feat in batch.features {
            if out.len() as u64 >= limit {
                return Ok(out);
            }
            if let Some(ref g) = feat.geometry {
                if let Ok(reproj) =
                    transform_geometry(g, &src.native_crs, &src.target_crs, crs_registry)
                {
                    feat.geometry = Some(reproj);
                }
            }
            out.push(feat);
        }
    }
    Ok(out)
}

/// Convert a [`Feature`] and optional [`Geometry<f64>`] to an RFC 7946 GeoJSON `Value`.
#[must_use]
pub fn feature_to_geojson_value(
    feat: &Feature,
    geometry: Option<&Geometry<f64>>,
) -> serde_json::Value {
    let props: serde_json::Map<String, serde_json::Value> = feat
        .properties
        .iter()
        .map(|(k, v)| (k.clone(), v.to_json_value()))
        .collect();
    let geom_json = geometry.map_or(serde_json::Value::Null, geometry_to_geojson_value);
    serde_json::json!({
        "type": "Feature",
        "id": feat.id,
        "geometry": geom_json,
        "properties": props,
    })
}

/// Convert a [`geo_types::Geometry<f64>`] to an RFC 7946 GeoJSON geometry `Value`.
#[must_use]
pub fn geometry_to_geojson_value(geom: &Geometry<f64>) -> serde_json::Value {
    match geom {
        Geometry::Point(p) => serde_json::json!({
            "type": "Point",
            "coordinates": [p.x(), p.y()]
        }),
        Geometry::Line(l) => serde_json::json!({
            "type": "LineString",
            "coordinates": [[l.start.x, l.start.y], [l.end.x, l.end.y]]
        }),
        Geometry::LineString(ls) => serde_json::json!({
            "type": "LineString",
            "coordinates": ls.0.iter().map(|c| [c.x, c.y]).collect::<Vec<_>>()
        }),
        Geometry::Polygon(poly) => {
            let mut rings = vec![poly
                .exterior()
                .0
                .iter()
                .map(|c| [c.x, c.y])
                .collect::<Vec<_>>()];
            for hole in poly.interiors() {
                rings.push(hole.0.iter().map(|c| [c.x, c.y]).collect::<Vec<_>>());
            }
            serde_json::json!({
                "type": "Polygon",
                "coordinates": rings
            })
        }
        Geometry::MultiPoint(mp) => serde_json::json!({
            "type": "MultiPoint",
            "coordinates": mp.0.iter().map(|p| [p.x(), p.y()]).collect::<Vec<_>>()
        }),
        Geometry::MultiLineString(mls) => serde_json::json!({
            "type": "MultiLineString",
            "coordinates": mls.0.iter().map(|ls| ls.0.iter().map(|c| [c.x, c.y]).collect::<Vec<_>>()).collect::<Vec<_>>()
        }),
        Geometry::MultiPolygon(mpoly) => serde_json::json!({
            "type": "MultiPolygon",
            "coordinates": mpoly.0.iter().map(|poly| {
                let mut rings = vec![poly.exterior().0.iter().map(|c| [c.x, c.y]).collect::<Vec<_>>()];
                for hole in poly.interiors() {
                    rings.push(hole.0.iter().map(|c| [c.x, c.y]).collect::<Vec<_>>());
                }
                rings
            }).collect::<Vec<_>>()
        }),
        Geometry::Rect(r) => {
            let min = r.min();
            let max = r.max();
            serde_json::json!({
                "type": "Polygon",
                "coordinates": [[[min.x, min.y], [max.x, min.y], [max.x, max.y], [min.x, max.y], [min.x, min.y]]]
            })
        }
        Geometry::Triangle(t) => {
            let (v1, v2, v3) = (t.v1(), t.v2(), t.v3());
            serde_json::json!({
                "type": "Polygon",
                "coordinates": [[[v1.x, v1.y], [v2.x, v2.y], [v3.x, v3.y], [v1.x, v1.y]]]
            })
        }
        Geometry::GeometryCollection(gc) => serde_json::json!({
            "type": "GeometryCollection",
            "geometries": gc.0.iter().map(geometry_to_geojson_value).collect::<Vec<_>>()
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn write_gml_member(
    out: &mut String,
    format: WfsOutputFormat,
    prefix: &str,
    layer_name: &str,
    geom_col: &str,
    srs_name: &str,
    feat: &Feature,
    geom: Option<&Geometry<f64>>,
) {
    let member_tag = match format {
        WfsOutputFormat::Gml32 => "wfs:member",
        _ => "gml:featureMember",
    };
    let id_attr = match format {
        WfsOutputFormat::Gml2 => "fid",
        _ => "gml:id",
    };
    let p = xml_escape(prefix);
    let l = xml_escape(layer_name);
    let _ = writeln!(out, "  <{member_tag}>");
    let _ = writeln!(out, "    <{p}:{l} {id_attr}=\"{}\">", xml_escape(&feat.id));
    if let Some(g) = geom {
        let gc = xml_escape(geom_col);
        let _ = write!(out, "      <{p}:{gc}>");
        write_gml_geometry(out, format, srs_name, &feat.id, g);
        let _ = writeln!(out, "</{p}:{gc}>");
    }
    for (k, v) in &feat.properties {
        if v.is_null() {
            continue;
        }
        let ek = xml_escape(k);
        let _ = writeln!(
            out,
            "      <{p}:{ek}>{}</{p}:{ek}>",
            xml_escape(&property_to_plain_string(v))
        );
    }
    let _ = writeln!(out, "    </{p}:{l}>");
    let _ = writeln!(out, "  </{member_tag}>");
}

fn write_gml_geometry(
    out: &mut String,
    format: WfsOutputFormat,
    srs_name: &str,
    fid: &str,
    geom: &Geometry<f64>,
) {
    let srs_esc = xml_escape(srs_name);
    let gml_id = if format == WfsOutputFormat::Gml32 {
        format!(" gml:id=\"{}.geom\"", xml_escape(fid))
    } else {
        String::new()
    };
    match geom {
        Geometry::Point(p) => {
            if format == WfsOutputFormat::Gml2 {
                let _ = write!(
                    out,
                    "<gml:Point srsName=\"{srs_esc}\"><gml:coordinates>{},{}</gml:coordinates></gml:Point>",
                    p.x(),
                    p.y()
                );
            } else {
                let _ = write!(
                    out,
                    "<gml:Point{gml_id} srsName=\"{srs_esc}\"><gml:pos>{} {}</gml:pos></gml:Point>",
                    p.x(),
                    p.y()
                );
            }
        }
        Geometry::LineString(ls) => {
            if format == WfsOutputFormat::Gml2 {
                let coords =
                    ls.0.iter()
                        .map(|c| format!("{},{}", c.x, c.y))
                        .collect::<Vec<_>>()
                        .join(" ");
                let _ = write!(
                    out,
                    "<gml:LineString srsName=\"{srs_esc}\"><gml:coordinates>{coords}</gml:coordinates></gml:LineString>"
                );
            } else {
                let pos_list =
                    ls.0.iter()
                        .map(|c| format!("{} {}", c.x, c.y))
                        .collect::<Vec<_>>()
                        .join(" ");
                let _ = write!(
                    out,
                    "<gml:LineString{gml_id} srsName=\"{srs_esc}\"><gml:posList>{pos_list}</gml:posList></gml:LineString>"
                );
            }
        }
        Geometry::Polygon(poly) => {
            if format == WfsOutputFormat::Gml2 {
                let ext = poly
                    .exterior()
                    .0
                    .iter()
                    .map(|c| format!("{},{}", c.x, c.y))
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = write!(
                    out,
                    "<gml:Polygon srsName=\"{srs_esc}\"><gml:outerBoundaryIs><gml:LinearRing><gml:coordinates>{ext}</gml:coordinates></gml:LinearRing></gml:outerBoundaryIs></gml:Polygon>"
                );
            } else {
                let ext = poly
                    .exterior()
                    .0
                    .iter()
                    .map(|c| format!("{} {}", c.x, c.y))
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = write!(
                    out,
                    "<gml:Polygon{gml_id} srsName=\"{srs_esc}\"><gml:exterior><gml:LinearRing><gml:posList>{ext}</gml:posList></gml:LinearRing></gml:exterior>"
                );
                for hole in poly.interiors() {
                    let ring = hole
                        .0
                        .iter()
                        .map(|c| format!("{} {}", c.x, c.y))
                        .collect::<Vec<_>>()
                        .join(" ");
                    let _ = write!(
                        out,
                        "<gml:interior><gml:LinearRing><gml:posList>{ring}</gml:posList></gml:LinearRing></gml:interior>"
                    );
                }
                out.push_str("</gml:Polygon>");
            }
        }
        Geometry::MultiPoint(mp) => {
            let _ = write!(out, "<gml:MultiPoint{gml_id} srsName=\"{srs_esc}\">");
            for (idx, p) in mp.0.iter().enumerate() {
                let _ = write!(out, "<gml:pointMember>");
                write_gml_geometry(
                    out,
                    format,
                    srs_name,
                    &format!("{fid}.p{idx}"),
                    &Geometry::Point(*p),
                );
                out.push_str("</gml:pointMember>");
            }
            out.push_str("</gml:MultiPoint>");
        }
        Geometry::MultiLineString(mls) => {
            let tag = if format == WfsOutputFormat::Gml32 {
                "gml:MultiCurve"
            } else {
                "gml:MultiLineString"
            };
            let member = if format == WfsOutputFormat::Gml32 {
                "gml:curveMember"
            } else {
                "gml:lineStringMember"
            };
            let _ = write!(out, "<{tag}{gml_id} srsName=\"{srs_esc}\">");
            for (idx, ls) in mls.0.iter().enumerate() {
                let _ = write!(out, "<{member}>");
                write_gml_geometry(
                    out,
                    format,
                    srs_name,
                    &format!("{fid}.l{idx}"),
                    &Geometry::LineString(ls.clone()),
                );
                let _ = write!(out, "</{member}>");
            }
            let _ = write!(out, "</{tag}>");
        }
        Geometry::MultiPolygon(mpoly) => {
            let tag = if format == WfsOutputFormat::Gml32 {
                "gml:MultiSurface"
            } else {
                "gml:MultiPolygon"
            };
            let member = if format == WfsOutputFormat::Gml32 {
                "gml:surfaceMember"
            } else {
                "gml:polygonMember"
            };
            let _ = write!(out, "<{tag}{gml_id} srsName=\"{srs_esc}\">");
            for (idx, poly) in mpoly.0.iter().enumerate() {
                let _ = write!(out, "<{member}>");
                write_gml_geometry(
                    out,
                    format,
                    srs_name,
                    &format!("{fid}.pg{idx}"),
                    &Geometry::Polygon(poly.clone()),
                );
                let _ = write!(out, "</{member}>");
            }
            let _ = write!(out, "</{tag}>");
        }
        other => {
            let _ = write!(
                out,
                "<gml:Point{gml_id} srsName=\"{srs_esc}\"><gml:pos>0 0</gml:pos></gml:Point>"
            );
            let _ = other;
        }
    }
}

fn detect_dominant_geom_type(
    features: &[Feature],
    schema_hint: Option<GeometryType>,
) -> GeometryType {
    if let Some(gt) = schema_hint {
        if gt != GeometryType::Geometry {
            return gt;
        }
    }
    for f in features {
        if let Some(ref g) = f.geometry {
            return GeometryType::of_geometry(g);
        }
    }
    GeometryType::Point
}

fn write_shapefile_record<T: IoWrite + std::io::Seek>(
    writer: &mut shapefile::Writer<T>,
    geom_kind: GeometryType,
    geom: Option<&Geometry<f64>>,
    rec: &shapefile::dbase::Record,
) -> GsResult<()> {
    match geom_kind {
        GeometryType::Point | GeometryType::MultiPoint => {
            let pt = match geom {
                Some(Geometry::Point(p)) => shapefile::Point::new(p.x(), p.y()),
                Some(Geometry::MultiPoint(mp)) => mp.0.first().map_or_else(
                    || shapefile::Point::new(0.0, 0.0),
                    |p| shapefile::Point::new(p.x(), p.y()),
                ),
                _ => shapefile::Point::new(0.0, 0.0),
            };
            writer
                .write_shape_and_record(&pt, rec)
                .map_err(|e| GsError::internal(format!("shapefile point write error: {e}")))?;
        }
        GeometryType::LineString | GeometryType::MultiLineString => {
            let parts: Vec<Vec<shapefile::Point>> = match geom {
                Some(Geometry::LineString(ls)) => vec![ls
                    .0
                    .iter()
                    .map(|c| shapefile::Point::new(c.x, c.y))
                    .collect()],
                Some(Geometry::MultiLineString(mls)) => mls
                    .0
                    .iter()
                    .map(|ls| {
                        ls.0.iter()
                            .map(|c| shapefile::Point::new(c.x, c.y))
                            .collect()
                    })
                    .collect(),
                _ => vec![vec![
                    shapefile::Point::new(0.0, 0.0),
                    shapefile::Point::new(0.0, 0.0),
                ]],
            };
            let pl = shapefile::Polyline::with_parts(parts);
            writer
                .write_shape_and_record(&pl, rec)
                .map_err(|e| GsError::internal(format!("shapefile polyline write error: {e}")))?;
        }
        _ => {
            let mut rings: Vec<shapefile::PolygonRing<shapefile::Point>> = Vec::new();
            match geom {
                Some(Geometry::Polygon(poly)) => {
                    rings.push(shapefile::PolygonRing::Outer(
                        poly.exterior()
                            .0
                            .iter()
                            .map(|c| shapefile::Point::new(c.x, c.y))
                            .collect(),
                    ));
                    for hole in poly.interiors() {
                        rings.push(shapefile::PolygonRing::Inner(
                            hole.0
                                .iter()
                                .map(|c| shapefile::Point::new(c.x, c.y))
                                .collect(),
                        ));
                    }
                }
                Some(Geometry::MultiPolygon(mpoly)) => {
                    for poly in &mpoly.0 {
                        rings.push(shapefile::PolygonRing::Outer(
                            poly.exterior()
                                .0
                                .iter()
                                .map(|c| shapefile::Point::new(c.x, c.y))
                                .collect(),
                        ));
                    }
                }
                _ => {
                    rings.push(shapefile::PolygonRing::Outer(vec![
                        shapefile::Point::new(0.0, 0.0),
                        shapefile::Point::new(1.0, 0.0),
                        shapefile::Point::new(1.0, 1.0),
                        shapefile::Point::new(0.0, 0.0),
                    ]));
                }
            }
            let shp_poly = shapefile::Polygon::with_rings(rings);
            writer
                .write_shape_and_record(&shp_poly, rec)
                .map_err(|e| GsError::internal(format!("shapefile polygon write error: {e}")))?;
        }
    }
    Ok(())
}

/// Encode a 2D [`Geometry<f64>`] as a standard OGC GeoPackage Binary (GP header + little-endian WKB).
fn encode_gpkg_binary(geom: &Geometry<f64>, srid: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    // Magic 'GP', version 0, flags = 0x01 (little-endian, no envelope, standard geometry)
    out.extend_from_slice(&[b'G', b'P', 0, 1]);
    out.extend_from_slice(&srid.to_le_bytes());
    write_wkb_le(&mut out, geom);
    out
}

fn write_wkb_le(out: &mut Vec<u8>, geom: &Geometry<f64>) {
    match geom {
        Geometry::Point(p) => {
            out.push(1); // NDR little endian
            out.extend_from_slice(&1_u32.to_le_bytes());
            out.extend_from_slice(&p.x().to_le_bytes());
            out.extend_from_slice(&p.y().to_le_bytes());
        }
        Geometry::LineString(ls) => {
            out.push(1);
            out.extend_from_slice(&2_u32.to_le_bytes());
            out.extend_from_slice(&(ls.0.len() as u32).to_le_bytes());
            for c in &ls.0 {
                out.extend_from_slice(&c.x.to_le_bytes());
                out.extend_from_slice(&c.y.to_le_bytes());
            }
        }
        Geometry::Polygon(poly) => {
            out.push(1);
            out.extend_from_slice(&3_u32.to_le_bytes());
            let ring_count = 1 + poly.interiors().len();
            out.extend_from_slice(&(ring_count as u32).to_le_bytes());
            out.extend_from_slice(&(poly.exterior().0.len() as u32).to_le_bytes());
            for c in &poly.exterior().0 {
                out.extend_from_slice(&c.x.to_le_bytes());
                out.extend_from_slice(&c.y.to_le_bytes());
            }
            for hole in poly.interiors() {
                out.extend_from_slice(&(hole.0.len() as u32).to_le_bytes());
                for c in &hole.0 {
                    out.extend_from_slice(&c.x.to_le_bytes());
                    out.extend_from_slice(&c.y.to_le_bytes());
                }
            }
        }
        Geometry::MultiPoint(mp) => {
            out.push(1);
            out.extend_from_slice(&4_u32.to_le_bytes());
            out.extend_from_slice(&(mp.0.len() as u32).to_le_bytes());
            for p in &mp.0 {
                write_wkb_le(out, &Geometry::Point(*p));
            }
        }
        Geometry::MultiLineString(mls) => {
            out.push(1);
            out.extend_from_slice(&5_u32.to_le_bytes());
            out.extend_from_slice(&(mls.0.len() as u32).to_le_bytes());
            for ls in &mls.0 {
                write_wkb_le(out, &Geometry::LineString(ls.clone()));
            }
        }
        Geometry::MultiPolygon(mpoly) => {
            out.push(1);
            out.extend_from_slice(&6_u32.to_le_bytes());
            out.extend_from_slice(&(mpoly.0.len() as u32).to_le_bytes());
            for poly in &mpoly.0 {
                write_wkb_le(out, &Geometry::Polygon(poly.clone()));
            }
        }
        _ => {
            out.push(1);
            out.extend_from_slice(&1_u32.to_le_bytes());
            out.extend_from_slice(&0.0_f64.to_le_bytes());
            out.extend_from_slice(&0.0_f64.to_le_bytes());
        }
    }
}

fn crs_to_wkt1(crs: &CrsRef) -> &'static str {
    match crs.epsg_code() {
        Some(3857) => "PROJCS[\"WGS 84 / Pseudo-Mercator\",GEOGCS[\"WGS 84\",DATUM[\"WGS_1984\",SPHEROID[\"WGS 84\",6378137,298.257223563]],PRIMEM[\"Greenwich\",0],UNIT[\"degree\",0.0174532925199433]],PROJECTION[\"Mercator_1SP\"],PARAMETER[\"central_meridian\",0],PARAMETER[\"scale_factor\",1],PARAMETER[\"false_easting\",0],PARAMETER[\"false_northing\",0],UNIT[\"metre\",1],AUTHORITY[\"EPSG\",\"3857\"]]",
        Some(4490) => "GEOGCS[\"China Geodetic Coordinate System 2000\",DATUM[\"China_2000\",SPHEROID[\"CGCS2000\",6378137,298.257222101]],PRIMEM[\"Greenwich\",0],UNIT[\"degree\",0.0174532925199433],AUTHORITY[\"EPSG\",\"4490\"]]",
        _ => "GEOGCS[\"WGS 84\",DATUM[\"WGS_1984\",SPHEROID[\"WGS 84\",6378137,298.257223563]],PRIMEM[\"Greenwich\",0],UNIT[\"degree\",0.0174532925199433],AUTHORITY[\"EPSG\",\"4326\"]]",
    }
}

pub(crate) fn property_to_plain_string(v: &PropertyValue) -> String {
    match v {
        PropertyValue::Null => String::new(),
        PropertyValue::Bool(b) => b.to_string(),
        PropertyValue::Int(i) => i.to_string(),
        PropertyValue::Float(f) => f.to_string(),
        PropertyValue::String(s) => s.clone(),
        PropertyValue::Date(d) => d.format("%Y-%m-%d").to_string(),
        PropertyValue::DateTime(dt) => dt.to_rfc3339(),
        PropertyValue::Uuid(u) => u.to_string(),
        other => other.to_json_value().to_string(),
    }
}

fn sanitize_filename(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "layer".to_owned()
    } else {
        s
    }
}

fn sanitize_sql_ident(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() || s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        s.insert(0, 't');
    }
    s
}

fn truncate_dbf_field_name(name: &str, idx: usize) -> String {
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(10)
        .collect();
    if clean.is_empty() || clean.eq_ignore_ascii_case("FID") {
        format!("F_{idx}")
    } else {
        clean
    }
}
