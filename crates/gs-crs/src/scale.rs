//! Unit conversions, OGC scale denominator, and Web Mercator zoom math (`CRS-16`, B5).
//!
//! Clean-room implementation based on:
//! - OGC Symbology Encoding 1.1.0 §10.2 (standardized rendering pixel size = 0.28 mm)
//! - OGC WMS 1.3.0 §7.2.4.6.9 (scale denominator calculation)
//! - OGC WMTS 1.0.0 Annex E (GoogleMapsCompatible / WebMercatorQuad scale denominators)

use crate::types::CrsUnit;
use gs_kernel::{BBox2D, GsError, GsResult};
use std::f64::consts::PI;

/// WGS 84 semi-major axis (equatorial radius) in metres.
pub const WGS84_SEMI_MAJOR_M: f64 = 6_378_137.0;

/// WGS 84 equatorial circumference (`2 * pi * a`) in metres (~40,075,016.6856 m).
pub const WGS84_EQUATORIAL_CIRCUMFERENCE_M: f64 = 2.0 * PI * WGS84_SEMI_MAJOR_M;

/// Metres per degree of longitude at the WGS 84 equator (~111,319.4908 m/deg).
pub const METERS_PER_DEGREE_EQUATOR: f64 = WGS84_EQUATORIAL_CIRCUMFERENCE_M / 360.0;

/// OGC standardized rendering pixel size in metres (0.28 mm = 0.00028 m, ~90.7143 DPI).
pub const OGC_STANDARD_PIXEL_SIZE_M: f64 = 0.00028;

/// Metres per international inch (exact: 25.4 mm).
pub const METERS_PER_INCH: f64 = 0.0254;

/// OGC standardized DPI corresponding to 0.28 mm pixel size (~90.7142857 DPI).
pub const OGC_STANDARD_DPI: f64 = METERS_PER_INCH / OGC_STANDARD_PIXEL_SIZE_M;

/// International foot in metres (exact: 0.3048 m).
pub const METERS_PER_FOOT: f64 = 0.3048;

/// US survey foot in metres (exact: 1200 / 3937 m).
pub const METERS_PER_US_SURVEY_FOOT: f64 = 1200.0 / 3937.0;

/// Pixel size in metres for a given DPI (defaults to OGC 0.28 mm when `dpi` is `None`).
pub fn pixel_size_meters(dpi: Option<f64>) -> GsResult<f64> {
    match dpi {
        None => Ok(OGC_STANDARD_PIXEL_SIZE_M),
        Some(d) if d.is_finite() && d > 0.0 => Ok(METERS_PER_INCH / d),
        Some(d) => Err(GsError::InvalidParameter {
            locator: "dpi".to_owned(),
            message: format!("DPI must be positive and finite, got {d}"),
        }),
    }
}

/// Exact metres per unit for linear units, or equatorial metres per degree for [`CrsUnit::Degree`].
#[must_use]
pub const fn unit_to_meters_equator(unit: CrsUnit) -> f64 {
    match unit {
        CrsUnit::Metre => 1.0,
        CrsUnit::Foot => METERS_PER_FOOT,
        CrsUnit::UsSurveyFoot => METERS_PER_US_SURVEY_FOOT,
        CrsUnit::Degree => METERS_PER_DEGREE_EQUATOR,
    }
}

/// Metres per degree of longitude at a given latitude in degrees (cosine-adjusted).
/// Clamps `|cos(lat)|` to a tiny positive floor near the poles to avoid zero division.
#[must_use]
pub fn meters_per_degree_at_latitude(latitude_deg: f64) -> f64 {
    let clamped_lat = latitude_deg.clamp(-89.9999, 89.9999);
    METERS_PER_DEGREE_EQUATOR * clamped_lat.to_radians().cos().abs().max(1e-6)
}

/// Convert a scalar distance between linear [`CrsUnit`]s.
///
/// Rejects angular [`CrsUnit::Degree`] because degree-to-metre conversion is latitude-dependent;
/// use [`degrees_to_meters_at_latitude`] or [`meters_to_degrees_at_latitude`] instead.
pub fn convert_linear_units(value: f64, from: CrsUnit, to: CrsUnit) -> GsResult<f64> {
    if !value.is_finite() {
        return Err(GsError::InvalidParameter {
            locator: "value".to_owned(),
            message: "distance value must be finite".to_owned(),
        });
    }
    if from.is_angular() || to.is_angular() {
        return Err(GsError::Crs {
            message: format!(
                "cannot convert directly between linear and angular units ({from:?} -> {to:?}) without latitude"
            ),
            code: None,
        });
    }
    if from == to {
        return Ok(value);
    }
    let meters = value * unit_to_meters_equator(from);
    Ok(meters / unit_to_meters_equator(to))
}

/// Convert degrees of longitude/arc to metres at a specified latitude.
#[must_use]
pub fn degrees_to_meters_at_latitude(degrees: f64, latitude_deg: f64) -> f64 {
    degrees * meters_per_degree_at_latitude(latitude_deg)
}

/// Convert metres to degrees of longitude at a specified latitude.
#[must_use]
pub fn meters_to_degrees_at_latitude(meters: f64, latitude_deg: f64) -> f64 {
    meters / meters_per_degree_at_latitude(latitude_deg)
}

/// Compute the OGC scale denominator for a map viewport (`CRS-16`).
///
/// Follows OGC WMS 1.3.0 §7.2.4.6.9 & Symbology Encoding 1.1.0 §10.2:
/// - `bbox`: map extent in internal East-North (`X/Lon, Y/Lat`) order.
/// - `width_px`, `height_px`: image dimensions in pixels (must be > 0).
/// - `unit`: coordinate unit of `bbox`.
/// - `dpi`: rendering DPI; `None` uses the OGC standardized 0.28 mm pixel size (~90.7143 DPI).
/// - `latitude_deg`: optional reference latitude in degrees for geographic (`Degree`) CRSs
///   or latitude-corrected Web Mercator scale calculations; when `None` for `Degree`, uses the
///   bounding box center latitude `(min_y + max_y) / 2.0`.
pub fn scale_denominator_ogc(
    bbox: BBox2D,
    width_px: u32,
    height_px: u32,
    unit: CrsUnit,
    dpi: Option<f64>,
    latitude_deg: Option<f64>,
) -> GsResult<f64> {
    if width_px == 0 || height_px == 0 {
        return Err(GsError::InvalidParameter {
            locator: "WIDTH/HEIGHT".to_owned(),
            message: format!("viewport dimensions must be non-zero, got {width_px}x{height_px}"),
        });
    }

    let pixel_m = pixel_size_meters(dpi)?;
    let dx = bbox.width();
    let dy = bbox.height();
    if dx <= 0.0 || dy <= 0.0 {
        return Err(GsError::InvalidParameter {
            locator: "BBOX".to_owned(),
            message: "bounding box must have positive width and height".to_owned(),
        });
    }

    let meters_per_pixel = match unit {
        CrsUnit::Metre | CrsUnit::Foot | CrsUnit::UsSurveyFoot => {
            let factor = unit_to_meters_equator(unit);
            let res_x = (dx * factor) / f64::from(width_px);
            let res_y = (dy * factor) / f64::from(height_px);
            let base_res = 0.5 * (res_x + res_y);
            // If an explicit latitude is provided for Mercator-style ground-scale adjustment,
            // scale by cos(lat) (Mercator stretches distances by 1 / cos(lat)).
            match latitude_deg {
                Some(lat) => base_res * lat.clamp(-85.05112878, 85.05112878).to_radians().cos(),
                None => base_res,
            }
        }
        CrsUnit::Degree => {
            let ref_lat = latitude_deg.unwrap_or(0.5 * (bbox.min_y + bbox.max_y));
            let res_x_m = (dx * meters_per_degree_at_latitude(ref_lat)) / f64::from(width_px);
            let res_y_m = (dy * METERS_PER_DEGREE_EQUATOR) / f64::from(height_px);
            0.5 * (res_x_m + res_y_m)
        }
    };

    Ok(meters_per_pixel / pixel_m)
}

/// Compute OGC scale denominator directly from ground resolution in metres per pixel.
pub fn scale_denominator_from_resolution(meters_per_pixel: f64, dpi: Option<f64>) -> GsResult<f64> {
    if !meters_per_pixel.is_finite() || meters_per_pixel <= 0.0 {
        return Err(GsError::InvalidParameter {
            locator: "resolution".to_owned(),
            message: format!("resolution must be positive and finite, got {meters_per_pixel}"),
        });
    }
    let pixel_m = pixel_size_meters(dpi)?;
    Ok(meters_per_pixel / pixel_m)
}

/// Convert a Web Mercator / MapLibre zoom level into an OGC scale denominator (`CRS-16`, B5).
///
/// Accounts for `tile_size` (typically `256` for WMTS/XYZ or `512` for MapLibre GL),
/// `latitude_deg` (0.0 at equator), and optional `dpi` (`None` = OGC 0.28 mm).
pub fn zoom_to_scale_denominator(
    zoom: f64,
    tile_size: u32,
    latitude_deg: f64,
    dpi: Option<f64>,
) -> GsResult<f64> {
    if !zoom.is_finite() {
        return Err(GsError::InvalidParameter {
            locator: "zoom".to_owned(),
            message: "zoom level must be finite".to_owned(),
        });
    }
    if tile_size == 0 {
        return Err(GsError::InvalidParameter {
            locator: "tile_size".to_owned(),
            message: "tile_size must be non-zero".to_owned(),
        });
    }
    let pixel_m = pixel_size_meters(dpi)?;
    let cos_lat = latitude_deg
        .clamp(-85.05112878, 85.05112878)
        .to_radians()
        .cos();
    let meters_per_pixel =
        (WGS84_EQUATORIAL_CIRCUMFERENCE_M * cos_lat) / (f64::from(tile_size) * 2.0_f64.powf(zoom));
    Ok(meters_per_pixel / pixel_m)
}

/// Convert an OGC scale denominator into a Web Mercator / MapLibre zoom level (`CRS-16`, B5).
pub fn scale_denominator_to_zoom(
    scale_denominator: f64,
    tile_size: u32,
    latitude_deg: f64,
    dpi: Option<f64>,
) -> GsResult<f64> {
    if !scale_denominator.is_finite() || scale_denominator <= 0.0 {
        return Err(GsError::InvalidParameter {
            locator: "scale_denominator".to_owned(),
            message: format!(
                "scale denominator must be positive and finite, got {scale_denominator}"
            ),
        });
    }
    if tile_size == 0 {
        return Err(GsError::InvalidParameter {
            locator: "tile_size".to_owned(),
            message: "tile_size must be non-zero".to_owned(),
        });
    }
    let pixel_m = pixel_size_meters(dpi)?;
    let cos_lat = latitude_deg
        .clamp(-85.05112878, 85.05112878)
        .to_radians()
        .cos();
    let meters_per_pixel = scale_denominator * pixel_m;
    let world_pixels = (WGS84_EQUATORIAL_CIRCUMFERENCE_M * cos_lat) / meters_per_pixel;
    Ok((world_pixels / f64::from(tile_size)).log2())
}
