//! GeoServer-RS Pure-Rust Data Store Drivers (`gs-stores`).
//!
//! Clean-room implementations (D-11, `Apache-2.0 OR MIT`) built from OGC standards covering:
//! - Vector: PostGIS, GeoPackage 1.3, Shapefile, GeoJSON / GeoJSONSeq, FlatGeobuf, CSV, Memory, GeoParquet
//! - Raster: GeoTIFF / Cloud-Optimized GeoTIFF (COG), WorldFile (PNG/JPEG/WebP), ImageMosaic (directory / STAC)
//! - Pre-tiled: PMTiles v3, MBTiles 1.3, Remote XYZ / TileJSON
//! - Cascading: Remote WMS, WMTS, WFS (guarded by `gs_security::OutboundUrlGuard` + circuit breaker)

pub mod cascade;
pub mod common;
pub mod mosaic;
pub mod raster;
pub mod tile;
pub mod vector;

use gs_kernel::{ModuleCategory, ModuleStatus};
use gs_store_api::StoreFactoryRegistry;
use std::sync::Arc;

/// Canonical store type identifiers registered by `gs-stores`.
pub mod store_types {
    pub const POSTGIS: &str = "postgis";
    pub const GEOPACKAGE: &str = "gpkg";
    pub const SHAPEFILE: &str = "shapefile";
    pub const GEOJSON: &str = "geojson";
    pub const FLATGEOBUF: &str = "flatgeobuf";
    pub const CSV: &str = "csv";
    pub const MEMORY: &str = "memory";
    pub const GEOPARQUET: &str = "geoparquet";
    pub const COG: &str = "cog";
    pub const GEOTIFF: &str = "geotiff";
    pub const WORLDFILE: &str = "worldfile";
    pub const IMAGE_MOSAIC: &str = "mosaic";
    pub const PMTILES: &str = "pmtiles";
    pub const MBTILES: &str = "mbtiles";
    pub const REMOTE_WMS: &str = "wms";
    pub const REMOTE_WMTS: &str = "wmts";
    pub const REMOTE_WFS: &str = "wfs";
    pub const REMOTE_XYZ: &str = "xyz";
}

/// Register all built-in pure-Rust store factories into `registry` (shared-ref signature).
pub fn register_builtin_stores(registry: &StoreFactoryRegistry) {
    // Vector stores
    registry.register(Arc::new(vector::PostGisStoreFactory));
    registry.register(Arc::new(vector::GeoPackageStoreFactory));
    registry.register(Arc::new(vector::ShapefileStoreFactory));
    registry.register(Arc::new(vector::GeoJsonStoreFactory));
    registry.register(Arc::new(vector::FlatGeobufStoreFactory));
    registry.register(Arc::new(vector::CsvStoreFactory));
    registry.register(Arc::new(vector::MemoryStoreFactory));
    registry.register(Arc::new(vector::GeoParquetStoreFactory));

    // Raster stores
    registry.register(Arc::new(raster::GeoTiffStoreFactory));
    registry.register(Arc::new(raster::CogStoreFactory));
    registry.register(Arc::new(raster::WorldFileStoreFactory));

    // Pre-tiled archives
    registry.register(Arc::new(tile::PmTilesStoreFactory));
    registry.register(Arc::new(tile::MbTilesStoreFactory));

    // Mosaic / STAC
    registry.register(Arc::new(mosaic::MosaicStoreFactory));

    // Cascading remote OGC & XYZ
    registry.register(Arc::new(cascade::CascadingWmsFactory));
    registry.register(Arc::new(cascade::CascadingWmtsFactory));
    registry.register(Arc::new(cascade::CascadingWfsFactory));
    registry.register(Arc::new(cascade::RemoteXyzStoreFactory));
}

/// Register all built-in pure-Rust store factories into `registry` (`&mut` signature).
pub fn register_builtin_factories(registry: &mut StoreFactoryRegistry) {
    register_builtin_stores(registry);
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
        message: Some(
            "Pure-Rust vector, raster, tile, mosaic, and cascading store drivers".to_owned(),
        ),
        standards: vec![
            "OGC GeoPackage 1.3".to_owned(),
            "OGC GeoTIFF 1.1 / COG".to_owned(),
            "RFC 7946 GeoJSON / RFC 8142 GeoJSONSeq".to_owned(),
            "FlatGeobuf v3".to_owned(),
            "GeoParquet 1.0/1.1".to_owned(),
            "PMTiles v3 / MBTiles 1.3".to_owned(),
            "STAC 1.0.0 ImageMosaic".to_owned(),
            "OGC WMS / WMTS / WFS Cascade".to_owned(),
        ],
    }
}
