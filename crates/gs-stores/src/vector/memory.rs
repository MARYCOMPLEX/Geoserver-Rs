//! In-memory transactional vector store (`VEC-27`).
//!
//! Ideal for desktop temporary layers (drag-and-drop preview), unit/conformance tests,
//! and ephemeral processing outputs. Maintains a live R-tree spatial index per layer.

use crate::common::query_eval::{apply_query_pipeline, eval_filter, features_to_stream};
use crate::common::{bbox_to_aabb, compute_field_stats, IndexedFeatureBBox};
use crate::store_types;
use async_trait::async_trait;
use gs_geo::geometry_bbox;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureSchema, FeatureStream, FieldStats,
    JsonSchemaParamBuilder, NativeLayerMeta, ParamFieldDescriptor, StoreCapabilities, StoreFactory,
    StoreFactoryDescriptor, StoreHandle, StoreKind, TransactionOp, TransactionResult, VectorQuery,
    VectorStore, VectorTransactionalStore,
};
use parking_lot::RwLock;
use rstar::RTree;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Clone)]
struct MemoryLayer {
    schema: Arc<FeatureSchema>,
    features: Vec<Feature>,
    rtree: RTree<IndexedFeatureBBox>,
    next_fid: u64,
}

impl MemoryLayer {
    fn new(schema: FeatureSchema, features: Vec<Feature>) -> Self {
        let next_fid = (features.len() as u64) + 1;
        let mut layer = Self {
            schema: Arc::new(schema),
            features,
            rtree: RTree::new(),
            next_fid,
        };
        layer.rebuild_index();
        layer
    }

    fn rebuild_index(&mut self) {
        let items: Vec<IndexedFeatureBBox> = self
            .features
            .iter()
            .enumerate()
            .filter_map(|(idx, f)| f.bbox().map(|bbox| IndexedFeatureBBox { index: idx, bbox }))
            .collect();
        self.rtree = RTree::bulk_load(items);
    }

    fn layer_bbox(&self) -> Option<BBox2D> {
        self.features
            .iter()
            .filter_map(Feature::bbox)
            .reduce(|acc, b| acc.union(&b))
    }

    fn candidate_features(&self, bbox: Option<BBox2D>) -> Vec<Feature> {
        match bbox {
            Some(bb) => {
                let env = bbox_to_aabb(bb);
                let mut indices: Vec<usize> = self
                    .rtree
                    .locate_in_envelope_intersecting(env)
                    .map(|item| item.index)
                    .collect();
                indices.sort_unstable();
                indices.dedup();
                indices
                    .into_iter()
                    .filter_map(|i| self.features.get(i).cloned())
                    .collect()
            }
            None => self.features.clone(),
        }
    }
}

/// Thread-safe in-memory vector store implementing [`VectorStore`] and [`VectorTransactionalStore`].
#[derive(Debug, Default)]
pub struct MemoryVectorStore {
    name: String,
    layers: RwLock<BTreeMap<String, MemoryLayer>>,
}

impl MemoryVectorStore {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            layers: RwLock::new(BTreeMap::new()),
        }
    }

    /// Add or replace a layer with its schema and initial features.
    pub fn add_layer(&self, schema: FeatureSchema, features: Vec<Feature>) {
        let layer_name = schema.native_name.clone();
        self.layers
            .write()
            .insert(layer_name, MemoryLayer::new(schema, features));
    }

    /// Remove a layer by name, returning `true` if it existed.
    pub fn remove_layer(&self, native_name: &str) -> bool {
        self.layers.write().remove(native_name).is_some()
    }
}

#[async_trait]
impl VectorStore for MemoryVectorStore {
    fn store_type(&self) -> &'static str {
        store_types::MEMORY
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            filter_pushdown: true,
            spatial_filter_pushdown: true,
            sort_pushdown: true,
            pagination_pushdown: true,
            fast_count: true,
            simplify_pushdown: true,
            native_mvt: false,
            transactions: true,
            sql_views: false,
            raster_overviews: false,
            dimensions: true,
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let count = self.layers.read().len();
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: 0,
            server_version: Some("memory-1.0".to_owned()),
            message: format!("Memory store '{}' ready with {count} layer(s)", self.name),
            native_layer_count: Some(count),
        })
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        ctx.check_cancelled()?;
        let guard = self.layers.read();
        let mut out = Vec::with_capacity(guard.len());
        for (name, layer) in guard.iter() {
            out.push(NativeLayerMeta {
                native_name: name.clone(),
                title: Some(name.clone()),
                geometry_type: layer.schema.geometry_type,
                native_crs: layer.schema.native_crs.clone(),
                native_bbox: layer.layer_bbox(),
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
        ctx.check_cancelled()?;
        self.layers
            .read()
            .get(native_name)
            .map(|l| Arc::clone(&l.schema))
            .ok_or_else(|| GsError::not_found("layer", native_name))
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        ctx.check_cancelled()?;
        let (schema, candidates) = {
            let guard = self.layers.read();
            let layer = guard
                .get(&query.native_name)
                .ok_or_else(|| GsError::not_found("layer", &query.native_name))?;
            (
                Arc::clone(&layer.schema),
                layer.candidate_features(query.bbox),
            )
        };
        let (out_schema, matched) = apply_query_pipeline(ctx, &schema, candidates, query)?;
        Ok(features_to_stream(
            out_schema,
            matched,
            query.hints.batch_size,
        ))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        ctx.check_cancelled()?;
        let (schema, candidates) = {
            let guard = self.layers.read();
            let layer = guard
                .get(&query.native_name)
                .ok_or_else(|| GsError::not_found("layer", &query.native_name))?;
            if query.bbox.is_none()
                && query.filter.is_none()
                && query.clip_geometry.is_none()
                && query.dimensions.is_empty()
            {
                return Ok(layer.features.len() as u64);
            }
            (
                Arc::clone(&layer.schema),
                layer.candidate_features(query.bbox),
            )
        };
        let mut count_query = query.clone();
        count_query.offset = None;
        count_query.limit = None;
        count_query.sort_by.clear();
        let (_, matched) = apply_query_pipeline(ctx, &schema, candidates, &count_query)?;
        Ok(matched.len() as u64)
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        ctx.check_cancelled()?;
        let (schema, candidates) = {
            let guard = self.layers.read();
            let layer = guard
                .get(&query.native_name)
                .ok_or_else(|| GsError::not_found("layer", &query.native_name))?;
            if query.bbox.is_none()
                && query.filter.is_none()
                && query.clip_geometry.is_none()
                && query.dimensions.is_empty()
            {
                return Ok(layer.layer_bbox());
            }
            (
                Arc::clone(&layer.schema),
                layer.candidate_features(query.bbox),
            )
        };
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        q.include_geometry = true;
        let (_, matched) = apply_query_pipeline(ctx, &schema, candidates, &q)?;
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
        let guard = self.layers.read();
        let layer = guard
            .get(native_name)
            .ok_or_else(|| GsError::not_found("layer", native_name))?;
        Ok(Some(compute_field_stats(&layer.features, field)))
    }

    fn transaction_cap(&self) -> Option<&dyn VectorTransactionalStore> {
        Some(self)
    }
}

#[async_trait]
impl VectorTransactionalStore for MemoryVectorStore {
    async fn execute_transaction(
        &self,
        ctx: &RequestContext,
        ops: Vec<TransactionOp>,
    ) -> GsResult<TransactionResult> {
        ctx.check_cancelled()?;
        let mut guard = self.layers.write();
        // Work on a cloned copy so any mid-transaction failure rolls back atomically!
        let mut staged = guard.clone();
        let mut result = TransactionResult::default();
        let mut affected: Option<BBox2D> = None;

        let mut expand_bbox = |bb: Option<BBox2D>| {
            if let Some(b) = bb {
                affected = Some(match affected {
                    Some(existing) => existing.union(&b),
                    None => b,
                });
            }
        };

        for op in ops {
            ctx.check_cancelled()?;
            match op {
                TransactionOp::Insert {
                    native_name,
                    features,
                } => {
                    let layer = staged
                        .get_mut(&native_name)
                        .ok_or_else(|| GsError::not_found("layer", &native_name))?;
                    for mut feat in features {
                        if feat.id.trim().is_empty() {
                            feat.id = format!("{}.{}", native_name, layer.next_fid);
                            layer.next_fid += 1;
                        } else if layer.features.iter().any(|existing| existing.id == feat.id) {
                            return Err(GsError::Conflict {
                                message: format!(
                                    "feature '{}' already exists in layer '{}'",
                                    feat.id, native_name
                                ),
                            });
                        }
                        expand_bbox(feat.bbox());
                        result.inserted_fids.push(feat.id.clone());
                        layer.features.push(feat);
                    }
                    layer.rebuild_index();
                }
                TransactionOp::Update {
                    native_name,
                    filter,
                    properties,
                    geometry,
                } => {
                    let layer = staged
                        .get_mut(&native_name)
                        .ok_or_else(|| GsError::not_found("layer", &native_name))?;
                    let mut changed = false;
                    for feat in &mut layer.features {
                        let matched = match &filter {
                            Some(expr) => eval_filter(expr, feat)?,
                            None => true,
                        };
                        if matched {
                            expand_bbox(feat.bbox());
                            for (k, v) in &properties {
                                feat.properties.insert(k.clone(), v.clone());
                            }
                            if let Some(new_geom) = &geometry {
                                expand_bbox(geometry_bbox(new_geom));
                                feat.geometry = Some(new_geom.clone());
                            }
                            result.updated_count += 1;
                            changed = true;
                        }
                    }
                    if changed {
                        layer.rebuild_index();
                    }
                }
                TransactionOp::Replace {
                    native_name,
                    fid,
                    mut feature,
                } => {
                    let layer = staged
                        .get_mut(&native_name)
                        .ok_or_else(|| GsError::not_found("layer", &native_name))?;
                    let slot = layer
                        .features
                        .iter_mut()
                        .find(|f| f.id == fid)
                        .ok_or_else(|| GsError::not_found("feature", &fid))?;
                    expand_bbox(slot.bbox());
                    feature.id = fid;
                    expand_bbox(feature.bbox());
                    *slot = feature;
                    result.replaced_count += 1;
                    layer.rebuild_index();
                }
                TransactionOp::Delete {
                    native_name,
                    filter,
                    fids,
                } => {
                    let layer = staged
                        .get_mut(&native_name)
                        .ok_or_else(|| GsError::not_found("layer", &native_name))?;
                    let mut kept = Vec::with_capacity(layer.features.len());
                    for feat in layer.features.drain(..) {
                        let matches_fid = !fids.is_empty() && fids.iter().any(|id| id == &feat.id);
                        let matches_filter = match &filter {
                            Some(expr) => eval_filter(expr, &feat)?,
                            None => fids.is_empty(),
                        };
                        if matches_fid || matches_filter {
                            expand_bbox(feat.bbox());
                            result.deleted_count += 1;
                        } else {
                            kept.push(feat);
                        }
                    }
                    layer.features = kept;
                    layer.rebuild_index();
                }
            }
        }

        *guard = staged;
        result.affected_bbox = affected;
        Ok(result)
    }
}

/// Factory for [`MemoryVectorStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct MemoryStoreFactory;

#[async_trait]
impl StoreFactory for MemoryStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("Memory Vector Store")
            .field(ParamFieldDescriptor {
                name: "name".to_owned(),
                title: "Store Name".to_owned(),
                description: "Logical name for the ephemeral in-memory vector store".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("memory".to_owned())),
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::MEMORY.to_owned(),
            display_name: "In-Memory Vector Store".to_owned(),
            description: "Transactional in-memory vector store with live R-tree spatial index"
                .to_owned(),
            kind: StoreKind::Vector,
            capabilities: MemoryVectorStore::new("default").capabilities(),
            param_schema,
            secret_fields,
            file_extensions: Vec::new(),
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        if !params.is_object() && !params.is_null() {
            return Err(GsError::invalid_param(
                "params",
                "memory store params must be a JSON object",
            ));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("memory");
        Ok(StoreHandle::Vector(Arc::new(MemoryVectorStore::new(name))))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        self.validate_params(params)?;
        let store = MemoryVectorStore::new(
            params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("memory"),
        );
        store.test_connection(ctx).await
    }
}
