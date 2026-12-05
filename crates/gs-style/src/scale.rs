//! Exact OGC Scale Denominator <-> Web Mercator Zoom conversion utilities (`STY-07`, `B5`).
//!
//! Clean-room implementation from:
//! - OGC Symbology Encoding 1.1.0 (OGC 05-077r4 §7.2.4.6.9): standard rendering pixel = 0.28 mm
//! - Web Mercator (`EPSG:3857`) spherical circumference C = 2 * pi * 6378137 m
//!
//! Formulae:
//! - `Resolution(z, lat) = (C * cos(lat)) / (tile_size_px * 2^z)` [metres / pixel]
//! - `ScaleDenominator(z, lat) = Resolution(z, lat) / pixel_size_m`
//! - `z(scale, lat) = log2((C * cos(lat)) / (tile_size_px * pixel_size_m * scale))`
//!
//! Notice:
//! - MapLibre v8 vector tiles default to `512 px`, while classic WMS/WMTS grids use `256 px`.
//!   For identical ground resolution, `z_512 = z_256 - 1.0`.
//! - In Web Mercator, ground scale varies by `cos(lat)` (at 60° N/S, `cos(60°) = 0.5`, i.e. 1 full zoom level).

use crate::{ScaleRange, OGC_STANDARD_PIXEL_METRES};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// WGS84 / Web Mercator (`EPSG:3857`) semi-major axis in metres.
pub const WEB_MERCATOR_RADIUS_M: f64 = 6_378_137.0;

/// Equatorial circumference of the Web Mercator sphere (`2 * pi * 6378137.0` m).
pub const EARTH_EQUATORIAL_CIRCUMFERENCE_M: f64 = 2.0 * PI * WEB_MERCATOR_RADIUS_M;

/// Classic WMS / WMTS tile size in pixels (`256 px`).
pub const TILE_SIZE_256: u32 = 256;

/// MapLibre Style Spec v8 standard tile size in pixels (`512 px`).
pub const TILE_SIZE_512: u32 = 512;

/// Maximum practical Web Mercator latitude (degrees) where `cos(lat) > 0`.
pub const MAX_WEB_MERCATOR_LAT_DEG: f64 = 85.051_128_779_806_59;

/// Configuration parameters for OGC scale denominator <-> Web Mercator zoom conversions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScaleConversionConfig {
    /// Physical size of one display pixel in metres (OGC default: `0.00028` m = 0.28 mm).
    pub pixel_size_m: f64,
    /// Tile edge length in pixels (`256` for WMTS/WMS, `512` for MapLibre).
    pub tile_size_px: u32,
    /// Reference latitude in degrees (`0.0` = equator for static style conversion).
    pub reference_latitude_deg: f64,
}

impl Default for ScaleConversionConfig {
    fn default() -> Self {
        Self::maplibre_512()
    }
}

impl ScaleConversionConfig {
    /// Classic OGC / WMTS 256 px tile grid at the equator with 0.28 mm pixel size.
    #[must_use]
    pub const fn ogc_256() -> Self {
        Self {
            pixel_size_m: OGC_STANDARD_PIXEL_METRES,
            tile_size_px: TILE_SIZE_256,
            reference_latitude_deg: 0.0,
        }
    }

    /// MapLibre Style Spec v8 512 px tile grid at the equator with 0.28 mm pixel size.
    #[must_use]
    pub const fn maplibre_512() -> Self {
        Self {
            pixel_size_m: OGC_STANDARD_PIXEL_METRES,
            tile_size_px: TILE_SIZE_512,
            reference_latitude_deg: 0.0,
        }
    }

    /// Override reference latitude in degrees.
    #[must_use]
    pub const fn with_latitude_deg(mut self, latitude_deg: f64) -> Self {
        self.reference_latitude_deg = latitude_deg;
        self
    }

    /// Override tile size in pixels (e.g. `256` or `512`).
    #[must_use]
    pub const fn with_tile_size(mut self, tile_size_px: u32) -> Self {
        self.tile_size_px = tile_size_px;
        self
    }

    /// Override physical pixel size from a DPI value (e.g. `96.0` DPI -> `0.0254 / 96.0`).
    #[must_use]
    pub fn with_dpi(mut self, dpi: f64) -> Self {
        if dpi.is_finite() && dpi > 0.0 {
            self.pixel_size_m = dpi_to_pixel_size_m(dpi);
        }
        self
    }
}

/// Convert display DPI (dots per inch) to physical pixel size in metres (`0.0254 / dpi`).
#[must_use]
pub fn dpi_to_pixel_size_m(dpi: f64) -> f64 {
    0.0254 / dpi
}

/// Convert physical pixel size in metres to equivalent DPI (`0.0254 / pixel_size_m`).
///
/// For `OGC_STANDARD_PIXEL_METRES` (`0.00028` m), this returns `~90.7142857` DPI.
#[must_use]
pub fn pixel_size_m_to_dpi(pixel_size_m: f64) -> f64 {
    0.0254 / pixel_size_m
}

/// Compute Web Mercator cosine scale factor at `latitude_deg`.
///
/// Returns `None` if `latitude_deg` is non-finite or `|latitude_deg| >= 90.0`.
#[must_use]
pub fn latitude_cosine_factor(latitude_deg: f64) -> Option<f64> {
    if !latitude_deg.is_finite() || latitude_deg.abs() >= 90.0 {
        return None;
    }
    let cos_lat = latitude_deg.to_radians().cos();
    if cos_lat > 0.0 && cos_lat.is_finite() {
        Some(cos_lat)
    } else {
        None
    }
}

/// Compute Web Mercator ground resolution in metres per pixel at `(zoom, tile_size_px, latitude_deg)`.
#[must_use]
pub fn resolution_m_per_px(zoom: f64, tile_size_px: u32, latitude_deg: f64) -> f64 {
    if tile_size_px == 0 || !zoom.is_finite() {
        return f64::NAN;
    }
    let Some(cos_lat) = latitude_cosine_factor(latitude_deg) else {
        return f64::NAN;
    };
    (EARTH_EQUATORIAL_CIRCUMFERENCE_M * cos_lat) / (f64::from(tile_size_px) * 2.0_f64.powf(zoom))
}

/// Convert Web Mercator zoom level to OGC scale denominator with explicit tile size and latitude (`STY-07`).
///
/// Uses the OGC standard 0.28 mm rendering pixel (`OGC_STANDARD_PIXEL_METRES`).
#[must_use]
pub fn zoom_to_scale(zoom: f64, tile_size_px: u32, latitude_deg: f64) -> f64 {
    zoom_to_scale_with_config(
        zoom,
        &ScaleConversionConfig {
            pixel_size_m: OGC_STANDARD_PIXEL_METRES,
            tile_size_px,
            reference_latitude_deg: latitude_deg,
        },
    )
}

/// Convert Web Mercator zoom level to OGC scale denominator using full [`ScaleConversionConfig`].
#[must_use]
pub fn zoom_to_scale_with_config(zoom: f64, cfg: &ScaleConversionConfig) -> f64 {
    if !cfg.pixel_size_m.is_finite() || cfg.pixel_size_m <= 0.0 {
        return f64::NAN;
    }
    let res = resolution_m_per_px(zoom, cfg.tile_size_px, cfg.reference_latitude_deg);
    res / cfg.pixel_size_m
}

/// Convert an OGC scale denominator to a Web Mercator zoom level with explicit tile size and latitude (`STY-07`).
///
/// Returns `None` for non-positive/non-finite scale denominators, zero tile size, or polar latitudes (`|lat| >= 90°`).
#[must_use]
pub fn scale_to_zoom(scale_denominator: f64, tile_size_px: u32, latitude_deg: f64) -> Option<f64> {
    scale_to_zoom_with_config(
        scale_denominator,
        &ScaleConversionConfig {
            pixel_size_m: OGC_STANDARD_PIXEL_METRES,
            tile_size_px,
            reference_latitude_deg: latitude_deg,
        },
    )
}

/// Convert an OGC scale denominator to a Web Mercator zoom level using full [`ScaleConversionConfig`].
#[must_use]
pub fn scale_to_zoom_with_config(
    scale_denominator: f64,
    cfg: &ScaleConversionConfig,
) -> Option<f64> {
    if !scale_denominator.is_finite()
        || scale_denominator <= 0.0
        || cfg.tile_size_px == 0
        || !cfg.pixel_size_m.is_finite()
        || cfg.pixel_size_m <= 0.0
    {
        return None;
    }
    let cos_lat = latitude_cosine_factor(cfg.reference_latitude_deg)?;
    let numerator = EARTH_EQUATORIAL_CIRCUMFERENCE_M * cos_lat;
    let denominator = f64::from(cfg.tile_size_px) * cfg.pixel_size_m * scale_denominator;
    let ratio = numerator / denominator;
    if ratio.is_finite() && ratio > 0.0 {
        Some(ratio.log2())
    } else {
        None
    }
}

/// Convert an SLD [`ScaleRange`] (`[min_denominator, max_denominator)`) into a MapLibre `(minzoom, maxzoom)` pair.
///
/// Note the scale-to-zoom inversion:
/// - `MaxScaleDenominator` (zoomed out limit) maps to `minzoom` (clamped to `>= 0.0`).
/// - `MinScaleDenominator` (zoomed in limit) maps to `maxzoom` (clamped to `[0.0, 24.0]`).
#[must_use]
pub fn scale_range_to_zoom_range(
    range: ScaleRange,
    cfg: &ScaleConversionConfig,
) -> (Option<f64>, Option<f64>) {
    let minzoom = range
        .max_denominator
        .and_then(|max_s| scale_to_zoom_with_config(max_s, cfg))
        .map(|z| z.clamp(0.0, 24.0));
    let maxzoom = range
        .min_denominator
        .and_then(|min_s| scale_to_zoom_with_config(min_s, cfg))
        .map(|z| z.clamp(0.0, 24.0));
    (minzoom, maxzoom)
}

/// Convert a MapLibre `(minzoom, maxzoom)` pair into an SLD [`ScaleRange`] (`[min_denominator, max_denominator)`).
///
/// Note the zoom-to-scale inversion:
/// - `maxzoom` (zoomed in limit) maps to `min_denominator`.
/// - `minzoom` (zoomed out limit) maps to `max_denominator`.
#[must_use]
pub fn zoom_range_to_scale_range(
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
    cfg: &ScaleConversionConfig,
) -> ScaleRange {
    let min_denominator = maxzoom.map(|z| zoom_to_scale_with_config(z, cfg));
    let max_denominator = minzoom.map(|z| zoom_to_scale_with_config(z, cfg));
    ScaleRange {
        min_denominator: min_denominator.filter(|v| v.is_finite() && *v > 0.0),
        max_denominator: max_denominator.filter(|v| v.is_finite() && *v > 0.0),
    }
}

impl ScaleRange {
    /// Returns `true` when neither minimum nor maximum scale denominator is constrained.
    #[must_use]
    pub const fn is_unbounded(&self) -> bool {
        self.min_denominator.is_none() && self.max_denominator.is_none()
    }

    /// Evaluate whether `scale_denominator` falls within OGC `[min, max)` bounds.
    ///
    /// Per OGC SE 1.1 §10.2: `MinScaleDenominator` is inclusive (`scale >= min`)
    /// and `MaxScaleDenominator` is exclusive (`scale < max`).
    #[must_use]
    pub fn matches(&self, scale_denominator: f64) -> bool {
        if !scale_denominator.is_finite() || scale_denominator <= 0.0 {
            return false;
        }
        if let Some(min) = self.min_denominator {
            if scale_denominator < min {
                return false;
            }
        }
        if let Some(max) = self.max_denominator {
            if scale_denominator >= max {
                return false;
            }
        }
        true
    }

    /// Convert to `(minzoom, maxzoom)` using the supplied [`ScaleConversionConfig`].
    #[must_use]
    pub fn to_zoom_range(&self, cfg: &ScaleConversionConfig) -> (Option<f64>, Option<f64>) {
        scale_range_to_zoom_range(*self, cfg)
    }

    /// Construct from MapLibre `(minzoom, maxzoom)` using the supplied [`ScaleConversionConfig`].
    #[must_use]
    pub fn from_zoom_range(
        minzoom: Option<f64>,
        maxzoom: Option<f64>,
        cfg: &ScaleConversionConfig,
    ) -> Self {
        zoom_range_to_scale_range(minzoom, maxzoom, cfg)
    }
}
