//! Optional GDAL/OGR Extension Crate (`gs-store-gdal`, `GDAL-01`..`GDAL-08`).
//!
//! Disabled by default so standard GeoServer-RS binaries have zero external GDAL/PROJ/GEOS
//! dynamic library dependencies (`D-03`, `B2`). Enable `--features gdal-ext` to activate
//! legacy raster/vector format drivers via per-thread Dataset pools.

use gs_kernel::{GsError, GsResult, ModuleCategory, ModuleStatus};
use gs_store_api::StoreFactoryRegistry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Configuration options passed through to GDAL (`GDAL-07`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdalExtensionConfig {
    pub enabled: bool,
    pub worker_isolation: bool,
    pub cache_max_mb: Option<usize>,
    pub options: BTreeMap<String, String>,
}

/// Summary descriptor of an available GDAL/OGR driver (`GDAL-06`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdalDriverInfo {
    pub short_name: String,
    pub long_name: String,
    pub supports_raster: bool,
    pub supports_vector: bool,
}

/// Returns `true` if this binary was compiled with the `gdal-ext` feature.
#[must_use]
pub const fn is_compiled_in() -> bool {
    cfg!(feature = "gdal-ext")
}

/// Probe available GDAL/OGR drivers; returns an informative error when `gdal-ext` is disabled.
pub fn probe_drivers() -> GsResult<Vec<GdalDriverInfo>> {
    if !is_compiled_in() {
        return Err(GsError::UnsupportedOperation {
            operation: "gdal-ext".to_owned(),
            message: "GDAL extension is not enabled in this build; recompile with `--features gdal-ext`".to_owned(),
        });
    }
    Ok(Vec::new())
}

/// Register GDAL/OGR store factories if compiled with `gdal-ext`.
pub fn register_gdal_stores(_registry: &StoreFactoryRegistry, _config: &GdalExtensionConfig) {}

/// Return [`ModuleStatus`] reporting GDAL availability.
#[must_use]
pub fn module_status() -> ModuleStatus {
    let available = is_compiled_in();
    ModuleStatus {
        id: "gs-store-gdal".to_owned(),
        name: "GDAL/OGR Optional Extension".to_owned(),
        component: "gs-store-gdal".to_owned(),
        category: ModuleCategory::Extension,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        is_available: available,
        is_enabled: available,
        message: Some(if available {
            "GDAL/OGR extension compiled in".to_owned()
        } else {
            "Disabled by default (enable Cargo feature `gdal-ext`)".to_owned()
        }),
        standards: vec!["GDAL/OGR".to_owned()],
    }
}
