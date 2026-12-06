//! GeoServer-RS Built-In Tile Cache Engine (`gs-tilecache`, `TILE-01`..`TILE-19`).
//!
//! Clean-room implementation based on:
//! - OGC 17-083r4 (OGC Two Dimensional Tile Matrix Set and Tile Set Metadata 2.0)
//! - OGC 07-057r7 (WMTS 1.0.0), OSGeo TMS 1.0, TileJSON 3.0, MBTiles 1.3
//! - Tianditu CGCS2000 (`EPSG:4490`) 20-level standard tile pyramid specification
//! - RFC 9110 / RFC 9111 HTTP caching & conditional validation (`ETag`, `Last-Modified`, `304`)
//!
//! Features:
//! - Built-in `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`), Tianditu `CGCS2000`
//!   (`EPSG:4490`), custom [`GridSetBuilder`], and OGC 2D TileMatrixSet JSON serialization.
//! - Parameter filter whitelists (`STYLES`, `TIME`, `ELEVATION`, `CQL_FILTER`, `ENV`) and
//!   ACL-aware role-partitioned cache keys or bypass (`TILE-18`).
//! - Two-tier L1 (`moka`) + L2 (`object_store` GWC/XYZ/cloud URI & SQLite MBTiles) engine with
//!   Singleflight 3x3 metatile coalescing, empty-tile deduplication, disk quota eviction, and
//!   Prometheus metrics.
//! - Resumable background Seed & Truncate jobs via `BackgroundTaskRegistry` + automatic
//!   `CatalogEvent` spatial invalidation (`FeaturesMutated`, `StyleChanged`, `LayerChanged`).
//! - WMS `tiled=true` grid alignment detector & cache interceptor + pre-tiled PMTiles/MBTiles passthrough.

pub mod config;
pub mod engine;
pub mod gridset;
pub mod http_cache;
pub mod jobs;
pub mod metatile;
pub mod quota;
pub mod storage;
pub mod wms_bridge;

pub use config::{
    compute_params_hash, compute_role_partition_id, resolve_acl_cache_policy, AclCacheConfig,
    AclCacheResolution, AclCacheStrategy, ParameterEvalResult, ParameterFilterRule,
    ParameterFilterSet, TileCacheKey, TileLayerConfig, UnmatchedParamPolicy,
    STANDARD_FILTER_PARAMS,
};
pub use engine::{
    CachedTileEntry, DefaultTileCacheEngine, MapRendererTileDelegate, MetaTileRenderRequest,
    TileCacheEngine, TileCacheEngineBuilder, TileCacheEngineConfig, TileCacheTier, TileFetchResult,
    TileLookupRequest, TileRenderDelegate, TileResponse,
};
pub use gridset::{
    crs_equivalent, GridSet, GridSetBuilder, GridSetRegistry, MetaTileSpec, MetaTileSubTile,
    OgcBoundingBox, OgcTileMatrix, OgcTileMatrixSet, TileMatrix, TileRange,
    EARTH_SEMI_MAJOR_AXIS_M, GRIDSET_CGCS2000, GRIDSET_WEB_MERCATOR_QUAD, GRIDSET_WORLD_CRS84_QUAD,
    METRES_PER_DEGREE_EQUATOR, WEB_MERCATOR_HALF_EXTENT_M,
};
pub use http_cache::{
    compute_etag, evaluate_conditional, format_http_date, parse_http_date, CacheControlPolicy,
    ConditionalHeaders, ConditionalOutcome, TileHttpHeaders,
};
pub use jobs::{
    CheckpointStore, InMemoryCheckpointStore, ObjectStoreCheckpointStore, TileJobCheckpoint,
    TileJobKind, TileJobRequest, TileJobSummary,
};
pub use metatile::{
    encode_rgba_png, is_blank_tile_bytes, is_rgba_fully_opaque, is_rgba_transparent_blank,
    slice_metatile, SlicedTile,
};
pub use quota::{
    DiskQuotaConfig, DiskQuotaTracker, EvictionPolicy, TileCacheMetrics, TileCacheStatsSnapshot,
};
pub use storage::{
    format_extension, parse_blob_store_uri, BlobStoreProvider, L2StoreConfig, MbtilesTileBackend,
    ObjectStoreTileBackend, ParsedBlobUri, StoredTile, TileBlobStore, TilePathLayout,
};
pub use wms_bridge::{
    AlignmentMissReason, WmsAlignmentConfig, WmsAlignmentResult, WmsCacheInterceptor, WmsTileProbe,
};
