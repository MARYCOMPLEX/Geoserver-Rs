//! Available GDAL/OGR driver enumerator (`GDAL-06`).

use crate::backend::GdalDriverBackend;
use crate::config::GdalRuntimeConfig;
use crate::driver_info::{GdalDriverDetails, GdalDriverInfo};
use gs_kernel::GsResult;
use std::sync::Arc;

/// Enumerates and filters available GDAL/OGR drivers exposed by a [`GdalDriverBackend`] (`GDAL-06`).
#[derive(Debug, Clone)]
pub struct GdalDriverEnumerator {
    backend: Arc<dyn GdalDriverBackend>,
}

impl GdalDriverEnumerator {
    /// Construct a new enumerator over `backend`.
    #[must_use]
    pub fn new(backend: Arc<dyn GdalDriverBackend>) -> Self {
        Self { backend }
    }

    /// Return the backend version string reported by GDAL.
    #[must_use]
    pub fn gdal_version(&self) -> String {
        self.backend.gdal_version()
    }

    /// Enumerate all available GDAL/OGR drivers sorted by `short_name`.
    pub fn enumerate_all(&self) -> GsResult<Vec<GdalDriverDetails>> {
        let mut drivers = self.backend.enumerate_drivers()?;
        drivers.sort_by(|a, b| {
            a.info
                .short_name
                .to_ascii_lowercase()
                .cmp(&b.info.short_name.to_ascii_lowercase())
        });
        Ok(drivers)
    }

    /// Enumerate drivers allowed by `config.allowed_drivers` and `config.denied_drivers`.
    pub fn enumerate_filtered(&self, config: &GdalRuntimeConfig) -> GsResult<Vec<GdalDriverDetails>> {
        config.validate()?;
        let all = self.enumerate_all()?;
        Ok(all
            .into_iter()
            .filter(|d| config.is_driver_permitted(d.short_name()))
            .collect())
    }

    /// Enumerate compact [`GdalDriverInfo`] descriptors for all drivers.
    pub fn enumerate_summaries(&self) -> GsResult<Vec<GdalDriverInfo>> {
        Ok(self
            .enumerate_all()?
            .into_iter()
            .map(|d| d.info)
            .collect())
    }

    /// Enumerate drivers supporting raster coverages.
    pub fn enumerate_raster(&self) -> GsResult<Vec<GdalDriverInfo>> {
        Ok(self
            .enumerate_all()?
            .into_iter()
            .filter(|d| d.info.supports_raster)
            .map(|d| d.info)
            .collect())
    }

    /// Enumerate drivers supporting OGR vector layers.
    pub fn enumerate_vector(&self) -> GsResult<Vec<GdalDriverInfo>> {
        Ok(self
            .enumerate_all()?
            .into_iter()
            .filter(|d| d.info.supports_vector)
            .map(|d| d.info)
            .collect())
    }

    /// Look up one driver by short name (case-insensitive).
    pub fn find_by_short_name(&self, short_name: &str) -> GsResult<Option<GdalDriverDetails>> {
        let needle = short_name.trim();
        if needle.is_empty() {
            return Ok(None);
        }
        Ok(self
            .enumerate_all()?
            .into_iter()
            .find(|d| d.info.short_name.eq_ignore_ascii_case(needle)))
    }

    /// Find all drivers matching a given file extension (e.g. `".jp2"` or `"nc"`).
    pub fn find_by_extension(&self, ext: &str) -> GsResult<Vec<GdalDriverDetails>> {
        Ok(self
            .enumerate_all()?
            .into_iter()
            .filter(|d| d.matches_extension(ext))
            .collect())
    }
}
