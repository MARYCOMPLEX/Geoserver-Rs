//! Two-tier tile cache engine with Singleflight metatile coalescing (`TILE-06`, `TILE-08`),
//! pre-tiled source passthrough (`TILE-17`), ACL partitioning/bypass (`TILE-18`),
//! automatic `CatalogEvent` spatial invalidation (`TILE-11`), and cluster L1 sync (`TILE-19`).

use crate::config::{
    compute_params_hash, resolve_acl_cache_policy, AclCacheConfig, AclCacheResolution,
    ParameterEvalResult, TileCacheKey, TileLayerConfig,
};
use crate::gridset::{crs_equivalent, GridSet, GridSetRegistry, MetaTileSpec, TileRange};
use crate::http_cache::{
    compute_etag, evaluate_conditional, CacheControlPolicy, ConditionalHeaders, ConditionalOutcome,
    TileHttpHeaders,
};
use crate::jobs::{
    spawn_seed_task, spawn_truncate_task, CheckpointStore, InMemoryCheckpointStore, TileJobRequest,
};
use crate::metatile::slice_metatile;
use crate::quota::{DiskQuotaConfig, DiskQuotaTracker, TileCacheMetrics, TileCacheStatsSnapshot};
use crate::storage::{ObjectStoreTileBackend, StoredTile, TileBlobStore, TilePathLayout};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Duration, Utc};
use dashmap::DashMap;
use gs_catalog::CatalogEngine;
use gs_crs::{CrsRef, CrsRegistry};
use gs_kernel::{
    BBox2D, BackgroundTaskRegistry, CancellationToken, CatalogEvent, ChangeOp, ErrorCode, EventBus,
    EventEnvelope, GsError, GsResult, LayerId, RequestContext, StyleId, TaskId,
};
use gs_render::{MapRenderer, RenderFormat, RenderLayerSpec, RenderRequest, RenderedOutput};
use gs_security::AclDecision;
use gs_store_api::{DimensionSlice, TileCoord, TileSource};
use gs_style::{StyleCompiler, StyleIR, UnifiedStyleCompiler};
use moka::future::Cache;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Debug;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::{debug, warn};

/// Cached tile response with cache hit telemetry and ETag (`TILE-13`).
#[derive(Debug, Clone)]
pub struct TileFetchResult {
    pub bytes: Bytes,
    pub content_type: String,
    pub etag: String,
    pub cache_tier: TileCacheTier,
}

/// Cache tier that satisfied a tile lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileCacheTier {
    L1Memory,
    L2Storage,
    RenderedMiss,
    PreTiledSource,
}

/// Core tile cache & seeding contract.
#[async_trait]
pub trait TileCacheEngine: Send + Sync + 'static {
    async fn get_or_render_tile(
        &self,
        ctx: &RequestContext,
        key: &TileCacheKey,
    ) -> GsResult<TileFetchResult>;

    async fn invalidate_bbox(&self, layer_id: LayerId, bbox: Option<BBox2D>) -> GsResult<u64>;

    async fn start_seed(&self, ctx: &RequestContext, req: TileJobRequest) -> GsResult<TaskId>;

    async fn start_truncate(&self, ctx: &RequestContext, req: TileJobRequest) -> GsResult<TaskId>;
}

/// Extended tile response carrying full HTTP caching headers, empty flag, and 304 evaluation (`TILE-13`).
#[derive(Debug, Clone)]
pub struct TileResponse {
    pub result: TileFetchResult,
    pub headers: TileHttpHeaders,
    pub is_empty: bool,
    pub bypassed_cache: bool,
    pub conditional_outcome: ConditionalOutcome,
}

/// Rich tile lookup specification supporting parameter filters, ACL decisions, and conditional GETs.
#[derive(Debug, Clone)]
pub struct TileLookupRequest {
    pub layer_id: LayerId,
    pub style_name: String,
    pub gridset_name: String,
    pub coord: TileCoord,
    pub format: RenderFormat,
    /// Raw WMS/WMTS/OGC API request parameters (`STYLES`, `TIME`, `ELEVATION`, `CQL_FILTER`, `ENV`, `DIM_*`).
    pub params: BTreeMap<String, String>,
    /// Optional evaluated ACL decision for `TILE-18` cache partitioning / bypass.
    pub acl_decision: Option<AclDecision>,
    /// Optional client HTTP conditional headers (`If-None-Match` / `If-Modified-Since`).
    pub conditional: ConditionalHeaders,
}

impl TileLookupRequest {
    /// Construct a basic tile lookup request with empty parameters and no ACL restrictions.
    #[must_use]
    pub fn new(
        layer_id: LayerId,
        style_name: impl Into<String>,
        gridset_name: impl Into<String>,
        coord: TileCoord,
        format: RenderFormat,
    ) -> Self {
        Self {
            layer_id,
            style_name: style_name.into(),
            gridset_name: gridset_name.into(),
            coord,
            format,
            params: BTreeMap::new(),
            acl_decision: None,
            conditional: ConditionalHeaders::default(),
        }
    }
}

/// Metatile rendering request passed from [`DefaultTileCacheEngine`] to a [`TileRenderDelegate`].
#[derive(Debug, Clone)]
pub struct MetaTileRenderRequest {
    pub layer_id: LayerId,
    pub style_name: String,
    pub gridset_name: String,
    pub crs: CrsRef,
    pub spec: MetaTileSpec,
    pub format: RenderFormat,
    pub params_hash: String,
    pub params: BTreeMap<String, String>,
    pub acl_decision: Option<AclDecision>,
}

/// Rendering backend delegate invoked on tile cache misses (or ACL cache bypasses).
#[async_trait]
pub trait TileRenderDelegate: Send + Sync + Debug + 'static {
    async fn render_metatile(
        &self,
        ctx: &RequestContext,
        req: &MetaTileRenderRequest,
    ) -> GsResult<RenderedOutput>;
}

/// Default [`TileRenderDelegate`] bridging `gs_render::MapRenderer` and `gs_catalog::CatalogEngine`.
pub struct MapRendererTileDelegate {
    renderer: Arc<dyn MapRenderer>,
    catalog: Arc<CatalogEngine>,
    style_compiler: Option<Arc<dyn StyleCompiler>>,
}

impl Debug for MapRendererTileDelegate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapRendererTileDelegate")
            .field("catalog", &self.catalog)
            .field("has_style_compiler", &self.style_compiler.is_some())
            .finish()
    }
}

impl MapRendererTileDelegate {
    /// Construct a renderer delegate backed by [`MapRenderer`] and [`CatalogEngine`].
    #[must_use]
    pub fn new(renderer: Arc<dyn MapRenderer>, catalog: Arc<CatalogEngine>) -> Self {
        Self {
            renderer,
            catalog,
            style_compiler: None,
        }
    }

    /// Attach a [`StyleCompiler`] used for on-the-fly compilation when `StyleInfo.compiled_ir` is `None`.
    #[must_use]
    pub fn with_style_compiler(mut self, compiler: Arc<dyn StyleCompiler>) -> Self {
        self.style_compiler = Some(compiler);
        self
    }

    fn style_to_ir(&self, style: &gs_catalog::StyleInfo) -> StyleIR {
        if let Some(ref ir) = style.compiled_ir {
            return ir.clone();
        }
        if !style.raw_content.trim().is_empty() {
            if let Some(ref compiler) = self.style_compiler {
                if let Ok((ir, _)) = compiler.parse(style.format, &style.raw_content) {
                    return ir;
                }
            } else if let Ok((ir, _)) =
                UnifiedStyleCompiler::new().parse(style.format, &style.raw_content)
            {
                return ir;
            }
        }
        empty_style(&style.name)
    }

    fn resolve_style(&self, layer_id: LayerId, style_name: &str) -> GsResult<StyleIR> {
        let snap = self.catalog.snapshot();
        let layer = snap
            .layers_by_id
            .get(&layer_id)
            .ok_or_else(|| GsError::not_found("layer", layer_id.to_string()))?;

        // Match explicit style name among bound styles or fall back to default_style_id.
        let mut candidate_ids = Vec::new();
        if let Some(def_id) = layer.default_style_id {
            candidate_ids.push(def_id);
        }
        candidate_ids.extend_from_slice(&layer.alternate_style_ids);

        if style_name != "default" && !style_name.is_empty() {
            for sid in &candidate_ids {
                if let Some(style) = snap.styles_by_id.get(sid) {
                    if style.name == style_name {
                        return Ok(self.style_to_ir(style));
                    }
                }
            }
        }

        if let Some(def_id) = layer.default_style_id {
            if let Some(style) = snap.styles_by_id.get(&def_id) {
                return Ok(self.style_to_ir(style));
            }
        }

        Ok(empty_style(style_name))
    }
}

fn empty_style(name: &str) -> StyleIR {
    StyleIR {
        name: name.to_owned(),
        title: Some(name.to_owned()),
        abstract_text: None,
        feature_type_styles: vec![gs_style::FeatureTypeStyleIr {
            name: Some("default".to_owned()),
            rules: vec![gs_style::StyleRule {
                name: "default".to_owned(),
                title: Some("Default".to_owned()),
                filter: None,
                else_filter: false,
                scale_range: gs_style::ScaleRange::default(),
                symbolizers: vec![
                    gs_style::Symbolizer::Polygon {
                        fill_color: Some(gs_style::RgbaColor {
                            r: 0.25,
                            g: 0.52,
                            b: 0.85,
                            a: 0.6,
                        }),
                        fill_opacity: 0.6,
                        stroke_color: Some(gs_style::RgbaColor {
                            r: 0.1,
                            g: 0.2,
                            b: 0.4,
                            a: 1.0,
                        }),
                        stroke_width: 1.5,
                        dash_array: Vec::new(),
                    },
                    gs_style::Symbolizer::Line {
                        stroke_color: gs_style::RgbaColor {
                            r: 0.12,
                            g: 0.35,
                            b: 0.72,
                            a: 1.0,
                        },
                        stroke_width: 2.0,
                        stroke_opacity: 1.0,
                        dash_array: Vec::new(),
                        line_cap: "round".to_owned(),
                        line_join: "round".to_owned(),
                        offset: 0.0,
                    },
                    gs_style::Symbolizer::Point {
                        mark_shape: "circle".to_owned(),
                        size: 10.0,
                        fill_color: Some(gs_style::RgbaColor {
                            r: 0.85,
                            g: 0.22,
                            b: 0.22,
                            a: 1.0,
                        }),
                        stroke_color: Some(gs_style::RgbaColor {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 1.0,
                        }),
                        stroke_width: 1.5,
                        rotation_deg: 0.0,
                        icon_href: None,
                    },
                    gs_style::Symbolizer::Raster {
                        opacity: 1.0,
                        band_indices: Vec::new(),
                        colormap: Vec::new(),
                        colormap_mode: "ramp".to_owned(),
                        hillshade_azimuth: None,
                        hillshade_altitude: None,
                    },
                ],
            }],
            render_transform: None,
        }],
        metadata: BTreeMap::new(),
    }
}

#[async_trait]
impl TileRenderDelegate for MapRendererTileDelegate {
    async fn render_metatile(
        &self,
        ctx: &RequestContext,
        req: &MetaTileRenderRequest,
    ) -> GsResult<RenderedOutput> {
        let style = self.resolve_style(req.layer_id, &req.style_name)?;
        let filter = req.acl_decision.as_ref().and_then(|d| d.row_filter.clone());
        let layer_spec = RenderLayerSpec {
            layer_id: req.layer_id,
            style,
            filter,
            dimensions: DimensionSlice::default(),
        };

        if req.format == RenderFormat::Mvt {
            let bytes = self
                .renderer
                .render_mvt(
                    ctx,
                    &[layer_spec],
                    req.spec.origin,
                    req.spec.core_bbox,
                    &req.crs,
                )
                .await?;
            let is_empty = bytes.is_empty();
            return Ok(RenderedOutput {
                content_type: RenderFormat::Mvt.mime_type().to_owned(),
                bytes,
                width: req.spec.render_width,
                height: req.spec.render_height,
                is_empty,
                query_ms: 0,
                render_ms: 0,
                encode_ms: 0,
            });
        }

        let render_req = RenderRequest {
            layers: vec![layer_spec],
            bbox: req.spec.render_bbox,
            crs: req.crs.clone(),
            width: req.spec.render_width,
            height: req.spec.render_height,
            dpi: 90.714_285_714_285_71,
            transparent: true,
            bg_color: [0, 0, 0, 0],
            antialias: true,
            format: req.format,
            buffer_px: req.spec.gutter_px,
            angle_deg: 0.0,
            format_options: req.params.clone(),
        };
        self.renderer.render_map(ctx, &render_req).await
    }
}

/// Top-level configuration for [`DefaultTileCacheEngine`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileCacheEngineConfig {
    /// Maximum memory capacity of L1 `moka` cache in bytes (default 128 MiB).
    pub l1_max_bytes: u64,
    /// Optional default L1 idle expiry in seconds.
    pub l1_idle_ttl_secs: Option<u64>,
    /// Default HTTP `Cache-Control: max-age` when a layer does not specify `ttl_seconds`.
    pub default_http_max_age_secs: u64,
    /// Disk quota & eviction configuration for L2 storage (`TILE-12`).
    pub disk_quota: DiskQuotaConfig,
    /// ACL cache partitioning / bypass policy (`TILE-18`).
    pub acl_cache: AclCacheConfig,
}

impl Default for TileCacheEngineConfig {
    fn default() -> Self {
        Self {
            l1_max_bytes: 128 * 1024 * 1024,
            l1_idle_ttl_secs: Some(600),
            default_http_max_age_secs: 3600,
            disk_quota: DiskQuotaConfig::default(),
            acl_cache: AclCacheConfig::default(),
        }
    }
}

/// Cached tile stored inside L1 `moka::future::Cache`.
#[derive(Debug, Clone)]
pub struct CachedTileEntry {
    pub bytes: Bytes,
    pub content_type: String,
    pub etag: String,
    pub last_modified: DateTime<Utc>,
    pub is_empty: bool,
    pub expires_at: Option<DateTime<Utc>>,
}

impl CachedTileEntry {
    #[must_use]
    fn is_expired(&self) -> bool {
        self.expires_at.is_some_and(|exp| Utc::now() > exp)
    }

    #[must_use]
    fn to_fetch_result(&self, tier: TileCacheTier) -> TileFetchResult {
        TileFetchResult {
            bytes: self.bytes.clone(),
            content_type: self.content_type.clone(),
            etag: self.etag.clone(),
            cache_tier: tier,
        }
    }
}

/// Singleflight coalescing key aligned to the metatile origin (`TILE-08`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MetaTileKey {
    layer_id: LayerId,
    style_name: String,
    gridset_name: String,
    z: u8,
    origin_x: u32,
    origin_y: u32,
    format: RenderFormat,
    params_hash: String,
}

#[derive(Debug, Clone)]
struct SharedFlightError {
    code: ErrorCode,
    message: String,
}

impl SharedFlightError {
    fn from_gs_error(err: &GsError) -> Self {
        Self {
            code: err.code(),
            message: err.to_string(),
        }
    }

    fn cancelled() -> Self {
        Self {
            code: ErrorCode::Cancelled,
            message: "metatile render flight cancelled or aborted".to_owned(),
        }
    }

    fn to_gs_error(&self) -> GsError {
        match self.code {
            ErrorCode::Cancelled => GsError::Cancelled,
            ErrorCode::Timeout => GsError::Timeout {
                message: self.message.clone(),
            },
            ErrorCode::NotFound => GsError::NotFound {
                entity: "tile".to_owned(),
                identifier: self.message.clone(),
            },
            ErrorCode::Forbidden => GsError::Forbidden {
                message: self.message.clone(),
            },
            ErrorCode::Unauthorized => GsError::Unauthorized {
                message: self.message.clone(),
            },
            ErrorCode::StoreError => GsError::Store {
                message: self.message.clone(),
            },
            _ => GsError::Render {
                message: self.message.clone(),
            },
        }
    }
}

#[derive(Debug, Clone)]
enum SingleflightOutcome {
    Ready(Arc<HashMap<TileCoord, Arc<CachedTileEntry>>>),
    Failed(SharedFlightError),
}

type InFlightMap = DashMap<MetaTileKey, watch::Receiver<Option<SingleflightOutcome>>>;

/// RAII drop guard ensuring an in-flight metatile slot is ALWAYS cleaned up and waiters
/// are woken even if the leader future is dropped or panics.
struct InFlightGuard {
    inflight: Arc<InFlightMap>,
    key: MetaTileKey,
    tx: Option<watch::Sender<Option<SingleflightOutcome>>>,
}

impl InFlightGuard {
    fn finish(mut self, outcome: SingleflightOutcome) {
        self.inflight.remove(&self.key);
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(outcome));
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.inflight.remove(&self.key);
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(SingleflightOutcome::Failed(
                SharedFlightError::cancelled(),
            )));
        }
    }
}

struct TileCacheInner {
    config: TileCacheEngineConfig,
    gridsets: Arc<GridSetRegistry>,
    l1: Cache<TileCacheKey, Arc<CachedTileEntry>>,
    l2: Arc<dyn TileBlobStore>,
    renderer: Arc<dyn TileRenderDelegate>,
    layer_configs: DashMap<LayerId, TileLayerConfig>,
    style_to_layers: DashMap<StyleId, BTreeSet<LayerId>>,
    pre_tiled_sources: DashMap<LayerId, Arc<dyn TileSource>>,
    catalog: Option<Arc<CatalogEngine>>,
    crs_registry: Option<Arc<dyn CrsRegistry>>,
    inflight: Arc<InFlightMap>,
    quota: Arc<DiskQuotaTracker>,
    metrics: Arc<TileCacheMetrics>,
    tasks: Arc<BackgroundTaskRegistry>,
    checkpoints: Arc<dyn CheckpointStore>,
    events: Option<EventBus>,
    shutdown: CancellationToken,
}

impl Debug for TileCacheInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TileCacheInner")
            .field("config", &self.config)
            .field("l1_entry_count", &self.l1.entry_count())
            .field("l2", &self.l2)
            .field("inflight_count", &self.inflight.len())
            .field("pre_tiled_count", &self.pre_tiled_sources.len())
            .finish()
    }
}

/// Production two-tier tile cache engine implementing [`TileCacheEngine`].
///
/// Cloning [`DefaultTileCacheEngine`] is O(1) (clones the internal `Arc` handle).
#[derive(Debug, Clone)]
pub struct DefaultTileCacheEngine {
    inner: Arc<TileCacheInner>,
}

impl DefaultTileCacheEngine {
    /// Start constructing a [`DefaultTileCacheEngine`] via [`TileCacheEngineBuilder`].
    #[must_use]
    pub fn builder(renderer: Arc<dyn TileRenderDelegate>) -> TileCacheEngineBuilder {
        TileCacheEngineBuilder::new(renderer)
    }

    /// Borrow the active engine configuration.
    #[must_use]
    pub fn config(&self) -> &TileCacheEngineConfig {
        &self.inner.config
    }

    /// Borrow the [`GridSetRegistry`].
    #[must_use]
    pub fn gridsets(&self) -> &Arc<GridSetRegistry> {
        &self.inner.gridsets
    }

    /// Borrow the L2 [`TileBlobStore`].
    #[must_use]
    pub fn l2_store(&self) -> &Arc<dyn TileBlobStore> {
        &self.inner.l2
    }

    /// Borrow the [`BackgroundTaskRegistry`].
    #[must_use]
    pub fn tasks(&self) -> &Arc<BackgroundTaskRegistry> {
        &self.inner.tasks
    }

    /// Borrow the resumable job [`CheckpointStore`].
    #[must_use]
    pub fn checkpoints(&self) -> &Arc<dyn CheckpointStore> {
        &self.inner.checkpoints
    }

    /// Borrow the [`DiskQuotaTracker`].
    #[must_use]
    pub fn quota(&self) -> &Arc<DiskQuotaTracker> {
        &self.inner.quota
    }

    /// Snapshot all atomic cache metrics (`TILE-16`).
    #[must_use]
    pub fn stats(&self) -> TileCacheStatsSnapshot {
        self.inner.metrics.snapshot()
    }

    /// Register or update the [`TileLayerConfig`] for a layer (`TILE-03`).
    pub fn set_layer_config(&self, layer_id: LayerId, config: TileLayerConfig) {
        self.inner.layer_configs.insert(layer_id, config);
    }

    /// Fetch the effective [`TileLayerConfig`] for a layer (falling back to catalog JSON or default).
    #[must_use]
    pub fn layer_config(&self, layer_id: LayerId) -> TileLayerConfig {
        if let Some(cfg) = self.inner.layer_configs.get(&layer_id) {
            return cfg.value().clone();
        }
        if let Some(catalog) = &self.inner.catalog {
            let snap = catalog.snapshot();
            if let Some(layer) = snap.layers_by_id.get(&layer_id) {
                if let Some(val) = &layer.tile_cache_config {
                    if let Ok(parsed) = serde_json::from_value::<TileLayerConfig>(val.clone()) {
                        return parsed;
                    }
                }
            }
        }
        TileLayerConfig::default()
    }

    /// Associate a [`StyleId`] with a [`LayerId`] so `CatalogEvent::StyleChanged` invalidates it (`TILE-11`).
    pub fn bind_layer_style(&self, layer_id: LayerId, style_id: StyleId) {
        self.inner
            .style_to_layers
            .entry(style_id)
            .or_default()
            .insert(layer_id);
    }

    /// Register a pre-tiled source (PMTiles / MBTiles / remote XYZ) for zero-re-render passthrough (`TILE-17`).
    pub fn register_pre_tiled_source(&self, layer_id: LayerId, source: Arc<dyn TileSource>) {
        self.inner.pre_tiled_sources.insert(layer_id, source);
    }

    /// Unregister a pre-tiled source for `layer_id`.
    pub fn unregister_pre_tiled_source(&self, layer_id: LayerId) -> Option<Arc<dyn TileSource>> {
        self.inner
            .pre_tiled_sources
            .remove(&layer_id)
            .map(|(_, s)| s)
    }

    /// Evict every entry from the L1 memory cache (useful for testing L2 fallback or cluster resync).
    pub async fn clear_l1(&self) {
        self.inner.l1.invalidate_all();
        self.inner.l1.run_pending_tasks().await;
    }

    /// Resume a previously cancelled/interrupted seed job from its saved [`TileJobCheckpoint`] (`TILE-09`).
    pub async fn resume_seed(&self, ctx: &RequestContext, task_id: TaskId) -> GsResult<TaskId> {
        let cp = self
            .inner
            .checkpoints
            .load(task_id)
            .await?
            .ok_or_else(|| GsError::not_found("tile_job_checkpoint", task_id.to_string()))?;
        if cp.kind != crate::jobs::TileJobKind::Seed {
            return Err(GsError::invalid_param(
                "task_id",
                "checkpoint does not belong to a seed job",
            ));
        }
        if cp.completed {
            return Err(GsError::Conflict {
                message: format!("seed job {task_id} is already completed"),
            });
        }
        let req = cp.request.clone();
        spawn_seed_task(self.clone(), ctx, req, Some(cp))
    }

    /// Full-featured tile lookup handling parameter whitelists (`TILE-04`), ACL cache partitioning/bypass
    /// (`TILE-18`), pre-tiled passthrough (`TILE-17`), HTTP cache headers, and conditional `304` (`TILE-13`).
    pub async fn fetch_tile_with_options(
        &self,
        ctx: &RequestContext,
        req: &TileLookupRequest,
    ) -> GsResult<TileResponse> {
        ctx.check_cancelled()?;
        let layer_cfg = self.layer_config(req.layer_id);

        // 1. Evaluate ACL cache policy FIRST so denied callers never probe cache presence.
        let acl_resolution = if let Some(decision) = &req.acl_decision {
            resolve_acl_cache_policy(decision, ctx, &self.inner.config.acl_cache)?
        } else {
            AclCacheResolution::Public
        };

        let max_age = layer_cfg
            .ttl_seconds
            .unwrap_or(self.inner.config.default_http_max_age_secs);

        // 2. Check pre-tiled passthrough sources (PMTiles / MBTiles) if not ACL-bypassed with row filter.
        if let Some(source) = self.inner.pre_tiled_sources.get(&req.layer_id) {
            let source = Arc::clone(source.value());
            if !matches!(acl_resolution, AclCacheResolution::BypassCache { .. }) {
                return self
                    .serve_pre_tiled(
                        ctx,
                        &source,
                        req.coord,
                        &req.conditional,
                        max_age,
                        &acl_resolution,
                    )
                    .await;
            }
        }

        // 3. Evaluate parameter filter whitelist (`TILE-04`).
        let filter_set = layer_cfg.to_parameter_filter_set();
        let param_eval = filter_set.evaluate(&req.params)?;

        let (must_bypass, acl_partition_opt, canonical_params) = match (&acl_resolution, param_eval)
        {
            (AclCacheResolution::BypassCache { .. }, _)
            | (_, ParameterEvalResult::BypassCache { .. }) => (true, None, req.params.clone()),
            (AclCacheResolution::Public, ParameterEvalResult::Cacheable(p)) => {
                (!layer_cfg.enabled, None, p)
            }
            (
                AclCacheResolution::RolePartition { partition_id },
                ParameterEvalResult::Cacheable(p),
            ) => (!layer_cfg.enabled, Some(partition_id.as_str()), p),
        };

        if must_bypass {
            return self.render_bypass(ctx, req, &canonical_params).await;
        }

        let params_hash = compute_params_hash(&canonical_params, acl_partition_opt);
        let key = TileCacheKey::new(
            req.layer_id,
            req.style_name.clone(),
            req.gridset_name.clone(),
            req.coord,
            req.format,
            params_hash,
        );

        let (entry, tier) = self
            .get_or_render_internal(ctx, &key, &canonical_params, req.acl_decision.clone())
            .await?;

        let cc_policy = match acl_resolution {
            AclCacheResolution::Public => CacheControlPolicy::Public {
                max_age_secs: max_age,
            },
            AclCacheResolution::RolePartition { .. } => CacheControlPolicy::Private {
                max_age_secs: max_age,
            },
            AclCacheResolution::BypassCache { .. } => CacheControlPolicy::NoStore,
        };
        let headers = TileHttpHeaders::build(
            entry.etag.clone(),
            entry.last_modified,
            cc_policy,
            tier,
            false,
        );
        let conditional_outcome =
            evaluate_conditional(&req.conditional, &entry.etag, entry.last_modified);

        Ok(TileResponse {
            result: entry.to_fetch_result(tier),
            headers,
            is_empty: entry.is_empty,
            bypassed_cache: false,
            conditional_outcome,
        })
    }

    async fn serve_pre_tiled(
        &self,
        ctx: &RequestContext,
        source: &Arc<dyn TileSource>,
        coord: TileCoord,
        conditional: &ConditionalHeaders,
        max_age: u64,
        acl_resolution: &AclCacheResolution,
    ) -> GsResult<TileResponse> {
        let meta = source.metadata();
        let raw_opt = source.get_tile(ctx, coord).await?;
        let (bytes, is_empty) = match raw_opt {
            Some(b) => {
                let empty = b.is_empty();
                (b, empty)
            }
            None => (Bytes::new(), true),
        };
        let etag = compute_etag(&bytes);
        let now = Utc::now();
        self.inner.metrics.record_pre_tiled_hit(bytes.len() as u64);

        let cc_policy = match acl_resolution {
            AclCacheResolution::Public => CacheControlPolicy::Public {
                max_age_secs: max_age,
            },
            AclCacheResolution::RolePartition { .. } => CacheControlPolicy::Private {
                max_age_secs: max_age,
            },
            AclCacheResolution::BypassCache { .. } => CacheControlPolicy::NoStore,
        };
        let headers = TileHttpHeaders::build(
            etag.clone(),
            now,
            cc_policy,
            TileCacheTier::PreTiledSource,
            false,
        );
        let conditional_outcome = evaluate_conditional(conditional, &etag, now);

        Ok(TileResponse {
            result: TileFetchResult {
                bytes,
                content_type: meta.format.mime_type().to_owned(),
                etag,
                cache_tier: TileCacheTier::PreTiledSource,
            },
            headers,
            is_empty,
            bypassed_cache: false,
            conditional_outcome,
        })
    }

    async fn render_bypass(
        &self,
        ctx: &RequestContext,
        req: &TileLookupRequest,
        params: &BTreeMap<String, String>,
    ) -> GsResult<TileResponse> {
        let gridset = self
            .inner
            .gridsets
            .get(&req.gridset_name)
            .ok_or_else(|| GsError::not_found("gridset", req.gridset_name.clone()))?;
        let spec = gridset.metatile_spec(req.coord, 1, 1, 0)?;
        let render_req = MetaTileRenderRequest {
            layer_id: req.layer_id,
            style_name: req.style_name.clone(),
            gridset_name: req.gridset_name.clone(),
            crs: gridset.crs.clone(),
            spec: spec.clone(),
            format: req.format,
            params_hash: "bypass".to_owned(),
            params: params.clone(),
            acl_decision: req.acl_decision.clone(),
        };
        let rendered = self
            .inner
            .renderer
            .render_metatile(ctx, &render_req)
            .await?;
        let sliced = slice_metatile(&spec, req.format, &rendered)?;
        let tile = sliced.into_iter().next().ok_or_else(|| GsError::Render {
            message: "bypass render returned no tile output".to_owned(),
        })?;
        let etag = compute_etag(&tile.bytes);
        let now = Utc::now();
        self.inner
            .metrics
            .record_bypass_render(tile.bytes.len() as u64);

        let headers = TileHttpHeaders::build(
            etag.clone(),
            now,
            CacheControlPolicy::NoStore,
            TileCacheTier::RenderedMiss,
            true,
        );
        let conditional_outcome = evaluate_conditional(&req.conditional, &etag, now);
        Ok(TileResponse {
            result: TileFetchResult {
                bytes: tile.bytes,
                content_type: tile.content_type,
                etag,
                cache_tier: TileCacheTier::RenderedMiss,
            },
            headers,
            is_empty: tile.is_empty,
            bypassed_cache: true,
            conditional_outcome,
        })
    }

    async fn get_or_render_internal(
        &self,
        ctx: &RequestContext,
        key: &TileCacheKey,
        params: &BTreeMap<String, String>,
        acl_decision: Option<AclDecision>,
    ) -> GsResult<(Arc<CachedTileEntry>, TileCacheTier)> {
        ctx.check_cancelled()?;

        // Pre-tiled passthrough even when called via base `TileCacheEngine::get_or_render_tile`.
        if let Some(source) = self.inner.pre_tiled_sources.get(&key.layer_id) {
            let source = Arc::clone(source.value());
            let meta = source.metadata();
            let raw_opt = source.get_tile(ctx, key.coord).await?;
            let (bytes, is_empty) = match raw_opt {
                Some(b) => {
                    let empty = b.is_empty();
                    (b, empty)
                }
                None => (Bytes::new(), true),
            };
            let etag = compute_etag(&bytes);
            self.inner.metrics.record_pre_tiled_hit(bytes.len() as u64);
            let entry = Arc::new(CachedTileEntry {
                bytes,
                content_type: meta.format.mime_type().to_owned(),
                etag,
                last_modified: Utc::now(),
                is_empty,
                expires_at: None,
            });
            return Ok((entry, TileCacheTier::PreTiledSource));
        }

        let layer_cfg = self.layer_config(key.layer_id);

        // 1. Check L1 in-memory moka cache.
        if let Some(entry) = self.inner.l1.get(key).await {
            if !entry.is_expired() {
                self.inner.quota.record_access(key);
                self.inner.metrics.record_l1_hit(entry.bytes.len() as u64);
                return Ok((entry, TileCacheTier::L1Memory));
            }
            self.inner.l1.invalidate(key).await;
        }

        // 2. Check L2 persistent storage.
        if let Some(stored) = self.inner.l2.get(key).await? {
            let expired = layer_cfg.ttl_seconds.is_some_and(|ttl| {
                Utc::now() > stored.last_modified + Duration::seconds(ttl as i64)
            });
            if !expired {
                let expires_at = layer_cfg
                    .ttl_seconds
                    .map(|ttl| stored.last_modified + Duration::seconds(ttl as i64));
                let entry = Arc::new(CachedTileEntry {
                    bytes: stored.bytes,
                    content_type: stored.content_type,
                    etag: stored.etag,
                    last_modified: stored.last_modified,
                    is_empty: stored.is_empty,
                    expires_at,
                });
                self.inner.l1.insert(key.clone(), Arc::clone(&entry)).await;
                self.inner.quota.record_access(key);
                self.inner.metrics.record_l2_hit(entry.bytes.len() as u64);
                return Ok((entry, TileCacheTier::L2Storage));
            }
        }

        // 3. Cache miss -> Singleflight metatile coalescing (`TILE-08`).
        let gridset = self
            .inner
            .gridsets
            .get(&key.gridset_name)
            .ok_or_else(|| GsError::not_found("gridset", key.gridset_name.clone()))?;
        let (meta_w, meta_h, gutter_px) = layer_cfg.effective_metatile_for_format(key.format);
        let spec = gridset.metatile_spec(key.coord, meta_w, meta_h, gutter_px)?;

        let meta_key = MetaTileKey {
            layer_id: key.layer_id,
            style_name: key.style_name.clone(),
            gridset_name: key.gridset_name.clone(),
            z: spec.origin.z,
            origin_x: spec.origin.x,
            origin_y: spec.origin.y,
            format: key.format,
            params_hash: key.params_hash.clone(),
        };

        // Atomically elect leader or attach as follower under DashMap shard lock.
        enum FlightRole {
            Leader(InFlightGuard),
            Follower(watch::Receiver<Option<SingleflightOutcome>>),
        }

        let role = match self.inner.inflight.entry(meta_key.clone()) {
            dashmap::mapref::entry::Entry::Occupied(occ) => FlightRole::Follower(occ.get().clone()),
            dashmap::mapref::entry::Entry::Vacant(vac) => {
                let (tx, rx) = watch::channel(None);
                vac.insert(rx);
                FlightRole::Leader(InFlightGuard {
                    inflight: Arc::clone(&self.inner.inflight),
                    key: meta_key.clone(),
                    tx: Some(tx),
                })
            }
        };

        match role {
            FlightRole::Follower(mut rx) => {
                self.inner.metrics.record_singleflight_coalesced();
                loop {
                    if let Some(outcome) = rx.borrow().clone() {
                        return self.resolve_flight_outcome(outcome, key.coord);
                    }
                    tokio::select! {
                        biased;
                        () = ctx.cancel_token.cancelled() => {
                            return Err(GsError::Cancelled);
                        }
                        changed = rx.changed() => {
                            if changed.is_err() {
                                return Err(GsError::Render {
                                    message: "metatile singleflight leader terminated unexpectedly".to_owned(),
                                });
                            }
                        }
                    }
                }
            }
            FlightRole::Leader(guard) => {
                // Re-check L1 across ALL sub-tiles of this metatile in case an identical flight
                // completed milliseconds before our entry (ensuring sibling followers get their tile).
                let mut l1_complete = HashMap::with_capacity(spec.sub_tiles.len());
                for sub in &spec.sub_tiles {
                    let sub_key = key.with_coord(sub.coord);
                    if let Some(entry) = self.inner.l1.get(&sub_key).await {
                        if !entry.is_expired() {
                            l1_complete.insert(sub.coord, entry);
                            continue;
                        }
                    }
                    l1_complete.clear();
                    break;
                }
                if l1_complete.len() == spec.sub_tiles.len() {
                    if let Some(entry) = l1_complete.get(&key.coord).cloned() {
                        guard.finish(SingleflightOutcome::Ready(Arc::new(l1_complete)));
                        self.inner.metrics.record_l1_hit(entry.bytes.len() as u64);
                        return Ok((entry, TileCacheTier::L1Memory));
                    }
                }

                // Detach render cancellation from a single transient client so one follower dropping
                // does not abort the shared metatile for N other concurrent callers, while still
                // honoring global server shutdown.
                let render_ctx = ctx
                    .clone()
                    .with_cancel_token(self.inner.shutdown.child_token());
                let render_req = MetaTileRenderRequest {
                    layer_id: key.layer_id,
                    style_name: key.style_name.clone(),
                    gridset_name: key.gridset_name.clone(),
                    crs: gridset.crs.clone(),
                    spec: spec.clone(),
                    format: key.format,
                    params_hash: key.params_hash.clone(),
                    params: params.clone(),
                    acl_decision,
                };

                let render_res = self
                    .execute_metatile_render(&render_ctx, key, &layer_cfg, &spec, &render_req)
                    .await;

                match render_res {
                    Ok(tile_map) => {
                        let shared = Arc::new(tile_map);
                        guard.finish(SingleflightOutcome::Ready(Arc::clone(&shared)));
                        ctx.check_cancelled()?;
                        let entry =
                            shared
                                .get(&key.coord)
                                .cloned()
                                .ok_or_else(|| GsError::Render {
                                    message: format!(
                                        "sliced metatile did not contain requested coord {:?}",
                                        key.coord
                                    ),
                                })?;
                        self.inner.metrics.record_miss(entry.bytes.len() as u64);
                        Ok((entry, TileCacheTier::RenderedMiss))
                    }
                    Err(err) => {
                        let shared_err = SharedFlightError::from_gs_error(&err);
                        guard.finish(SingleflightOutcome::Failed(shared_err));
                        Err(err)
                    }
                }
            }
        }
    }

    fn resolve_flight_outcome(
        &self,
        outcome: SingleflightOutcome,
        coord: TileCoord,
    ) -> GsResult<(Arc<CachedTileEntry>, TileCacheTier)> {
        match outcome {
            SingleflightOutcome::Ready(tile_map) => {
                let entry = tile_map
                    .get(&coord)
                    .cloned()
                    .ok_or_else(|| GsError::Render {
                        message: format!(
                            "coalesced metatile missing requested tile coordinate {:?}",
                            coord
                        ),
                    })?;
                self.inner.metrics.record_miss(entry.bytes.len() as u64);
                Ok((entry, TileCacheTier::RenderedMiss))
            }
            SingleflightOutcome::Failed(err) => Err(err.to_gs_error()),
        }
    }

    async fn execute_metatile_render(
        &self,
        ctx: &RequestContext,
        base_key: &TileCacheKey,
        layer_cfg: &TileLayerConfig,
        spec: &MetaTileSpec,
        render_req: &MetaTileRenderRequest,
    ) -> GsResult<HashMap<TileCoord, Arc<CachedTileEntry>>> {
        let rendered = self.inner.renderer.render_metatile(ctx, render_req).await?;
        self.inner.metrics.record_metatile_rendered();

        let sliced = slice_metatile(spec, base_key.format, &rendered)?;
        let now = Utc::now();
        let expires_at = layer_cfg
            .ttl_seconds
            .map(|ttl| now + Duration::seconds(ttl as i64));

        let mut tile_map = HashMap::with_capacity(sliced.len());
        let mut all_victims = Vec::new();

        for tile in sliced {
            let sub_key = base_key.with_coord(tile.coord);
            let etag = compute_etag(&tile.bytes);
            if tile.is_empty {
                self.inner.metrics.record_empty_tile_deduped();
            }

            let stored = StoredTile {
                bytes: tile.bytes.clone(),
                content_type: tile.content_type.clone(),
                etag: etag.clone(),
                last_modified: now,
                is_empty: tile.is_empty,
            };

            let written_bytes = self.inner.l2.put(&sub_key, &stored).await?;
            let victims = self.inner.quota.record_put(sub_key.clone(), written_bytes);
            if !victims.is_empty() {
                all_victims.extend(victims);
            }

            let entry = Arc::new(CachedTileEntry {
                bytes: tile.bytes,
                content_type: tile.content_type,
                etag,
                last_modified: now,
                is_empty: tile.is_empty,
                expires_at,
            });
            self.inner.l1.insert(sub_key, Arc::clone(&entry)).await;
            tile_map.insert(tile.coord, entry);
        }

        // Apply any quota-triggered L2 + L1 evictions (`TILE-12`).
        if !all_victims.is_empty() {
            let mut evicted_count = 0u64;
            let mut evicted_bytes = 0u64;
            for (v_key, v_size) in all_victims {
                let _ = self.inner.l2.delete(&v_key).await;
                self.inner.l1.invalidate(&v_key).await;
                evicted_count += 1;
                evicted_bytes = evicted_bytes.saturating_add(v_size);
            }
            self.inner
                .metrics
                .record_evictions(evicted_count, evicted_bytes);
        }
        self.inner
            .metrics
            .set_l2_bytes_stored(self.inner.quota.total_bytes());

        Ok(tile_map)
    }

    /// Truncate a specific [`TileRange`] for a layer/gridset from both L1 and L2 (used by Truncate jobs).
    pub async fn truncate_tile_range(
        &self,
        layer_id: LayerId,
        gridset_name: &str,
        style_name: Option<&str>,
        format: Option<RenderFormat>,
        range: TileRange,
    ) -> GsResult<u64> {
        let style_owned = style_name.map(ToOwned::to_owned);
        let gridset_owned = gridset_name.to_owned();

        let style_for_l1 = style_owned.clone();
        let gs_for_l1 = gridset_owned.clone();
        let _ = self.inner.l1.invalidate_entries_if(move |k, _v| {
            k.layer_id == layer_id
                && k.gridset_name == gs_for_l1
                && range.contains(k.coord)
                && style_for_l1.as_ref().is_none_or(|s| &k.style_name == s)
                && format.is_none_or(|f| k.format == f)
        });
        self.inner.l1.run_pending_tasks().await;

        let deleted_l2 = self
            .inner
            .l2
            .delete_range(
                layer_id,
                gridset_name,
                style_name,
                format,
                range.z,
                range.x_range(),
                range.y_range(),
            )
            .await?;

        self.inner.quota.remove_matching(|k| {
            k.layer_id == layer_id
                && k.gridset_name == gridset_owned
                && range.contains(k.coord)
                && style_owned.as_ref().is_none_or(|s| &k.style_name == s)
                && format.is_none_or(|f| k.format == f)
        });
        self.inner
            .metrics
            .set_l2_bytes_stored(self.inner.quota.total_bytes());
        self.inner.metrics.record_invalidations(deleted_l2);

        Ok(deleted_l2)
    }

    /// Spatial invalidation supporting optional source CRS transformation and cluster event broadcast (`TILE-11`, `TILE-19`).
    pub async fn invalidate_bbox_with_crs(
        &self,
        layer_id: LayerId,
        bbox: Option<BBox2D>,
        bbox_crs: Option<&CrsRef>,
        broadcast: bool,
    ) -> GsResult<u64> {
        let deleted = match bbox {
            None => {
                let _ = self
                    .inner
                    .l1
                    .invalidate_entries_if(move |k, _v| k.layer_id == layer_id);
                self.inner.l1.run_pending_tasks().await;

                let l2_deleted = self.inner.l2.delete_layer(layer_id).await?;
                self.inner.quota.remove_matching(|k| k.layer_id == layer_id);
                l2_deleted
            }
            Some(raw_bbox) => {
                let gridsets = self.target_gridsets_for_layer(layer_id);
                let mut total_deleted = 0u64;

                for gs in gridsets {
                    let Some(gs_bbox) = self.transform_bbox_to_gridset(raw_bbox, bbox_crs, &gs)
                    else {
                        continue;
                    };
                    let mut ranges = Vec::with_capacity(gs.matrices.len());
                    for m in &gs.matrices {
                        if let Some(r) = gs.bbox_to_tile_range(m.zoom, gs_bbox)? {
                            ranges.push(r);
                        }
                    }
                    if ranges.is_empty() {
                        continue;
                    }

                    let gs_name = gs.name.clone();
                    let range_map: HashMap<u8, TileRange> =
                        ranges.iter().map(|r| (r.z, *r)).collect();
                    let range_map_l1 = range_map.clone();
                    let gs_name_l1 = gs_name.clone();
                    let _ = self.inner.l1.invalidate_entries_if(move |k, _v| {
                        k.layer_id == layer_id
                            && k.gridset_name == gs_name_l1
                            && range_map_l1
                                .get(&k.coord.z)
                                .is_some_and(|r| r.contains(k.coord))
                    });

                    let l2_del = self
                        .inner
                        .l2
                        .delete_ranges(layer_id, &gs.name, None, None, &ranges)
                        .await?;
                    total_deleted += l2_del;

                    self.inner.quota.remove_matching(|k| {
                        k.layer_id == layer_id
                            && k.gridset_name == gs_name
                            && range_map
                                .get(&k.coord.z)
                                .is_some_and(|r| r.contains(k.coord))
                    });
                }
                self.inner.l1.run_pending_tasks().await;
                total_deleted
            }
        };

        self.inner
            .metrics
            .set_l2_bytes_stored(self.inner.quota.total_bytes());
        self.inner.metrics.record_invalidations(deleted);

        if broadcast {
            if let Some(bus) = &self.inner.events {
                bus.publish(EventEnvelope::new(
                    0,
                    "tilecache",
                    CatalogEvent::TileCacheInvalidated {
                        layer_id,
                        affected_bbox: bbox,
                    },
                ));
            }
        }

        Ok(deleted)
    }

    /// Invalidate L1 entries only (used when receiving peer cluster `TileCacheInvalidated` broadcasts, `TILE-19`).
    pub async fn invalidate_l1_only(
        &self,
        layer_id: LayerId,
        bbox: Option<BBox2D>,
        bbox_crs: Option<&CrsRef>,
    ) -> GsResult<()> {
        match bbox {
            None => {
                let _ = self
                    .inner
                    .l1
                    .invalidate_entries_if(move |k, _v| k.layer_id == layer_id);
            }
            Some(raw_bbox) => {
                let gridsets = self.target_gridsets_for_layer(layer_id);
                for gs in gridsets {
                    let Some(gs_bbox) = self.transform_bbox_to_gridset(raw_bbox, bbox_crs, &gs)
                    else {
                        continue;
                    };
                    let mut range_map = HashMap::new();
                    for m in &gs.matrices {
                        if let Some(r) = gs.bbox_to_tile_range(m.zoom, gs_bbox)? {
                            range_map.insert(r.z, r);
                        }
                    }
                    if range_map.is_empty() {
                        continue;
                    }
                    let gs_name = gs.name.clone();
                    let _ = self.inner.l1.invalidate_entries_if(move |k, _v| {
                        k.layer_id == layer_id
                            && k.gridset_name == gs_name
                            && range_map
                                .get(&k.coord.z)
                                .is_some_and(|r| r.contains(k.coord))
                    });
                }
            }
        }
        self.inner.l1.run_pending_tasks().await;
        Ok(())
    }

    /// Handle a single [`CatalogEvent`] for WFS-T bbox invalidation, style/layer changes,
    /// ACL updates, and cluster L1 invalidation (`TILE-11`, `TILE-19`).
    pub async fn handle_catalog_event(&self, event: &CatalogEvent) -> GsResult<u64> {
        match event {
            CatalogEvent::FeaturesMutated {
                layer_id,
                affected_bbox,
                crs_code,
                ..
            } => {
                let parsed_crs = crs_code.as_deref().and_then(|c| CrsRef::parse(c).ok());
                self.invalidate_bbox_with_crs(*layer_id, *affected_bbox, parsed_crs.as_ref(), false)
                    .await
            }
            CatalogEvent::LayerChanged {
                op: ChangeOp::Modified | ChangeOp::Removed,
                layer_id,
                ..
            } => {
                self.invalidate_bbox_with_crs(*layer_id, None, None, false)
                    .await
            }
            CatalogEvent::StyleChanged {
                op: ChangeOp::Modified | ChangeOp::Removed,
                style_id,
                ..
            } => {
                let layers = self.layers_referencing_style(*style_id);
                let mut total = 0u64;
                for lid in layers {
                    total += self
                        .invalidate_bbox_with_crs(lid, None, None, false)
                        .await?;
                }
                Ok(total)
            }
            CatalogEvent::AclRuleChanged { .. } | CatalogEvent::CatalogReloaded { .. } => {
                self.clear_l1().await;
                Ok(0)
            }
            CatalogEvent::TileCacheInvalidated {
                layer_id,
                affected_bbox,
            } => {
                self.invalidate_l1_only(*layer_id, *affected_bbox, None)
                    .await?;
                Ok(0)
            }
            _ => Ok(0),
        }
    }

    /// Spawn a background Tokio subscriber listening to `event_bus` and automatically truncating
    /// stale tiles on `FeaturesMutated`, `StyleChanged`, `LayerChanged`, `AclRuleChanged`, and
    /// cluster `TileCacheInvalidated` events (`TILE-11`, `TILE-19`).
    #[must_use]
    pub fn spawn_event_subscriber(&self, event_bus: &EventBus) -> JoinHandle<()> {
        let engine = self.clone();
        let mut rx = event_bus.subscribe();
        let shutdown = self.inner.shutdown.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    () = shutdown.cancelled() => {
                        debug!("tilecache catalog event subscriber shutting down");
                        break;
                    }
                    recv = rx.recv() => {
                        match recv {
                            Ok(envelope) => {
                                if let Err(err) = engine.handle_catalog_event(&envelope.event).await {
                                    warn!(error = %err, "tilecache failed to handle catalog event");
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                                warn!(skipped, "tilecache event subscriber lagged; clearing L1 cache");
                                engine.clear_l1().await;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        })
    }

    fn target_gridsets_for_layer(&self, layer_id: LayerId) -> Vec<Arc<GridSet>> {
        let cfg = self.layer_config(layer_id);
        let mut out = Vec::new();
        for name in &cfg.gridsets {
            if let Some(gs) = self.inner.gridsets.get(name) {
                if !out
                    .iter()
                    .any(|existing: &Arc<GridSet>| existing.name == gs.name)
                {
                    out.push(gs);
                }
            }
        }
        if out.is_empty() {
            self.inner.gridsets.list()
        } else {
            out
        }
    }

    fn transform_bbox_to_gridset(
        &self,
        bbox: BBox2D,
        bbox_crs: Option<&CrsRef>,
        gridset: &GridSet,
    ) -> Option<BBox2D> {
        let Some(src_crs) = bbox_crs else {
            // Caller omitted CRS: assume bbox is already in gridset CRS if it intersects extent.
            return if bbox.intersects(&gridset.extent) {
                Some(bbox)
            } else {
                None
            };
        };
        if crs_equivalent(src_crs, &gridset.crs) {
            return Some(bbox);
        }
        if let Some(crs_reg) = &self.inner.crs_registry {
            if let Ok(tx) = crs_reg.transform(src_crs, &gridset.crs) {
                if let Ok(transformed) = tx.transform_bbox(bbox) {
                    return Some(transformed);
                }
            }
        }
        // Built-in pure-math WGS84/CGCS2000 <-> WebMercator fallback when no CrsRegistry is attached.
        if let Some(transformed) = approx_geographic_mercator_bbox(bbox, src_crs, &gridset.crs) {
            return Some(transformed);
        }
        // Conservative fallback: invalidate full gridset extent if CRS cannot be transformed.
        Some(gridset.extent)
    }

    fn layers_referencing_style(&self, style_id: StyleId) -> Vec<LayerId> {
        let mut set = BTreeSet::new();
        if let Some(entry) = self.inner.style_to_layers.get(&style_id) {
            set.extend(entry.value().iter().copied());
        }
        if let Some(catalog) = &self.inner.catalog {
            let snap = catalog.snapshot();
            for (lid, layer) in &snap.layers_by_id {
                if layer.default_style_id == Some(style_id)
                    || layer.alternate_style_ids.contains(&style_id)
                {
                    set.insert(*lid);
                }
            }
        }
        set.into_iter().collect()
    }
}

#[async_trait]
impl TileCacheEngine for DefaultTileCacheEngine {
    async fn get_or_render_tile(
        &self,
        ctx: &RequestContext,
        key: &TileCacheKey,
    ) -> GsResult<TileFetchResult> {
        let (entry, tier) = self
            .get_or_render_internal(ctx, key, &BTreeMap::new(), None)
            .await?;
        Ok(entry.to_fetch_result(tier))
    }

    async fn invalidate_bbox(&self, layer_id: LayerId, bbox: Option<BBox2D>) -> GsResult<u64> {
        self.invalidate_bbox_with_crs(layer_id, bbox, None, true)
            .await
    }

    async fn start_seed(&self, ctx: &RequestContext, req: TileJobRequest) -> GsResult<TaskId> {
        spawn_seed_task(self.clone(), ctx, req, None)
    }

    async fn start_truncate(&self, ctx: &RequestContext, req: TileJobRequest) -> GsResult<TaskId> {
        spawn_truncate_task(self.clone(), ctx, req)
    }
}

/// Fluent builder for [`DefaultTileCacheEngine`].
pub struct TileCacheEngineBuilder {
    config: TileCacheEngineConfig,
    gridsets: Option<Arc<GridSetRegistry>>,
    l2: Option<Arc<dyn TileBlobStore>>,
    renderer: Arc<dyn TileRenderDelegate>,
    catalog: Option<Arc<CatalogEngine>>,
    crs_registry: Option<Arc<dyn CrsRegistry>>,
    tasks: Option<Arc<BackgroundTaskRegistry>>,
    checkpoints: Option<Arc<dyn CheckpointStore>>,
    events: Option<EventBus>,
    shutdown: CancellationToken,
}

impl Debug for TileCacheEngineBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TileCacheEngineBuilder")
            .field("config", &self.config)
            .finish()
    }
}

impl TileCacheEngineBuilder {
    #[must_use]
    pub fn new(renderer: Arc<dyn TileRenderDelegate>) -> Self {
        Self {
            config: TileCacheEngineConfig::default(),
            gridsets: None,
            l2: None,
            renderer,
            catalog: None,
            crs_registry: None,
            tasks: None,
            checkpoints: None,
            events: None,
            shutdown: CancellationToken::new(),
        }
    }

    #[must_use]
    pub fn config(mut self, config: TileCacheEngineConfig) -> Self {
        self.config = config;
        self
    }

    #[must_use]
    pub fn gridsets(mut self, gridsets: Arc<GridSetRegistry>) -> Self {
        self.gridsets = Some(gridsets);
        self
    }

    #[must_use]
    pub fn l2_store(mut self, l2: Arc<dyn TileBlobStore>) -> Self {
        self.l2 = Some(l2);
        self
    }

    #[must_use]
    pub fn catalog(mut self, catalog: Arc<CatalogEngine>) -> Self {
        self.catalog = Some(catalog);
        self
    }

    #[must_use]
    pub fn crs_registry(mut self, crs_registry: Arc<dyn CrsRegistry>) -> Self {
        self.crs_registry = Some(crs_registry);
        self
    }

    #[must_use]
    pub fn tasks(mut self, tasks: Arc<BackgroundTaskRegistry>) -> Self {
        self.tasks = Some(tasks);
        self
    }

    #[must_use]
    pub fn checkpoints(mut self, checkpoints: Arc<dyn CheckpointStore>) -> Self {
        self.checkpoints = Some(checkpoints);
        self
    }

    #[must_use]
    pub fn events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    #[must_use]
    pub fn shutdown_token(mut self, token: CancellationToken) -> Self {
        self.shutdown = token;
        self
    }

    /// Build the configured [`DefaultTileCacheEngine`].
    #[must_use]
    pub fn build(self) -> DefaultTileCacheEngine {
        let mut l1_builder = Cache::builder()
            .support_invalidation_closures()
            .weigher(|_k: &TileCacheKey, v: &Arc<CachedTileEntry>| {
                // Ensure zero-byte empty tiles still carry minimum weight of 64 bytes.
                v.bytes.len().clamp(64, u32::MAX as usize) as u32
            })
            .max_capacity(self.config.l1_max_bytes.max(1024));

        if let Some(idle_secs) = self.config.l1_idle_ttl_secs {
            l1_builder = l1_builder.time_to_idle(std::time::Duration::from_secs(idle_secs));
        }

        let l1 = l1_builder.build();
        let gridsets = self
            .gridsets
            .unwrap_or_else(|| Arc::new(GridSetRegistry::with_builtins()));
        let l2: Arc<dyn TileBlobStore> = self
            .l2
            .unwrap_or_else(|| Arc::new(ObjectStoreTileBackend::in_memory(TilePathLayout::Xyz)));
        let tasks = self
            .tasks
            .unwrap_or_else(|| BackgroundTaskRegistry::new(self.shutdown.clone()));
        let checkpoints: Arc<dyn CheckpointStore> = self
            .checkpoints
            .unwrap_or_else(|| Arc::new(InMemoryCheckpointStore::new()));
        let quota = Arc::new(DiskQuotaTracker::new(self.config.disk_quota.clone()));

        DefaultTileCacheEngine {
            inner: Arc::new(TileCacheInner {
                config: self.config,
                gridsets,
                l1,
                l2,
                renderer: self.renderer,
                layer_configs: DashMap::new(),
                style_to_layers: DashMap::new(),
                pre_tiled_sources: DashMap::new(),
                catalog: self.catalog,
                crs_registry: self.crs_registry,
                inflight: Arc::new(DashMap::new()),
                quota,
                metrics: Arc::new(TileCacheMetrics::new()),
                tasks,
                checkpoints,
                events: self.events,
                shutdown: self.shutdown,
            }),
        }
    }
}

/// Built-in spherical Mercator (`EPSG:3857`) <-> WGS84/CGCS2000 (`EPSG:4326`/`EPSG:4490`/`OGC:CRS84`)
/// bbox transform used as a zero-dependency fallback when no external [`CrsRegistry`] is attached.
fn approx_geographic_mercator_bbox(bbox: BBox2D, src: &CrsRef, dst: &CrsRef) -> Option<BBox2D> {
    use crate::gridset::{EARTH_SEMI_MAJOR_AXIS_M, WEB_MERCATOR_HALF_EXTENT_M};
    use std::f64::consts::FRAC_PI_4;

    let is_geo = |c: &CrsRef| {
        (c.authority == "EPSG" && (c.code == "4326" || c.code == "4490"))
            || (c.authority == "OGC" && c.code == "CRS84")
    };
    let is_3857 = |c: &CrsRef| c.authority == "EPSG" && (c.code == "3857" || c.code == "900913");

    if is_geo(src) && is_geo(dst) {
        return Some(bbox);
    }
    if is_geo(src) && is_3857(dst) {
        let lon_to_x = |lon: f64| lon.clamp(-180.0, 180.0).to_radians() * EARTH_SEMI_MAJOR_AXIS_M;
        let lat_to_y = |lat: f64| {
            let clamped = lat.clamp(-85.051_128_779_806_6, 85.051_128_779_806_6);
            EARTH_SEMI_MAJOR_AXIS_M * (FRAC_PI_4 + clamped.to_radians() / 2.0).tan().ln()
        };
        return BBox2D::new(
            lon_to_x(bbox.min_x),
            lat_to_y(bbox.min_y),
            lon_to_x(bbox.max_x),
            lat_to_y(bbox.max_y),
        );
    }
    if is_3857(src) && is_geo(dst) {
        let x_to_lon = |x: f64| {
            (x.clamp(-WEB_MERCATOR_HALF_EXTENT_M, WEB_MERCATOR_HALF_EXTENT_M)
                / EARTH_SEMI_MAJOR_AXIS_M)
                .to_degrees()
        };
        let y_to_lat = |y: f64| {
            (2.0 * (y / EARTH_SEMI_MAJOR_AXIS_M).exp().atan() - std::f64::consts::FRAC_PI_2)
                .to_degrees()
        };
        return BBox2D::new(
            x_to_lon(bbox.min_x),
            y_to_lat(bbox.min_y),
            x_to_lon(bbox.max_x),
            y_to_lat(bbox.max_y),
        );
    }
    None
}
