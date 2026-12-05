//! GeoServer-RS Pure-Rust Data Store Drivers (`gs-stores`).
//!
//! Clean-room implementations covering:
//! - Vector: PostGIS, GeoPackage, Shapefile, GeoJSON / GeoJSONSeq, FlatGeobuf, CSV, Memory
//! - Raster: GeoTIFF / Cloud-Optimized GeoTIFF (COG), WorldFile images, ImageMosaic (directory / STAC)
//! - Pre-tiled: PMTiles, MBTiles, Remote XYZ / TileJSON
//! - Cascading: Remote WMS, WMTS, WFS (guarded by `gs_security::OutboundUrlGuard`)

use gs_kernel::{ModuleCategory, ModuleStatus};
use gs_store_api::StoreFactoryRegistry;

/// Canonical store type identifiers registered by `gs-stores`.
pub mod store_types {
    pub const POSTGIS: &str = "postgis";
    pub const GEOPACKAGE: &str = "gpkg";
    pub const SHAPEFILE: &str = "shapefile";
    pub const GEOJSON: &str = "geojson";
    pub const FLATGEOBUF: &str = "flatgeobuf";
    pub const CSV: &str = "csv";
    pub const MEMORY: &str = "memory";
    pub const COG: &str = "cog";
    pub const GEOTIFF: &str = "geotiff";
    pub const IMAGE_MOSAIC: &str = "mosaic";
    pub const PMTILES: &str = "pmtiles";
    pub const MBTILES: &str = "mbtiles";
    pub const REMOTE_WMS: &str = "wms";
    pub const REMOTE_WMTS: &str = "wmts";
    pub const REMOTE_WFS: &str = "wfs";
    pub const REMOTE_XYZ: &str = "xyz";
}

/// Register all built-in pure-Rust store factories into `registry`.
pub fn register_builtin_stores(_registry: &StoreFactoryRegistry) {
    // Populated by Wave 1 store driver implementations.
}

/// Return module status descriptor for `gs-stores`.
#[must_use]
pub fn module_status() -> ModuleStatus {
    ModuleStatus {
        id: "gs-stores".to_owned(),
        name: "GeoServer-RS Built-in Stores".to_owned(),
        component: "gs-stores".to_owned(),
        category: ModuleCategory::Store,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        is_available: true,
        is_enabled: true,
        message: Some("Pure-Rust vector, raster, tile, mosaic, and cascading store drivers".to_owned()),
        standards: vec![
            "OGC GeoPackage 1.3".to_owned(),
            "OGC GeoTIFF 1.1 / COG".to_owned(),
            "RFC 7946 GeoJSON".to_owned(),
            "FlatGeobuf".to_owned(),
            "PMTiles v3".to_owned(),
        ],
    }
}
