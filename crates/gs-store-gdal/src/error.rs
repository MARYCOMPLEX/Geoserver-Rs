//! Structured error helpers for the optional GDAL/OGR extension (`GDAL-01`, `RAS-10`).
//!
//! Clean-room implementation based on GeoServer-RS error conventions (`gs-kernel`)
//! and OGC Web Services exception semantics.

use gs_kernel::GsError;

/// Cargo feature flag enabling the GDAL/OGR adapter architecture.
pub const GDAL_EXT_FEATURE: &str = "gdal-ext";

/// Recommended Cargo invocation to rebuild GeoServer-RS with GDAL support enabled.
pub const GDAL_REBUILD_HINT: &str = "cargo build --features gdal-ext";

/// Build a structured [`GsError::UnsupportedOperation`] explaining why a GDAL/OGR
/// operation is unavailable in the default build and how to enable `gdal-ext`.
#[must_use]
pub fn gdal_disabled_error(operation: impl Into<String>) -> GsError {
    let op = operation.into();
    GsError::UnsupportedOperation {
        operation: op.clone(),
        message: format!(
            "GDAL/OGR extension is disabled in this build (default builds carry zero external \
             GDAL/PROJ/GEOS dynamic library dependencies). Operation '{op}' requires rebuilding \
             with `--features {GDAL_EXT_FEATURE}` (e.g. `{GDAL_REBUILD_HINT}` or \
             `cargo build -p gs-server --features {GDAL_EXT_FEATURE}`)."
        ),
    }
}

/// Build a structured [`GsError::Config`] when `gdal-ext` is compiled in but
/// turned off via runtime configuration (e.g. safe mode or `enabled = false`).
#[must_use]
pub fn gdal_runtime_disabled_error(operation: impl Into<String>) -> GsError {
    let op = operation.into();
    GsError::Config {
        message: format!(
            "GDAL/OGR extension is compiled in but disabled by runtime configuration \
             (`gdal.enabled = false` or safe mode); cannot execute '{op}'."
        ),
    }
}

/// Build a structured [`GsError::UnsupportedFormat`] informing callers that a legacy
/// raster/vector format or compression codec requires `--features gdal-ext` (`RAS-10`, `R2`).
#[must_use]
pub fn unsupported_format_needs_gdal(
    format: impl Into<String>,
    detail: impl Into<String>,
) -> GsError {
    let fmt = format.into();
    let why = detail.into();
    GsError::UnsupportedFormat {
        format: fmt.clone(),
        message: format!(
            "format '{fmt}' is not handled by the pure-Rust core ({why}); enable the optional \
             GDAL extension by rebuilding with `--features {GDAL_EXT_FEATURE}`."
        ),
    }
}

/// Build a [`GsError::Store`] wrapping a GDAL/OGR driver failure.
#[must_use]
pub fn gdal_store_error(message: impl Into<String>) -> GsError {
    GsError::Store {
        message: message.into(),
    }
}

/// Build a [`GsError::ExternalService`] wrapping an isolated GDAL worker IPC failure.
#[must_use]
pub fn gdal_worker_error(message: impl Into<String>) -> GsError {
    GsError::ExternalService {
        message: format!("GDAL worker IPC error: {}", message.into()),
    }
}
