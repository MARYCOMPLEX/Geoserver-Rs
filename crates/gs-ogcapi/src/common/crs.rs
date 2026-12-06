//! OGC API CRS Extension helpers (`crs`, `bbox-crs`, `Content-Crs` header, axis order & transforms) (`OAC-07`).
//!
//! References:
//! - OGC API - Features Part 2: Coordinate Reference Systems by Reference (OGC 18-058r1)
//! - OGC Topic 2 / ISO 19111 CRS URI conventions

use geo::MapCoords;
use geo_types::{Coord, Geometry};
use gs_crs::{AxisOrder, CrsRef, CrsRegistry};
use gs_kernel::{BBox2D, GsError, GsResult};
use std::sync::Arc;

/// Canonical OGC HTTP URI for WGS84 Lon/Lat (`CRS84`).
pub const CRS84_URI: &str = "http://www.opengis.net/def/crs/OGC/1.3/CRS84";
/// Canonical OGC HTTP URI for EPSG:4326 (Lat/Lon authoritative axis order).
pub const EPSG_4326_URI: &str = "http://www.opengis.net/def/crs/EPSG/0/4326";
/// Canonical OGC HTTP URI for EPSG:3857 (Web Mercator).
pub const EPSG_3857_URI: &str = "http://www.opengis.net/def/crs/EPSG/0/3857";
/// Canonical OGC HTTP URI for EPSG:4490 (CGCS2000).
pub const EPSG_4490_URI: &str = "http://www.opengis.net/def/crs/EPSG/0/4490";

/// Earth semi-major axis used for Web Mercator spherical projection (EPSG:3857).
const MERCATOR_RADIUS: f64 = 6_378_137.0;
const MAX_MERCATOR_LAT: f64 = 85.051_128_779_806_6;

/// Default supported CRS URI list advertised on collections (`OAC-07`).
#[must_use]
pub fn default_supported_crs_uris(storage_crs: Option<&CrsRef>) -> Vec<String> {
    let mut uris = vec![
        CRS84_URI.to_owned(),
        EPSG_4326_URI.to_owned(),
        EPSG_3857_URI.to_owned(),
        EPSG_4490_URI.to_owned(),
    ];
    if let Some(crs) = storage_crs {
        let uri = crs_to_ogc_uri(crs);
        if !uris.contains(&uri) {
            uris.push(uri);
        }
    }
    uris
}

/// Convert a [`CrsRef`] to its canonical OGC HTTP CRS URI (`OAC-07`).
#[must_use]
pub fn crs_to_ogc_uri(crs: &CrsRef) -> String {
    if crs.authority.eq_ignore_ascii_case("OGC") && crs.code.eq_ignore_ascii_case("CRS84") {
        return CRS84_URI.to_owned();
    }
    format!(
        "http://www.opengis.net/def/crs/{}/0/{}",
        crs.authority.to_ascii_uppercase(),
        crs.code
    )
}

/// Format the HTTP `Content-Crs` header value wrapped in angle brackets per OGC API Features Part 2 §6.2.2.
#[must_use]
pub fn content_crs_header_value(crs: &CrsRef) -> String {
    format!("<{}>", crs_to_ogc_uri(crs))
}

/// Parse an OGC API `crs` or `bbox-crs` parameter string (accepts angle-bracketed URIs too).
pub fn parse_crs_param(raw: &str) -> GsResult<CrsRef> {
    let cleaned = raw.trim().trim_start_matches('<').trim_end_matches('>');
    CrsRef::parse(cleaned)
}

/// Determine authoritative axis order for a CRS in OGC API contexts.
#[must_use]
pub fn ogc_axis_order(crs: &CrsRef, registry: Option<&Arc<dyn CrsRegistry>>) -> AxisOrder {
    if crs.authority.eq_ignore_ascii_case("OGC") && crs.code.eq_ignore_ascii_case("CRS84") {
        return AxisOrder::En;
    }
    if let Some(reg) = registry {
        if let Ok(def) = reg.lookup(crs) {
            return def.axis_order;
        }
    }
    match crs.epsg_code() {
        Some(4326) | Some(4490) | Some(4258) => AxisOrder::Ne,
        _ => AxisOrder::En,
    }
}

/// Parse a `bbox=minx,miny,maxx,maxy` (or 6-value 3D bbox) parameter into a 2D [`BBox2D`].
///
/// If `bbox_crs` uses Lat/Lon authoritative axis order (`EPSG:4326`), flips `(lat_min, lon_min, lat_max, lon_max)`
/// into internal `(lon_min, lat_min, lon_max, lat_max)` Easting/Northing order.
pub fn parse_bbox_param(
    raw: &str,
    bbox_crs: Option<&CrsRef>,
    registry: Option<&Arc<dyn CrsRegistry>>,
) -> GsResult<BBox2D> {
    let parts: Vec<f64> = raw
        .split(',')
        .map(|s| {
            s.trim().parse::<f64>().map_err(|_| {
                GsError::invalid_param("bbox", format!("non-numeric coordinate '{s}' in bbox"))
            })
        })
        .collect::<GsResult<Vec<_>>>()?;

    let (x1, y1, x2, y2) = match parts.as_slice() {
        [a, b, c, d] => (*a, *b, *c, *d),
        [a, b, _z1, c, d, _z2] => (*a, *b, *c, *d),
        _ => {
            return Err(GsError::invalid_param(
                "bbox",
                "bbox must contain 4 (or 6) comma-separated numbers",
            ));
        }
    };

    let flip = bbox_crs.is_some_and(|crs| ogc_axis_order(crs, registry) == AxisOrder::Ne);
    let (min_x, min_y, max_x, max_y) = if flip {
        (y1, x1, y2, x2)
    } else {
        (x1, y1, x2, y2)
    };

    BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| {
        GsError::invalid_param(
            "bbox",
            format!("invalid bounding box coordinates [{min_x}, {min_y}, {max_x}, {max_y}]"),
        )
    })
}

/// Check whether two CRSs are equivalent in internal Easting/Northing coordinates (e.g. CRS84 == EPSG:4326 == EPSG:4490).
#[must_use]
pub fn is_wgs84_geographic(crs: &CrsRef) -> bool {
    (crs.authority.eq_ignore_ascii_case("OGC") && crs.code.eq_ignore_ascii_case("CRS84"))
        || matches!(crs.epsg_code(), Some(4326) | Some(4490))
}

/// Check whether a CRS is Web Mercator (`EPSG:3857` / `EPSG:900913`).
#[must_use]
pub fn is_web_mercator(crs: &CrsRef) -> bool {
    matches!(crs.epsg_code(), Some(3857) | Some(900913))
}

/// Transform a 2D coordinate between CRSs (delegating to `CrsRegistry`, with built-in WGS84 <-> WebMercator math).
pub fn transform_coord(
    coord: Coord<f64>,
    source: &CrsRef,
    target: &CrsRef,
    registry: Option<&Arc<dyn CrsRegistry>>,
) -> GsResult<Coord<f64>> {
    if source == target || (is_wgs84_geographic(source) && is_wgs84_geographic(target)) {
        return Ok(coord);
    }
    if let Some(reg) = registry {
        if let Ok(tx) = reg.transform(source, target) {
            return tx.transform_coord(coord);
        }
    }
    if is_wgs84_geographic(source) && is_web_mercator(target) {
        return Ok(lonlat_to_mercator(coord));
    }
    if is_web_mercator(source) && is_wgs84_geographic(target) {
        return Ok(mercator_to_lonlat(coord));
    }
    Err(GsError::Crs {
        message: format!("unsupported CRS transformation from {source} to {target}"),
        code: Some(target.as_auth_code()),
    })
}

/// Transform a 2D bounding box between CRSs.
pub fn transform_bbox(
    bbox: BBox2D,
    source: &CrsRef,
    target: &CrsRef,
    registry: Option<&Arc<dyn CrsRegistry>>,
) -> GsResult<BBox2D> {
    if source == target || (is_wgs84_geographic(source) && is_wgs84_geographic(target)) {
        return Ok(bbox);
    }
    if let Some(reg) = registry {
        if let Ok(tx) = reg.transform(source, target) {
            return tx.transform_bbox(bbox);
        }
    }
    let corners = [
        Coord {
            x: bbox.min_x,
            y: bbox.min_y,
        },
        Coord {
            x: bbox.max_x,
            y: bbox.min_y,
        },
        Coord {
            x: bbox.max_x,
            y: bbox.max_y,
        },
        Coord {
            x: bbox.min_x,
            y: bbox.max_y,
        },
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for c in corners {
        let t = transform_coord(c, source, target, None)?;
        min_x = min_x.min(t.x);
        min_y = min_y.min(t.y);
        max_x = max_x.max(t.x);
        max_y = max_y.max(t.y);
    }
    BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| GsError::Crs {
        message: format!("transformed bbox produced non-finite bounds for {source} -> {target}"),
        code: Some(target.as_auth_code()),
    })
}

/// Transform a [`geo_types::Geometry<f64>`] between CRSs.
pub fn transform_geometry(
    geom: &Geometry<f64>,
    source: &CrsRef,
    target: &CrsRef,
    registry: Option<&Arc<dyn CrsRegistry>>,
) -> GsResult<Geometry<f64>> {
    if source == target || (is_wgs84_geographic(source) && is_wgs84_geographic(target)) {
        return Ok(geom.clone());
    }
    if let Some(reg) = registry {
        if let Ok(tx) = reg.transform(source, target) {
            return tx.transform_geometry(geom);
        }
    }
    if is_wgs84_geographic(source) && is_web_mercator(target) {
        return Ok(geom.map_coords(lonlat_to_mercator));
    }
    if is_web_mercator(source) && is_wgs84_geographic(target) {
        return Ok(geom.map_coords(mercator_to_lonlat));
    }
    Err(GsError::Crs {
        message: format!("unsupported CRS transformation from {source} to {target}"),
        code: Some(target.as_auth_code()),
    })
}

/// Forward spherical Web Mercator projection `(lon_deg, lat_deg) -> (x_m, y_m)`.
#[must_use]
pub fn lonlat_to_mercator(c: Coord<f64>) -> Coord<f64> {
    let lon = c.x.clamp(-180.0, 180.0);
    let lat = c.y.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
    let x = MERCATOR_RADIUS * lon.to_radians();
    let y = MERCATOR_RADIUS
        * ((std::f64::consts::FRAC_PI_4) + (lat.to_radians() / 2.0))
            .tan()
            .ln();
    Coord { x, y }
}

/// Inverse spherical Web Mercator projection `(x_m, y_m) -> (lon_deg, lat_deg)`.
#[must_use]
pub fn mercator_to_lonlat(c: Coord<f64>) -> Coord<f64> {
    let lon = (c.x / MERCATOR_RADIUS).to_degrees();
    let lat =
        (2.0 * (c.y / MERCATOR_RADIUS).exp().atan() - std::f64::consts::FRAC_PI_2).to_degrees();
    Coord { x: lon, y: lat }
}
