//! CSV vector store supporting Lon/Lat coordinate columns and WKT geometry columns (`VEC-26`).

use crate::common::query_eval::{apply_query_pipeline, features_to_stream};
use crate::common::{
    bbox_to_aabb, compute_field_stats, extract_path_param, infer_schema_fields, IndexedFeatureBBox,
};
use crate::store_types;
use async_trait::async_trait;
use chrono::DateTime;
use geo_types::{Coord, Geometry, Point};
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureSchema, FeatureStream, FieldStats,
    JsonSchemaParamBuilder, NativeLayerMeta, ParamFieldDescriptor, PropertyValue,
    StoreCapabilities, StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind, VectorQuery,
    VectorStore,
};
use rstar::RTree;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// Geometry extraction strategy for [`CsvVectorStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CsvStoreOptions {
    /// Explicit WKT column name (e.g. `"wkt"`, `"geom"`). Auto-detected if `None`.
    pub wkt_column: Option<String>,
    /// Explicit longitude / X column name. Auto-detected if `None`.
    pub lon_column: Option<String>,
    /// Explicit latitude / Y column name. Auto-detected if `None`.
    pub lat_column: Option<String>,
    /// Field delimiter byte (default `b','`).
    pub delimiter: u8,
    /// Native CRS (default `EPSG:4326`).
    pub crs: CrsRef,
    /// When both WKT and Lon/Lat exist, prefer WKT if `true` (default `true`).
    pub prefer_wkt: bool,
}

impl Default for CsvStoreOptions {
    fn default() -> Self {
        Self {
            wkt_column: None,
            lon_column: None,
            lat_column: None,
            delimiter: b',',
            crs: CrsRef::epsg(4326),
            prefer_wkt: true,
        }
    }
}

/// Pure-Rust CSV geospatial vector store supporting WKT and Lon/Lat columns.
#[derive(Debug)]
pub struct CsvVectorStore {
    path: PathBuf,
    layer_name: String,
    schema: Arc<FeatureSchema>,
    features: Vec<Feature>,
    rtree: RTree<IndexedFeatureBBox>,
    bbox: Option<BBox2D>,
}

impl CsvVectorStore {
    /// Open a CSV file using default auto-detected geometry columns (`wkt` or `lon`/`lat`).
    pub fn open(path: impl AsRef<Path>) -> GsResult<Self> {
        Self::open_with_options(path, CsvStoreOptions::default())
    }

    /// Open a CSV file with explicit column / delimiter / CRS options.
    pub fn open_with_options(path: impl AsRef<Path>, opts: CsvStoreOptions) -> GsResult<Self> {
        let path_buf = path.as_ref().to_path_buf();
        if !path_buf.exists() {
            return Err(GsError::not_found(
                "csv_file",
                path_buf.display().to_string(),
            ));
        }
        let layer_name = path_buf
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("csv")
            .to_owned();

        let mut reader = csv::ReaderBuilder::new()
            .delimiter(opts.delimiter)
            .flexible(true)
            .from_path(&path_buf)
            .map_err(|e| GsError::Store {
                message: format!("failed to open CSV '{}': {e}", path_buf.display()),
            })?;

        let headers: Vec<String> = reader
            .headers()
            .map_err(|e| GsError::Store {
                message: format!("failed to read CSV headers '{}': {e}", path_buf.display()),
            })?
            .iter()
            .map(|h| h.trim().trim_start_matches('\u{feff}').to_owned())
            .collect();

        let wkt_idx = find_column_index(
            &headers,
            opts.wkt_column.as_deref(),
            &["wkt", "geometry", "geom", "the_geom", "shape"],
        );
        let lon_idx = find_column_index(
            &headers,
            opts.lon_column.as_deref(),
            &["lon", "lng", "longitude", "long", "x", "easting"],
        );
        let lat_idx = find_column_index(
            &headers,
            opts.lat_column.as_deref(),
            &["lat", "latitude", "y", "northing"],
        );

        let mut features = Vec::new();
        for (row_idx, rec_res) in reader.records().enumerate() {
            let rec = rec_res.map_err(|e| GsError::Store {
                message: format!("CSV parse error at row {}: {e}", row_idx + 2),
            })?;

            let geom = extract_row_geometry(&rec, wkt_idx, lon_idx, lat_idx, opts.prefer_wkt)?;
            let mut props = BTreeMap::new();
            for (col_idx, col_name) in headers.iter().enumerate() {
                if Some(col_idx) == wkt_idx {
                    continue;
                }
                let raw = rec.get(col_idx).unwrap_or("").trim();
                props.insert(col_name.clone(), parse_csv_scalar(raw));
            }
            let fid = props
                .get("id")
                .or_else(|| props.get("code"))
                .and_then(PropertyValue::as_str)
                .map_or_else(|| (row_idx + 1).to_string(), ToOwned::to_owned);

            features.push(Feature {
                id: fid,
                geometry: geom,
                properties: props,
            });
        }

        let srid = opts.crs.epsg_code().and_then(|c| i32::try_from(c).ok());
        let fields = infer_schema_fields(&features, "geometry", srid);
        let mut schema = FeatureSchema::new(layer_name.clone(), fields);
        schema.native_crs = Some(opts.crs);

        let bbox = features
            .iter()
            .filter_map(Feature::bbox)
            .reduce(|acc, b| acc.union(&b));

        let items: Vec<IndexedFeatureBBox> = features
            .iter()
            .enumerate()
            .filter_map(|(idx, f)| {
                f.bbox().map(|bb| IndexedFeatureBBox {
                    index: idx,
                    bbox: bb,
                })
            })
            .collect();
        let rtree = RTree::bulk_load(items);

        Ok(Self {
            path: path_buf,
            layer_name,
            schema: Arc::new(schema),
            features,
            rtree,
            bbox,
        })
    }

    fn ensure_layer(&self, native_name: &str) -> GsResult<()> {
        if native_name == self.layer_name {
            Ok(())
        } else {
            Err(GsError::not_found("layer", native_name))
        }
    }
}

fn find_column_index(
    headers: &[String],
    explicit: Option<&str>,
    candidates: &[&str],
) -> Option<usize> {
    if let Some(target) = explicit {
        return headers
            .iter()
            .position(|h| h.eq_ignore_ascii_case(target.trim()));
    }
    for cand in candidates {
        if let Some(idx) = headers.iter().position(|h| h.eq_ignore_ascii_case(cand)) {
            return Some(idx);
        }
    }
    None
}

fn extract_row_geometry(
    rec: &csv::StringRecord,
    wkt_idx: Option<usize>,
    lon_idx: Option<usize>,
    lat_idx: Option<usize>,
    prefer_wkt: bool,
) -> GsResult<Option<Geometry<f64>>> {
    let parse_wkt = || -> GsResult<Option<Geometry<f64>>> {
        if let Some(idx) = wkt_idx {
            let s = rec.get(idx).unwrap_or("").trim();
            if !s.is_empty() {
                return Ok(Some(gs_geo::from_wkt(s)?));
            }
        }
        Ok(None)
    };

    let parse_lon_lat = || -> Option<Geometry<f64>> {
        let (Some(xi), Some(yi)) = (lon_idx, lat_idx) else {
            return None;
        };
        let x = rec.get(xi)?.trim().parse::<f64>().ok()?;
        let y = rec.get(yi)?.trim().parse::<f64>().ok()?;
        if x.is_finite() && y.is_finite() {
            Some(Geometry::Point(Point(Coord { x, y })))
        } else {
            None
        }
    };

    if prefer_wkt {
        if let Some(g) = parse_wkt()? {
            return Ok(Some(g));
        }
        Ok(parse_lon_lat())
    } else {
        if let Some(g) = parse_lon_lat() {
            return Ok(Some(g));
        }
        parse_wkt()
    }
}

fn parse_csv_scalar(raw: &str) -> PropertyValue {
    if raw.is_empty() {
        return PropertyValue::Null;
    }
    if raw.eq_ignore_ascii_case("true") {
        return PropertyValue::Bool(true);
    }
    if raw.eq_ignore_ascii_case("false") {
        return PropertyValue::Bool(false);
    }
    if let Ok(i) = raw.parse::<i64>() {
        return PropertyValue::Int(i);
    }
    if let Ok(f) = raw.parse::<f64>() {
        if f.is_finite() {
            return PropertyValue::Float(f);
        }
    }
    if raw.len() >= 19 && raw.contains('T') {
        if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
            return PropertyValue::DateTime(dt.with_timezone(&chrono::Utc));
        }
    }
    PropertyValue::String(raw.to_owned())
}

#[async_trait]
impl VectorStore for CsvVectorStore {
    fn store_type(&self) -> &'static str {
        store_types::CSV
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            spatial_filter_pushdown: true,
            fast_count: true,
            dimensions: true,
            ..StoreCapabilities::default()
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let start = Instant::now();
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some("csv-1.0".to_owned()),
            message: format!(
                "CSV store '{}' loaded {} feature(s)",
                self.path.display(),
                self.features.len()
            ),
            native_layer_count: Some(1),
        })
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        ctx.check_cancelled()?;
        Ok(vec![NativeLayerMeta {
            native_name: self.layer_name.clone(),
            title: Some(self.layer_name.clone()),
            geometry_type: self.schema.geometry_type,
            native_crs: self.schema.native_crs.clone(),
            native_bbox: self.bbox,
            estimated_feature_count: Some(self.features.len() as u64),
            is_view: false,
        }])
    }

    async fn schema(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        ctx.check_cancelled()?;
        self.ensure_layer(native_name)?;
        Ok(Arc::clone(&self.schema))
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        ctx.check_cancelled()?;
        self.ensure_layer(&query.native_name)?;
        let candidates = match (query.bbox, query.hints.use_spatial_index) {
            (Some(bb), true) => {
                let env = bbox_to_aabb(bb);
                let mut idxs: Vec<usize> = self
                    .rtree
                    .locate_in_envelope_intersecting(env)
                    .map(|item| item.index)
                    .collect();
                idxs.sort_unstable();
                idxs.dedup();
                idxs.into_iter()
                    .filter_map(|i| self.features.get(i).cloned())
                    .collect()
            }
            _ => self.features.clone(),
        };
        let (out_schema, matched) = apply_query_pipeline(ctx, &self.schema, candidates, query)?;
        Ok(features_to_stream(
            out_schema,
            matched,
            query.hints.batch_size,
        ))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        ctx.check_cancelled()?;
        self.ensure_layer(&query.native_name)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            return Ok(self.features.len() as u64);
        }
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        let (_, matched) = apply_query_pipeline(ctx, &self.schema, self.features.clone(), &q)?;
        Ok(matched.len() as u64)
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        ctx.check_cancelled()?;
        self.ensure_layer(&query.native_name)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            return Ok(self.bbox);
        }
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        q.include_geometry = true;
        let (_, matched) = apply_query_pipeline(ctx, &self.schema, self.features.clone(), &q)?;
        Ok(matched
            .iter()
            .filter_map(Feature::bbox)
            .reduce(|acc, b| acc.union(&b)))
    }

    async fn field_stats(
        &self,
        ctx: &RequestContext,
        native_name: &str,
        field: &str,
    ) -> GsResult<Option<FieldStats>> {
        ctx.check_cancelled()?;
        self.ensure_layer(native_name)?;
        Ok(Some(compute_field_stats(&self.features, field)))
    }
}

/// Factory for [`CsvVectorStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct CsvStoreFactory;

#[async_trait]
impl StoreFactory for CsvStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("CSV Vector Store")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "CSV File Path".to_owned(),
                description:
                    "Path to a delimited text file containing lon/lat or WKT geometry columns"
                        .to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "wkt_column".to_owned(),
                title: "WKT Column".to_owned(),
                description: "Optional column name containing WKT geometry".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "lon_column".to_owned(),
                title: "Longitude / X Column".to_owned(),
                description: "Optional column name containing longitude or X coordinates"
                    .to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "lat_column".to_owned(),
                title: "Latitude / Y Column".to_owned(),
                description: "Optional column name containing latitude or Y coordinates".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "delimiter".to_owned(),
                title: "Delimiter".to_owned(),
                description: "Single-character field delimiter (default ',')".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String(",".to_owned())),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "crs".to_owned(),
                title: "Coordinate Reference System".to_owned(),
                description: "CRS identifier (default EPSG:4326)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("EPSG:4326".to_owned())),
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::CSV.to_owned(),
            display_name: "CSV / Delimited Text".to_owned(),
            description: "Delimited text vector store supporting Lon/Lat and WKT geometry columns"
                .to_owned(),
            kind: StoreKind::Vector,
            capabilities: StoreCapabilities {
                spatial_filter_pushdown: true,
                fast_count: true,
                dimensions: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![".csv".to_owned(), ".tsv".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "CSV 'path' parameter is required"))?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let defaults = CsvStoreOptions::default();
        let delimiter = params
            .get("delimiter")
            .and_then(Value::as_str)
            .and_then(|s| s.bytes().next())
            .unwrap_or(defaults.delimiter);
        let crs = match params.get("crs").and_then(Value::as_str) {
            Some(crs_str) => CrsRef::parse(crs_str)?,
            None => defaults.crs,
        };
        let opts = CsvStoreOptions {
            wkt_column: params
                .get("wkt_column")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            lon_column: params
                .get("lon_column")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            lat_column: params
                .get("lat_column")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            delimiter,
            crs,
            ..defaults
        };
        Ok(StoreHandle::Vector(Arc::new(
            CsvVectorStore::open_with_options(path, opts)?,
        )))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let store = CsvVectorStore::open(path)?;
        store.test_connection(ctx).await
    }
}
