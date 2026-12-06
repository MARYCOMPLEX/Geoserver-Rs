//! Comprehensive Axum `oneshot` integration test suite for `gs-ogcapi`:
//! - OGC API Common (landing, conformance, OpenAPI 3.1, merged OpenAPI, negotiation, RFC 7807, virtual services, isolated workspaces)
//! - Offline `minijinja` HTML views (strict ZERO external URL check across all 6 APIs)
//! - OGC API Features Parts 1-5 (GeoJSON, JSON-FG, HTML, CSV, FlatGeobuf, CRS, CQL2-Text/JSON, pagination, schema, Part 4 CRUD)
//! - OGC API Tiles (TileMatrixSets, dataset & collection tilesets, MVT & PNG tiles, ETag/304)
//! - OGC API Maps (dataset & collection map PNG/JPEG/SVG, bgcolor/transparent, CRS, legend, map tiles)
//! - OGC API Styles (MapLibre JSON / SLD 1.0 / SE 1.1 negotiation, metadata, CRUD, collection styles)
//! - OGC API Coverages (CIS 1.1 domainset/rangetype, subset, scaling, range subsetting, real GeoTIFF decode, CoverageJSON, PNG)
//! - OGC API Processes (all 12 built-in operators, collection refs, sync & async jobs, results, dismiss, payload/resource limits)

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use chrono::{TimeZone, Utc};
use compact_str::CompactString;
use futures::stream;
use geo_types::{coord, Geometry, LineString, Point, Polygon};
use gs_catalog::{
    CatalogEngine, CatalogRepository, CatalogSnapshot, LayerGroupInfo, LayerInfo, PublishedRef,
    ResourceInfo, ResourceKind, StoreInfo, StyleInfo, WorkspaceInfo,
};
use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::{
    BBox2D, CatalogEvent, EventBus, GsError, GsResult, LayerGroupId, LayerId, RequestContext,
    ResourceId, StoreId, StyleId, WorkspaceId,
};
use gs_ogcapi::{
    module_status, ogcapi_router, InMemoryStoreResolver, OgcApiAppState, OgcProcess,
    ProcessDescriptor, ProcessLimits,
};
use gs_store_api::{
    BandMetadata, ColorInterpretation, ConnectionTestResult, CoverageMetadata, CoverageReader,
    DimensionSlice, Feature, FeatureBatch, FeatureSchema, FeatureStream, FieldDef, FieldType,
    NativeLayerMeta, PropertyValue, RasterDataType, RasterPixelSample, RasterReadPlan,
    RasterSampleData, RasterTileBuffer, StoreCapabilities, StoreHandle, StoreKind, TransactionOp,
    TransactionResult, VectorQuery, VectorStore, VectorTransactionalStore,
};
use gs_style::{
    FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleFormat, StyleIR, StyleRule, Symbolizer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use tower::ServiceExt;

// ===========================================================================
// Clean-Room In-Memory Test Fixtures
// ===========================================================================

#[derive(Default)]
struct MemCatalogRepo {
    rev: AtomicU64,
}

#[async_trait]
impl CatalogRepository for MemCatalogRepo {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot> {
        Ok(CatalogSnapshot::default())
    }
    async fn current_revision(&self) -> GsResult<u64> {
        Ok(self.rev.load(Ordering::SeqCst))
    }
    async fn upsert_workspace(&self, _: &RequestContext, _: &WorkspaceInfo) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn delete_workspace(&self, _: &RequestContext, _: WorkspaceId) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn upsert_store(&self, _: &RequestContext, _: &StoreInfo) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn delete_store(&self, _: &RequestContext, _: StoreId) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn upsert_resource(&self, _: &RequestContext, _: &ResourceInfo) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn delete_resource(&self, _: &RequestContext, _: ResourceId) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn upsert_layer(&self, _: &RequestContext, _: &LayerInfo) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn delete_layer(&self, _: &RequestContext, _: LayerId) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn upsert_layer_group(&self, _: &RequestContext, _: &LayerGroupInfo) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn delete_layer_group(&self, _: &RequestContext, _: LayerGroupId) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn upsert_style(&self, _: &RequestContext, _: &StyleInfo) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
    async fn delete_style(&self, _: &RequestContext, _: StyleId) -> GsResult<u64> {
        Ok(self.rev.fetch_add(1, Ordering::SeqCst) + 1)
    }
}

struct MemVectorStore {
    schema: Arc<FeatureSchema>,
    features: RwLock<Vec<Feature>>,
}

impl MemVectorStore {
    fn new(schema: FeatureSchema, features: Vec<Feature>) -> Arc<Self> {
        Arc::new(Self {
            schema: Arc::new(schema),
            features: RwLock::new(features),
        })
    }
}

#[async_trait]
impl VectorStore for MemVectorStore {
    fn store_type(&self) -> &'static str {
        "memory"
    }
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            transactions: true,
            ..Default::default()
        }
    }
    async fn test_connection(&self, _: &RequestContext) -> GsResult<ConnectionTestResult> {
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: 0,
            server_version: Some("memory-1.0".to_owned()),
            message: "ok".to_owned(),
            native_layer_count: Some(1),
        })
    }
    async fn list_native_layers(&self, _: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        Ok(vec![NativeLayerMeta {
            native_name: self.schema.native_name.clone(),
            title: Some(self.schema.native_name.clone()),
            geometry_type: self.schema.geometry_type,
            native_crs: self.schema.native_crs.clone(),
            native_bbox: None,
            estimated_feature_count: Some(self.features.read().unwrap().len() as u64),
            is_view: false,
        }])
    }
    async fn schema(&self, _: &RequestContext, _: &str) -> GsResult<Arc<FeatureSchema>> {
        Ok(Arc::clone(&self.schema))
    }
    async fn query_features(&self, _: &RequestContext, _: &VectorQuery) -> GsResult<FeatureStream> {
        let items = self.features.read().unwrap().clone();
        let batch = FeatureBatch::new(Arc::clone(&self.schema), items);
        Ok(Box::pin(stream::iter(vec![Ok(batch)])))
    }
    async fn count_features(&self, _: &RequestContext, _: &VectorQuery) -> GsResult<u64> {
        Ok(self.features.read().unwrap().len() as u64)
    }
    async fn bounds(&self, _: &RequestContext, _: &VectorQuery) -> GsResult<Option<BBox2D>> {
        let mut acc: Option<BBox2D> = None;
        for f in self.features.read().unwrap().iter() {
            if let Some(b) = f.bbox() {
                acc = Some(match acc {
                    Some(prev) => prev.union(&b),
                    None => b,
                });
            }
        }
        Ok(acc)
    }
    fn transaction_cap(&self) -> Option<&dyn VectorTransactionalStore> {
        Some(self)
    }
}

#[async_trait]
impl VectorTransactionalStore for MemVectorStore {
    async fn execute_transaction(
        &self,
        _: &RequestContext,
        ops: Vec<TransactionOp>,
    ) -> GsResult<TransactionResult> {
        let mut guard = self.features.write().unwrap();
        let mut res = TransactionResult::default();

        for op in ops {
            match op {
                TransactionOp::Insert { features, .. } => {
                    for f in features {
                        if let Some(b) = f.bbox() {
                            res.affected_bbox = Some(match res.affected_bbox {
                                Some(prev) => prev.union(&b),
                                None => b,
                            });
                        }
                        res.inserted_fids.push(f.id.clone());
                        guard.push(f);
                    }
                }
                TransactionOp::Replace { fid, feature, .. } => {
                    if let Some(slot) = guard.iter_mut().find(|f| f.id == fid) {
                        if let Some(b) = feature.bbox() {
                            res.affected_bbox = Some(b);
                        }
                        *slot = feature;
                        res.replaced_count += 1;
                    }
                }
                TransactionOp::Update {
                    filter,
                    properties,
                    geometry,
                    ..
                } => {
                    let target_id = filter.and_then(|e| match e {
                        gs_cql2::Expr::Binary { right, .. } => match *right {
                            gs_cql2::Expr::Literal(gs_cql2::Literal::String(s)) => Some(s),
                            _ => None,
                        },
                        _ => None,
                    });
                    for feat in guard.iter_mut() {
                        if target_id.as_deref().is_none_or(|id| feat.id == id) {
                            for (k, v) in &properties {
                                feat.properties.insert(k.clone(), v.clone());
                            }
                            if let Some(ref g) = geometry {
                                feat.geometry = Some(g.clone());
                            }
                            res.updated_count += 1;
                        }
                    }
                }
                TransactionOp::Delete { fids, .. } => {
                    let before = guard.len();
                    guard.retain(|f| !fids.contains(&f.id));
                    res.deleted_count += (before - guard.len()) as u64;
                }
            }
        }
        Ok(res)
    }
}

struct MemDemCoverage {
    meta: CoverageMetadata,
    data: Vec<f32>,
}

impl MemDemCoverage {
    fn new() -> Arc<Self> {
        let width = 8u32;
        let height = 8u32;
        let mut data = Vec::with_capacity((width * height) as usize);
        for row in 0..height {
            for col in 0..width {
                // Smooth inclined elevation ramp 100..240m
                data.push(100.0 + (col as f32) * 10.0 + (row as f32) * 10.0);
            }
        }
        let meta = CoverageMetadata {
            native_name: "dem".to_owned(),
            crs: CrsRef::epsg(4326),
            bounds: BBox2D::new(0.0, 0.0, 8.0, 8.0).unwrap(),
            width,
            height,
            pixel_size_x: 1.0,
            pixel_size_y: 1.0,
            bands: vec![BandMetadata {
                index: 0,
                name: "elevation".to_owned(),
                data_type: RasterDataType::Float32,
                nodata: Some(-9999.0),
                scale: Some(1.0),
                offset: Some(0.0),
                color_interpretation: ColorInterpretation::GrayIndex,
                min_value: Some(100.0),
                max_value: Some(240.0),
                has_rat: false,
            }],
            overviews: Vec::new(),
            has_internal_mask: false,
            dimensions: Vec::new(),
            metadata_tags: BTreeMap::new(),
        };
        Arc::new(Self { meta, data })
    }
}

#[async_trait]
impl CoverageReader for MemDemCoverage {
    fn metadata(&self) -> &CoverageMetadata {
        &self.meta
    }
    async fn read_window(
        &self,
        _: &RequestContext,
        plan: &RasterReadPlan,
    ) -> GsResult<RasterTileBuffer> {
        let w = plan.out_width.max(1);
        let h = plan.out_height.max(1);
        let mut samples = Vec::with_capacity((w * h) as usize);
        for py in 0..h {
            let y = plan.bbox.max_y - ((f64::from(py) + 0.5) / f64::from(h)) * plan.bbox.height();
            let src_row = ((self.meta.bounds.max_y - y) / self.meta.pixel_size_y)
                .floor()
                .clamp(0.0, f64::from(self.meta.height - 1)) as usize;
            for px in 0..w {
                let x =
                    plan.bbox.min_x + ((f64::from(px) + 0.5) / f64::from(w)) * plan.bbox.width();
                let src_col = ((x - self.meta.bounds.min_x) / self.meta.pixel_size_x)
                    .floor()
                    .clamp(0.0, f64::from(self.meta.width - 1))
                    as usize;
                samples.push(self.data[src_row * (self.meta.width as usize) + src_col]);
            }
        }
        Ok(RasterTileBuffer {
            width: w,
            height: h,
            band_count: 1,
            bounds: plan.bbox,
            crs: plan
                .target_crs
                .clone()
                .unwrap_or_else(|| self.meta.crs.clone()),
            nodata: vec![Some(-9999.0)],
            data: RasterSampleData::F32(samples),
            alpha_mask: None,
        })
    }
    async fn sample_point(
        &self,
        _: &RequestContext,
        coord_native: geo_types::Coord<f64>,
        _: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>> {
        let col =
            ((coord_native.x - self.meta.bounds.min_x) / self.meta.pixel_size_x).floor() as u32;
        let row =
            ((self.meta.bounds.max_y - coord_native.y) / self.meta.pixel_size_y).floor() as u32;
        if col >= self.meta.width || row >= self.meta.height {
            return Ok(None);
        }
        let val =
            f64::from(self.data[(row as usize) * (self.meta.width as usize) + (col as usize)]);
        Ok(Some(RasterPixelSample {
            coord: coord_native,
            col,
            row,
            band_names: vec!["elevation".to_owned()],
            values: vec![Some(val)],
            rat_attributes: None,
        }))
    }
}

fn build_test_state_with_limits(limits: ProcessLimits) -> Arc<OgcApiAppState> {
    let mut snap = CatalogSnapshot {
        revision: 1,
        ..Default::default()
    };

    // Public workspace `topp`
    let mut ws = WorkspaceInfo::new("topp", "http://example.org/topp");
    ws.is_default = true;
    let ws_id = ws.id;
    snap.workspaces_by_id.insert(ws_id, Arc::new(ws));
    snap.workspaces_by_name
        .insert(CompactString::new("topp"), ws_id);
    snap.default_workspace = Some(ws_id);

    // Isolated workspace `secret_ws`
    let mut iso_ws = WorkspaceInfo::new("secret_ws", "http://example.org/secret");
    iso_ws.isolated = true;
    let iso_ws_id = iso_ws.id;
    snap.workspaces_by_id.insert(iso_ws_id, Arc::new(iso_ws));
    snap.workspaces_by_name
        .insert(CompactString::new("secret_ws"), iso_ws_id);

    // Style `cities_style`
    let style_json = json!({
        "version": 8,
        "name": "cities_style",
        "sources": {},
        "layers": [{
            "id": "cities-circle",
            "type": "circle",
            "paint": { "circle-color": "#0284c7", "circle-radius": 5 }
        }]
    });
    let style_ir = StyleIR {
        name: "cities_style".to_owned(),
        title: Some("Cities Point Style".to_owned()),
        abstract_text: Some("Default style for cities".to_owned()),
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some("cities".to_owned()),
            rules: vec![StyleRule {
                name: "major_cities".to_owned(),
                title: Some("Major Cities".to_owned()),
                filter: None,
                else_filter: false,
                scale_range: ScaleRange::default(),
                symbolizers: vec![Symbolizer::Point {
                    mark_shape: "circle".to_owned(),
                    size: 8.0,
                    fill_color: Some(RgbaColor {
                        r: 0.01,
                        g: 0.52,
                        b: 0.78,
                        a: 1.0,
                    }),
                    stroke_color: Some(RgbaColor {
                        r: 0.06,
                        g: 0.09,
                        b: 0.16,
                        a: 1.0,
                    }),
                    stroke_width: 1.5,
                    rotation_deg: 0.0,
                    icon_href: None,
                }],
            }],
            render_transform: None,
        }],
        metadata: BTreeMap::new(),
    };
    let mut style = StyleInfo::new(
        None,
        "cities_style",
        StyleFormat::MaplibreJson,
        serde_json::to_string_pretty(&style_json).unwrap(),
    );
    style.compiled_ir = Some(style_ir);
    let style_id = style.id;
    snap.styles_by_id.insert(style_id, Arc::new(style));

    // Stores resolver
    let resolver = InMemoryStoreResolver::new();

    // 1. Vector layer: `topp:cities`
    let cities_store = StoreInfo::new(ws_id, "cities_mem", "memory", StoreKind::Vector, json!({}));
    let cities_store_id = cities_store.id;
    snap.stores_by_id
        .insert(cities_store_id, Arc::new(cities_store));

    let cities_schema = FeatureSchema {
        native_name: "cities".to_owned(),
        primary_key: Some("id".to_owned()),
        geometry_column: Some("geom".to_owned()),
        geometry_type: Some(GeometryType::Point),
        native_crs: Some(CrsRef::crs84()),
        fields: vec![
            FieldDef::new("name", FieldType::String).not_null(),
            FieldDef::new("country", FieldType::String).not_null(),
            FieldDef::new("population", FieldType::Int64),
            FieldDef::new("observed_at", FieldType::DateTime),
            FieldDef::geometry("geom", GeometryType::Point, Some(4326)),
        ],
    };
    let cities_features = vec![
        Feature::new("city-1", Some(Geometry::Point(Point::new(116.4, 39.9))))
            .with_property("name", "Beijing")
            .with_property("country", "CN")
            .with_property("population", 21_540_000_i64)
            .with_property(
                "observed_at",
                PropertyValue::DateTime(Utc.with_ymd_and_hms(2025, 6, 1, 0, 0, 0).unwrap()),
            ),
        Feature::new("city-2", Some(Geometry::Point(Point::new(121.5, 31.2))))
            .with_property("name", "Shanghai")
            .with_property("country", "CN")
            .with_property("population", 24_870_000_i64)
            .with_property(
                "observed_at",
                PropertyValue::DateTime(Utc.with_ymd_and_hms(2025, 9, 15, 0, 0, 0).unwrap()),
            ),
        Feature::new("city-3", Some(Geometry::Point(Point::new(139.7, 35.7))))
            .with_property("name", "Tokyo")
            .with_property("country", "JP")
            .with_property("population", 13_960_000_i64)
            .with_property(
                "observed_at",
                PropertyValue::DateTime(Utc.with_ymd_and_hms(2026, 2, 10, 0, 0, 0).unwrap()),
            ),
        Feature::new("city-4", Some(Geometry::Point(Point::new(114.3, 30.6))))
            .with_property("name", "Wuhan")
            .with_property("country", "CN")
            .with_property("population", 13_650_000_i64)
            .with_property(
                "observed_at",
                PropertyValue::DateTime(Utc.with_ymd_and_hms(2026, 5, 20, 0, 0, 0).unwrap()),
            ),
    ];
    resolver.insert(
        cities_store_id,
        StoreHandle::Vector(MemVectorStore::new(cities_schema, cities_features)),
    );

    let mut cities_res = ResourceInfo::new(
        ws_id,
        cities_store_id,
        "cities",
        "cities",
        ResourceKind::Vector,
        CrsRef::crs84(),
    );
    cities_res.native_bbox = BBox2D::new(110.0, 25.0, 145.0, 45.0);
    cities_res.latlon_bbox = BBox2D::new(110.0, 25.0, 145.0, 45.0);
    let cities_res_id = cities_res.id;
    snap.resources_by_id
        .insert(cities_res_id, Arc::new(cities_res));

    let mut cities_layer = LayerInfo::new(ws_id, cities_res_id, "cities");
    cities_layer.title = Some("East Asia Cities".to_owned());
    cities_layer.abstract_text = Some("Sample vector cities layer".to_owned());
    cities_layer.keywords = vec!["cities".to_owned()];
    cities_layer.default_style_id = Some(style_id);
    let cities_layer_id = cities_layer.id;
    snap.layers_by_id
        .insert(cities_layer_id, Arc::new(cities_layer));
    snap.published_by_qname.insert(
        (ws_id, CompactString::new("cities")),
        PublishedRef::Layer(cities_layer_id),
    );

    // 2. Raster coverage layer: `topp:dem`
    let dem_store = StoreInfo::new(ws_id, "dem_mem", "cog", StoreKind::Raster, json!({}));
    let dem_store_id = dem_store.id;
    snap.stores_by_id.insert(dem_store_id, Arc::new(dem_store));
    resolver.insert(dem_store_id, StoreHandle::Raster(MemDemCoverage::new()));

    let mut dem_res = ResourceInfo::new(
        ws_id,
        dem_store_id,
        "dem",
        "dem",
        ResourceKind::Raster,
        CrsRef::epsg(4326),
    );
    dem_res.native_bbox = BBox2D::new(0.0, 0.0, 8.0, 8.0);
    dem_res.latlon_bbox = BBox2D::new(0.0, 0.0, 8.0, 8.0);
    let dem_res_id = dem_res.id;
    snap.resources_by_id.insert(dem_res_id, Arc::new(dem_res));

    let mut dem_layer = LayerInfo::new(ws_id, dem_res_id, "dem");
    dem_layer.title = Some("Sample Elevation DEM".to_owned());
    dem_layer.abstract_text = Some("Synthetic 8x8 Float32 elevation grid".to_owned());
    dem_layer.keywords = vec!["dem".to_owned()];
    dem_layer.opaque = true;
    let dem_layer_id = dem_layer.id;
    snap.layers_by_id.insert(dem_layer_id, Arc::new(dem_layer));
    snap.published_by_qname.insert(
        (ws_id, CompactString::new("dem")),
        PublishedRef::Layer(dem_layer_id),
    );

    // 3. Isolated workspace layer: `secret_ws:vault`
    let iso_store = StoreInfo::new(
        iso_ws_id,
        "vault_mem",
        "memory",
        StoreKind::Vector,
        json!({}),
    );
    let iso_store_id = iso_store.id;
    snap.stores_by_id.insert(iso_store_id, Arc::new(iso_store));
    let iso_schema = FeatureSchema::new(
        "vault",
        vec![
            FieldDef::new("label", FieldType::String),
            FieldDef::geometry("geom", GeometryType::Point, Some(4326)),
        ],
    );
    resolver.insert(
        iso_store_id,
        StoreHandle::Vector(MemVectorStore::new(
            iso_schema,
            vec![
                Feature::new("v-1", Some(Geometry::Point(Point::new(10.0, 20.0))))
                    .with_property("label", "classified"),
            ],
        )),
    );
    let mut iso_res = ResourceInfo::new(
        iso_ws_id,
        iso_store_id,
        "vault",
        "vault",
        ResourceKind::Vector,
        CrsRef::crs84(),
    );
    iso_res.native_bbox = BBox2D::new(0.0, 0.0, 20.0, 30.0);
    iso_res.latlon_bbox = BBox2D::new(0.0, 0.0, 20.0, 30.0);
    let iso_res_id = iso_res.id;
    snap.resources_by_id.insert(iso_res_id, Arc::new(iso_res));

    let mut iso_layer = LayerInfo::new(iso_ws_id, iso_res_id, "vault");
    iso_layer.title = Some("Isolated Vault Layer".to_owned());
    let iso_layer_id = iso_layer.id;
    snap.layers_by_id.insert(iso_layer_id, Arc::new(iso_layer));
    snap.published_by_qname.insert(
        (iso_ws_id, CompactString::new("vault")),
        PublishedRef::Layer(iso_layer_id),
    );

    let catalog = CatalogEngine::new(
        snap,
        Arc::new(MemCatalogRepo::default()),
        EventBus::default(),
    );
    OgcApiAppState::builder(catalog, resolver)
        .process_limits(limits)
        .build()
}

fn build_test_state() -> Arc<OgcApiAppState> {
    build_test_state_with_limits(ProcessLimits::default())
}

async fn send_req(
    app: &axum::Router,
    req: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec();
    (status, headers, bytes)
}

async fn get_json(app: &axum::Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, Value) {
    let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let (status, headers, bytes) = send_req(app, req).await;
    let val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!(
            "expected JSON from {uri} (status {status}), error {e}, body: {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, headers, val)
}

// ===========================================================================
// 1. OGC API Common: All 6 APIs, OpenAPI 3.1, Negotiation, RFC 7807, Isolation
// ===========================================================================

#[tokio::test]
async fn common_landing_conformance_openapi_and_workspace_isolation() {
    let state = build_test_state();
    let app = ogcapi_router(state);

    let status_desc = module_status();
    assert_eq!(status_desc.id, "gs-ogcapi");
    assert!(status_desc.is_available);

    for api in [
        "features",
        "tiles",
        "maps",
        "styles",
        "coverages",
        "processes",
    ] {
        // Global landing, conformance, OpenAPI 3.1
        let (st, hdrs, lp) = get_json(&app, &format!("/geoserver/ogc/{api}/v1")).await;
        assert_eq!(st, StatusCode::OK, "landing failed for {api}");
        assert_eq!(hdrs.get("api-version").unwrap(), "1.0.0");
        assert!(hdrs.get("x-request-id").is_some());
        assert!(lp["links"].as_array().unwrap().len() >= 4);

        let (st, _, conf) = get_json(&app, &format!("/geoserver/ogc/{api}/v1/conformance")).await;
        assert_eq!(st, StatusCode::OK);
        assert!(!conf["conformsTo"].as_array().unwrap().is_empty());

        let (st, hdrs, oas) = get_json(&app, &format!("/geoserver/ogc/{api}/v1/api")).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(oas["openapi"], "3.1.0");
        assert!(hdrs[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("openapi+json"));

        // Workspace virtual service landing
        let (st, _, ws_lp) = get_json(&app, &format!("/geoserver/topp/ogc/{api}/v1")).await;
        assert_eq!(st, StatusCode::OK, "ws landing failed for {api}");
        assert!(ws_lp["title"].as_str().unwrap().contains("topp"));
    }

    // Unified root & merged OpenAPI 3.1 (`OAC-12`)
    let (st, _, merged) = get_json(&app, "/geoserver/ogc/v1/api").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(merged["openapi"], "3.1.0");
    let paths = merged["paths"].as_object().unwrap();
    assert!(paths.contains_key("/features/v1/collections/{collectionId}/items"));
    assert!(paths.contains_key("/tiles/v1/tileMatrixSets"));
    assert!(paths.contains_key("/maps/v1/map"));
    assert!(paths.contains_key("/styles/v1/styles"));
    assert!(paths.contains_key("/coverages/v1/collections/{collectionId}/coverage"));
    assert!(paths.contains_key("/processes/v1/processes/{processId}/execution"));

    // Content negotiation failure -> 406 RFC 7807 `application/problem+json`
    let (st, hdrs, prob) = get_json(&app, "/geoserver/ogc/features/v1?f=unsupported_xyz").await;
    assert_eq!(st, StatusCode::NOT_ACCEPTABLE);
    assert_eq!(hdrs[header::CONTENT_TYPE], "application/problem+json");
    assert_eq!(prob["status"], 406);
    assert!(prob["type"]
        .as_str()
        .unwrap()
        .starts_with("urn:geoserver-rs:problem:"));

    // Isolated workspace `secret_ws` hidden globally, visible under virtual service!
    let (st, _, global_cols) = get_json(&app, "/geoserver/ogc/features/v1/collections").await;
    assert_eq!(st, StatusCode::OK);
    let ids: Vec<&str> = global_cols["collections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"topp:cities"));
    assert!(!ids.iter().any(|id| id.contains("vault")));

    let (st, _, iso_cols) =
        get_json(&app, "/geoserver/secret_ws/ogc/features/v1/collections").await;
    assert_eq!(st, StatusCode::OK);
    let iso_ids: Vec<&str> = iso_cols["collections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(iso_ids, vec!["vault"]);
}

// ===========================================================================
// 2. Offline HTML Views Check — ZERO External CDN / Asset URLs!
// ===========================================================================

#[tokio::test]
async fn offline_html_views_have_zero_external_urls() {
    let state = build_test_state();
    let app = ogcapi_router(state);

    let html_endpoints = [
        "/geoserver/ogc/v1?f=html",
        "/geoserver/ogc/v1/api?f=html",
        "/geoserver/ogc/v1/conformance?f=html",
        "/geoserver/ogc/features/v1?f=html",
        "/geoserver/ogc/features/v1/conformance?f=html",
        "/geoserver/ogc/features/v1/api?f=html",
        "/geoserver/ogc/features/v1/collections?f=html",
        "/geoserver/ogc/features/v1/collections/topp:cities?f=html",
        "/geoserver/ogc/features/v1/collections/topp:cities/items?f=html",
        "/geoserver/ogc/features/v1/collections/topp:cities/items/city-1?f=html",
        "/geoserver/ogc/features/v1/collections/topp:cities/queryables?f=html",
        "/geoserver/ogc/features/v1/collections/topp:cities/sortables?f=html",
        "/geoserver/ogc/features/v1/collections/topp:cities/schema?f=html",
        "/geoserver/ogc/tiles/v1?f=html",
        "/geoserver/ogc/tiles/v1/tileMatrixSets?f=html",
        "/geoserver/ogc/tiles/v1/tileMatrixSets/WebMercatorQuad?f=html",
        "/geoserver/ogc/tiles/v1/tiles?f=html",
        "/geoserver/ogc/tiles/v1/collections/topp:cities/tiles?f=html",
        "/geoserver/ogc/maps/v1?f=html",
        "/geoserver/ogc/maps/v1/collections?f=html",
        "/geoserver/ogc/styles/v1?f=html",
        "/geoserver/ogc/styles/v1/styles?f=html",
        "/geoserver/ogc/styles/v1/styles/cities_style?f=html",
        "/geoserver/ogc/styles/v1/styles/cities_style/metadata?f=html",
        "/geoserver/ogc/coverages/v1?f=html",
        "/geoserver/ogc/coverages/v1/collections?f=html",
        "/geoserver/ogc/coverages/v1/collections/topp:dem/domainset?f=html",
        "/geoserver/ogc/coverages/v1/collections/topp:dem/rangetype?f=html",
        "/geoserver/ogc/processes/v1?f=html",
        "/geoserver/ogc/processes/v1/processes?f=html",
        "/geoserver/ogc/processes/v1/processes/buffer?f=html",
        "/geoserver/ogc/processes/v1/jobs?f=html",
    ];

    for uri in html_endpoints {
        let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let (st, hdrs, bytes) = send_req(&app, req).await;
        assert_eq!(st, StatusCode::OK, "HTML page failed: {uri}");
        assert!(
            hdrs[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html"),
            "wrong content type for {uri}"
        );
        let html = String::from_utf8(bytes).unwrap();
        let lower = html.to_ascii_lowercase();
        assert!(
            lower.contains("<!doctype html>"),
            "missing doctype on {uri}"
        );

        // ZERO external scripts, stylesheets, images, or CDN asset links!
        assert!(
            !lower.contains("<script"),
            "external/inline script found on {uri}"
        );
        assert!(
            !lower.contains("<link "),
            "external stylesheet link found on {uri}"
        );
        assert!(!lower.contains("@import"), "CSS @import found on {uri}");
        assert!(
            !lower.contains("src=\"http"),
            "external src=http found on {uri}"
        );
        assert!(
            !lower.contains("href=\"http"),
            "external href=http found on {uri}"
        );
        assert!(
            !lower.contains("url(http"),
            "external CSS url(http found on {uri}"
        );
    }

    // Also test Accept: text/html content negotiation without ?f=
    let req = Request::builder()
        .uri("/geoserver/ogc/features/v1")
        .header(header::ACCEPT, "text/html, application/json;q=0.5")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, _) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdrs[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/html"));
}

// ===========================================================================
// 3. OGC API Features: Query, Formats (GeoJSON, JSON-FG, CSV, FGB), CRS, CQL2, Schema
// ===========================================================================

#[tokio::test]
async fn features_query_crs_cql2_schema_and_all_encodings() {
    let state = build_test_state();
    let app = ogcapi_router(state);

    // Queryables, Sortables, Part 5 Schema
    let (st, _, q_schema) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/queryables",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(q_schema["properties"]["population"].is_object());
    assert!(q_schema["properties"]["geom"].is_object());

    let (st, _, s_schema) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/sortables",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(s_schema["properties"]["population"].is_object());
    assert!(s_schema["properties"]["geom"].is_null()); // geometry excluded from sortables

    let (st, _, p5_schema) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/schema",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        p5_schema["properties"]["geom"]["x-ogc-role"],
        "primary-geometry"
    );
    assert_eq!(p5_schema["properties"]["name"]["x-ogc-propertySeq"], 1);

    // Pagination + sortby=-population + numberMatched/numberReturned + next/prev links
    let (st, hdrs, page) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/items?sortby=-population&limit=2&offset=1",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        hdrs.get("content-crs").unwrap(),
        "<http://www.opengis.net/def/crs/OGC/1.3/CRS84>"
    );
    assert_eq!(page["numberMatched"], 4);
    assert_eq!(page["numberReturned"], 2);
    let feats = page["features"].as_array().unwrap();
    assert_eq!(feats[0]["properties"]["name"], "Beijing");
    assert_eq!(feats[1]["properties"]["name"], "Tokyo");
    let rels: Vec<&str> = page["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["rel"].as_str().unwrap())
        .collect();
    assert!(rels.contains(&"prev"));
    assert!(rels.contains(&"next"));

    // BBOX + datetime + properties projection
    let (st, _, sub) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/items?bbox=110,25,125,42&datetime=2025-01-01/2025-12-31&properties=name",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sub["numberReturned"], 2);
    assert!(sub["features"][0]["properties"]["country"].is_null());
    assert!(sub["features"][0]["properties"]["name"].is_string());

    // CQL2-Text filter
    let (st, _, cql_t) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/items?filter=country%3D%27CN%27%20AND%20population%20%3E%2020000000",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cql_t["numberReturned"], 2);

    // CQL2-JSON filter
    let cql_json =
        url::form_urlencoded::byte_serialize(br#"{"op":"=","args":[{"property":"country"},"JP"]}"#)
            .collect::<String>();
    let (st, _, cql_j) = get_json(
        &app,
        &format!(
            "/geoserver/ogc/features/v1/collections/topp:cities/items?filter={cql_json}&filter-lang=cql2-json"
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cql_j["numberReturned"], 1);
    assert_eq!(cql_j["features"][0]["properties"]["name"], "Tokyo");

    // CRS reprojection to EPSG:3857 + JSON-FG output (`place` + `coordRefSys` + `Content-Crs`)
    let (st, hdrs, jsonfg) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/items?f=jsonfg&crs=EPSG:3857&limit=1",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "application/vnd.ogc.fg+json");
    assert_eq!(
        hdrs.get("content-crs").unwrap(),
        "<http://www.opengis.net/def/crs/EPSG/0/3857>"
    );
    assert_eq!(
        jsonfg["coordRefSys"],
        "http://www.opengis.net/def/crs/EPSG/0/3857"
    );
    let place_coords = jsonfg["features"][0]["place"]["coordinates"]
        .as_array()
        .unwrap();
    assert!(place_coords[0].as_f64().unwrap() > 10_000_000.0); // Web Mercator metres!

    // CSV output
    let req = Request::builder()
        .uri("/geoserver/ogc/features/v1/collections/topp:cities/items?f=csv")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, csv_bytes) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdrs[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/csv"));
    let csv_str = String::from_utf8(csv_bytes).unwrap();
    assert!(csv_str.starts_with("id,geometry,"));
    assert!(csv_str.contains("POINT(116.4 39.9)"));
    assert!(csv_str.contains("Beijing"));

    // FlatGeobuf binary output + roundtrip decode check!
    let req = Request::builder()
        .uri("/geoserver/ogc/features/v1/collections/topp:cities/items?f=fgb")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, fgb_bytes) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "application/flatgeobuf");
    assert_eq!(
        &fgb_bytes[0..8],
        &[b'f', b'g', b'b', 3, b'f', b'g', b'b', 0]
    );
    use flatgeobuf::FallibleStreamingIterator as _;
    let mut reader = flatgeobuf::FgbReader::open(Cursor::new(&fgb_bytes))
        .unwrap()
        .select_all()
        .unwrap();
    assert_eq!(reader.features_count(), Some(4));
    assert!(reader.next().unwrap().is_some());

    // Single feature + ETag
    let (st, hdrs, single) = get_json(
        &app,
        "/geoserver/topp/ogc/features/v1/collections/cities/items/city-1",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdrs.get("etag").is_some());
    assert_eq!(single["id"], "city-1");
    assert_eq!(single["properties"]["name"], "Beijing");
}

// ===========================================================================
// 4. OGC API Features Part 4 Transactional CRUD (POST / PUT / PATCH / DELETE)
// ===========================================================================

#[tokio::test]
async fn features_part4_transactions_crud_and_mutation_events() {
    let state = build_test_state();
    let mut rx = state.catalog.events().subscribe();
    let app = ogcapi_router(state);

    // POST create
    let new_feat = json!({
        "type": "Feature",
        "id": "city-99",
        "geometry": { "type": "Point", "coordinates": [104.06, 30.67] },
        "properties": { "name": "Chengdu", "country": "CN", "population": 20_937_000 }
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/geoserver/ogc/features/v1/collections/topp:cities/items")
        .header(header::CONTENT_TYPE, "application/geo+json")
        .body(Body::from(new_feat.to_string()))
        .unwrap();
    let (st, hdrs, _) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(hdrs[header::LOCATION]
        .to_str()
        .unwrap()
        .ends_with("/items/city-99"));

    // EventBus received FeaturesMutated!
    let ev = rx.try_recv().unwrap();
    assert!(matches!(ev.event, CatalogEvent::FeaturesMutated { .. }));

    // PUT replace
    let replaced = json!({
        "type": "Feature",
        "geometry": { "type": "Point", "coordinates": [104.07, 30.66] },
        "properties": { "name": "Chengdu Metro", "country": "CN", "population": 21_200_000 }
    });
    let req = Request::builder()
        .method(Method::PUT)
        .uri("/geoserver/ogc/features/v1/collections/topp:cities/items/city-99")
        .header(header::CONTENT_TYPE, "application/geo+json")
        .body(Body::from(replaced.to_string()))
        .unwrap();
    let (st, _, _) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    // PATCH update
    let patch = json!({ "properties": { "population": 21_500_000 } });
    let req = Request::builder()
        .method(Method::PATCH)
        .uri("/geoserver/ogc/features/v1/collections/topp:cities/items/city-99")
        .header(header::CONTENT_TYPE, "application/merge-patch+json")
        .body(Body::from(patch.to_string()))
        .unwrap();
    let (st, _, _) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    let (st, _, fetched) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/items/city-99",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fetched["properties"]["name"], "Chengdu Metro");
    assert_eq!(fetched["properties"]["population"], 21_500_000);

    // DELETE
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/geoserver/ogc/features/v1/collections/topp:cities/items/city-99")
        .body(Body::empty())
        .unwrap();
    let (st, _, _) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    let (st, _, _) = get_json(
        &app,
        "/geoserver/ogc/features/v1/collections/topp:cities/items/city-99",
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

// ===========================================================================
// 5. OGC API Tiles: TileMatrixSets, Dataset Tiles, Collection MVT & PNG, ETag/304
// ===========================================================================

#[tokio::test]
async fn tiles_tms_tilesets_mvt_png_and_etag_304() {
    let state = build_test_state();
    let app = ogcapi_router(state);

    let (st, _, tms_list) = get_json(&app, "/geoserver/ogc/tiles/v1/tileMatrixSets").await;
    assert_eq!(st, StatusCode::OK);
    let tms_ids: Vec<&str> = tms_list["tileMatrixSets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert!(tms_ids.contains(&"WebMercatorQuad"));
    assert!(tms_ids.contains(&"WorldCRS84Quad"));
    assert!(tms_ids.contains(&"CGCS2000Quad"));

    let (st, _, wmq) = get_json(
        &app,
        "/geoserver/ogc/tiles/v1/tileMatrixSets/WebMercatorQuad",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(wmq["id"], "WebMercatorQuad");
    assert!(!wmq["tileMatrices"].as_array().unwrap().is_empty());

    let (st, _, ds_tiles) = get_json(&app, "/geoserver/ogc/tiles/v1/tiles").await;
    assert_eq!(st, StatusCode::OK);
    assert!(!ds_tiles["tilesets"].as_array().unwrap().is_empty());

    let (st, _, col_ts) = get_json(
        &app,
        "/geoserver/ogc/tiles/v1/collections/topp:cities/tiles/WebMercatorQuad",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(col_ts["dataType"], "vector");

    // Fetch MVT tile + ETag + 304 Not Modified
    let req = Request::builder()
        .uri("/geoserver/ogc/tiles/v1/collections/topp:cities/tiles/WebMercatorQuad/0/0/0?f=mvt")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, mvt_bytes) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        hdrs[header::CONTENT_TYPE],
        "application/vnd.mapbox-vector-tile"
    );
    assert!(!mvt_bytes.is_empty());
    let etag = hdrs[header::ETAG].to_str().unwrap().to_owned();

    let req304 = Request::builder()
        .uri("/geoserver/ogc/tiles/v1/collections/topp:cities/tiles/WebMercatorQuad/0/0/0?f=mvt")
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty())
        .unwrap();
    let (st304, _, _) = send_req(&app, req304).await;
    assert_eq!(st304, StatusCode::NOT_MODIFIED);

    // Fetch PNG rasterized tile for vector layer
    let req_png = Request::builder()
        .uri("/geoserver/ogc/tiles/v1/collections/topp:cities/tiles/WebMercatorQuad/0/0/0?f=png")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, png_bytes) = send_req(&app, req_png).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "image/png");
    assert_eq!(&png_bytes[0..4], b"\x89PNG");

    // Out-of-bounds tile returns 400 RFC 7807
    let (st, _, prob) = get_json(
        &app,
        "/geoserver/ogc/tiles/v1/collections/topp:cities/tiles/WebMercatorQuad/0/5/5",
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(prob["status"], 400);
}

// ===========================================================================
// 6. OGC API Maps: Dataset Map, Collection Map (PNG/JPEG/SVG), Legend, Map Tiles
// ===========================================================================

#[tokio::test]
async fn maps_render_formats_legend_and_tiles() {
    let state = build_test_state();
    let app = ogcapi_router(state);

    // Dataset map PNG
    let req = Request::builder()
        .uri("/geoserver/ogc/maps/v1/map?bbox=110,25,145,45&width=128&height=96&bgcolor=112233&transparent=false&f=png")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, png_bytes) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "image/png");
    let decoded = image::load_from_memory(&png_bytes).unwrap();
    assert_eq!(decoded.width(), 128);
    assert_eq!(decoded.height(), 96);

    // Collection map JPEG + EPSG:3857
    let req = Request::builder()
        .uri("/geoserver/ogc/maps/v1/collections/topp:cities/map?width=64&height=64&crs=EPSG:3857&f=jpeg")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, jpg_bytes) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(
        hdrs.get("content-crs").unwrap(),
        "<http://www.opengis.net/def/crs/EPSG/0/3857>"
    );
    assert_eq!(&jpg_bytes[0..2], &[0xFF, 0xD8]);

    // Collection map SVG
    let req = Request::builder()
        .uri("/geoserver/ogc/maps/v1/collections/topp:cities/map?width=100&height=100&f=svg")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, svg_bytes) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "image/svg+xml");
    assert!(String::from_utf8(svg_bytes).unwrap().contains("<svg"));

    // Legend PNG, SVG, JSON
    let req = Request::builder()
        .uri("/geoserver/ogc/maps/v1/collections/topp:cities/map/legend?f=png")
        .body(Body::empty())
        .unwrap();
    let (st, _, legend_png) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(&legend_png[0..4], b"\x89PNG");

    let (st, _, legend_json) = get_json(
        &app,
        "/geoserver/ogc/maps/v1/collections/topp:cities/map/legend?f=json",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(legend_json["Legend"][0]["rules"][0]["name"], "major_cities");

    // Map tile under Maps API
    let req = Request::builder()
        .uri("/geoserver/ogc/maps/v1/collections/topp:cities/map/tiles/WebMercatorQuad/0/0/0")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, tile_png) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "image/png");
    assert_eq!(&tile_png[0..4], b"\x89PNG");
}

// ===========================================================================
// 7. OGC API Styles: Encoding Negotiation (MapLibre / SLD 1.0 / SE 1.1), Metadata, CRUD
// ===========================================================================

#[tokio::test]
async fn styles_negotiation_metadata_crud_and_collection_styles() {
    let state = build_test_state();
    let app = ogcapi_router(state);

    let (st, _, list) = get_json(&app, "/geoserver/ogc/styles/v1/styles").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["styles"][0]["id"], "cities_style");

    let (st, _, col_styles) = get_json(
        &app,
        "/geoserver/ogc/styles/v1/collections/topp:cities/styles",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(col_styles["default"], "cities_style");

    // Negotiate MapLibre JSON, SLD 1.0, SE 1.1
    let (st, hdrs, mb) = get_json(
        &app,
        "/geoserver/ogc/styles/v1/styles/cities_style?f=mbstyle",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        hdrs[header::CONTENT_TYPE],
        "application/vnd.mapbox.style+json"
    );
    assert_eq!(mb["version"], 8);

    let req_sld10 = Request::builder()
        .uri("/geoserver/ogc/styles/v1/styles/cities_style")
        .header(header::ACCEPT, "application/vnd.ogc.sld+xml;version=1.0")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, sld10) = send_req(&app, req_sld10).await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdrs[header::CONTENT_TYPE].to_str().unwrap().contains("1.0"));
    assert!(String::from_utf8(sld10)
        .unwrap()
        .contains("version=\"1.0.0\""));

    let req_sld11 = Request::builder()
        .uri("/geoserver/ogc/styles/v1/styles/cities_style?f=sld11")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, sld11) = send_req(&app, req_sld11).await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdrs[header::CONTENT_TYPE].to_str().unwrap().contains("1.1"));
    assert!(String::from_utf8(sld11)
        .unwrap()
        .contains("version=\"1.1.0\""));

    // Metadata GET & PUT
    let (st, _, meta) = get_json(
        &app,
        "/geoserver/ogc/styles/v1/styles/cities_style/metadata",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(meta["stylesheets"].as_array().unwrap().len(), 3);

    // POST create -> PUT replace -> DELETE
    let new_style = json!({ "version": 8, "name": "parks_green", "sources": {}, "layers": [] });
    let req = Request::builder()
        .method(Method::POST)
        .uri("/geoserver/ogc/styles/v1/styles?name=parks_green")
        .header(header::CONTENT_TYPE, "application/vnd.mapbox.style+json")
        .body(Body::from(new_style.to_string()))
        .unwrap();
    let (st, hdrs, _) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(hdrs[header::LOCATION]
        .to_str()
        .unwrap()
        .ends_with("/styles/parks_green"));

    let req_put = Request::builder()
        .method(Method::PUT)
        .uri("/geoserver/ogc/styles/v1/styles/parks_green")
        .header(header::CONTENT_TYPE, "application/vnd.mapbox.style+json")
        .body(Body::from(
            json!({ "version": 8, "name": "parks_green", "sources": {}, "layers": [] }).to_string(),
        ))
        .unwrap();
    let (st, _, _) = send_req(&app, req_put).await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    let req_del = Request::builder()
        .method(Method::DELETE)
        .uri("/geoserver/ogc/styles/v1/styles/parks_green")
        .body(Body::empty())
        .unwrap();
    let (st, _, _) = send_req(&app, req_del).await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    let (st, _, _) = get_json(&app, "/geoserver/ogc/styles/v1/styles/parks_green").await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

// ===========================================================================
// 8. OGC API Coverages: DomainSet, RangeType, Subsetting, GeoTIFF/COG Decode
// ===========================================================================

#[tokio::test]
async fn coverages_domainset_rangetype_and_geotiff_output() {
    let state = build_test_state();
    let app = ogcapi_router(state);

    let (st, _, ds) = get_json(
        &app,
        "/geoserver/ogc/coverages/v1/collections/topp:dem/coverage/domainset",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ds["type"], "DomainSet");
    assert_eq!(ds["generalGrid"]["gridLimits"]["axis"][0]["upperBound"], 7);

    let (st, _, rt) = get_json(
        &app,
        "/geoserver/ogc/coverages/v1/collections/topp:dem/rangetype",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rt["type"], "DataRecord");
    assert_eq!(rt["field"][0]["name"], "elevation");

    // GeoTIFF / COG download with subsetting, scaling, and band selection
    let req = Request::builder()
        .uri("/geoserver/ogc/coverages/v1/collections/topp:dem/coverage?subset=x(0:4),y(0:4)&scale-size=x(4),y(4)&properties=elevation&f=geotiff")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, tif_bytes) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdrs[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .contains("image/tiff"));

    // Decode GeoTIFF with `tiff::decoder::Decoder` and verify GeoKeys!
    let mut dec = tiff::decoder::Decoder::new(Cursor::new(&tif_bytes)).unwrap();
    assert_eq!(dec.dimensions().unwrap(), (4, 4));
    assert!(dec.get_tag(tiff::tags::Tag::ModelPixelScaleTag).is_ok());
    assert!(dec.get_tag(tiff::tags::Tag::ModelTiepointTag).is_ok());
    assert!(dec.get_tag(tiff::tags::Tag::GeoKeyDirectoryTag).is_ok());

    // CoverageJSON output
    let (st, hdrs, covjson) = get_json(
        &app,
        "/geoserver/ogc/coverages/v1/collections/topp:dem/coverage?scale-factor=2&f=covjson",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "application/prs.coverage+json");
    assert_eq!(covjson["type"], "Coverage");
    assert_eq!(covjson["ranges"]["elevation"]["shape"], json!([4, 4]));

    // PNG preview output
    let req_png = Request::builder()
        .uri("/geoserver/ogc/coverages/v1/collections/topp:dem/coverage?f=png")
        .body(Body::empty())
        .unwrap();
    let (st, hdrs, png_bytes) = send_req(&app, req_png).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdrs[header::CONTENT_TYPE], "image/png");
    assert_eq!(&png_bytes[0..4], b"\x89PNG");
}

// ===========================================================================
// 9. OGC API Processes: ALL 12 Built-ins + Collection Refs + Async Jobs + Dismiss + Limits
// ===========================================================================

async fn exec_sync(app: &axum::Router, proc_id: &str, inputs: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!(
            "/geoserver/ogc/processes/v1/processes/{proc_id}/execution"
        ))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "inputs": inputs }).to_string()))
        .unwrap();
    let (st, _, bytes) = send_req(app, req).await;
    let val: Value = serde_json::from_slice(&bytes).unwrap();
    (st, val)
}

#[tokio::test]
async fn processes_all_12_builtins_and_collection_references() {
    let state = build_test_state();
    let app = ogcapi_router(state);

    // List processes — verify all 12 built-ins are registered
    let (st, _, list) = get_json(&app, "/geoserver/ogc/processes/v1/processes").await;
    assert_eq!(st, StatusCode::OK);
    let ids: Vec<&str> = list["processes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    for expected in [
        "buffer",
        "clip",
        "overlay",
        "simplify",
        "reproject",
        "feature-stats",
        "raster-clip",
        "raster-reclassify",
        "zonal-stats",
        "contours",
        "slope-aspect",
        "export-bundle",
    ] {
        assert!(
            ids.contains(&expected),
            "missing built-in process: {expected}"
        );
    }

    // 1. buffer (using catalog collection reference!)
    let (st, res) = exec_sync(
        &app,
        "buffer",
        json!({
            "features": { "collection": "topp:cities" },
            "distance": 0.5
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["features"].as_array().unwrap().len(), 4);
    assert_eq!(res["features"][0]["geometry"]["type"], "MultiPolygon");

    // 2. clip
    let square_a = Polygon::new(
        LineString::new(vec![
            coord! { x: 0.0, y: 0.0 },
            coord! { x: 10.0, y: 0.0 },
            coord! { x: 10.0, y: 10.0 },
            coord! { x: 0.0, y: 10.0 },
            coord! { x: 0.0, y: 0.0 },
        ]),
        vec![],
    );
    let square_b = Polygon::new(
        LineString::new(vec![
            coord! { x: 5.0, y: 5.0 },
            coord! { x: 15.0, y: 5.0 },
            coord! { x: 15.0, y: 15.0 },
            coord! { x: 5.0, y: 15.0 },
            coord! { x: 5.0, y: 5.0 },
        ]),
        vec![],
    );
    let gj_a = serde_json::to_value(geojson::Geometry::from(&Geometry::Polygon(square_a))).unwrap();
    let gj_b = serde_json::to_value(geojson::Geometry::from(&Geometry::Polygon(square_b))).unwrap();

    let (st, res) = exec_sync(
        &app,
        "clip",
        json!({ "features": gj_a, "clip": [0.0, 0.0, 4.0, 4.0] }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["features"].as_array().unwrap().len(), 1);

    // 3. overlay (intersection = 25, union = 175, difference = 75)
    for (op, expected_area) in [
        ("intersection", 25.0),
        ("union", 175.0),
        ("difference", 75.0),
    ] {
        let (st, res) = exec_sync(
            &app,
            "overlay",
            json!({ "a": gj_a, "b": gj_b, "operation": op }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let area = res["features"][0]["properties"]["area"].as_f64().unwrap();
        assert!(
            (area - expected_area).abs() < 1e-3,
            "overlay {op} expected area {expected_area}, got {area}"
        );
    }

    // 4. simplify
    let jagged = json!({
        "type": "LineString",
        "coordinates": [[0.0, 0.0], [1.0, 0.05], [2.0, 0.0], [3.0, -0.05], [4.0, 0.0]]
    });
    let (st, res) = exec_sync(
        &app,
        "simplify",
        json!({ "features": jagged, "tolerance": 0.2, "preserve_topology": false }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let simplified_coords = res["features"][0]["geometry"]["coordinates"]
        .as_array()
        .unwrap();
    assert_eq!(simplified_coords.len(), 2);

    // 5. reproject
    let (st, res) = exec_sync(
        &app,
        "reproject",
        json!({
            "features": { "type": "Point", "coordinates": [116.4, 39.9] },
            "source_crs": "OGC:CRS84",
            "target_crs": "EPSG:3857"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["crs"], "EPSG:3857");
    let x = res["features"][0]["geometry"]["coordinates"][0]
        .as_f64()
        .unwrap();
    assert!((x - 12_957_589.0).abs() < 500.0);

    // 6. feature-stats (on catalog collection `topp:cities`!)
    let (st, res) = exec_sync(
        &app,
        "feature-stats",
        json!({ "features": { "collection": "topp:cities" } }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["featureCount"], 4);
    assert_eq!(res["fields"]["population"]["min"], 13_650_000.0);
    assert_eq!(res["fields"]["population"]["max"], 24_870_000.0);

    // 7. raster-clip (referencing catalog raster `topp:dem`!)
    let (st, res) = exec_sync(
        &app,
        "raster-clip",
        json!({ "raster": { "collection": "topp:dem" }, "bbox": [0.0, 4.0, 4.0, 8.0] }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["width"], 4);
    assert_eq!(res["height"], 4);

    // 8. raster-reclassify
    let (st, res) = exec_sync(
        &app,
        "raster-reclassify",
        json!({
            "raster": {
                "width": 2, "height": 2, "bounds": [0, 0, 2, 2], "crs": "EPSG:4326",
                "values": [5.0, 15.0, 25.0, null]
            },
            "rules": [
                { "min": 0, "max": 10, "value": 1 },
                { "min": 10.01, "max": 20, "value": 2 },
                { "min": 20.01, "max": 100, "value": 3 }
            ]
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["values"], json!([1.0, 2.0, 3.0, null]));

    // 9. zonal-stats (catalog `topp:dem` + inline zone polygon)
    let (st, res) = exec_sync(
        &app,
        "zonal-stats",
        json!({
            "raster": { "collection": "topp:dem" },
            "zones": {
                "type": "Feature",
                "id": "z1",
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[0.0, 4.0], [4.0, 4.0], [4.0, 8.0], [0.0, 8.0], [0.0, 4.0]]]
                },
                "properties": {}
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["zoneCount"], 1);
    assert_eq!(res["zones"][0]["stats"]["count"], 16);
    assert_eq!(res["zones"][0]["stats"]["min"], 100.0);

    // 10. contours (Marching Squares on `topp:dem`!)
    let (st, res) = exec_sync(
        &app,
        "contours",
        json!({ "raster": { "collection": "topp:dem" }, "interval": 25.0 }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!res["features"].as_array().unwrap().is_empty());
    assert_eq!(res["features"][0]["geometry"]["type"], "LineString");

    // 11. slope-aspect (Horn 3x3 on `topp:dem`!)
    let (st, res) = exec_sync(
        &app,
        "slope-aspect",
        json!({ "dem": { "collection": "topp:dem" }, "slope_units": "degrees" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let center_slope = res["slope"]["values"][3 * 8 + 3].as_f64().unwrap();
    assert!(center_slope > 45.0 && center_slope < 90.0);

    // 12. export-bundle (ZIP archive containing GeoJSON + CSV + manifest!)
    let (st, res) = exec_sync(
        &app,
        "export-bundle",
        json!({
            "features": { "collection": "topp:cities" },
            "name": "east_asia_cities"
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(res["mediaType"], "application/zip");
    assert_eq!(res["featureCount"], 4);
    use base64::Engine as _;
    let zip_bytes = base64::engine::general_purpose::STANDARD
        .decode(res["dataBase64"].as_str().unwrap())
        .unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
    assert!(archive.by_name("east_asia_cities.geojson").is_ok());
    assert!(archive.by_name("east_asia_cities.csv").is_ok());
    assert!(archive.by_name("manifest.json").is_ok());
}

#[derive(Debug)]
struct SlowCancelableProcess;

#[async_trait]
impl OgcProcess for SlowCancelableProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "slow-wait".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Slow Cancellable Process".to_owned(),
            description: Some("Waits until cancelled for async dismiss tests".to_owned()),
            inputs_schema: json!({}),
            outputs_schema: json!({}),
            supports_async: true,
        }
    }
    async fn execute(&self, ctx: &RequestContext, _inputs: Value) -> GsResult<Value> {
        ctx.cancel_token.cancelled().await;
        Err(GsError::Cancelled)
    }
}

#[tokio::test]
async fn processes_async_lifecycle_dismiss_and_resource_limits() {
    let limits = ProcessLimits {
        max_input_bytes: 2048,
        ..Default::default()
    };
    let state = build_test_state_with_limits(limits);
    state.processes.register(Arc::new(SlowCancelableProcess));
    let app = ogcapi_router(state);

    // 1. Async execution (`Prefer: respond-async`) -> 201 + poll -> results
    let req = Request::builder()
        .method(Method::POST)
        .uri("/geoserver/ogc/processes/v1/processes/feature-stats/execution")
        .header(header::CONTENT_TYPE, "application/json")
        .header("prefer", "respond-async")
        .body(Body::from(
            json!({ "inputs": { "features": { "collection": "topp:cities" } } }).to_string(),
        ))
        .unwrap();
    let (st, hdrs, body) = send_req(&app, req).await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(hdrs.get(header::LOCATION).is_some());
    let status_doc: Value = serde_json::from_slice(&body).unwrap();
    let job_id = status_doc["jobID"].as_str().unwrap().to_owned();

    // Poll until successful
    let mut finished = false;
    for _ in 0..50 {
        let (st, _, sdoc) =
            get_json(&app, &format!("/geoserver/ogc/processes/v1/jobs/{job_id}")).await;
        assert_eq!(st, StatusCode::OK);
        if sdoc["status"] == "successful" {
            finished = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(finished, "async job did not reach successful status");

    let (st, _, results) = get_json(
        &app,
        &format!("/geoserver/ogc/processes/v1/jobs/{job_id}/results"),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(results["featureCount"], 4);

    let (st, _, jobs_list) = get_json(&app, "/geoserver/ogc/processes/v1/jobs").await;
    assert_eq!(st, StatusCode::OK);
    assert!(!jobs_list["jobs"].as_array().unwrap().is_empty());

    // 2. Dismiss (`DELETE /jobs/{jobId}`) on long-running custom plugin process
    let req_slow = Request::builder()
        .method(Method::POST)
        .uri("/geoserver/ogc/processes/v1/processes/slow-wait/execution?mode=async")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"inputs":{}}"#))
        .unwrap();
    let (st, _, slow_body) = send_req(&app, req_slow).await;
    assert_eq!(st, StatusCode::CREATED);
    let slow_id = serde_json::from_slice::<Value>(&slow_body).unwrap()["jobID"]
        .as_str()
        .unwrap()
        .to_owned();

    let req_del = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/geoserver/ogc/processes/v1/jobs/{slow_id}"))
        .body(Body::empty())
        .unwrap();
    let (st, _, del_body) = send_req(&app, req_del).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&del_body).unwrap()["status"],
        "dismissed"
    );

    // 3. Payload size resource limit -> 413 Payload Too Large RFC 7807
    let huge_payload = "x".repeat(4096);
    let req_huge = Request::builder()
        .method(Method::POST)
        .uri("/geoserver/ogc/processes/v1/processes/buffer/execution")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(huge_payload))
        .unwrap();
    let (st, hdrs, prob_bytes) = send_req(&app, req_huge).await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(hdrs[header::CONTENT_TYPE], "application/problem+json");
    let prob: Value = serde_json::from_slice(&prob_bytes).unwrap();
    assert_eq!(prob["status"], 413);
}
