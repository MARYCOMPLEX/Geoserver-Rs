//! Vector feature export encoders: streaming GeoJSON, streaming GML 2 / 3.1 / 3.2,
//! CSV, Shapefile ZIP (`.shp`/`.shx`/`.dbf`/`.prj`/`.cpg`), and FlatGeobuf
//! (`ENC-12`..`ENC-17`).
//!
//! Clean-room implementations adhering to:
//! - RFC 7946 (GeoJSON)
//! - OGC GML 2.1.2, GML 3.1.1, GML 3.2.1
//! - RFC 4180 (CSV with WKT geometry)
//! - ESRI Shapefile Technical Description (1998)
//! - FlatGeobuf Specification v3 (Hilbert R-tree indexed)

use crate::context::property_to_display_string;
use bytes::Bytes;
use flatgeobuf::geozero::{ColumnValue, FeatureProcessor, GeomProcessor, PropertyProcessor};
use flatgeobuf::{ColumnType, FgbCrs, FgbWriter, FgbWriterOptions, GeometryType as FgbGeomType};
use geo_types::Geometry;
use gs_crs::CrsRef;
use gs_geo::to_wkt;
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_store_api::{Feature, FeatureSchema, FieldType, PropertyValue};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use quick_xml::Writer as XmlWriter;
use serde::{Deserialize, Serialize};
use shapefile::dbase::{FieldName, FieldValue, Record as DbfRecord, TableWriterBuilder};
use shapefile::{
    Point as ShpPoint, Polygon as ShpPolygon, PolygonRing, Polyline as ShpPolyline, ShapeWriter,
};
use std::collections::BTreeSet;
use std::io::{Cursor, Write};
use tokio_util::sync::CancellationToken;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// GML output version selector (`ENC-13`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GmlVersion {
    Gml2,
    Gml31,
    Gml32,
}

/// Supported vector data export formats (`ENC-12`..`ENC-17`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VectorExportFormat {
    GeoJson,
    Gml2,
    Gml31,
    Gml32,
    Csv,
    ShapefileZip,
    FlatGeobuf,
}

impl VectorExportFormat {
    #[must_use]
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::GeoJson => "application/geo+json",
            Self::Gml2 => "text/xml; subtype=gml/2.1.2",
            Self::Gml31 => "text/xml; subtype=gml/3.1.1",
            Self::Gml32 => "application/gml+xml; version=3.2",
            Self::Csv => "text/csv; charset=utf-8",
            Self::ShapefileZip => "application/zip",
            Self::FlatGeobuf => "application/flatgeobuf",
        }
    }
}

/// Stream a RFC 7946 GeoJSON `FeatureCollection` directly to any [`Write`] sink (`ENC-12`).
pub fn write_geojson_stream<W: Write>(
    writer: &mut W,
    features: &[Feature],
    bbox: Option<BBox2D>,
    coord_precision: Option<usize>,
    cancel_token: &CancellationToken,
) -> GsResult<()> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    writer
        .write_all(br#"{"type":"FeatureCollection""#)
        .map_err(io_err)?;
    if let Some(b) = bbox {
        write!(
            writer,
            r#","bbox":[{},{},{},{}]"#,
            round_opt(b.min_x, coord_precision),
            round_opt(b.min_y, coord_precision),
            round_opt(b.max_x, coord_precision),
            round_opt(b.max_y, coord_precision),
        )
        .map_err(io_err)?;
    }
    writer.write_all(br#","features":["#).map_err(io_err)?;

    for (idx, feat) in features.iter().enumerate() {
        if idx % 256 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        if idx > 0 {
            writer.write_all(b",").map_err(io_err)?;
        }
        writer
            .write_all(br#"{"type":"Feature","id":"#)
            .map_err(io_err)?;
        serde_json::to_writer(&mut *writer, &feat.id).map_err(json_err)?;
        writer.write_all(br#","geometry":"#).map_err(io_err)?;
        match &feat.geometry {
            Some(g) => write_geojson_geometry(writer, g, coord_precision)?,
            None => writer.write_all(b"null").map_err(io_err)?,
        }
        writer.write_all(br#","properties":{"#).map_err(io_err)?;
        for (p_idx, (k, v)) in feat.properties.iter().enumerate() {
            if p_idx > 0 {
                writer.write_all(b",").map_err(io_err)?;
            }
            serde_json::to_writer(&mut *writer, k).map_err(json_err)?;
            writer.write_all(b":").map_err(io_err)?;
            serde_json::to_writer(&mut *writer, &v.to_json_value()).map_err(json_err)?;
        }
        writer.write_all(b"}}").map_err(io_err)?;
    }

    writer.write_all(b"]}").map_err(io_err)?;
    Ok(())
}

/// Encode features as RFC 7946 GeoJSON bytes (`ENC-12`).
pub fn encode_geojson(
    features: &[Feature],
    bbox: Option<BBox2D>,
    coord_precision: Option<usize>,
    cancel_token: &CancellationToken,
) -> GsResult<Bytes> {
    let mut buf = Vec::with_capacity(features.len() * 128 + 128);
    write_geojson_stream(&mut buf, features, bbox, coord_precision, cancel_token)?;
    Ok(Bytes::from(buf))
}

/// Stream OGC GML 2.1.2 / 3.1.1 / 3.2.1 `wfs:FeatureCollection` XML directly to a [`Write`] sink (`ENC-13`).
#[allow(clippy::too_many_arguments)]
pub fn write_gml_stream<W: Write>(
    writer: &mut W,
    type_name: &str,
    namespace_prefix: &str,
    namespace_uri: &str,
    crs: &CrsRef,
    features: &[Feature],
    version: GmlVersion,
    cancel_token: &CancellationToken,
) -> GsResult<()> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let mut xml = XmlWriter::new(writer);
    xml.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .map_err(xml_err)?;

    let (wfs_ns, gml_ns, member_tag) = match version {
        GmlVersion::Gml2 => (
            "http://www.opengis.net/wfs",
            "http://www.opengis.net/gml",
            "gml:featureMember",
        ),
        GmlVersion::Gml31 => (
            "http://www.opengis.net/wfs",
            "http://www.opengis.net/gml",
            "gml:featureMember",
        ),
        GmlVersion::Gml32 => (
            "http://www.opengis.net/wfs/2.0",
            "http://www.opengis.net/gml/3.2",
            "wfs:member",
        ),
    };

    let mut root = BytesStart::new("wfs:FeatureCollection");
    root.push_attribute(("xmlns:wfs", wfs_ns));
    root.push_attribute(("xmlns:gml", gml_ns));
    let ns_attr = format!("xmlns:{namespace_prefix}");
    root.push_attribute((ns_attr.as_str(), namespace_uri));
    let count_str = features.len().to_string();
    match version {
        GmlVersion::Gml32 => {
            root.push_attribute(("numberMatched", count_str.as_str()));
            root.push_attribute(("numberReturned", count_str.as_str()));
        }
        GmlVersion::Gml2 | GmlVersion::Gml31 => {
            root.push_attribute(("numberOfFeatures", count_str.as_str()));
        }
    }
    xml.write_event(Event::Start(root)).map_err(xml_err)?;

    let srs_name = crs.as_auth_code();
    let qname = format!("{namespace_prefix}:{type_name}");

    for (idx, feat) in features.iter().enumerate() {
        if idx % 128 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        xml.write_event(Event::Start(BytesStart::new(member_tag)))
            .map_err(xml_err)?;

        let mut feat_el = BytesStart::new(qname.as_str());
        let id_attr = match version {
            GmlVersion::Gml2 => "fid",
            GmlVersion::Gml31 | GmlVersion::Gml32 => "gml:id",
        };
        feat_el.push_attribute((id_attr, feat.id.as_str()));
        xml.write_event(Event::Start(feat_el)).map_err(xml_err)?;

        if let Some(geom) = &feat.geometry {
            let geom_prop = format!("{namespace_prefix}:geom");
            xml.write_event(Event::Start(BytesStart::new(geom_prop.as_str())))
                .map_err(xml_err)?;
            write_gml_geometry(&mut xml, geom, &srs_name, version)?;
            xml.write_event(Event::End(BytesEnd::new(geom_prop.as_str())))
                .map_err(xml_err)?;
        }

        for (k, v) in &feat.properties {
            if v.is_null() {
                continue;
            }
            let prop_tag = format!("{namespace_prefix}:{k}");
            xml.write_event(Event::Start(BytesStart::new(prop_tag.as_str())))
                .map_err(xml_err)?;
            let text = property_to_display_string(v);
            xml.write_event(Event::Text(BytesText::new(&text)))
                .map_err(xml_err)?;
            xml.write_event(Event::End(BytesEnd::new(prop_tag.as_str())))
                .map_err(xml_err)?;
        }

        xml.write_event(Event::End(BytesEnd::new(qname.as_str())))
            .map_err(xml_err)?;
        xml.write_event(Event::End(BytesEnd::new(member_tag)))
            .map_err(xml_err)?;
    }

    xml.write_event(Event::End(BytesEnd::new("wfs:FeatureCollection")))
        .map_err(xml_err)?;
    Ok(())
}

/// Encode features as OGC GML 2 / 3.1 / 3.2 XML bytes (`ENC-13`).
pub fn encode_gml(
    type_name: &str,
    namespace_prefix: &str,
    namespace_uri: &str,
    crs: &CrsRef,
    features: &[Feature],
    version: GmlVersion,
    cancel_token: &CancellationToken,
) -> GsResult<Bytes> {
    let mut buf = Vec::with_capacity(features.len() * 256 + 256);
    write_gml_stream(
        &mut buf,
        type_name,
        namespace_prefix,
        namespace_uri,
        crs,
        features,
        version,
        cancel_token,
    )?;
    Ok(Bytes::from(buf))
}

/// Encode features as RFC 4180 CSV with WKT geometry column (`ENC-14`).
pub fn encode_csv(
    features: &[Feature],
    schema: Option<&FeatureSchema>,
    cancel_token: &CancellationToken,
) -> GsResult<Bytes> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let columns = collect_property_columns(features, schema);
    let mut wtr = csv::Writer::from_writer(Vec::with_capacity(features.len() * 64 + 64));

    let mut header = Vec::with_capacity(columns.len() + 2);
    header.push("FID".to_owned());
    header.push("WKT".to_owned());
    header.extend(columns.iter().cloned());
    wtr.write_record(&header).map_err(|e| GsError::Render {
        message: format!("failed to write CSV header: {e}"),
    })?;

    for (idx, feat) in features.iter().enumerate() {
        if idx % 256 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let mut row = Vec::with_capacity(columns.len() + 2);
        row.push(feat.id.clone());
        row.push(feat.geometry.as_ref().map_or_else(String::new, to_wkt));
        for col in &columns {
            row.push(
                feat.get(col)
                    .map_or_else(String::new, property_to_display_string),
            );
        }
        wtr.write_record(&row).map_err(|e| GsError::Render {
            message: format!("failed to write CSV record: {e}"),
        })?;
    }

    let bytes = wtr.into_inner().map_err(|e| GsError::Render {
        message: format!("failed to flush CSV writer: {e}"),
    })?;
    Ok(Bytes::from(bytes))
}

/// Encode features into an ESRI Shapefile ZIP archive containing `.shp`, `.shx`, `.dbf`,
/// `.prj`, and `.cpg` (`UTF-8`) (`ENC-15`).
pub fn encode_shapefile_zip(
    layer_name: &str,
    crs: &CrsRef,
    features: &[Feature],
    schema: Option<&FeatureSchema>,
    cancel_token: &CancellationToken,
) -> GsResult<Bytes> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let safe_base: String = layer_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let base = if safe_base.is_empty() {
        "layer"
    } else {
        safe_base.as_str()
    };

    let columns = collect_property_columns(features, schema);
    let mut shp_cursor = Cursor::new(Vec::<u8>::new());
    let mut shx_cursor = Cursor::new(Vec::<u8>::new());
    let mut dbf_cursor = Cursor::new(Vec::<u8>::new());

    // Build DBF schema (ESRI DBF field names are max 10 ASCII chars)
    let mut dbf_field_map: Vec<(String, String, DbfFieldKind)> = Vec::new();
    let mut builder = TableWriterBuilder::new();
    let fid_name = FieldName::try_from("FID").map_err(|e| GsError::Render {
        message: format!("invalid DBF field name: {e}"),
    })?;
    builder = builder.add_character_field(fid_name, 64);

    let mut used_dbf_names: BTreeSet<String> = BTreeSet::new();
    used_dbf_names.insert("FID".to_owned());

    for col in &columns {
        let dbf_name = make_unique_dbf_name(col, &mut used_dbf_names);
        let kind = infer_dbf_kind(col, features, schema);
        let fname = FieldName::try_from(dbf_name.as_str()).map_err(|e| GsError::Render {
            message: format!("invalid DBF field name '{dbf_name}': {e}"),
        })?;
        builder = match kind {
            DbfFieldKind::NumericInt => builder.add_numeric_field(fname, 18, 0),
            DbfFieldKind::NumericFloat => builder.add_numeric_field(fname, 19, 6),
            DbfFieldKind::Logical => builder.add_logical_field(fname),
            DbfFieldKind::Character => builder.add_character_field(fname, 128),
        };
        dbf_field_map.push((col.clone(), dbf_name, kind));
    }

    // Determine dominant shapefile geometry class (Point / Polyline / Polygon)
    let shp_kind = detect_shapefile_geom_kind(features);
    {
        let mut shape_writer = ShapeWriter::with_shx(&mut shp_cursor, &mut shx_cursor);
        let mut dbf_writer = builder.build_with_dest(&mut dbf_cursor);

        for (idx, feat) in features.iter().enumerate() {
            if idx % 256 == 0 && cancel_token.is_cancelled() {
                return Err(GsError::Cancelled);
            }
            let Some(geom) = &feat.geometry else {
                continue;
            };
            let wrote = match shp_kind {
                ShpKind::Point => {
                    if let Some(pt) = geom_to_shp_point(geom) {
                        shape_writer.write_shape(&pt).map_err(shp_err)?;
                        true
                    } else {
                        false
                    }
                }
                ShpKind::Polyline => {
                    if let Some(pl) = geom_to_shp_polyline(geom) {
                        shape_writer.write_shape(&pl).map_err(shp_err)?;
                        true
                    } else {
                        false
                    }
                }
                ShpKind::Polygon => {
                    if let Some(pg) = geom_to_shp_polygon(geom) {
                        shape_writer.write_shape(&pg).map_err(shp_err)?;
                        true
                    } else {
                        false
                    }
                }
            };
            if !wrote {
                continue;
            }

            let mut rec = DbfRecord::default();
            rec.insert(
                "FID".to_owned(),
                FieldValue::Character(Some(truncate_chars(&feat.id, 64))),
            );
            for (orig, dbf_name, kind) in &dbf_field_map {
                let fv = match (feat.get(orig), kind) {
                    (None | Some(PropertyValue::Null), DbfFieldKind::Character) => {
                        FieldValue::Character(None)
                    }
                    (None | Some(PropertyValue::Null), DbfFieldKind::Logical) => {
                        FieldValue::Logical(None)
                    }
                    (None | Some(PropertyValue::Null), _) => FieldValue::Numeric(None),
                    (Some(v), DbfFieldKind::NumericInt) => FieldValue::Numeric(v.as_f64()),
                    (Some(v), DbfFieldKind::NumericFloat) => FieldValue::Numeric(v.as_f64()),
                    (Some(v), DbfFieldKind::Logical) => FieldValue::Logical(v.as_bool()),
                    (Some(v), DbfFieldKind::Character) => FieldValue::Character(Some(
                        truncate_chars(&property_to_display_string(v), 128),
                    )),
                };
                rec.insert(dbf_name.clone(), fv);
            }
            dbf_writer.write_record(&rec).map_err(|e| GsError::Render {
                message: format!("failed to write DBF record: {e}"),
            })?;
        }
        shape_writer.finalize().map_err(shp_err)?;
        dbf_writer.finalize().map_err(|e| GsError::Render {
            message: format!("failed to finalize DBF writer: {e}"),
        })?;
    }

    // Assemble ZIP archive with .shp, .shx, .dbf, .prj, .cpg
    let mut zip_cursor = Cursor::new(Vec::<u8>::new());
    {
        let mut zip = ZipWriter::new(&mut zip_cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let prj = crs_to_esri_wkt1(crs);
        let entries: [(&str, &[u8]); 5] = [
            ("shp", shp_cursor.get_ref()),
            ("shx", shx_cursor.get_ref()),
            ("dbf", dbf_cursor.get_ref()),
            ("prj", prj.as_bytes()),
            ("cpg", b"UTF-8"),
        ];
        for (ext, data) in entries {
            zip.start_file(format!("{base}.{ext}"), opts)
                .map_err(zip_err)?;
            zip.write_all(data).map_err(io_err)?;
        }
        zip.finish().map_err(zip_err)?;
    }

    Ok(Bytes::from(zip_cursor.into_inner()))
}

/// Encode features into a Hilbert-indexed FlatGeobuf (`.fgb`) binary buffer (`ENC-17`).
pub fn encode_flatgeobuf(
    layer_name: &str,
    crs: &CrsRef,
    features: &[Feature],
    schema: Option<&FeatureSchema>,
    cancel_token: &CancellationToken,
) -> GsResult<Bytes> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let columns = collect_property_columns(features, schema);
    let epsg = crs.epsg_code().unwrap_or(4326) as i32;
    let fgb_geom_type = detect_fgb_geom_type(features);

    let mut fgb = FgbWriter::create_with_options(
        layer_name,
        fgb_geom_type,
        FgbWriterOptions {
            write_index: true,
            detect_type: true,
            promote_to_multi: true,
            crs: FgbCrs {
                org: Some(&crs.authority),
                code: epsg,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .map_err(fgb_err)?;

    fgb.add_column("fid", ColumnType::String, |_, _| {});
    let mut col_types = Vec::with_capacity(columns.len());
    for col in &columns {
        let ct = infer_fgb_column_type(col, features, schema);
        fgb.add_column(col, ct, |_, _| {});
        col_types.push(ct);
    }

    for (idx, feat) in features.iter().enumerate() {
        if idx % 256 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let Some(geom) = &feat.geometry else {
            continue;
        };
        fgb.feature_begin(idx as u64).map_err(geozero_err)?;
        fgb.geometry_begin().map_err(geozero_err)?;
        feed_geom_to_geozero(&mut fgb, geom)?;
        fgb.geometry_end().map_err(geozero_err)?;

        fgb.properties_begin().map_err(geozero_err)?;
        fgb.property(0, "fid", &ColumnValue::String(&feat.id))
            .map_err(geozero_err)?;
        for (ci, col) in columns.iter().enumerate() {
            if let Some(val) = feat.get(col) {
                match (val, col_types[ci]) {
                    (PropertyValue::Null, _) => {}
                    (PropertyValue::Bool(b), ColumnType::Bool) => {
                        fgb.property(ci + 1, col, &ColumnValue::Bool(*b))
                            .map_err(geozero_err)?;
                    }
                    (PropertyValue::Int(i), ColumnType::Long) => {
                        fgb.property(ci + 1, col, &ColumnValue::Long(*i))
                            .map_err(geozero_err)?;
                    }
                    (v, ColumnType::Double) => {
                        if let Some(f) = v.as_f64() {
                            fgb.property(ci + 1, col, &ColumnValue::Double(f))
                                .map_err(geozero_err)?;
                        }
                    }
                    (v, _) => {
                        let s = property_to_display_string(v);
                        fgb.property(ci + 1, col, &ColumnValue::String(&s))
                            .map_err(geozero_err)?;
                    }
                }
            }
        }
        fgb.properties_end().map_err(geozero_err)?;
        fgb.feature_end(idx as u64).map_err(geozero_err)?;
    }

    let mut out = Vec::new();
    fgb.write(&mut out).map_err(fgb_err)?;
    Ok(Bytes::from(out))
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn round_opt(v: f64, prec: Option<usize>) -> f64 {
    match prec {
        Some(p) if p <= 12 => {
            let factor = 10_f64.powi(p as i32);
            (v * factor).round() / factor
        }
        _ => v,
    }
}

fn write_geojson_geometry<W: Write>(
    w: &mut W,
    geom: &Geometry<f64>,
    prec: Option<usize>,
) -> GsResult<()> {
    let write_coord = |w: &mut W, x: f64, y: f64| -> GsResult<()> {
        write!(w, "[{},{}]", round_opt(x, prec), round_opt(y, prec)).map_err(io_err)
    };
    let write_line = |w: &mut W, coords: &[geo_types::Coord<f64>]| -> GsResult<()> {
        w.write_all(b"[").map_err(io_err)?;
        for (i, c) in coords.iter().enumerate() {
            if i > 0 {
                w.write_all(b",").map_err(io_err)?;
            }
            write_coord(w, c.x, c.y)?;
        }
        w.write_all(b"]").map_err(io_err)
    };
    let write_poly_rings = |w: &mut W, poly: &geo_types::Polygon<f64>| -> GsResult<()> {
        w.write_all(b"[").map_err(io_err)?;
        write_line(w, &poly.exterior().0)?;
        for hole in poly.interiors() {
            w.write_all(b",").map_err(io_err)?;
            write_line(w, &hole.0)?;
        }
        w.write_all(b"]").map_err(io_err)
    };

    match geom {
        Geometry::Point(p) => {
            w.write_all(br#"{"type":"Point","coordinates":"#)
                .map_err(io_err)?;
            write_coord(w, p.x(), p.y())?;
            w.write_all(b"}").map_err(io_err)
        }
        Geometry::MultiPoint(mp) => {
            w.write_all(br#"{"type":"MultiPoint","coordinates":["#)
                .map_err(io_err)?;
            for (i, p) in mp.0.iter().enumerate() {
                if i > 0 {
                    w.write_all(b",").map_err(io_err)?;
                }
                write_coord(w, p.x(), p.y())?;
            }
            w.write_all(b"]}").map_err(io_err)
        }
        Geometry::Line(l) => {
            w.write_all(br#"{"type":"LineString","coordinates":"#)
                .map_err(io_err)?;
            write_line(w, &[l.start, l.end])?;
            w.write_all(b"}").map_err(io_err)
        }
        Geometry::LineString(ls) => {
            w.write_all(br#"{"type":"LineString","coordinates":"#)
                .map_err(io_err)?;
            write_line(w, &ls.0)?;
            w.write_all(b"}").map_err(io_err)
        }
        Geometry::MultiLineString(mls) => {
            w.write_all(br#"{"type":"MultiLineString","coordinates":["#)
                .map_err(io_err)?;
            for (i, ls) in mls.0.iter().enumerate() {
                if i > 0 {
                    w.write_all(b",").map_err(io_err)?;
                }
                write_line(w, &ls.0)?;
            }
            w.write_all(b"]}").map_err(io_err)
        }
        Geometry::Polygon(p) => {
            w.write_all(br#"{"type":"Polygon","coordinates":"#)
                .map_err(io_err)?;
            write_poly_rings(w, p)?;
            w.write_all(b"}").map_err(io_err)
        }
        Geometry::MultiPolygon(mp) => {
            w.write_all(br#"{"type":"MultiPolygon","coordinates":["#)
                .map_err(io_err)?;
            for (i, p) in mp.0.iter().enumerate() {
                if i > 0 {
                    w.write_all(b",").map_err(io_err)?;
                }
                write_poly_rings(w, p)?;
            }
            w.write_all(b"]}").map_err(io_err)
        }
        Geometry::Rect(r) => write_geojson_geometry(w, &Geometry::Polygon(r.to_polygon()), prec),
        Geometry::Triangle(t) => {
            write_geojson_geometry(w, &Geometry::Polygon(t.to_polygon()), prec)
        }
        Geometry::GeometryCollection(gc) => {
            w.write_all(br#"{"type":"GeometryCollection","geometries":["#)
                .map_err(io_err)?;
            for (i, g) in gc.0.iter().enumerate() {
                if i > 0 {
                    w.write_all(b",").map_err(io_err)?;
                }
                write_geojson_geometry(w, g, prec)?;
            }
            w.write_all(b"]}").map_err(io_err)
        }
    }
}

fn write_gml_geometry<W: Write>(
    xml: &mut XmlWriter<W>,
    geom: &Geometry<f64>,
    srs_name: &str,
    version: GmlVersion,
) -> GsResult<()> {
    match geom {
        Geometry::Point(p) => {
            let mut el = BytesStart::new("gml:Point");
            el.push_attribute(("srsName", srs_name));
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            write_gml_coords(xml, &[p.0], version, true)?;
            xml.write_event(Event::End(BytesEnd::new("gml:Point")))
                .map_err(xml_err)?;
        }
        Geometry::LineString(ls) => {
            let mut el = BytesStart::new("gml:LineString");
            el.push_attribute(("srsName", srs_name));
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            write_gml_coords(xml, &ls.0, version, false)?;
            xml.write_event(Event::End(BytesEnd::new("gml:LineString")))
                .map_err(xml_err)?;
        }
        Geometry::Line(l) => {
            let mut el = BytesStart::new("gml:LineString");
            el.push_attribute(("srsName", srs_name));
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            write_gml_coords(xml, &[l.start, l.end], version, false)?;
            xml.write_event(Event::End(BytesEnd::new("gml:LineString")))
                .map_err(xml_err)?;
        }
        Geometry::Polygon(poly) => {
            write_gml_polygon(xml, poly, srs_name, version)?;
        }
        Geometry::MultiPoint(mp) => {
            let mut el = BytesStart::new("gml:MultiPoint");
            el.push_attribute(("srsName", srs_name));
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            for p in &mp.0 {
                xml.write_event(Event::Start(BytesStart::new("gml:pointMember")))
                    .map_err(xml_err)?;
                write_gml_geometry(xml, &Geometry::Point(*p), srs_name, version)?;
                xml.write_event(Event::End(BytesEnd::new("gml:pointMember")))
                    .map_err(xml_err)?;
            }
            xml.write_event(Event::End(BytesEnd::new("gml:MultiPoint")))
                .map_err(xml_err)?;
        }
        Geometry::MultiLineString(mls) => {
            let tag = match version {
                GmlVersion::Gml2 => "gml:MultiLineString",
                GmlVersion::Gml31 | GmlVersion::Gml32 => "gml:MultiCurve",
            };
            let mem = match version {
                GmlVersion::Gml2 => "gml:lineStringMember",
                GmlVersion::Gml31 | GmlVersion::Gml32 => "gml:curveMember",
            };
            let mut el = BytesStart::new(tag);
            el.push_attribute(("srsName", srs_name));
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            for ls in &mls.0 {
                xml.write_event(Event::Start(BytesStart::new(mem)))
                    .map_err(xml_err)?;
                write_gml_geometry(xml, &Geometry::LineString(ls.clone()), srs_name, version)?;
                xml.write_event(Event::End(BytesEnd::new(mem)))
                    .map_err(xml_err)?;
            }
            xml.write_event(Event::End(BytesEnd::new(tag)))
                .map_err(xml_err)?;
        }
        Geometry::MultiPolygon(mp) => {
            let tag = match version {
                GmlVersion::Gml2 => "gml:MultiPolygon",
                GmlVersion::Gml31 | GmlVersion::Gml32 => "gml:MultiSurface",
            };
            let mem = match version {
                GmlVersion::Gml2 => "gml:polygonMember",
                GmlVersion::Gml31 | GmlVersion::Gml32 => "gml:surfaceMember",
            };
            let mut el = BytesStart::new(tag);
            el.push_attribute(("srsName", srs_name));
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            for p in &mp.0 {
                xml.write_event(Event::Start(BytesStart::new(mem)))
                    .map_err(xml_err)?;
                write_gml_polygon(xml, p, srs_name, version)?;
                xml.write_event(Event::End(BytesEnd::new(mem)))
                    .map_err(xml_err)?;
            }
            xml.write_event(Event::End(BytesEnd::new(tag)))
                .map_err(xml_err)?;
        }
        Geometry::Rect(r) => write_gml_polygon(xml, &r.to_polygon(), srs_name, version)?,
        Geometry::Triangle(t) => write_gml_polygon(xml, &t.to_polygon(), srs_name, version)?,
        Geometry::GeometryCollection(gc) => {
            let mut el = BytesStart::new("gml:MultiGeometry");
            el.push_attribute(("srsName", srs_name));
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            for g in &gc.0 {
                xml.write_event(Event::Start(BytesStart::new("gml:geometryMember")))
                    .map_err(xml_err)?;
                write_gml_geometry(xml, g, srs_name, version)?;
                xml.write_event(Event::End(BytesEnd::new("gml:geometryMember")))
                    .map_err(xml_err)?;
            }
            xml.write_event(Event::End(BytesEnd::new("gml:MultiGeometry")))
                .map_err(xml_err)?;
        }
    }
    Ok(())
}

fn write_gml_polygon<W: Write>(
    xml: &mut XmlWriter<W>,
    poly: &geo_types::Polygon<f64>,
    srs_name: &str,
    version: GmlVersion,
) -> GsResult<()> {
    let mut el = BytesStart::new("gml:Polygon");
    el.push_attribute(("srsName", srs_name));
    xml.write_event(Event::Start(el)).map_err(xml_err)?;

    let ext_tag = match version {
        GmlVersion::Gml2 => "gml:outerBoundaryIs",
        GmlVersion::Gml31 | GmlVersion::Gml32 => "gml:exterior",
    };
    let int_tag = match version {
        GmlVersion::Gml2 => "gml:innerBoundaryIs",
        GmlVersion::Gml31 | GmlVersion::Gml32 => "gml:interior",
    };

    xml.write_event(Event::Start(BytesStart::new(ext_tag)))
        .map_err(xml_err)?;
    xml.write_event(Event::Start(BytesStart::new("gml:LinearRing")))
        .map_err(xml_err)?;
    write_gml_coords(xml, &poly.exterior().0, version, false)?;
    xml.write_event(Event::End(BytesEnd::new("gml:LinearRing")))
        .map_err(xml_err)?;
    xml.write_event(Event::End(BytesEnd::new(ext_tag)))
        .map_err(xml_err)?;

    for hole in poly.interiors() {
        xml.write_event(Event::Start(BytesStart::new(int_tag)))
            .map_err(xml_err)?;
        xml.write_event(Event::Start(BytesStart::new("gml:LinearRing")))
            .map_err(xml_err)?;
        write_gml_coords(xml, &hole.0, version, false)?;
        xml.write_event(Event::End(BytesEnd::new("gml:LinearRing")))
            .map_err(xml_err)?;
        xml.write_event(Event::End(BytesEnd::new(int_tag)))
            .map_err(xml_err)?;
    }

    xml.write_event(Event::End(BytesEnd::new("gml:Polygon")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_gml_coords<W: Write>(
    xml: &mut XmlWriter<W>,
    coords: &[geo_types::Coord<f64>],
    version: GmlVersion,
    is_single_point: bool,
) -> GsResult<()> {
    match version {
        GmlVersion::Gml2 => {
            let mut el = BytesStart::new("gml:coordinates");
            el.push_attribute(("decimal", "."));
            el.push_attribute(("cs", ","));
            el.push_attribute(("ts", " "));
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            let text: String = coords
                .iter()
                .map(|c| format!("{},{}", c.x, c.y))
                .collect::<Vec<_>>()
                .join(" ");
            xml.write_event(Event::Text(BytesText::new(&text)))
                .map_err(xml_err)?;
            xml.write_event(Event::End(BytesEnd::new("gml:coordinates")))
                .map_err(xml_err)?;
        }
        GmlVersion::Gml31 | GmlVersion::Gml32 => {
            let tag = if is_single_point {
                "gml:pos"
            } else {
                "gml:posList"
            };
            let mut el = BytesStart::new(tag);
            if !is_single_point {
                el.push_attribute(("srsDimension", "2"));
            }
            xml.write_event(Event::Start(el)).map_err(xml_err)?;
            let text: String = coords
                .iter()
                .map(|c| format!("{} {}", c.x, c.y))
                .collect::<Vec<_>>()
                .join(" ");
            xml.write_event(Event::Text(BytesText::new(&text)))
                .map_err(xml_err)?;
            xml.write_event(Event::End(BytesEnd::new(tag)))
                .map_err(xml_err)?;
        }
    }
    Ok(())
}

fn collect_property_columns(features: &[Feature], schema: Option<&FeatureSchema>) -> Vec<String> {
    if let Some(s) = schema {
        return s
            .fields
            .iter()
            .filter(|f| !f.field_type.is_geometry())
            .map(|f| f.name.clone())
            .collect();
    }
    let mut cols = BTreeSet::new();
    for f in features {
        for k in f.properties.keys() {
            cols.insert(k.clone());
        }
    }
    cols.into_iter().collect()
}

#[derive(Clone, Copy)]
enum DbfFieldKind {
    NumericInt,
    NumericFloat,
    Logical,
    Character,
}

fn infer_dbf_kind(col: &str, features: &[Feature], schema: Option<&FeatureSchema>) -> DbfFieldKind {
    if let Some(s) = schema {
        if let Some(fd) = s.field(col) {
            return match fd.field_type {
                FieldType::Int32 | FieldType::Int64 => DbfFieldKind::NumericInt,
                FieldType::Float32 | FieldType::Float64 | FieldType::Decimal => {
                    DbfFieldKind::NumericFloat
                }
                FieldType::Boolean => DbfFieldKind::Logical,
                _ => DbfFieldKind::Character,
            };
        }
    }
    for f in features {
        if let Some(v) = f.get(col) {
            match v {
                PropertyValue::Null => continue,
                PropertyValue::Int(_) => return DbfFieldKind::NumericInt,
                PropertyValue::Float(_) => return DbfFieldKind::NumericFloat,
                PropertyValue::Bool(_) => return DbfFieldKind::Logical,
                _ => return DbfFieldKind::Character,
            }
        }
    }
    DbfFieldKind::Character
}

fn make_unique_dbf_name(orig: &str, used: &mut BTreeSet<String>) -> String {
    let clean: String = orig
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(10)
        .collect::<String>()
        .to_ascii_uppercase();
    let base = if clean.is_empty() {
        "FIELD".to_owned()
    } else {
        clean
    };
    if used.insert(base.clone()) {
        return base;
    }
    for n in 1..1000 {
        let suffix = n.to_string();
        let prefix: String = base
            .chars()
            .take(10usize.saturating_sub(suffix.len()))
            .collect();
        let candidate = format!("{prefix}{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    "F_OVERFLOW".to_owned()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

#[derive(Clone, Copy)]
enum ShpKind {
    Point,
    Polyline,
    Polygon,
}

fn detect_shapefile_geom_kind(features: &[Feature]) -> ShpKind {
    for f in features {
        if let Some(g) = &f.geometry {
            return match g {
                Geometry::Point(_) | Geometry::MultiPoint(_) => ShpKind::Point,
                Geometry::Line(_) | Geometry::LineString(_) | Geometry::MultiLineString(_) => {
                    ShpKind::Polyline
                }
                Geometry::Polygon(_)
                | Geometry::MultiPolygon(_)
                | Geometry::Rect(_)
                | Geometry::Triangle(_) => ShpKind::Polygon,
                Geometry::GeometryCollection(_) => ShpKind::Point,
            };
        }
    }
    ShpKind::Point
}

fn geom_to_shp_point(g: &Geometry<f64>) -> Option<ShpPoint> {
    match g {
        Geometry::Point(p) => Some(ShpPoint::new(p.x(), p.y())),
        Geometry::MultiPoint(mp) => mp.0.first().map(|p| ShpPoint::new(p.x(), p.y())),
        _ => None,
    }
}

fn geom_to_shp_polyline(g: &Geometry<f64>) -> Option<ShpPolyline> {
    match g {
        Geometry::Line(l) => Some(ShpPolyline::new(vec![
            ShpPoint::new(l.start.x, l.start.y),
            ShpPoint::new(l.end.x, l.end.y),
        ])),
        Geometry::LineString(ls) => {
            let pts: Vec<ShpPoint> = ls.0.iter().map(|c| ShpPoint::new(c.x, c.y)).collect();
            if pts.len() >= 2 {
                Some(ShpPolyline::new(pts))
            } else {
                None
            }
        }
        Geometry::MultiLineString(mls) => {
            let parts: Vec<Vec<ShpPoint>> = mls
                .0
                .iter()
                .filter(|ls| ls.0.len() >= 2)
                .map(|ls| ls.0.iter().map(|c| ShpPoint::new(c.x, c.y)).collect())
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(ShpPolyline::with_parts(parts))
            }
        }
        _ => None,
    }
}

fn geom_to_shp_polygon(g: &Geometry<f64>) -> Option<ShpPolygon> {
    let mut rings = Vec::new();
    let mut push_poly = |p: &geo_types::Polygon<f64>| {
        let ext: Vec<ShpPoint> = p
            .exterior()
            .0
            .iter()
            .map(|c| ShpPoint::new(c.x, c.y))
            .collect();
        if ext.len() >= 3 {
            rings.push(PolygonRing::Outer(ext));
            for hole in p.interiors() {
                let inner: Vec<ShpPoint> = hole.0.iter().map(|c| ShpPoint::new(c.x, c.y)).collect();
                if inner.len() >= 3 {
                    rings.push(PolygonRing::Inner(inner));
                }
            }
        }
    };
    match g {
        Geometry::Polygon(p) => push_poly(p),
        Geometry::MultiPolygon(mp) => {
            for p in &mp.0 {
                push_poly(p);
            }
        }
        Geometry::Rect(r) => push_poly(&r.to_polygon()),
        Geometry::Triangle(t) => push_poly(&t.to_polygon()),
        _ => return None,
    }
    if rings.is_empty() {
        None
    } else {
        Some(ShpPolygon::with_rings(rings))
    }
}

fn crs_to_esri_wkt1(crs: &CrsRef) -> String {
    match crs.epsg_code() {
        Some(3857) => {
            "PROJCS[\"WGS_1984_Web_Mercator_Auxiliary_Sphere\",GEOGCS[\"GCS_WGS_1984\",DATUM[\"D_WGS_1984\",SPHEROID[\"WGS_1984\",6378137.0,298.257223563]],PRIMEM[\"Greenwich\",0.0],UNIT[\"Degree\",0.0174532925199433]],PROJECTION[\"Mercator_Auxiliary_Sphere\"],PARAMETER[\"False_Easting\",0.0],PARAMETER[\"False_Northing\",0.0],PARAMETER[\"Central_Meridian\",0.0],PARAMETER[\"Standard_Parallel_1\",0.0],PARAMETER[\"Auxiliary_Sphere_Type\",0.0],UNIT[\"Meter\",1.0]]".to_owned()
        }
        Some(4490) => {
            "GEOGCS[\"GCS_China_Geodetic_Coordinate_System_2000\",DATUM[\"D_China_2000\",SPHEROID[\"CGCS2000\",6378137.0,298.257222101]],PRIMEM[\"Greenwich\",0.0],UNIT[\"Degree\",0.0174532925199433]]".to_owned()
        }
        _ => {
            "GEOGCS[\"GCS_WGS_1984\",DATUM[\"D_WGS_1984\",SPHEROID[\"WGS_1984\",6378137.0,298.257223563]],PRIMEM[\"Greenwich\",0.0],UNIT[\"Degree\",0.0174532925199433]]".to_owned()
        }
    }
}

fn detect_fgb_geom_type(features: &[Feature]) -> FgbGeomType {
    for f in features {
        if let Some(g) = &f.geometry {
            return match g {
                Geometry::Point(_) => FgbGeomType::Point,
                Geometry::MultiPoint(_) => FgbGeomType::MultiPoint,
                Geometry::Line(_) | Geometry::LineString(_) => FgbGeomType::LineString,
                Geometry::MultiLineString(_) => FgbGeomType::MultiLineString,
                Geometry::Polygon(_) | Geometry::Rect(_) | Geometry::Triangle(_) => {
                    FgbGeomType::Polygon
                }
                Geometry::MultiPolygon(_) => FgbGeomType::MultiPolygon,
                Geometry::GeometryCollection(_) => FgbGeomType::GeometryCollection,
            };
        }
    }
    FgbGeomType::Unknown
}

fn infer_fgb_column_type(
    col: &str,
    features: &[Feature],
    schema: Option<&FeatureSchema>,
) -> ColumnType {
    if let Some(s) = schema {
        if let Some(fd) = s.field(col) {
            return match fd.field_type {
                FieldType::Boolean => ColumnType::Bool,
                FieldType::Int32 | FieldType::Int64 => ColumnType::Long,
                FieldType::Float32 | FieldType::Float64 | FieldType::Decimal => ColumnType::Double,
                _ => ColumnType::String,
            };
        }
    }
    for f in features {
        if let Some(v) = f.get(col) {
            match v {
                PropertyValue::Null => continue,
                PropertyValue::Bool(_) => return ColumnType::Bool,
                PropertyValue::Int(_) => return ColumnType::Long,
                PropertyValue::Float(_) => return ColumnType::Double,
                _ => return ColumnType::String,
            }
        }
    }
    ColumnType::String
}

fn feed_geom_to_geozero(fgb: &mut FgbWriter<'_>, geom: &Geometry<f64>) -> GsResult<()> {
    match geom {
        Geometry::Point(p) => {
            fgb.point_begin(0).map_err(geozero_err)?;
            fgb.xy(p.x(), p.y(), 0).map_err(geozero_err)?;
            fgb.point_end(0).map_err(geozero_err)?;
        }
        Geometry::MultiPoint(mp) => {
            fgb.multipoint_begin(mp.0.len(), 0).map_err(geozero_err)?;
            for (i, p) in mp.0.iter().enumerate() {
                fgb.xy(p.x(), p.y(), i).map_err(geozero_err)?;
            }
            fgb.multipoint_end(0).map_err(geozero_err)?;
        }
        Geometry::Line(l) => {
            fgb.linestring_begin(true, 2, 0).map_err(geozero_err)?;
            fgb.xy(l.start.x, l.start.y, 0).map_err(geozero_err)?;
            fgb.xy(l.end.x, l.end.y, 1).map_err(geozero_err)?;
            fgb.linestring_end(true, 0).map_err(geozero_err)?;
        }
        Geometry::LineString(ls) => {
            fgb.linestring_begin(true, ls.0.len(), 0)
                .map_err(geozero_err)?;
            for (i, c) in ls.0.iter().enumerate() {
                fgb.xy(c.x, c.y, i).map_err(geozero_err)?;
            }
            fgb.linestring_end(true, 0).map_err(geozero_err)?;
        }
        Geometry::MultiLineString(mls) => {
            fgb.multilinestring_begin(mls.0.len(), 0)
                .map_err(geozero_err)?;
            for (li, ls) in mls.0.iter().enumerate() {
                fgb.linestring_begin(false, ls.0.len(), li)
                    .map_err(geozero_err)?;
                for (i, c) in ls.0.iter().enumerate() {
                    fgb.xy(c.x, c.y, i).map_err(geozero_err)?;
                }
                fgb.linestring_end(false, li).map_err(geozero_err)?;
            }
            fgb.multilinestring_end(0).map_err(geozero_err)?;
        }
        Geometry::Polygon(p) => {
            feed_polygon_to_geozero(fgb, p, true, 0)?;
        }
        Geometry::MultiPolygon(mp) => {
            fgb.multipolygon_begin(mp.0.len(), 0).map_err(geozero_err)?;
            for (pi, p) in mp.0.iter().enumerate() {
                feed_polygon_to_geozero(fgb, p, false, pi)?;
            }
            fgb.multipolygon_end(0).map_err(geozero_err)?;
        }
        Geometry::Rect(r) => feed_polygon_to_geozero(fgb, &r.to_polygon(), true, 0)?,
        Geometry::Triangle(t) => feed_polygon_to_geozero(fgb, &t.to_polygon(), true, 0)?,
        Geometry::GeometryCollection(gc) => {
            if let Some(first) = gc.0.first() {
                feed_geom_to_geozero(fgb, first)?;
            }
        }
    }
    Ok(())
}

fn feed_polygon_to_geozero(
    fgb: &mut FgbWriter<'_>,
    poly: &geo_types::Polygon<f64>,
    tagged: bool,
    idx: usize,
) -> GsResult<()> {
    let ring_count = 1 + poly.interiors().len();
    fgb.polygon_begin(tagged, ring_count, idx)
        .map_err(geozero_err)?;
    fgb.linestring_begin(false, poly.exterior().0.len(), 0)
        .map_err(geozero_err)?;
    for (i, c) in poly.exterior().0.iter().enumerate() {
        fgb.xy(c.x, c.y, i).map_err(geozero_err)?;
    }
    fgb.linestring_end(false, 0).map_err(geozero_err)?;
    for (ri, hole) in poly.interiors().iter().enumerate() {
        fgb.linestring_begin(false, hole.0.len(), ri + 1)
            .map_err(geozero_err)?;
        for (i, c) in hole.0.iter().enumerate() {
            fgb.xy(c.x, c.y, i).map_err(geozero_err)?;
        }
        fgb.linestring_end(false, ri + 1).map_err(geozero_err)?;
    }
    fgb.polygon_end(tagged, idx).map_err(geozero_err)?;
    Ok(())
}

fn io_err(e: std::io::Error) -> GsError {
    GsError::Render {
        message: format!("vector encoder I/O error: {e}"),
    }
}
fn json_err(e: serde_json::Error) -> GsError {
    GsError::Render {
        message: format!("GeoJSON serialization error: {e}"),
    }
}
fn xml_err(e: std::io::Error) -> GsError {
    GsError::Render {
        message: format!("GML XML write error: {e}"),
    }
}
fn shp_err(e: shapefile::Error) -> GsError {
    GsError::Render {
        message: format!("Shapefile write error: {e}"),
    }
}
fn zip_err(e: zip::result::ZipError) -> GsError {
    GsError::Render {
        message: format!("Shapefile ZIP archive error: {e}"),
    }
}
fn fgb_err(e: flatgeobuf::Error) -> GsError {
    GsError::Render {
        message: format!("FlatGeobuf write error: {e}"),
    }
}
fn geozero_err(e: flatgeobuf::geozero::error::GeozeroError) -> GsError {
    GsError::Render {
        message: format!("FlatGeobuf geometry feed error: {e}"),
    }
}
