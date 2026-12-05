//! GeoServer-RS Built-In Tile Cache Engine (`gs-tilecache`, `TILE-01`..`TILE-19`).
//!
//! Clean-room implementation of OGC 2D TileMatrixSet / WMTS grid sets, 3x3 metatile
//! Singleflight request coalescing, two-tier caching (L1 `moka` + L2 `object_store`/MBTiles),
//! seeding/truncation background tasks, and WFS-T spatial invalidation.

use async_trait::async_trait;
use bytes::Bytes;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GridSetId, GsResult, LayerId, RequestContext, TaskId};
use gs_render::RenderFormat;
use gs_store_api::TileCoord;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Single zoom level matrix inside a [`GridSet`] (`TILE-01`, `TILE-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileMatrix {
    pub identifier: String,
    pub zoom: u8,
    pub scale_denominator: f64,
    pub resolution: f64,
    pub top_left_x: f64,
    pub top_left_y: f64,
    pub tile_width: u32,
    pub tile_height: u32,
    pub matrix_width: u32,
    pub matrix_height: u32,
}

/// Named tile pyramid grid set (`WebMercatorQuad`, `WorldCRS84Quad`, `CGCS2000`, custom).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridSet {
    pub id: GridSetId,
    pub name: String,
    pub crs: CrsRef,
    pub extent: BBox2D,
    pub tile_width: u32,
    pub tile_height: u32,
    pub matrices: Vec<TileMatrix>,
}

/// Cache key uniquely identifying one rendered tile (`TILE-05`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TileCacheKey {
    pub layer_id: LayerId,
    pub style_name: String,
    pub gridset_name: String,
    pub coord: TileCoord,
    pub format: RenderFormat,
    /// Deterministic hash of whitelisted parameter filters + ACL role partition (`TILE-04`, `TILE-18`).
    pub params_hash: String,
}

/// Per-layer tile cache configuration (`TILE-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileLayerConfig {
    pub enabled: bool,
    pub gridsets: Vec<String>,
    pub formats: Vec<RenderFormat>,
    pub meta_tile_width: u32,
    pub meta_tile_height: u32,
    pub gutter_px: u32,
    pub ttl_seconds: Option<u64>,
    pub parameter_filters: BTreeMap<String, Vec<String>>,
}

impl Default for TileLayerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            gridsets: vec!["WebMercatorQuad".to_owned(), "WorldCRS84Quad".to_owned()],
            formats: vec![RenderFormat::Png, RenderFormat::Mvt],
            meta_tile_width: 3,
            meta_tile_height: 3,
            gutter_px: 0,
            ttl_seconds: None,
            parameter_filters: BTreeMap::new(),
        }
    }
}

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

/// Seed or truncate job specification (`TILE-09`, `TILE-10`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileJobRequest {
    pub layer_id: LayerId,
    pub gridset_name: String,
    pub style_name: Option<String>,
    pub format: RenderFormat,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub bbox: Option<BBox2D>,
    pub concurrency: usize,
}

/// Core tile cache & seeding contract.
#[async_trait]
pub trait TileCacheEngine: Send + Sync + 'static {
    async fn get_or_render_tile(
        &self,
        ctx: &RequestContext,
        key: &TileCacheKey,
    ) -> GsResult<TileFetchResult>;

    async fn invalidate_bbox(
        &self,
        layer_id: LayerId,
        bbox: Option<BBox2D>,
    ) -> GsResult<u64>;

    async fn start_seed(
        &self,
        ctx: &RequestContext,
        req: TileJobRequest,
    ) -> GsResult<TaskId>;

    async fn start_truncate(
        &self,
        ctx: &RequestContext,
        req: TileJobRequest,
    ) -> GsResult<TaskId>;
}
