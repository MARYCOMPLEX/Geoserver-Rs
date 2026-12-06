//! Comprehensive Axum `tower::ServiceExt::oneshot` HTTP integration test suite for `gs-ows`.
//!
//! Covers all 4 classic OGC protocols (WMS 1.1.1/1.3.0, WFS 1.1.0/2.0.0 + WFS-T,
//! WMTS 1.0.0/XYZ/TMS/TileJSON, WCS 2.0.1), OWS Common, virtual service scoping,
//! WMS 1.3.0 EPSG:4326 Lat/Lon axis-order flipping, WFS-T ACL write fences,
//! `CatalogEvent::FeaturesMutated` emission, and D-14 exclusions.

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use bytes::Bytes;
use chrono::Utc;
use compact_str::CompactString;
use futures::stream;
use geo_types::{Coord, Geometry, LineString, Point, Polygon};
use gs_catalog::{
    CatalogSnapshot, LayerGroupInfo, LayerGroupMode, LayerGroupTarget, LayerInfo, ProjectionPolicy,
    PublishedRef, ResourceInfo, ResourceKind, StoreInfo, StyleInfo, WorkspaceInfo,
};
use gs_cql2::{BinaryOp, Expr, Literal};
use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::{
    BBox2D, CatalogEvent, EventBus, GsError, GsResult, LayerGroupId, LayerId, RequestContext,
    ResourceId, RuleId, SecurityPrincipal, StoreId, StyleId, TaskId, WorkspaceId,
};
use gs_ows::{
    ows_router, DispatcherCallback, InjectedPrincipal, OwsAppState, OwsDataProvider, OwsRequest,
    OwsServiceType, StaticCatalogProvider, TransactionHook, STORED_QUERY_GET_FEATURE_BY_ID,
};
use gs_render::{
    FeatureInfoHit, FeatureInfoRequest, LegendRequest, MapRenderer, RenderFormat, RenderLayerSpec,
    RenderRequest, RenderedOutput,
};
use gs_security::{AccessMode, AclEffect, AclRule, CatalogMode, CompiledAclIndex};
use gs_store_api::{
    BandMetadata, ColorInterpretation, ConnectionTestResult, CoverageMetadata, CoverageReader,
    DimensionDomain, DimensionSlice, Feature, FeatureBatch, FeatureSchema, FeatureStream, FieldDef,
    FieldType, NativeLayerMeta, OverviewMeta, OverviewPolicy, PropertyValue, RasterDataType,
    RasterPixelSample, RasterReadPlan, RasterSampleData, RasterTileBuffer, ResamplingMethod,
    StoreCapabilities, StoreKind, TileCoord, TransactionOp, TransactionResult, VectorQuery,
    VectorStore, VectorTransactionalStore,
};
use gs_style::StyleFormat;
use gs_tilecache::{TileCacheEngine, TileCacheKey, TileCacheTier, TileFetchResult, TileJobRequest};
use http::Method;
use parking_lot::Mutex;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::sync::Arc;
use tower::ServiceExt;

// ============================================================================
// Realistic In-Memory Test Harness Engines
// ============================================================================

#[derive(Debug)]
struct MockVectorStore {
    writable: bool,
    schema: Arc<FeatureSchema>,
    features: Mutex<Vec<Feature>>,
}

impl MockVectorStore {
    fn new_cities(writable: bool) -> Arc<Self> {
        let schema = Arc::new(FeatureSchema::new(
            "cities",
            vec![
                FieldDef::new("name", FieldType::String).not_null(),
                FieldDef::new("pop", FieldType::Int64),
                FieldDef::new("secret_tag", FieldType::String),
                FieldDef::geometry("geom", GeometryType::Point, Some(4326)),
            ],
        ));
        let features = vec![
            Feature::new("cities.1", Some(Geometry::Point(Point::new(116.4, 39.9))))
                .with_property("name", "Beijing")
                .with_property("pop", 21_540_000_i64)
                .with_property("secret_tag", "internal-bj"),
            Feature::new("cities.2", Some(Geometry::Point(Point::new(121.5, 31.2))))
                .with_property("name", "Shanghai")
                .with_property("pop", 24_870_000_i64)
                .with_property("secret_tag", "internal-sh"),
            Feature::new("cities.3", Some(Geometry::Point(Point::new(113.3, 23.1))))
                .with_property("name", "Guangzhou")
                .with_property("pop", 18_680_000_i64)
                .with_property("secret_tag", "internal-gz"),
        ];
        Arc::new(Self {
            writable,
            schema,
            features: Mutex::new(features),
        })
    }

    fn filter_features(&self, query: &VectorQuery) -> Vec<Feature> {
        let guard = self.features.lock();
        let mut rows: Vec<Feature> = guard
            .iter()
            .filter(|f| {
                if let Some(bbox) = query.bbox {
                    if let Some(fb) = f.bbox() {
                        if !fb.intersects(&bbox) {
                            return false;
                        }
                    }
                }
                if let Some(ref expr) = query.filter {
                    if !eval_simple_expr(expr, f) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();

        if let Some(spec) = query.sort_by.first() {
            rows.sort_by(|a, b| {
                let va = a
                    .get(&spec.field)
                    .and_then(PropertyValue::as_str)
                    .unwrap_or("");
                let vb = b
                    .get(&spec.field)
                    .and_then(PropertyValue::as_str)
                    .unwrap_or("");
                let ord = va.cmp(vb);
                match spec.direction {
                    gs_store_api::SortDirection::Asc => ord,
                    gs_store_api::SortDirection::Desc => ord.reverse(),
                }
            });
        }
        if let Some(offset) = query.offset {
            rows = rows.into_iter().skip(offset as usize).collect();
        }
        if let Some(limit) = query.limit {
            rows.truncate(limit as usize);
        }
        if let Some(ref allowed) = query.properties {
            for f in &mut rows {
                f.retain_properties(allowed);
            }
        }
        rows
    }
}

fn eval_simple_expr(expr: &Expr, feat: &Feature) -> bool {
    match expr {
        Expr::Literal(Literal::Bool(b)) => *b,
        Expr::Binary { op, left, right } => match op {
            BinaryOp::And => eval_simple_expr(left, feat) && eval_simple_expr(right, feat),
            BinaryOp::Or => eval_simple_expr(left, feat) || eval_simple_expr(right, feat),
            BinaryOp::Eq | BinaryOp::Neq | BinaryOp::Gt | BinaryOp::Lt => {
                let Expr::Property(prop) = left.as_ref() else {
                    return true;
                };
                let Expr::Literal(lit) = right.as_ref() else {
                    return true;
                };
                let val = feat.get(prop);
                match (op, val, lit) {
                    (BinaryOp::Eq, Some(PropertyValue::String(s)), Literal::String(t)) => s == t,
                    (BinaryOp::Neq, Some(PropertyValue::String(s)), Literal::String(t)) => s != t,
                    (BinaryOp::Gt, Some(PropertyValue::Int(i)), Literal::Int(t)) => i > t,
                    (BinaryOp::Lt, Some(PropertyValue::Int(i)), Literal::Int(t)) => i < t,
                    (BinaryOp::Eq, Some(PropertyValue::Int(i)), Literal::Int(t)) => i == t,
                    _ => false,
                }
            }
            _ => true,
        },
        Expr::InList {
            expr,
            items,
            negated,
        } => {
            let Expr::Property(prop) = expr.as_ref() else {
                return true;
            };
            let hit = items.iter().any(|it| match it {
                Expr::Literal(Literal::String(s)) => {
                    if prop == "@id" {
                        feat.id == *s
                    } else {
                        feat.get(prop).and_then(PropertyValue::as_str) == Some(s.as_str())
                    }
                }
                _ => false,
            });
            if *negated {
                !hit
            } else {
                hit
            }
        }
        _ => true,
    }
}

#[async_trait]
impl VectorTransactionalStore for MockVectorStore {
    async fn execute_transaction(
        &self,
        _ctx: &RequestContext,
        ops: Vec<TransactionOp>,
    ) -> GsResult<TransactionResult> {
        let mut guard = self.features.lock();
        let mut res = TransactionResult::default();
        for op in ops {
            match op {
                TransactionOp::Insert { features, .. } => {
                    for f in features {
                        if let Some(fb) = f.bbox() {
                            res.affected_bbox = Some(match res.affected_bbox {
                                Some(prev) => prev.union(&fb),
                                None => fb,
                            });
                        }
                        res.inserted_fids.push(f.id.clone());
                        guard.push(f);
                    }
                }
                TransactionOp::Update {
                    filter,
                    properties,
                    geometry,
                    ..
                } => {
                    for f in guard.iter_mut() {
                        let matched = filter.as_ref().is_none_or(|e| eval_simple_expr(e, f));
                        if matched {
                            for (k, v) in &properties {
                                f.properties.insert(k.clone(), v.clone());
                            }
                            if let Some(ref g) = geometry {
                                f.geometry = Some(g.clone());
                            }
                            if let Some(fb) = f.bbox() {
                                res.affected_bbox = Some(match res.affected_bbox {
                                    Some(prev) => prev.union(&fb),
                                    None => fb,
                                });
                            }
                            res.updated_count += 1;
                        }
                    }
                }
                TransactionOp::Replace { fid, feature, .. } => {
                    if let Some(slot) = guard.iter_mut().find(|f| f.id == fid) {
                        *slot = feature;
                        if let Some(fb) = slot.bbox() {
                            res.affected_bbox = Some(match res.affected_bbox {
                                Some(prev) => prev.union(&fb),
                                None => fb,
                            });
                        }
                        res.replaced_count += 1;
                    }
                }
                TransactionOp::Delete { filter, fids, .. } => {
                    let before = guard.len();
                    guard.retain(|f| {
                        let by_fid = !fids.is_empty() && fids.contains(&f.id);
                        let by_filter = filter.as_ref().is_some_and(|e| eval_simple_expr(e, f));
                        let del = by_fid || by_filter;
                        if del {
                            if let Some(fb) = f.bbox() {
                                res.affected_bbox = Some(match res.affected_bbox {
                                    Some(prev) => prev.union(&fb),
                                    None => fb,
                                });
                            }
                        }
                        !del
                    });
                    res.deleted_count += (before - guard.len()) as u64;
                }
            }
        }
        Ok(res)
    }
}

#[async_trait]
impl VectorStore for MockVectorStore {
    fn store_type(&self) -> &'static str {
        if self.writable {
            "gpkg"
        } else {
            "shapefile"
        }
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            transactions: self.writable,
            ..StoreCapabilities::default()
        }
    }

    async fn test_connection(&self, _ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: 1,
            message: "ok".to_owned(),
            server_version: None,
            native_layer_count: Some(1),
        })
    }

    async fn list_native_layers(&self, _ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        Ok(vec![])
    }

    async fn schema(&self, _ctx: &RequestContext, _native: &str) -> GsResult<Arc<FeatureSchema>> {
        Ok(Arc::clone(&self.schema))
    }

    async fn query_features(
        &self,
        _ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        let rows = self.filter_features(query);
        let batch = FeatureBatch::new(Arc::clone(&self.schema), rows);
        Ok(Box::pin(stream::iter(vec![Ok(batch)])))
    }

    async fn count_features(&self, _ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        Ok(self.filter_features(&q).len() as u64)
    }

    async fn bounds(
        &self,
        _ctx: &RequestContext,
        _query: &VectorQuery,
    ) -> GsResult<Option<BBox2D>> {
        Ok(BBox2D::new(113.0, 23.0, 122.0, 40.0))
    }

    fn transaction_cap(&self) -> Option<&dyn VectorTransactionalStore> {
        if self.writable {
            Some(self)
        } else {
            None
        }
    }
}

#[derive(Debug)]
struct MockCoverageReader {
    meta: CoverageMetadata,
    last_plan: Mutex<Option<RasterReadPlan>>,
}

impl MockCoverageReader {
    fn new_dem() -> Arc<Self> {
        Arc::new(Self {
            meta: CoverageMetadata {
                native_name: "dem".to_owned(),
                crs: CrsRef::epsg(4326),
                bounds: BBox2D::new(100.0, 20.0, 120.0, 40.0).unwrap(),
                width: 200,
                height: 200,
                pixel_size_x: 0.1,
                pixel_size_y: 0.1,
                bands: vec![
                    BandMetadata {
                        index: 0,
                        name: "elevation".to_owned(),
                        data_type: RasterDataType::Float32,
                        nodata: Some(-9999.0),
                        scale: None,
                        offset: None,
                        color_interpretation: ColorInterpretation::GrayIndex,
                        min_value: Some(0.0),
                        max_value: Some(8848.0),
                        has_rat: true,
                    },
                    BandMetadata {
                        index: 1,
                        name: "slope".to_owned(),
                        data_type: RasterDataType::Float32,
                        nodata: Some(-9999.0),
                        scale: None,
                        offset: None,
                        color_interpretation: ColorInterpretation::Undefined,
                        min_value: Some(0.0),
                        max_value: Some(90.0),
                        has_rat: false,
                    },
                ],
                overviews: vec![OverviewMeta {
                    level: 1,
                    width: 100,
                    height: 100,
                    res_x: 0.2,
                    res_y: 0.2,
                }],
                has_internal_mask: false,
                dimensions: vec![DimensionDomain {
                    name: "time".to_owned(),
                    units: Some("ISO8601".to_owned()),
                    unit_symbol: None,
                    default_value: Some("2026-01-01T00:00:00Z".to_owned()),
                    nearest_match: true,
                    extent_values: vec!["2026-01-01T00:00:00Z".to_owned()],
                }],
                metadata_tags: BTreeMap::new(),
            },
            last_plan: Mutex::new(None),
        })
    }
}

#[async_trait]
impl CoverageReader for MockCoverageReader {
    fn metadata(&self) -> &CoverageMetadata {
        &self.meta
    }

    async fn read_window(
        &self,
        _ctx: &RequestContext,
        plan: &RasterReadPlan,
    ) -> GsResult<RasterTileBuffer> {
        *self.last_plan.lock() = Some(plan.clone());
        let w = plan.out_width.max(1);
        let h = plan.out_height.max(1);
        let band_count = plan.bands.as_ref().map_or(1, Vec::len);
        let samples = vec![1234.5_f32; (w as usize) * (h as usize) * band_count];
        Ok(RasterTileBuffer {
            width: w,
            height: h,
            band_count,
            bounds: plan.bbox,
            crs: plan
                .target_crs
                .clone()
                .unwrap_or_else(|| self.meta.crs.clone()),
            nodata: vec![Some(-9999.0); band_count],
            data: RasterSampleData::F32(samples),
            alpha_mask: None,
        })
    }

    async fn sample_point(
        &self,
        _ctx: &RequestContext,
        coord_native: Coord<f64>,
        _dimensions: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>> {
        let mut rat = BTreeMap::new();
        rat.insert(
            "landcover".to_owned(),
            PropertyValue::String("alpine".to_owned()),
        );
        Ok(Some(RasterPixelSample {
            coord: coord_native,
            col: 50,
            row: 50,
            band_names: vec!["elevation".to_owned(), "slope".to_owned()],
            values: vec![Some(1520.25), Some(12.5)],
            rat_attributes: Some(rat),
        }))
    }
}

#[derive(Debug)]
struct MockDataProvider {
    writable_store_id: StoreId,
    readonly_store_id: StoreId,
    raster_store_id: StoreId,
    writable_cities: Arc<MockVectorStore>,
    readonly_cities: Arc<MockVectorStore>,
    dem_reader: Arc<MockCoverageReader>,
}

#[async_trait]
impl OwsDataProvider for MockDataProvider {
    async fn vector_store(
        &self,
        _ctx: &RequestContext,
        store: &StoreInfo,
    ) -> GsResult<Arc<dyn VectorStore>> {
        if store.id == self.writable_store_id {
            Ok(Arc::clone(&self.writable_cities) as Arc<dyn VectorStore>)
        } else if store.id == self.readonly_store_id {
            Ok(Arc::clone(&self.readonly_cities) as Arc<dyn VectorStore>)
        } else {
            Err(GsError::not_found("VectorStore", &store.name))
        }
    }

    async fn coverage_reader(
        &self,
        _ctx: &RequestContext,
        store: &StoreInfo,
        _resource: &ResourceInfo,
    ) -> GsResult<Arc<dyn CoverageReader>> {
        if store.id == self.raster_store_id {
            Ok(Arc::clone(&self.dem_reader) as Arc<dyn CoverageReader>)
        } else {
            Err(GsError::not_found("CoverageReader", &store.name))
        }
    }
}

#[derive(Debug, Default)]
struct MockMapRenderer {
    last_render: Mutex<Option<RenderRequest>>,
    last_mvt: Mutex<Option<(TileCoord, BBox2D)>>,
    return_empty_fi: Mutex<bool>,
}

#[async_trait]
impl MapRenderer for MockMapRenderer {
    async fn render_map(
        &self,
        _ctx: &RequestContext,
        req: &RenderRequest,
    ) -> GsResult<RenderedOutput> {
        *self.last_render.lock() = Some(req.clone());
        let png_bytes =
            gs_ows::common::exception::encode_blank_png(req.width.min(16), req.height.min(16));
        Ok(RenderedOutput {
            content_type: req.format.mime_type().to_owned(),
            bytes: Bytes::from(png_bytes),
            width: req.width,
            height: req.height,
            is_empty: false,
            query_ms: 1,
            render_ms: 2,
            encode_ms: 1,
        })
    }

    async fn render_mvt(
        &self,
        _ctx: &RequestContext,
        _layers: &[RenderLayerSpec],
        coord: TileCoord,
        tile_bbox: BBox2D,
        _crs: &CrsRef,
    ) -> GsResult<Bytes> {
        *self.last_mvt.lock() = Some((coord, tile_bbox));
        Ok(Bytes::from_static(b"\x1a\x02ok"))
    }

    async fn get_feature_info(
        &self,
        _ctx: &RequestContext,
        req: &FeatureInfoRequest,
    ) -> GsResult<Vec<FeatureInfoHit>> {
        if *self.return_empty_fi.lock() {
            return Ok(Vec::new());
        }
        let mut props = BTreeMap::new();
        props.insert(
            "name".to_owned(),
            PropertyValue::String("Beijing".to_owned()),
        );
        props.insert("pop".to_owned(), PropertyValue::Int(21_540_000));
        props.insert("px".to_owned(), PropertyValue::Int(i64::from(req.pixel_x)));
        Ok(vec![FeatureInfoHit {
            layer_name: "topp:cities".to_owned(),
            feature_id: Some("cities.1".to_owned()),
            properties: props,
        }])
    }

    async fn render_legend(
        &self,
        _ctx: &RequestContext,
        req: &LegendRequest,
    ) -> GsResult<RenderedOutput> {
        let png_bytes = gs_ows::common::exception::encode_blank_png(req.width, req.height);
        Ok(RenderedOutput {
            content_type: req.format.mime_type().to_owned(),
            bytes: Bytes::from(png_bytes),
            width: req.width,
            height: req.height,
            is_empty: false,
            query_ms: 0,
            render_ms: 1,
            encode_ms: 0,
        })
    }
}

#[derive(Debug, Default)]
struct MockTileCache {
    fetched_keys: Mutex<Vec<TileCacheKey>>,
    invalidated: Mutex<Vec<(LayerId, Option<BBox2D>)>>,
}

#[async_trait]
impl TileCacheEngine for MockTileCache {
    async fn get_or_render_tile(
        &self,
        _ctx: &RequestContext,
        key: &TileCacheKey,
    ) -> GsResult<TileFetchResult> {
        self.fetched_keys.lock().push(key.clone());
        let bytes = if key.format == RenderFormat::Mvt {
            Bytes::from_static(b"\x1a\x05mvt01")
        } else {
            Bytes::from(gs_ows::common::exception::encode_blank_png(8, 8))
        };
        Ok(TileFetchResult {
            bytes,
            content_type: key.format.mime_type().to_owned(),
            etag: format!("\"tile-{}-{}-{}\"", key.coord.z, key.coord.x, key.coord.y),
            cache_tier: TileCacheTier::L1Memory,
        })
    }

    async fn invalidate_bbox(&self, layer_id: LayerId, bbox: Option<BBox2D>) -> GsResult<u64> {
        self.invalidated.lock().push((layer_id, bbox));
        Ok(1)
    }

    async fn start_seed(&self, _ctx: &RequestContext, _req: TileJobRequest) -> GsResult<TaskId> {
        Ok(TaskId::new())
    }

    async fn start_truncate(
        &self,
        _ctx: &RequestContext,
        _req: TileJobRequest,
    ) -> GsResult<TaskId> {
        Ok(TaskId::new())
    }
}

#[derive(Debug, Default)]
struct RecordingCallback {
    events: Mutex<Vec<String>>,
}

#[async_trait]
impl DispatcherCallback for RecordingCallback {
    fn name(&self) -> &'static str {
        "recording-cb"
    }

    async fn on_init(&self, _ctx: &RequestContext) -> GsResult<()> {
        self.events.lock().push("init".to_owned());
        Ok(())
    }

    async fn on_dispatched(&self, _ctx: &RequestContext, req: &OwsRequest) -> GsResult<()> {
        self.events
            .lock()
            .push(format!("dispatched:{:?}:{}", req.service, req.operation));
        Ok(())
    }

    async fn on_finished(&self, _ctx: &RequestContext, _req: &OwsRequest, status: u16) {
        self.events.lock().push(format!("finished:{status}"));
    }
}

#[derive(Debug, Default)]
struct RecordingTxHook {
    log: Mutex<Vec<String>>,
}

#[async_trait]
impl TransactionHook for RecordingTxHook {
    fn name(&self) -> &'static str {
        "recording-tx-hook"
    }

    async fn before_transaction(
        &self,
        _ctx: &RequestContext,
        _ws: WorkspaceId,
        _layer: LayerId,
        ops: &[TransactionOp],
    ) -> GsResult<()> {
        self.log.lock().push(format!("before:{}", ops.len()));
        Ok(())
    }

    async fn after_transaction(
        &self,
        _ctx: &RequestContext,
        _ws: WorkspaceId,
        _layer: LayerId,
        result: &TransactionResult,
    ) {
        self.log.lock().push(format!(
            "after:ins={},upd={},rep={},del={}",
            result.inserted_fids.len(),
            result.updated_count,
            result.replaced_count,
            result.deleted_count
        ));
    }
}

struct TestEnv {
    state: OwsAppState,
    renderer: Arc<MockMapRenderer>,
    tile_cache: Arc<MockTileCache>,
    dem_reader: Arc<MockCoverageReader>,
    cities_layer_id: LayerId,
    catalog_provider: Arc<StaticCatalogProvider>,
    base_snapshot: CatalogSnapshot,
}

fn build_test_env() -> TestEnv {
    let now = Utc::now();
    let topp_ws_id = WorkspaceId::new();
    let secret_ws_id = WorkspaceId::new();

    let writable_store_id = StoreId::new();
    let readonly_store_id = StoreId::new();
    let raster_store_id = StoreId::new();

    let cities_res_id = ResourceId::new();
    let readonly_res_id = ResourceId::new();
    let dem_res_id = ResourceId::new();
    let secret_res_id = ResourceId::new();

    let cities_layer_id = LayerId::new();
    let readonly_layer_id = LayerId::new();
    let dem_layer_id = LayerId::new();
    let secret_layer_id = LayerId::new();
    let group_id = LayerGroupId::new();
    let style_id = StyleId::new();

    let mut snap = CatalogSnapshot {
        revision: 42,
        default_workspace: Some(topp_ws_id),
        acl_index: Arc::new(CompiledAclIndex::compile(vec![], true, CatalogMode::Hide)),
        ..CatalogSnapshot::default()
    };

    // Workspaces
    let mut topp_ws_val = WorkspaceInfo::new("topp", "http://example.com/topp");
    topp_ws_val.id = topp_ws_id;
    topp_ws_val.is_default = true;
    topp_ws_val.updated_at = now;
    let mut secret_ws_val = WorkspaceInfo::new("secret", "http://example.com/secret");
    secret_ws_val.id = secret_ws_id;
    secret_ws_val.isolated = true;
    secret_ws_val.updated_at = now;
    snap.workspaces_by_id
        .insert(topp_ws_id, Arc::new(topp_ws_val));
    snap.workspaces_by_id
        .insert(secret_ws_id, Arc::new(secret_ws_val));
    snap.workspaces_by_name
        .insert(CompactString::new("topp"), topp_ws_id);
    snap.workspaces_by_name
        .insert(CompactString::new("secret"), secret_ws_id);

    // Stores
    let mut writable_store = StoreInfo::new(
        topp_ws_id,
        "cities_gpkg",
        "gpkg",
        StoreKind::Vector,
        serde_json::json!({}),
    );
    writable_store.id = writable_store_id;
    writable_store.updated_at = now;
    snap.stores_by_id
        .insert(writable_store_id, Arc::new(writable_store));

    let mut readonly_store = StoreInfo::new(
        topp_ws_id,
        "cities_shp",
        "shapefile",
        StoreKind::Vector,
        serde_json::json!({}),
    );
    readonly_store.id = readonly_store_id;
    readonly_store.updated_at = now;
    snap.stores_by_id
        .insert(readonly_store_id, Arc::new(readonly_store));

    let mut raster_store = StoreInfo::new(
        topp_ws_id,
        "dem_cog",
        "cog",
        StoreKind::Raster,
        serde_json::json!({}),
    );
    raster_store.id = raster_store_id;
    raster_store.updated_at = now;
    snap.stores_by_id
        .insert(raster_store_id, Arc::new(raster_store));

    // Resources
    let cn_bbox = BBox2D::new(100.0, 20.0, 125.0, 45.0).unwrap();
    let mut cities_res = ResourceInfo::new(
        topp_ws_id,
        writable_store_id,
        "cities",
        "cities",
        ResourceKind::Vector,
        CrsRef::epsg(4326),
    );
    cities_res.id = cities_res_id;
    cities_res.projection_policy = ProjectionPolicy::ForceDeclared;
    cities_res.native_bbox = Some(cn_bbox);
    cities_res.latlon_bbox = Some(cn_bbox);
    cities_res.dimensions = vec![DimensionDomain {
        name: "time".to_owned(),
        units: Some("ISO8601".to_owned()),
        unit_symbol: None,
        default_value: Some("2026-01-01T00:00:00Z".to_owned()),
        nearest_match: true,
        extent_values: vec!["2026-01-01T00:00:00Z/2026-12-31T00:00:00Z/P1M".to_owned()],
    }];
    cities_res.updated_at = now;
    snap.resources_by_id
        .insert(cities_res_id, Arc::new(cities_res));

    let mut readonly_res = ResourceInfo::new(
        topp_ws_id,
        readonly_store_id,
        "cities_ro",
        "cities",
        ResourceKind::Vector,
        CrsRef::epsg(4326),
    );
    readonly_res.id = readonly_res_id;
    readonly_res.native_bbox = Some(cn_bbox);
    readonly_res.latlon_bbox = Some(cn_bbox);
    readonly_res.updated_at = now;
    snap.resources_by_id
        .insert(readonly_res_id, Arc::new(readonly_res));

    let mut dem_res = ResourceInfo::new(
        topp_ws_id,
        raster_store_id,
        "dem",
        "dem",
        ResourceKind::Raster,
        CrsRef::epsg(4326),
    );
    dem_res.id = dem_res_id;
    dem_res.projection_policy = ProjectionPolicy::KeepNative;
    dem_res.native_bbox = Some(BBox2D::new(100.0, 20.0, 120.0, 40.0).unwrap());
    dem_res.latlon_bbox = Some(BBox2D::new(100.0, 20.0, 120.0, 40.0).unwrap());
    dem_res.updated_at = now;
    snap.resources_by_id.insert(dem_res_id, Arc::new(dem_res));

    let mut secret_res = ResourceInfo::new(
        secret_ws_id,
        writable_store_id,
        "private_sites",
        "cities",
        ResourceKind::Vector,
        CrsRef::epsg(4326),
    );
    secret_res.id = secret_res_id;
    secret_res.native_bbox = Some(cn_bbox);
    secret_res.latlon_bbox = Some(cn_bbox);
    secret_res.updated_at = now;
    snap.resources_by_id
        .insert(secret_res_id, Arc::new(secret_res));

    // Style
    let mut style = StyleInfo::new(
        None,
        "city_points",
        StyleFormat::Sld10,
        "<StyledLayerDescriptor/>",
    );
    style.id = style_id;
    style.updated_at = now;
    snap.styles_by_id.insert(style_id, Arc::new(style));

    // Layers
    let mut loc_titles = BTreeMap::new();
    loc_titles.insert("zh-CN".to_owned(), "中国主要城市".to_owned());
    let mut loc_abs = BTreeMap::new();
    loc_abs.insert("zh-CN".to_owned(), "用于测试的中文摘要".to_owned());

    let mut cities_layer = LayerInfo::new(topp_ws_id, cities_res_id, "cities");
    cities_layer.id = cities_layer_id;
    cities_layer.title = Some("Major Cities".to_owned());
    cities_layer.abstract_text = Some("Chinese major cities dataset".to_owned());
    cities_layer.localized_titles = loc_titles;
    cities_layer.localized_abstracts = loc_abs;
    cities_layer.keywords = vec!["cities".to_owned()];
    cities_layer.default_style_id = Some(style_id);
    cities_layer.updated_at = now;
    snap.layers_by_id
        .insert(cities_layer_id, Arc::new(cities_layer));

    let mut readonly_layer = LayerInfo::new(topp_ws_id, readonly_res_id, "cities_ro");
    readonly_layer.id = readonly_layer_id;
    readonly_layer.title = Some("Read-Only Cities".to_owned());
    readonly_layer.default_style_id = Some(style_id);
    readonly_layer.updated_at = now;
    snap.layers_by_id
        .insert(readonly_layer_id, Arc::new(readonly_layer));

    let mut dem_layer = LayerInfo::new(topp_ws_id, dem_res_id, "dem");
    dem_layer.id = dem_layer_id;
    dem_layer.title = Some("Elevation DEM".to_owned());
    dem_layer.abstract_text = Some("Digital Elevation Model".to_owned());
    dem_layer.keywords = vec!["dem".to_owned()];
    dem_layer.opaque = true;
    dem_layer.updated_at = now;
    snap.layers_by_id.insert(dem_layer_id, Arc::new(dem_layer));

    let mut secret_layer = LayerInfo::new(secret_ws_id, secret_res_id, "private_sites");
    secret_layer.id = secret_layer_id;
    secret_layer.title = Some("Private Sites".to_owned());
    secret_layer.default_style_id = Some(style_id);
    secret_layer.updated_at = now;
    snap.layers_by_id
        .insert(secret_layer_id, Arc::new(secret_layer));

    // LayerGroup
    let mut group = LayerGroupInfo::new(Some(topp_ws_id), "base_group");
    group.id = group_id;
    group.title = Some("Base Group".to_owned());
    group.mode = LayerGroupMode::Named;
    group.bounds = Some(cn_bbox);
    group.bounds_crs = Some(CrsRef::epsg(4326));
    group.items = vec![
        LayerGroupTarget::Layer {
            layer_id: dem_layer_id,
            override_style_id: None,
        },
        LayerGroupTarget::Layer {
            layer_id: cities_layer_id,
            override_style_id: Some(style_id),
        },
    ];
    group.updated_at = now;
    snap.layer_groups_by_id.insert(group_id, Arc::new(group));

    snap.published_by_qname.insert(
        (topp_ws_id, CompactString::new("cities")),
        PublishedRef::Layer(cities_layer_id),
    );
    snap.published_by_qname.insert(
        (topp_ws_id, CompactString::new("cities_ro")),
        PublishedRef::Layer(readonly_layer_id),
    );
    snap.published_by_qname.insert(
        (topp_ws_id, CompactString::new("dem")),
        PublishedRef::Layer(dem_layer_id),
    );
    snap.published_by_qname.insert(
        (topp_ws_id, CompactString::new("base_group")),
        PublishedRef::LayerGroup(group_id),
    );
    snap.published_by_qname.insert(
        (secret_ws_id, CompactString::new("private_sites")),
        PublishedRef::Layer(secret_layer_id),
    );

    let catalog_provider = StaticCatalogProvider::new(snap.clone());
    let writable_cities = MockVectorStore::new_cities(true);
    let readonly_cities = MockVectorStore::new_cities(false);
    let dem_reader = MockCoverageReader::new_dem();

    let data_provider = Arc::new(MockDataProvider {
        writable_store_id,
        readonly_store_id,
        raster_store_id,
        writable_cities,
        readonly_cities,
        dem_reader: Arc::clone(&dem_reader),
    });
    let renderer = Arc::new(MockMapRenderer::default());
    let tile_cache = Arc::new(MockTileCache::default());
    let events = EventBus::default();

    let state = OwsAppState::new(
        Arc::clone(&catalog_provider) as Arc<dyn gs_ows::CatalogSnapshotProvider>,
        data_provider,
        Arc::clone(&renderer) as Arc<dyn MapRenderer>,
        events,
    )
    .with_tile_cache(Arc::clone(&tile_cache) as Arc<dyn TileCacheEngine>);

    TestEnv {
        state,
        renderer,
        tile_cache,
        dem_reader,
        cities_layer_id,
        catalog_provider,
        base_snapshot: snap,
    }
}

async fn body_bytes(resp: axum::response::Response) -> Bytes {
    axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024)
        .await
        .expect("read body")
}

async fn body_string(resp: axum::response::Response) -> String {
    String::from_utf8(body_bytes(resp).await.to_vec()).expect("utf8 body")
}

// ============================================================================
// 1. OWS Common, Virtual Services, Callbacks, D-14 Exclusions & Exceptions
// ============================================================================

#[tokio::test]
async fn ows_case_insensitive_kvp_etag_304_and_proxy_url() {
    let env = build_test_env();
    env.state.config.write().proxy_base_url = Some("https://gis.corp.local/geoserver".to_owned());
    let app = ows_router(env.state);

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/ows?SeRvIcE=wMs&rEqUeSt=GetCapabilities&VeRsIoN=1.3.0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().get("x-request-id").is_some());
    let etag = resp
        .headers()
        .get(header::ETAG)
        .expect("ETag header")
        .to_str()
        .unwrap()
        .to_owned();
    let xml = body_string(resp).await;
    assert!(xml.contains("https://gis.corp.local/geoserver/wms"));
    assert!(xml.contains("topp:cities"));

    // Conditional If-None-Match -> 304 Not Modified
    let resp_304 = app
        .oneshot(
            Request::builder()
                .uri("/geoserver/ows?service=WMS&request=GetCapabilities&version=1.3.0")
                .header(header::IF_NONE_MATCH, etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_304.status(), StatusCode::NOT_MODIFIED);
}

#[tokio::test]
async fn ows_virtual_service_scoping_and_isolated_workspace() {
    let env = build_test_env();
    let app = ows_router(env.state);

    // Global endpoint hides isolated workspace `secret`
    let global_xml = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wms?REQUEST=GetCapabilities&VERSION=1.3.0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(global_xml.contains("<Name>topp:cities</Name>"));
    assert!(!global_xml.contains("private_sites"));

    // Workspace virtual service `/geoserver/secret/wms` exposes isolated workspace layer locally
    let secret_xml = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/secret/wms?REQUEST=GetCapabilities&VERSION=1.3.0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(secret_xml.contains("<Name>private_sites</Name>"));
    assert!(!secret_xml.contains("cities"));

    // Layer virtual service `/geoserver/topp/cities/wms` exposes ONLY `cities`
    let layer_xml = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/topp/cities/wms?REQUEST=GetCapabilities&VERSION=1.3.0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(layer_xml.contains("<Name>cities</Name>"));
    assert!(!layer_xml.contains("<Name>dem</Name>"));

    // Requesting `dem` via `cities` layer virtual service fails with 404
    let resp_other = app
        .oneshot(
            Request::builder()
                .uri("/geoserver/topp/cities/wms?REQUEST=GetMap&VERSION=1.3.0&LAYERS=dem&CRS=EPSG:4326&BBOX=20,100,40,120&WIDTH=64&HEIGHT=64&FORMAT=image/png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_other.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn ows_callbacks_service_disable_and_cite_strict() {
    let env = build_test_env();
    let cb = Arc::new(RecordingCallback::default());
    env.state
        .add_callback(Arc::clone(&cb) as Arc<dyn DispatcherCallback>);
    let app = ows_router(env.state.clone());

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let evs = cb.events.lock().clone();
    assert_eq!(
        evs,
        vec![
            "init".to_owned(),
            "dispatched:Wms:GetCapabilities".to_owned(),
            "finished:200".to_owned()
        ]
    );

    // Enable CITE strict mode: GetMap without VERSION must fail
    env.state.config.write().cite_strict = true;
    let cite_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetMap&LAYERS=topp:cities&CRS=EPSG:4326&BBOX=20,100,40,120&WIDTH=64&HEIGHT=64&FORMAT=image/png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cite_resp.status(), StatusCode::BAD_REQUEST);
    let cite_body = body_string(cite_resp).await;
    assert!(cite_body.contains("MissingParameterValue"));

    // Disable WMS service globally
    env.state
        .config
        .write()
        .set_service_enabled(OwsServiceType::Wms, false);
    let disabled_resp = app
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let disabled_body = body_string(disabled_resp).await;
    assert!(disabled_body.contains("OperationNotSupported"));
}

#[tokio::test]
async fn ows_rejects_excluded_d14_protocols_and_xxe() {
    let env = build_test_env();
    let app = ows_router(env.state);

    for uri in [
        "/geoserver/ows?SERVICE=CSW&REQUEST=GetCapabilities",
        "/geoserver/ows?SERVICE=WPS&REQUEST=GetCapabilities",
        "/geoserver/wcs?SERVICE=WCS&VERSION=1.0.0&REQUEST=GetCapabilities",
        "/geoserver/wcs?SERVICE=WCS&VERSION=1.1.1&REQUEST=GetCapabilities",
    ] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(
            resp.status().is_client_error() || resp.status().is_server_error(),
            "expected rejection for {uri}, got {}",
            resp.status()
        );
        let body = body_string(resp).await;
        assert!(
            body.contains("D-14"),
            "expected D-14 explanation for {uri}, got {body}"
        );
    }

    // XXE DOCTYPE rejection
    let xxe_xml = r#"<?xml version="1.0"?>
<!DOCTYPE foo [ <!ENTITY xxe SYSTEM "file:///etc/passwd"> ]>
<wfs:GetFeature service="WFS" version="2.0.0" xmlns:wfs="http://www.opengis.net/wfs/2.0">&xxe;</wfs:GetFeature>"#;
    let xxe_resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/geoserver/wfs")
                .header(header::CONTENT_TYPE, "application/xml")
                .body(Body::from(xxe_xml))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(xxe_resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn ows_exception_formats_inimage_blank_json_and_schemas() {
    let env = build_test_env();
    let app = ows_router(env.state);

    // INIMAGE PNG
    let r_inimg = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetMap&VERSION=1.3.0&EXCEPTIONS=INIMAGE&WIDTH=64&HEIGHT=64")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_inimg.status(), StatusCode::OK);
    assert_eq!(
        r_inimg.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/png"
    );
    let png_bytes = body_bytes(r_inimg).await;
    assert_eq!(&png_bytes[..4], b"\x89PNG");

    // BLANK PNG
    let r_blank = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetMap&VERSION=1.3.0&EXCEPTIONS=BLANK&WIDTH=32&HEIGHT=32")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_blank.status(), StatusCode::OK);
    assert_eq!(&body_bytes(r_blank).await[..4], b"\x89PNG");

    // JSON exception
    let r_json = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetMap&VERSION=1.3.0&EXCEPTIONS=application/json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_json.status(), StatusCode::BAD_REQUEST);
    let parsed: serde_json::Value = serde_json::from_str(&body_string(r_json).await).unwrap();
    assert_eq!(parsed["exceptions"][0]["code"], "MissingParameterValue");

    // Offline schemas endpoint
    let r_xsd = app
        .oneshot(
            Request::builder()
                .uri("/geoserver/schemas/wfs/2.0/wfs.xsd")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_xsd.status(), StatusCode::OK);
    assert!(body_string(r_xsd).await.contains("WFS_Capabilities"));
}

// ============================================================================
// 2. WMS 1.1.1 & 1.3.0 (Axis Flip, All Params, Tiled Cache, FeatureInfo, Legend)
// ============================================================================

#[tokio::test]
async fn wms_capabilities_111_130_and_i18n() {
    let env = build_test_env();
    let app = ows_router(env.state);

    let r111 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetCapabilities&VERSION=1.1.1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r111.status(), StatusCode::OK);
    let xml111 = body_string(r111).await;
    assert!(xml111.contains("<WMT_MS_Capabilities version=\"1.1.1\""));
    assert!(xml111.contains("<LatLonBoundingBox"));
    assert!(xml111.contains("<Extent name=\"time\""));
    assert!(xml111.contains("base_group"));

    let r130_zh = app
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetCapabilities&VERSION=1.3.0")
                .header(header::ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r130_zh.status(), StatusCode::OK);
    let xml130 = body_string(r130_zh).await;
    assert!(xml130.contains("<WMS_Capabilities version=\"1.3.0\""));
    assert!(xml130.contains("<EX_GeographicBoundingBox>"));
    assert!(xml130.contains("中国主要城市"));
}

#[tokio::test]
async fn wms_130_epsg4326_axis_order_flip_vs_111_and_crs84() {
    let env = build_test_env();
    let app = ows_router(env.state);

    // WMS 1.3.0 + EPSG:4326 -> wire order is minLat,minLon,maxLat,maxLon -> MUST flip to Lon/Lat!
    let r130 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=topp:cities&STYLES=&CRS=EPSG:4326&BBOX=25.0,110.0,42.0,125.0&WIDTH=256&HEIGHT=256&FORMAT=image/png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r130.status(), StatusCode::OK);
    let captured_130 = env.renderer.last_render.lock().clone().unwrap();
    assert_eq!(captured_130.bbox.min_x, 110.0);
    assert_eq!(captured_130.bbox.min_y, 25.0);
    assert_eq!(captured_130.bbox.max_x, 125.0);
    assert_eq!(captured_130.bbox.max_y, 42.0);

    // WMS 1.1.1 + EPSG:4326 -> wire order is ALWAYS minLon,minLat,maxLon,maxLat (NO flip)
    let r111 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=topp:cities&STYLES=&SRS=EPSG:4326&BBOX=110.0,25.0,125.0,42.0&WIDTH=256&HEIGHT=256&FORMAT=image/png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r111.status(), StatusCode::OK);
    let captured_111 = env.renderer.last_render.lock().clone().unwrap();
    assert_eq!(captured_111.bbox.min_x, 110.0);
    assert_eq!(captured_111.bbox.min_y, 25.0);

    // WMS 1.3.0 + CRS:84 -> Lon/Lat order (NO flip)
    let rcrs84 = app
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=topp:cities&STYLES=&CRS=CRS:84&BBOX=110.0,25.0,125.0,42.0&WIDTH=256&HEIGHT=256&FORMAT=image/png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rcrs84.status(), StatusCode::OK);
    let captured_crs84 = env.renderer.last_render.lock().clone().unwrap();
    assert_eq!(captured_crs84.bbox.min_x, 110.0);
    assert_eq!(captured_crs84.bbox.min_y, 25.0);
}

#[tokio::test]
async fn wms_getmap_all_params_and_tiled_cache_routing() {
    let env = build_test_env();
    let app = ows_router(env.state);

    // Full params + LayerGroup expansion + CQL_FILTER + ENV + TIME + ANGLE + FORMAT_OPTIONS
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?VERSION=1.3.0&REQUEST=GetMap&LAYERS=topp:base_group&CRS=EPSG:3857&BBOX=0,0,1000000,1000000&WIDTH=128&HEIGHT=128&FORMAT=image/png&TRANSPARENT=TRUE&BGCOLOR=0x112233&TIME=2026-06-01T00:00:00Z&ELEVATION=500&CQL_FILTER=pop%3E1000&ENV=scale:2&FORMAT_OPTIONS=dpi:180&ANGLE=30")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let rr = env.renderer.last_render.lock().clone().unwrap();
    assert_eq!(rr.layers.len(), 2); // expanded base_group -> dem + cities
    assert!((rr.dpi - 180.0).abs() < 1e-6);
    assert!((rr.angle_deg - 30.0).abs() < 1e-6);
    assert!(rr.transparent);
    assert_eq!(rr.bg_color, [0x11, 0x22, 0x33, 0]);
    assert!(rr.layers[1].filter.is_some());
    assert!(rr.layers[1].dimensions.time.is_some());

    // TILED=true aligned to WebMercatorQuad tile (z=0, x=0, y=0) hits TileCacheEngine!
    let ext = gs_ows::wmts::gridset::WEB_MERCATOR_HALF_EXTENT;
    let tiled_uri = format!(
        "/geoserver/wms?VERSION=1.3.0&REQUEST=GetMap&LAYERS=topp:cities&CRS=EPSG:3857&BBOX={},{},{},{}&WIDTH=256&HEIGHT=256&FORMAT=image/png&TILED=true",
        -ext, -ext, ext, ext
    );
    let r_tiled = app
        .oneshot(
            Request::builder()
                .uri(tiled_uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_tiled.status(), StatusCode::OK);
    assert_eq!(
        r_tiled.headers().get("x-geoserver-cache-tier").unwrap(),
        "L1Memory"
    );
    assert_eq!(env.tile_cache.fetched_keys.lock().len(), 1);
}

#[tokio::test]
async fn wms_getfeatureinfo_formats_legend_and_describelayer() {
    let env = build_test_env();
    let app = ows_router(env.state);

    for (fmt, needle) in [
        ("text/plain", "Beijing"),
        ("text/html", "<table>"),
        ("application/json", "\"FeatureCollection\""),
        ("application/vnd.ogc.gml", "gml:featureMember"),
        ("application/vnd.ogc.gml/3.1.1", "gml:id=\"cities.1\""),
    ] {
        let uri = format!(
            "/geoserver/wms?VERSION=1.3.0&REQUEST=GetFeatureInfo&LAYERS=topp:cities&QUERY_LAYERS=topp:cities&CRS=EPSG:4326&BBOX=20,100,45,125&WIDTH=256&HEIGHT=256&I=120&J=80&INFO_FORMAT={fmt}"
        );
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "failed format {fmt}");
        let body = body_string(resp).await;
        assert!(
            body.contains(needle),
            "format {fmt} missing '{needle}': {body}"
        );
    }

    // Raster GetFeatureInfo fallback -> CoverageReader::sample_point with RAT
    *env.renderer.return_empty_fi.lock() = true;
    let r_dem_fi = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?VERSION=1.3.0&REQUEST=GetFeatureInfo&LAYERS=topp:dem&QUERY_LAYERS=topp:dem&CRS=EPSG:4326&BBOX=20,100,40,120&WIDTH=100&HEIGHT=100&I=50&J=50&INFO_FORMAT=application/json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_dem_fi.status(), StatusCode::OK);
    let dem_json = body_string(r_dem_fi).await;
    assert!(dem_json.contains("1520.25"));
    assert!(dem_json.contains("alpine"));

    // GetLegendGraphic PNG + JSON
    let r_leg_json = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=GetLegendGraphic&LAYER=topp:cities&FORMAT=application/json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_leg_json.status(), StatusCode::OK);
    assert!(body_string(r_leg_json).await.contains("city_points"));

    // DescribeLayer
    let r_desc = app
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?REQUEST=DescribeLayer&LAYERS=topp:cities,topp:dem")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_desc.status(), StatusCode::OK);
    let desc_xml = body_string(r_desc).await;
    assert!(desc_xml.contains("<owsType>WFS</owsType>"));
    assert!(desc_xml.contains("<owsType>WCS</owsType>"));
}

// ============================================================================
// 3. WFS 1.1.0 & 2.0.0 + Streaming Formats + Stored Queries + WFS-T
// ============================================================================

#[tokio::test]
async fn wfs_capabilities_describe_and_all_output_formats() {
    let env = build_test_env();
    let app = ows_router(env.state);

    // WFS 2.0 Capabilities (Locking=FALSE per WFST-06, vector only)
    let caps = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetCapabilities")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(caps.contains("<wfs:WFS_Capabilities version=\"2.0.0\""));
    assert!(caps.contains("ImplementsLockingWFS\"><ows:NoValues/><ows:DefaultValue>FALSE"));
    assert!(caps.contains("<wfs:Name>topp:cities</wfs:Name>"));
    assert!(!caps.contains("<wfs:Name>topp:dem</wfs:Name>"));

    // DescribeFeatureType dynamic XSD
    let xsd = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=DescribeFeatureType&TYPENAMES=topp:cities")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(xsd.contains("http://www.opengis.net/gml/3.2"));
    assert!(xsd.contains("name=\"name\" type=\"xsd:string\" minOccurs=\"1\""));
    assert!(xsd.contains("name=\"geom\" type=\"gml:PointPropertyType\""));

    // GeoJSON with pagination next link (STARTINDEX=0, COUNT=2 out of 3 features)
    let r_gj = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&TYPENAMES=topp:cities&OUTPUTFORMAT=application/json&STARTINDEX=0&COUNT=2&SORTBY=name%20A")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_gj.status(), StatusCode::OK);
    let gj: serde_json::Value = serde_json::from_str(&body_string(r_gj).await).unwrap();
    assert_eq!(gj["numberMatched"], 3);
    assert_eq!(gj["numberReturned"], 2);
    assert_eq!(gj["features"][0]["properties"]["name"], "Beijing");
    assert_eq!(gj["links"][0]["rel"], "next");

    // GML 3.2
    let gml32 = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&TYPENAMES=topp:cities&OUTPUTFORMAT=gml32")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(gml32.contains("wfs:member"));
    assert!(gml32.contains("Beijing"));

    // CSV
    let csv_text = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&TYPENAMES=topp:cities&OUTPUTFORMAT=text/csv")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(csv_text.contains("FID,geom,name,pop"));
    assert!(csv_text.contains("POINT(116.4 39.9)"));

    // SHAPE-ZIP (verify valid zip containing .shp, .shx, .dbf, .prj, .cpg!)
    let zip_bytes = body_bytes(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&TYPENAMES=topp:cities&OUTPUTFORMAT=shape-zip")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).expect("valid shape-zip");
    let mut names = BTreeSet::new();
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).unwrap();
        names.insert(f.name().to_owned());
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).unwrap();
        assert!(!buf.is_empty(), "empty file {}", f.name());
    }
    assert!(names.contains("cities.shp"));
    assert!(names.contains("cities.shx"));
    assert!(names.contains("cities.dbf"));
    assert!(names.contains("cities.prj"));
    assert!(names.contains("cities.cpg"));

    // GeoPackage (verify valid SQLite3 + GPKG header!)
    let gpkg_bytes = body_bytes(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&TYPENAMES=topp:cities&OUTPUTFORMAT=application/geopackage%2Bsqlite3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(&gpkg_bytes[..16], b"SQLite format 3\0");

    // FlatGeobuf (verify valid FGB v3 magic bytes!)
    let fgb_bytes = body_bytes(
        app.oneshot(
            Request::builder()
                .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&TYPENAMES=topp:cities&OUTPUTFORMAT=application/flatgeobuf")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(&fgb_bytes[..8], &[b'f', b'g', b'b', 3, b'f', b'g', b'b', 0]);
}

#[tokio::test]
async fn wfs_hits_getpropertyvalue_and_stored_queries() {
    let env = build_test_env();
    let app = ows_router(env.state);

    // resultType=hits
    let hits_xml = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&TYPENAMES=topp:cities&RESULTTYPE=hits&CQL_FILTER=pop%3E20000000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(hits_xml.contains("numberMatched=\"2\""));
    assert!(hits_xml.contains("numberReturned=\"0\""));

    // GetPropertyValue
    let prop_xml = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetPropertyValue&TYPENAMES=topp:cities&VALUEREFERENCE=name")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(prop_xml.contains("<wfs:ValueCollection"));
    assert!(prop_xml.contains("<topp:name>Beijing</topp:name>"));

    // Stored Queries: List, Describe, Execute GetFeatureById, Create, Drop
    let list_xml = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=ListStoredQueries")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(list_xml.contains(STORED_QUERY_GET_FEATURE_BY_ID));

    let by_id_json: serde_json::Value = serde_json::from_str(
        &body_string(
            app.clone()
                .oneshot(
                    Request::builder()
                        .uri(format!(
                            "/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&STOREDQUERY_ID={STORED_QUERY_GET_FEATURE_BY_ID}&ID=cities.2&OUTPUTFORMAT=application/json"
                        ))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await,
    )
    .unwrap();
    assert_eq!(by_id_json["numberReturned"], 1);
    assert_eq!(by_id_json["features"][0]["properties"]["name"], "Shanghai");

    // CreateStoredQuery + DropStoredQuery
    let create_xml = r#"<wfs:CreateStoredQuery service="WFS" version="2.0.0" xmlns:wfs="http://www.opengis.net/wfs/2.0">
      <wfs:StoredQueryDefinition id="urn:example:ByName">
        <wfs:Title>Cities by name</wfs:Title>
        <wfs:Parameter name="cityName" type="xs:string"/>
        <wfs:QueryExpressionText returnFeatureTypes="topp:cities" language="urn:ogc:def:queryLanguage:OGC-WFS::WFS_QueryExpression" isPrivate="false">
          <wfs:Query typeNames="topp:cities"><fes:Filter xmlns:fes="http://www.opengis.net/fes/2.0"><fes:PropertyIsEqualTo><fes:ValueReference>name</fes:ValueReference><fes:Literal>${cityName}</fes:Literal></fes:PropertyIsEqualTo></fes:Filter></wfs:Query>
        </wfs:QueryExpressionText>
      </wfs:StoredQueryDefinition>
    </wfs:CreateStoredQuery>"#;
    let r_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/geoserver/wfs")
                .header(header::CONTENT_TYPE, "application/xml")
                .body(Body::from(create_xml))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_create.status(), StatusCode::OK);

    let r_drop = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=DropStoredQuery&ID=urn:example:ByName")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_drop.status(), StatusCode::OK);

    // Dropping built-in GetFeatureById must be forbidden
    let r_drop_builtin = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=DropStoredQuery&ID={STORED_QUERY_GET_FEATURE_BY_ID}"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_drop_builtin.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn wfst_transaction_crud_events_cache_invalidation_and_write_fence() {
    let env = build_test_env();
    let tx_hook = Arc::new(RecordingTxHook::default());
    env.state
        .add_transaction_hook(Arc::clone(&tx_hook) as Arc<dyn TransactionHook>);
    let mut rx = env.state.events.subscribe();
    let app = ows_router(env.state.clone());

    // 1. Insert + Update + Replace + Delete in one atomic Transaction
    let tx_xml = r#"<wfs:Transaction service="WFS" version="2.0.0"
      xmlns:wfs="http://www.opengis.net/wfs/2.0"
      xmlns:fes="http://www.opengis.net/fes/2.0"
      xmlns:gml="http://www.opengis.net/gml/3.2"
      xmlns:topp="http://example.com/topp">
      <wfs:Insert handle="ins-chengdu">
        <topp:cities>
          <topp:name>Chengdu</topp:name>
          <topp:pop>20940000</topp:pop>
          <topp:geom><gml:Point srsName="EPSG:4326"><gml:pos>104.06 30.67</gml:pos></gml:Point></topp:geom>
        </topp:cities>
      </wfs:Insert>
      <wfs:Update typeName="topp:cities">
        <wfs:Property><wfs:ValueReference>pop</wfs:ValueReference><wfs:Value>22000000</wfs:Value></wfs:Property>
        <fes:Filter><fes:PropertyIsEqualTo><fes:ValueReference>name</fes:ValueReference><fes:Literal>Beijing</fes:Literal></fes:PropertyIsEqualTo></fes:Filter>
      </wfs:Update>
      <wfs:Replace>
        <topp:cities gml:id="cities.2">
          <topp:name>Shanghai Metro</topp:name>
          <topp:pop>25000000</topp:pop>
          <topp:geom><gml:Point srsName="EPSG:4326"><gml:pos>121.5 31.2</gml:pos></gml:Point></topp:geom>
        </topp:cities>
        <fes:Filter><fes:ResourceId rid="cities.2"/></fes:Filter>
      </wfs:Replace>
      <wfs:Delete typeName="topp:cities">
        <fes:Filter><fes:ResourceId rid="cities.3"/></fes:Filter>
      </wfs:Delete>
    </wfs:Transaction>"#;

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/geoserver/wfs")
                .header(header::CONTENT_TYPE, "application/xml")
                .body(Body::from(tx_xml))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_string(resp).await;
    assert!(body.contains("<wfs:totalInserted>1</wfs:totalInserted>"));
    assert!(body.contains("<wfs:totalUpdated>1</wfs:totalUpdated>"));
    assert!(body.contains("<wfs:totalReplaced>1</wfs:totalReplaced>"));
    assert!(body.contains("<wfs:totalDeleted>1</wfs:totalDeleted>"));
    assert!(body.contains("handle=\"ins-chengdu\""));

    // Verify CatalogEvent::FeaturesMutated emitted!
    let ev = rx.try_recv().expect("FeaturesMutated event");
    assert!(matches!(
        ev.event,
        CatalogEvent::FeaturesMutated { layer_id, affected_bbox: Some(_), .. }
            if layer_id == env.cities_layer_id
    ));
    // Verify TileCache invalidated!
    assert_eq!(env.tile_cache.invalidated.lock().len(), 1);
    // Verify TransactionHooks fired!
    assert_eq!(
        *tx_hook.log.lock(),
        vec![
            "before:4".to_owned(),
            "after:ins=1,upd=1,rep=1,del=1".to_owned()
        ]
    );

    // 2. Read-only store (`topp:cities_ro`) must reject Transaction!
    let ro_tx = r#"<wfs:Transaction service="WFS" version="2.0.0" xmlns:wfs="http://www.opengis.net/wfs/2.0" xmlns:topp="http://example.com/topp">
      <wfs:Insert><topp:cities_ro><topp:name>Blocked</topp:name></topp:cities_ro></wfs:Insert>
    </wfs:Transaction>"#;
    let r_ro = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/geoserver/wfs")
                .header(header::CONTENT_TYPE, "application/xml")
                .body(Body::from(ro_tx))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_ro.status(), StatusCode::NOT_IMPLEMENTED);

    // 3. ACL spatial write fence check (WFST-09): restrict editor to box [115..118, 39..41]
    let fence = Geometry::Polygon(Polygon::new(
        LineString::from(vec![
            Coord { x: 115.0, y: 39.0 },
            Coord { x: 118.0, y: 39.0 },
            Coord { x: 118.0, y: 41.0 },
            Coord { x: 115.0, y: 41.0 },
            Coord { x: 115.0, y: 39.0 },
        ]),
        vec![],
    ));
    let mut fenced_snap = env.base_snapshot.clone();
    fenced_snap.acl_index = Arc::new(CompiledAclIndex::compile(
        vec![AclRule {
            id: RuleId::new(),
            priority: 1,
            effect: AclEffect::Allow,
            role_match: Some("ROLE_EDITOR".to_owned()),
            user_match: None,
            ip_range: None,
            workspace_match: Some("topp".to_owned()),
            layer_match: Some("cities".to_owned()),
            service_match: Some("WFS".to_owned()),
            operation_match: None,
            access_mode: AccessMode::Write,
            catalog_mode: CatalogMode::Challenge,
            cql2_filter: None,
            allowed_attributes: None,
            allowed_area: Some(fence),
            allowed_area_crs: Some(CrsRef::epsg(4326)),
        }],
        false,
        CatalogMode::Challenge,
    ));
    env.catalog_provider.update(fenced_snap);

    let mut editor = SecurityPrincipal::anonymous();
    editor.username = "editor1".to_owned();
    editor.auth_method = gs_kernel::AuthMethod::JwtBearer;
    editor.roles.insert("ROLE_EDITOR".to_owned());
    let editor_ext = InjectedPrincipal(Arc::new(editor));

    // Point OUTSIDE fence (104.06, 30.67) -> 403 Forbidden!
    let out_tx = r#"<wfs:Transaction service="WFS" version="2.0.0" xmlns:wfs="http://www.opengis.net/wfs/2.0" xmlns:gml="http://www.opengis.net/gml/3.2" xmlns:topp="http://example.com/topp">
      <wfs:Insert><topp:cities><topp:name>OutsideFence</topp:name><topp:geom><gml:Point srsName="EPSG:4326"><gml:pos>104.06 30.67</gml:pos></gml:Point></topp:geom></topp:cities></wfs:Insert>
    </wfs:Transaction>"#;
    let mut req_out = Request::builder()
        .method(Method::POST)
        .uri("/geoserver/wfs")
        .header(header::CONTENT_TYPE, "application/xml")
        .body(Body::from(out_tx))
        .unwrap();
    req_out.extensions_mut().insert(editor_ext.clone());
    let r_out = app.clone().oneshot(req_out).await.unwrap();
    assert_eq!(r_out.status(), StatusCode::FORBIDDEN);

    // Point INSIDE fence (116.5, 40.0) -> 200 OK!
    let in_tx = r#"<wfs:Transaction service="WFS" version="2.0.0" xmlns:wfs="http://www.opengis.net/wfs/2.0" xmlns:gml="http://www.opengis.net/gml/3.2" xmlns:topp="http://example.com/topp">
      <wfs:Insert><topp:cities><topp:name>InsideFence</topp:name><topp:geom><gml:Point srsName="EPSG:4326"><gml:pos>116.5 40.0</gml:pos></gml:Point></topp:geom></topp:cities></wfs:Insert>
    </wfs:Transaction>"#;
    let mut req_in = Request::builder()
        .method(Method::POST)
        .uri("/geoserver/wfs")
        .header(header::CONTENT_TYPE, "application/xml")
        .body(Body::from(in_tx))
        .unwrap();
    req_in.extensions_mut().insert(editor_ext);
    let r_in = app.oneshot(req_in).await.unwrap();
    assert_eq!(r_in.status(), StatusCode::OK);
}

// ============================================================================
// 4. WMTS 1.0.0 (KVP + REST), XYZ, TMS 1.0, TileJSON 3.0 & ETag/304
// ============================================================================

#[tokio::test]
async fn wmts_xyz_tms_tilejson_and_etag_304() {
    let env = build_test_env();
    let app = ows_router(env.state);

    // WMTS 1.0 GetCapabilities
    let caps = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/gwc/service/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetCapabilities")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(caps.contains("<Capabilities version=\"1.0.0\""));
    assert!(caps.contains("WebMercatorQuad"));
    assert!(caps.contains("CGCS2000_Tianditu"));
    assert!(caps.contains("ResourceURL"));

    // WMTS KVP GetTile + ETag + 304 Not Modified
    let r_kvp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/gwc/service/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetTile&LAYER=topp:cities&STYLE=city_points&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX=2&TILEROW=1&TILECOL=3&FORMAT=image/png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_kvp.status(), StatusCode::OK);
    assert!(r_kvp.headers().get(header::CACHE_CONTROL).is_some());
    let etag = r_kvp
        .headers()
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();

    let r_304 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/gwc/service/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetTile&LAYER=topp:cities&STYLE=city_points&TILEMATRIXSET=WebMercatorQuad&TILEMATRIX=2&TILEROW=1&TILECOL=3&FORMAT=image/png")
                .header(header::IF_NONE_MATCH, etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_304.status(), StatusCode::NOT_MODIFIED);

    // WMTS REST GetTile + GetFeatureInfo
    let r_rest = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/gwc/service/wmts/rest/topp:cities/default/WebMercatorQuad/2/1/3?format=application/vnd.mapbox-vector-tile")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_rest.status(), StatusCode::OK);
    assert_eq!(
        r_rest.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/vnd.mapbox-vector-tile"
    );

    let r_fi = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/gwc/service/wmts/rest/topp:cities/default/WebMercatorQuad/2/1/3/100/120?format=application/json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_fi.status(), StatusCode::OK);
    assert!(body_string(r_fi).await.contains("Beijing"));

    // XYZ MVT tile
    let r_xyz = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/tiles/topp:cities/2/3/1.pbf")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_xyz.status(), StatusCode::OK);
    assert_eq!(
        r_xyz.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/vnd.mapbox-vector-tile"
    );

    // TMS 1.0 root, layer, and Y-flipped tile
    let tms_root = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/gwc/service/tms/1.0.0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(tms_root.contains("<TileMapService version=\"1.0.0\""));
    let r_tms_tile = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/gwc/service/tms/1.0.0/topp:cities/2/3/2.png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_tms_tile.status(), StatusCode::OK);
    // At z=2, TMS y=2 flips to XYZ y = 3 - 2 = 1!
    let last_key = env.tile_cache.fetched_keys.lock().last().cloned().unwrap();
    assert_eq!(last_key.coord, TileCoord::new(2, 3, 1));

    // TileJSON 3.0
    let tj: serde_json::Value = serde_json::from_str(
        &body_string(
            app.oneshot(
                Request::builder()
                    .uri("/geoserver/tiles/topp:cities/tilejson.json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
        )
        .await,
    )
    .unwrap();
    assert_eq!(tj["tilejson"], "3.0.0");
    assert_eq!(tj["vector_layers"][0]["id"], "cities");
}

// ============================================================================
// 5. WCS 2.0.1 (Capabilities, DescribeCoverage, KVP & XML POST GetCoverage)
// ============================================================================

#[tokio::test]
async fn wcs_201_capabilities_describe_and_getcoverage_kvp_and_post() {
    let env = build_test_env();
    let app = ows_router(env.state);

    // WCS 2.0.1 GetCapabilities
    let caps = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCapabilities")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(caps.contains("<wcs:Capabilities version=\"2.0.1\""));
    assert!(caps.contains("<wcs:CoverageId>topp:dem</wcs:CoverageId>"));
    assert!(!caps.contains("<wcs:CoverageId>topp:cities</wcs:CoverageId>"));

    // DescribeCoverage
    let desc = body_string(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/geoserver/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=DescribeCoverage&COVERAGEID=topp:dem")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(desc.contains("<gml:RectifiedGrid"));
    assert!(desc.contains("<swe:field name=\"elevation\">"));
    assert!(desc.contains("-9999"));

    // KVP GetCoverage with spatial+temporal SUBSET, SCALESIZE, INTERPOLATION, RANGESUBSET
    // Verify default OverviewPolicy::Quality AND valid GeoTIFF with GeoKeys!
    let r_cov = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCoverage&COVERAGEID=topp:dem&SUBSET=x(105,115)&SUBSET=y(25,35)&SUBSET=time(%222026-01-01T00:00:00Z%22)&SCALESIZE=x(32),y(32)&INTERPOLATION=bilinear&RANGESUBSET=elevation&FORMAT=image/tiff")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_cov.status(), StatusCode::OK);
    assert_eq!(
        r_cov.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/tiff"
    );
    let tif_bytes = body_bytes(r_cov).await;

    let plan = env.dem_reader.last_plan.lock().clone().unwrap();
    assert_eq!(plan.overview_policy, OverviewPolicy::Quality);
    assert_eq!(plan.resampling, ResamplingMethod::Bilinear);
    assert_eq!(plan.out_width, 32);
    assert_eq!(plan.out_height, 32);
    assert_eq!(plan.bands, Some(vec![0]));
    assert!(plan.dimensions.time.is_some());
    assert_eq!(plan.bbox, BBox2D::new(105.0, 25.0, 115.0, 35.0).unwrap());

    // Decode returned GeoTIFF with `tiff::decoder::Decoder` & verify GeoTIFF tags!
    let mut decoder = tiff::decoder::Decoder::new(Cursor::new(tif_bytes)).expect("valid GeoTIFF");
    assert_eq!(decoder.dimensions().unwrap(), (32, 32));
    assert!(decoder
        .find_tag(tiff::tags::Tag::Unknown(33550))
        .unwrap()
        .is_some()); // ModelPixelScaleTag
    assert!(decoder
        .find_tag(tiff::tags::Tag::Unknown(33922))
        .unwrap()
        .is_some()); // ModelTiepointTag
    assert!(decoder
        .find_tag(tiff::tags::Tag::Unknown(34735))
        .unwrap()
        .is_some()); // GeoKeyDirectoryTag
    assert!(decoder
        .find_tag(tiff::tags::Tag::Unknown(42113))
        .unwrap()
        .is_some()); // GDAL_NODATA

    // XML POST GetCoverage
    let post_xml = r#"<wcs:GetCoverage service="WCS" version="2.0.1"
      xmlns:wcs="http://www.opengis.net/wcs/2.0"
      xmlns:scal="http://www.opengis.net/wcs/scaling/1.0"
      xmlns:int="http://www.opengis.net/wcs/interpolation/1.0">
      <wcs:CoverageId>topp:dem</wcs:CoverageId>
      <wcs:DimensionTrim><wcs:Dimension>x</wcs:Dimension><wcs:TrimLow>100</wcs:TrimLow><wcs:TrimHigh>110</wcs:TrimHigh></wcs:DimensionTrim>
      <wcs:DimensionTrim><wcs:Dimension>y</wcs:Dimension><wcs:TrimLow>20</wcs:TrimLow><wcs:TrimHigh>30</wcs:TrimHigh></wcs:DimensionTrim>
      <wcs:Extension>
        <scal:Scaling><scal:ScaleByFactor><scal:scaleFactor>0.2</scal:scaleFactor></scal:ScaleByFactor></scal:Scaling>
        <int:Interpolation><int:globalInterpolation>http://www.opengis.net/def/interpolation/OGC/1/cubic</int:globalInterpolation></int:Interpolation>
      </wcs:Extension>
      <wcs:format>image/tiff; application=geotiff; profile=cloud-optimized</wcs:format>
    </wcs:GetCoverage>"#;
    let r_post = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/geoserver/wcs")
                .header(header::CONTENT_TYPE, "application/xml")
                .body(Body::from(post_xml))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_post.status(), StatusCode::OK);
    let plan2 = env.dem_reader.last_plan.lock().clone().unwrap();
    assert_eq!(plan2.resampling, ResamplingMethod::Bicubic);
    assert_eq!(plan2.out_width, 20);
    assert_eq!(plan2.out_height, 20);
}
