//! GeoJSON (RFC 7946) and GeoJSONSeq (RFC 8142 / NDJSON) vector store (`VEC-21`, `VEC-22`).
//!
//! Supports both single files and multi-file directories, streaming line-by-line decoding for
//! GeoJSONSeq, and an in-memory R-tree side-index for fast spatial bbox queries.

use crate::common::query_eval::{apply_query_pipeline, features_to_stream};
use crate::common::{
    bbox_to_aabb, compute_field_stats, extract_path_param, geojson_feature_to_gs,
    geojson_geometry_to_geo, infer_schema_fields, IndexedFeatureBBox,
};
use crate::store_types;
use async_trait::async_trait;
use geojson::GeoJson;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureSchema, FeatureStream, FieldStats,
    JsonSchemaParamBuilder, NativeLayerMeta, ParamFieldDescriptor, StoreCapabilities, StoreFactory,
    StoreFactoryDescriptor, StoreHandle, StoreKind, VectorQuery, VectorStore,
};
use parking_lot::RwLock;
use rstar::RTree;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone)]
struct LoadedGeoJsonLayer {
    schema: Arc<FeatureSchema>,
    features: Vec<Feature>,
    rtree: RTree<IndexedFeatureBBox>,
    bbox: Option<BBox2D>,
    is_seq: bool,
}

#[derive(Debug)]
struct GeoJsonLayerEntry {
    path: PathBuf,
    loaded: RwLock<Option<Arc<LoadedGeoJsonLayer>>>,
}

/// Vector store reading RFC 7946 GeoJSON and RFC 8142 GeoJSONSeq files (or directories thereof).
#[derive(Debug)]
pub struct GeoJsonStore {
    root_path: PathBuf,
    layers: BTreeMap<String, GeoJsonLayerEntry>,
}

impl GeoJsonStore {
    /// Open a single GeoJSON / GeoJSONSeq file or a directory containing such files.
    pub fn open(path: impl AsRef<Path>) -> GsResult<Self> {
        let root_path = path.as_ref().to_path_buf();
        if !root_path.exists() {
            return Err(GsError::not_found(
                "geojson_path",
                root_path.display().to_string(),
            ));
        }

        let mut layers = BTreeMap::new();
        if root_path.is_dir() {
            let entries = fs::read_dir(&root_path).map_err(|e| GsError::Store {
                message: format!("failed to read directory '{}': {e}", root_path.display()),
            })?;
            for entry in entries {
                let entry = entry.map_err(|e| GsError::Store {
                    message: format!("directory iteration error: {e}"),
                })?;
                let p = entry.path();
                if p.is_file() && is_geojson_extension(&p) {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        layers.insert(
                            stem.to_owned(),
                            GeoJsonLayerEntry {
                                path: p,
                                loaded: RwLock::new(None),
                            },
                        );
                    }
                }
            }
        } else {
            let stem = root_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("geojson")
                .to_owned();
            layers.insert(
                stem,
                GeoJsonLayerEntry {
                    path: root_path.clone(),
                    loaded: RwLock::new(None),
                },
            );
        }

        Ok(Self { root_path, layers })
    }

    fn load_layer(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<LoadedGeoJsonLayer>> {
        let entry = self
            .layers
            .get(native_name)
            .ok_or_else(|| GsError::not_found("layer", native_name))?;
        if let Some(cached) = entry.loaded.read().as_ref() {
            return Ok(Arc::clone(cached));
        }

        let loaded = Arc::new(parse_geojson_or_seq(ctx, &entry.path, native_name)?);
        *entry.loaded.write() = Some(Arc::clone(&loaded));
        Ok(loaded)
    }

    /// Stream features directly from a GeoJSONSeq file without caching the full dataset in memory.
    fn stream_geojsonseq_filtered(
        ctx: &RequestContext,
        path: &Path,
        native_name: &str,
        query: &VectorQuery,
    ) -> GsResult<(Arc<FeatureSchema>, Vec<Feature>)> {
        let file = File::open(path).map_err(|e| GsError::Store {
            message: format!("failed to open '{}': {e}", path.display()),
        })?;
        let reader = BufReader::new(file);
        let mut features = Vec::new();
        for (idx, line_res) in reader.lines().enumerate() {
            if idx % 128 == 0 {
                ctx.check_cancelled()?;
            }
            let raw = line_res.map_err(|e| GsError::Store {
                message: format!("failed to read GeoJSONSeq line {}: {e}", idx + 1),
            })?;
            let trimmed = raw.trim().trim_start_matches('\u{001e}');
            if trimmed.is_empty() {
                continue;
            }
            let gj: GeoJson = trimmed.parse().map_err(|e| GsError::Store {
                message: format!("invalid GeoJSONSeq line {}: {e}", idx + 1),
            })?;
            collect_geojson_features(gj, &mut features)?;
        }
        let fields = infer_schema_fields(&features, "geometry", Some(4326));
        let mut schema = FeatureSchema::new(native_name, fields);
        schema.native_crs = Some(CrsRef::epsg(4326));
        apply_query_pipeline(ctx, &schema, features, query)
    }
}

fn is_geojson_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "geojson" | "geojsonl" | "geojsonseq" | "ndjson"
    )
}

fn is_seq_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "geojsonl" | "geojsonseq" | "ndjson"
    )
}

fn parse_geojson_or_seq(
    ctx: &RequestContext,
    path: &Path,
    native_name: &str,
) -> GsResult<LoadedGeoJsonLayer> {
    ctx.check_cancelled()?;
    let mut features = Vec::new();
    let mut is_seq = is_seq_path(path);

    if !is_seq {
        let content = fs::read_to_string(path).map_err(|e| GsError::Store {
            message: format!("failed to read GeoJSON '{}': {e}", path.display()),
        })?;
        let trimmed = content.trim_start();
        if trimmed.starts_with('\u{001e}') {
            is_seq = true;
        } else {
            match trimmed.parse::<GeoJson>() {
                Ok(gj) => {
                    collect_geojson_features(gj, &mut features)?;
                }
                Err(first_err) => {
                    // Fallback: try line-delimited GeoJSONSeq
                    let mut seq_features = Vec::new();
                    let mut ok = true;
                    for (idx, line) in content.lines().enumerate() {
                        if idx % 128 == 0 {
                            ctx.check_cancelled()?;
                        }
                        let l = line.trim().trim_start_matches('\u{001e}');
                        if l.is_empty() {
                            continue;
                        }
                        match l.parse::<GeoJson>() {
                            Ok(gj) => collect_geojson_features(gj, &mut seq_features)?,
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok && !seq_features.is_empty() {
                        is_seq = true;
                        features = seq_features;
                    } else {
                        return Err(GsError::Store {
                            message: format!(
                                "failed to parse GeoJSON '{}': {first_err}",
                                path.display()
                            ),
                        });
                    }
                }
            }
        }
    }

    if is_seq && features.is_empty() {
        let file = File::open(path).map_err(|e| GsError::Store {
            message: format!("failed to open GeoJSONSeq '{}': {e}", path.display()),
        })?;
        let reader = BufReader::new(file);
        for (idx, line_res) in reader.lines().enumerate() {
            if idx % 128 == 0 {
                ctx.check_cancelled()?;
            }
            let raw = line_res.map_err(|e| GsError::Store {
                message: format!("failed to read GeoJSONSeq line {}: {e}", idx + 1),
            })?;
            let trimmed = raw.trim().trim_start_matches('\u{001e}');
            if trimmed.is_empty() {
                continue;
            }
            let gj: GeoJson = trimmed.parse().map_err(|e| GsError::Store {
                message: format!("invalid GeoJSONSeq line {}: {e}", idx + 1),
            })?;
            collect_geojson_features(gj, &mut features)?;
        }
    }

    let fields = infer_schema_fields(&features, "geometry", Some(4326));
    let mut schema = FeatureSchema::new(native_name, fields);
    schema.native_crs = Some(CrsRef::epsg(4326));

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

    Ok(LoadedGeoJsonLayer {
        schema: Arc::new(schema),
        features,
        rtree,
        bbox,
        is_seq,
    })
}

fn collect_geojson_features(gj: GeoJson, out: &mut Vec<Feature>) -> GsResult<()> {
    match gj {
        GeoJson::FeatureCollection(fc) => {
            for f in &fc.features {
                let fallback_id = out.len() + 1;
                out.push(geojson_feature_to_gs(f, fallback_id)?);
            }
        }
        GeoJson::Feature(f) => {
            let fallback_id = out.len() + 1;
            out.push(geojson_feature_to_gs(&f, fallback_id)?);
        }
        GeoJson::Geometry(g) => {
            let fallback_id = out.len() + 1;
            let geom = geojson_geometry_to_geo(&g)?;
            out.push(Feature::new(fallback_id.to_string(), Some(geom)));
        }
    }
    Ok(())
}

#[async_trait]
impl VectorStore for GeoJsonStore {
    fn store_type(&self) -> &'static str {
        store_types::GEOJSON
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            filter_pushdown: false,
            spatial_filter_pushdown: true,
            sort_pushdown: false,
            pagination_pushdown: false,
            fast_count: true,
            simplify_pushdown: false,
            native_mvt: false,
            transactions: false,
            sql_views: false,
            raster_overviews: false,
            dimensions: true,
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let start = Instant::now();
        let count = self.layers.len();
        Ok(ConnectionTestResult {
            ok: count > 0,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some("RFC7946/RFC8142".to_owned()),
            message: format!(
                "GeoJSON store '{}' contains {count} layer(s)",
                self.root_path.display()
            ),
            native_layer_count: Some(count),
        })
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        let mut out = Vec::with_capacity(self.layers.len());
        for name in self.layers.keys() {
            let layer = self.load_layer(ctx, name)?;
            out.push(NativeLayerMeta {
                native_name: name.clone(),
                title: Some(name.clone()),
                geometry_type: layer.schema.geometry_type,
                native_crs: layer.schema.native_crs.clone(),
                native_bbox: layer.bbox,
                estimated_feature_count: Some(layer.features.len() as u64),
                is_view: false,
            });
        }
        Ok(out)
    }

    async fn schema(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        let layer = self.load_layer(ctx, native_name)?;
        Ok(Arc::clone(&layer.schema))
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        ctx.check_cancelled()?;
        let entry = self
            .layers
            .get(&query.native_name)
            .ok_or_else(|| GsError::not_found("layer", &query.native_name))?;

        if is_seq_path(&entry.path)
            && entry.loaded.read().is_none()
            && !query.hints.use_spatial_index
        {
            let (out_schema, matched) =
                Self::stream_geojsonseq_filtered(ctx, &entry.path, &query.native_name, query)?;
            return Ok(features_to_stream(
                out_schema,
                matched,
                query.hints.batch_size,
            ));
        }

        let layer = self.load_layer(ctx, &query.native_name)?;
        let _is_seq = layer.is_seq;
        let candidates = match (query.bbox, query.hints.use_spatial_index) {
            (Some(bb), true) => {
                let env = bbox_to_aabb(bb);
                let mut idxs: Vec<usize> = layer
                    .rtree
                    .locate_in_envelope_intersecting(env)
                    .map(|item| item.index)
                    .collect();
                idxs.sort_unstable();
                idxs.dedup();
                idxs.into_iter()
                    .filter_map(|i| layer.features.get(i).cloned())
                    .collect()
            }
            _ => layer.features.clone(),
        };

        let (out_schema, matched) = apply_query_pipeline(ctx, &layer.schema, candidates, query)?;
        Ok(features_to_stream(
            out_schema,
            matched,
            query.hints.batch_size,
        ))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        let layer = self.load_layer(ctx, &query.native_name)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            return Ok(layer.features.len() as u64);
        }
        let candidates = match query.bbox {
            Some(bb) => {
                let env = bbox_to_aabb(bb);
                let mut idxs: Vec<usize> = layer
                    .rtree
                    .locate_in_envelope_intersecting(env)
                    .map(|item| item.index)
                    .collect();
                idxs.sort_unstable();
                idxs.dedup();
                idxs.into_iter()
                    .filter_map(|i| layer.features.get(i).cloned())
                    .collect()
            }
            None => layer.features.clone(),
        };
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        let (_, matched) = apply_query_pipeline(ctx, &layer.schema, candidates, &q)?;
        Ok(matched.len() as u64)
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        let layer = self.load_layer(ctx, &query.native_name)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            return Ok(layer.bbox);
        }
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        q.include_geometry = true;
        let (_, matched) = apply_query_pipeline(ctx, &layer.schema, layer.features.clone(), &q)?;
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
        let layer = self.load_layer(ctx, native_name)?;
        Ok(Some(compute_field_stats(&layer.features, field)))
    }
}

/// Factory for [`GeoJsonStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct GeoJsonStoreFactory;

#[async_trait]
impl StoreFactory for GeoJsonStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) =
            JsonSchemaParamBuilder::new("GeoJSON / GeoJSONSeq Store")
                .field(ParamFieldDescriptor {
                    name: "path".to_owned(),
                    title: "File or Directory Path".to_owned(),
                    description:
                        "Path to a .geojson/.geojsonl/.ndjson file or a directory of GeoJSON files"
                            .to_owned(),
                    json_type: "string".to_owned(),
                    required: true,
                    secret: false,
                    default_value: None,
                    enum_values: Vec::new(),
                })
                .build();
        StoreFactoryDescriptor {
            type_id: store_types::GEOJSON.to_owned(),
            display_name: "GeoJSON / GeoJSONSeq".to_owned(),
            description: "RFC 7946 GeoJSON and RFC 8142 newline-delimited GeoJSONSeq reader with R-tree spatial index".to_owned(),
            kind: StoreKind::Vector,
            capabilities: StoreCapabilities {
                spatial_filter_pushdown: true,
                fast_count: true,
                dimensions: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![
                ".geojson".to_owned(),
                ".geojsonl".to_owned(),
                ".geojsonseq".to_owned(),
                ".ndjson".to_owned(),
            ],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = extract_path_param(params, &["path", "url", "file"]).ok_or_else(|| {
            GsError::missing_param("path", "GeoJSON 'path' parameter is required")
        })?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        Ok(StoreHandle::Vector(Arc::new(GeoJsonStore::open(path)?)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let store = GeoJsonStore::open(path)?;
        store.test_connection(ctx).await
    }
}
