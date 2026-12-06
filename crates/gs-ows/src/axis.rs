//! OGC coordinate axis-order normalization and CRS transform helpers (`WMS-05`, `WFS-13`, `WCS-04`).
//!
//! Clean-room implementation based on:
//! - OGC WMS 1.1.1 §6.5.6 (always X/Y = Lon/Lat) vs WMS 1.3.0 §6.7.3 (authoritative EPSG axis order)
//! - OGC WFS 1.1.0 / 2.0.0 URN/URI CRS axis-order conventions
//! - OGC Topic 2 / EPSG registry axis conventions (EPSG:4326, EPSG:4490, OGC:CRS84, EPSG:3857)

use geo::MapCoords;
use geo_types::{Coord, Geometry};
use gs_crs::{AxisOrder, CrsRef, CrsRegistry};
use gs_kernel::{BBox2D, GsError, GsResult};

/// Known geographic EPSG codes whose authoritative EPSG axis order is Latitude/Longitude (`AxisOrder::Ne`).
const AUTHORITATIVE_NE_EPSG_CODES: &[u32] = &[
    4326, // WGS 84
    4490, // CGCS2000
    4258, // ETRS89
    4269, // NAD83
    4267, // NAD27
    4610, // Xian 1980
    4214, // Beijing 1954
    4167, // NZGD2000
    4283, // GDA94
    4312, // MGI
    4314, // DHDN
    4612, // JGD2000
    4745, // RD/83
];

/// Return true if `crs` uses authoritative Northing/Easting or Latitude/Longitude (`AxisOrder::Ne`).
#[must_use]
pub fn is_authoritative_ne(crs: &CrsRef, registry: Option<&dyn CrsRegistry>) -> bool {
    if crs.authority.eq_ignore_ascii_case("OGC") && crs.code.eq_ignore_ascii_case("CRS84") {
        return false;
    }
    if crs.authority.eq_ignore_ascii_case("CRS") && crs.code == "84" {
        return false;
    }
    if let Some(reg) = registry {
        if let Ok(def) = reg.lookup(crs) {
            return def.axis_order == AxisOrder::Ne;
        }
    }
    if let Some(code) = crs.epsg_code() {
        if code == 3857 || code == 900913 || code == 3785 {
            return false;
        }
        return AUTHORITATIVE_NE_EPSG_CODES.contains(&code);
    }
    false
}

/// Return true if a WMS request in `wms_version` requires axis flip (Lat/Lon on wire -> Lon/Lat internal).
///
/// - WMS 1.1.1: NEVER flips (always `minx,miny,maxx,maxy` = Lon/Lat or E/N).
/// - WMS 1.3.0: Flips whenever the CRS has authoritative `AxisOrder::Ne` (e.g. `EPSG:4326`, `EPSG:4490`),
///   while `CRS:84` and `EPSG:3857` remain `minx,miny,maxx,maxy`.
#[must_use]
pub fn wms_uses_flipped_axis(
    crs: &CrsRef,
    wms_version: &str,
    registry: Option<&dyn CrsRegistry>,
) -> bool {
    wms_version.starts_with("1.3") && is_authoritative_ne(crs, registry)
}

/// Parse a WMS `BBOX` KVP string (`v1,v2,v3,v4`) and normalize it to internal `(min_x=Lon/E, min_y=Lat/N, max_x, max_y)`.
pub fn parse_wms_bbox(
    raw: &str,
    crs: &CrsRef,
    wms_version: &str,
    registry: Option<&dyn CrsRegistry>,
) -> GsResult<BBox2D> {
    let vals = parse_4_f64(raw, "BBOX")?;
    let (min_x, min_y, max_x, max_y) = if wms_uses_flipped_axis(crs, wms_version, registry) {
        // Wire order in WMS 1.3.0 for EPSG:4326 is (min_lat, min_lon, max_lat, max_lon)
        (vals[1], vals[0], vals[3], vals[2])
    } else {
        (vals[0], vals[1], vals[2], vals[3])
    };
    BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| {
        GsError::invalid_param(
            "BBOX",
            format!("invalid or inverted bounding box coordinates '{raw}'"),
        )
    })
}

/// Format an internal `(min_x, min_y, max_x, max_y)` BBOX into WMS wire coordinate order.
#[must_use]
pub fn format_wms_bbox(
    bbox: BBox2D,
    crs: &CrsRef,
    wms_version: &str,
    registry: Option<&dyn CrsRegistry>,
) -> [f64; 4] {
    if wms_uses_flipped_axis(crs, wms_version, registry) {
        [bbox.min_y, bbox.min_x, bbox.max_y, bbox.max_x]
    } else {
        [bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y]
    }
}

/// Return true if a raw WFS `srsName` or BBOX CRS identifier uses authoritative `AxisOrder::Ne` on the wire.
///
/// Per OGC WFS 1.1.0 / 2.0.0 conventions:
/// - `urn:ogc:def:crs:EPSG::4326` and `http://www.opengis.net/def/crs/EPSG/0/4326` use EPSG Lat/Lon order.
/// - `CRS:84` / `OGC:CRS84` and shorthand `EPSG:4326` use Lon/Lat order.
#[must_use]
pub fn wfs_srs_uses_flipped_axis(
    raw_srs: Option<&str>,
    crs: &CrsRef,
    registry: Option<&dyn CrsRegistry>,
) -> bool {
    let Some(raw) = raw_srs else {
        return false;
    };
    let trimmed = raw.trim();
    let is_formal_uri = trimmed.starts_with("urn:ogc:def:crs:")
        || trimmed.starts_with("http://www.opengis.net/def/crs/")
        || trimmed.starts_with("https://www.opengis.net/def/crs/");
    is_formal_uri && is_authoritative_ne(crs, registry)
}

/// Parse a WFS `BBOX` KVP parameter (`a,b,c,d[,srs]`) into normalized internal `(BBox2D, CrsRef)`.
pub fn parse_wfs_bbox(
    raw: &str,
    default_crs: &CrsRef,
    registry: Option<&dyn CrsRegistry>,
) -> GsResult<(BBox2D, CrsRef)> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 4 && parts.len() != 5 {
        return Err(GsError::invalid_param(
            "BBOX",
            format!("BBOX must contain 4 numbers and an optional 5th CRS element, got '{raw}'"),
        ));
    }
    let mut vals = [0.0_f64; 4];
    for (idx, part) in parts[..4].iter().enumerate() {
        vals[idx] = part.parse::<f64>().map_err(|_| {
            GsError::invalid_param("BBOX", format!("non-numeric BBOX coordinate '{part}'"))
        })?;
    }
    let (crs, raw_srs) = if parts.len() == 5 && !parts[4].is_empty() {
        (CrsRef::parse(parts[4])?, Some(parts[4]))
    } else {
        (default_crs.clone(), None)
    };
    let (min_x, min_y, max_x, max_y) = if wfs_srs_uses_flipped_axis(raw_srs, &crs, registry) {
        (vals[1], vals[0], vals[3], vals[2])
    } else {
        (vals[0], vals[1], vals[2], vals[3])
    };
    let bbox = BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| {
        GsError::invalid_param("BBOX", format!("invalid BBOX bounds in '{raw}'"))
    })?;
    Ok((bbox, crs))
}

/// Format a [`CrsRef`] as an OGC URN (`urn:ogc:def:crs:EPSG::4326` or `urn:ogc:def:crs:OGC:1.3:CRS84`).
#[must_use]
pub fn format_crs_urn(crs: &CrsRef) -> String {
    if crs.authority.eq_ignore_ascii_case("OGC") && crs.code.eq_ignore_ascii_case("CRS84") {
        "urn:ogc:def:crs:OGC:1.3:CRS84".to_owned()
    } else {
        format!("urn:ogc:def:crs:{}::{}", crs.authority, crs.code)
    }
}

/// Format a [`CrsRef`] as an OGC HTTP URI (`http://www.opengis.net/def/crs/EPSG/0/4326`).
#[must_use]
pub fn format_crs_uri(crs: &CrsRef) -> String {
    if crs.authority.eq_ignore_ascii_case("OGC") && crs.code.eq_ignore_ascii_case("CRS84") {
        "http://www.opengis.net/def/crs/OGC/1.3/CRS84".to_owned()
    } else {
        format!(
            "http://www.opengis.net/def/crs/{}/0/{}",
            crs.authority, crs.code
        )
    }
}

/// Return true if two CRS identifiers refer to the same horizontal coordinate system
/// (treating `EPSG:4326` and `OGC:CRS84` as equivalent once axis order is normalized).
#[must_use]
pub fn crs_equivalent(a: &CrsRef, b: &CrsRef) -> bool {
    if a == b {
        return true;
    }
    let is_wgs84 = |c: &CrsRef| {
        (c.authority.eq_ignore_ascii_case("EPSG") && c.code == "4326")
            || (c.authority.eq_ignore_ascii_case("OGC") && c.code.eq_ignore_ascii_case("CRS84"))
            || (c.authority.eq_ignore_ascii_case("CRS") && c.code == "84")
    };
    is_wgs84(a) && is_wgs84(b)
}

/// Transform a 2D coordinate using `registry` when available, with exact built-in Web Mercator
/// (`EPSG:4326` <-> `EPSG:3857`) fallback.
pub fn transform_coord(
    coord: Coord<f64>,
    source: &CrsRef,
    target: &CrsRef,
    registry: Option<&dyn CrsRegistry>,
) -> GsResult<Coord<f64>> {
    if crs_equivalent(source, target) {
        return Ok(coord);
    }
    if let Some(reg) = registry {
        if let Ok(tx) = reg.transform(source, target) {
            return tx.transform_coord(coord);
        }
    }
    if is_wgs84_lonlat(source) && is_web_mercator(target) {
        return Ok(lonlat_to_web_mercator(coord));
    }
    if is_web_mercator(source) && is_wgs84_lonlat(target) {
        return Ok(web_mercator_to_lonlat(coord));
    }
    Err(GsError::Crs {
        message: format!("no coordinate transform available from {source} to {target}"),
        code: Some(target.as_auth_code()),
    })
}

/// Transform a [`BBox2D`] from `source` to `target` CRS.
pub fn transform_bbox(
    bbox: BBox2D,
    source: &CrsRef,
    target: &CrsRef,
    registry: Option<&dyn CrsRegistry>,
) -> GsResult<BBox2D> {
    if crs_equivalent(source, target) {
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
        message: format!("failed to transform bounding box from {source} to {target}"),
        code: Some(target.as_auth_code()),
    })
}

/// Transform a [`Geometry<f64>`] from `source` to `target` CRS.
pub fn transform_geometry(
    geom: &Geometry<f64>,
    source: &CrsRef,
    target: &CrsRef,
    registry: Option<&dyn CrsRegistry>,
) -> GsResult<Geometry<f64>> {
    if crs_equivalent(source, target) {
        return Ok(geom.clone());
    }
    if let Some(reg) = registry {
        if let Ok(tx) = reg.transform(source, target) {
            return tx.transform_geometry(geom);
        }
    }
    if is_wgs84_lonlat(source) && is_web_mercator(target) {
        return Ok(geom.map_coords(lonlat_to_web_mercator));
    }
    if is_web_mercator(source) && is_wgs84_lonlat(target) {
        return Ok(geom.map_coords(web_mercator_to_lonlat));
    }
    Err(GsError::Crs {
        message: format!("no geometry transform available from {source} to {target}"),
        code: Some(target.as_auth_code()),
    })
}

/// Flip X and Y coordinates of a geometry (for GML Lat/Lon emission/ingestion when URN srsName is requested).
#[must_use]
pub fn swap_geometry_axes(geom: &Geometry<f64>) -> Geometry<f64> {
    geom.map_coords(|c| Coord { x: c.y, y: c.x })
}

fn parse_4_f64(raw: &str, locator: &str) -> GsResult<[f64; 4]> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(GsError::invalid_param(
            locator,
            format!("expected 4 comma-separated numbers, got '{raw}'"),
        ));
    }
    let mut vals = [0.0_f64; 4];
    for (idx, p) in parts.iter().enumerate() {
        vals[idx] = p.parse::<f64>().map_err(|_| {
            GsError::invalid_param(locator, format!("invalid numeric coordinate '{p}'"))
        })?;
    }
    Ok(vals)
}

fn is_wgs84_lonlat(crs: &CrsRef) -> bool {
    (crs.authority.eq_ignore_ascii_case("EPSG") && (crs.code == "4326" || crs.code == "4490"))
        || (crs.authority.eq_ignore_ascii_case("OGC") && crs.code.eq_ignore_ascii_case("CRS84"))
        || (crs.authority.eq_ignore_ascii_case("CRS") && crs.code == "84")
}

fn is_web_mercator(crs: &CrsRef) -> bool {
    crs.authority.eq_ignore_ascii_case("EPSG")
        && (crs.code == "3857" || crs.code == "900913" || crs.code == "3785")
}

const WEB_MERCATOR_RADIUS: f64 = 6_378_137.0;
const MAX_MERCATOR_LAT: f64 = 85.051_128_779_806_6;

fn lonlat_to_web_mercator(c: Coord<f64>) -> Coord<f64> {
    let x = c.x.to_radians() * WEB_MERCATOR_RADIUS;
    let lat = c.y.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT).to_radians();
    let y = WEB_MERCATOR_RADIUS * ((std::f64::consts::FRAC_PI_4 + lat * 0.5).tan()).ln();
    Coord { x, y }
}

fn web_mercator_to_lonlat(c: Coord<f64>) -> Coord<f64> {
    let lon = (c.x / WEB_MERCATOR_RADIUS).to_degrees();
    let lat = (2.0 * (c.y / WEB_MERCATOR_RADIUS).exp().atan() - std::f64::consts::FRAC_PI_2)
        .to_degrees();
    Coord { x: lon, y: lat }
}
