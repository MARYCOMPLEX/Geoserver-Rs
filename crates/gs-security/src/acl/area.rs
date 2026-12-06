//! Spatial fence (`AllowedArea`) parsing (WKT/GeoJSON), CRS reconciliation,
//! vector clipping, write containment checks, and raster Alpha/NoData masking (`ACL-09`, `ACL-10`).

use geo::{BooleanOps, BoundingRect, Contains, Intersects, MapCoords};
use geo_types::{
    Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon,
    Point, Polygon,
};
use gs_crs::{CrsRef, CrsRegistry};
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_store_api::RasterTileBuffer;
use serde_json::Value;

/// Parse an `AllowedArea` polygon/multipolygon from either WKT or RFC 7946 GeoJSON (`ACL-09`).
///
/// Accepts:
/// - WKT (`POLYGON ((...))`, `MULTIPOLYGON (((...)))`)
/// - GeoJSON `Polygon`, `MultiPolygon`, `Feature` wrapping a geometry, or `FeatureCollection`.
pub fn parse_allowed_area(raw: &str) -> GsResult<Geometry<f64>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: "allowed_area must not be empty".to_owned(),
        });
    }
    let geom = if trimmed.starts_with('{') {
        parse_geojson_geometry(trimmed)?
    } else {
        gs_geo::from_wkt(trimmed)?
    };
    validate_area_geometry(&geom)?;
    Ok(geom)
}

fn validate_area_geometry(geom: &Geometry<f64>) -> GsResult<()> {
    match geom {
        Geometry::Polygon(_) | Geometry::MultiPolygon(_) | Geometry::Rect(_) => Ok(()),
        Geometry::GeometryCollection(gc) if !gc.0.is_empty() => Ok(()),
        _ => Err(GsError::Validation {
            message: "allowed_area must be a Polygon, MultiPolygon, or Rect geometry".to_owned(),
            locator: Some("allowed_area".to_owned()),
        }),
    }
}

fn parse_geojson_geometry(raw: &str) -> GsResult<Geometry<f64>> {
    let value: Value = serde_json::from_str(raw).map_err(|e| GsError::InvalidParameter {
        locator: "allowed_area".to_owned(),
        message: format!("invalid GeoJSON for allowed_area: {e}"),
    })?;
    geojson_value_to_geometry(&value)
}

fn geojson_value_to_geometry(value: &Value) -> GsResult<Geometry<f64>> {
    let obj = value.as_object().ok_or_else(|| GsError::InvalidParameter {
        locator: "allowed_area".to_owned(),
        message: "GeoJSON allowed_area must be a JSON object".to_owned(),
    })?;
    let ty = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: "GeoJSON object missing 'type' field".to_owned(),
        })?;

    match ty {
        "Feature" => {
            let geom_val = obj
                .get("geometry")
                .ok_or_else(|| GsError::InvalidParameter {
                    locator: "allowed_area".to_owned(),
                    message: "GeoJSON Feature missing 'geometry'".to_owned(),
                })?;
            geojson_value_to_geometry(geom_val)
        }
        "FeatureCollection" => {
            let feats = obj
                .get("features")
                .and_then(Value::as_array)
                .ok_or_else(|| GsError::InvalidParameter {
                    locator: "allowed_area".to_owned(),
                    message: "GeoJSON FeatureCollection missing 'features' array".to_owned(),
                })?;
            let mut polys = Vec::new();
            for f in feats {
                match geojson_value_to_geometry(f)? {
                    Geometry::Polygon(p) => polys.push(p),
                    Geometry::MultiPolygon(mp) => polys.extend(mp.0),
                    _ => {
                        return Err(GsError::InvalidParameter {
                            locator: "allowed_area".to_owned(),
                            message: "FeatureCollection allowed_area must contain polygons"
                                .to_owned(),
                        });
                    }
                }
            }
            if polys.is_empty() {
                return Err(GsError::InvalidParameter {
                    locator: "allowed_area".to_owned(),
                    message: "GeoJSON FeatureCollection contains no polygon geometries".to_owned(),
                });
            }
            Ok(Geometry::MultiPolygon(MultiPolygon::new(polys)))
        }
        "Polygon" => {
            let coords = obj
                .get("coordinates")
                .and_then(Value::as_array)
                .ok_or_else(|| GsError::InvalidParameter {
                    locator: "allowed_area".to_owned(),
                    message: "GeoJSON Polygon missing 'coordinates'".to_owned(),
                })?;
            Ok(Geometry::Polygon(parse_geojson_polygon_coords(coords)?))
        }
        "MultiPolygon" => {
            let coords = obj
                .get("coordinates")
                .and_then(Value::as_array)
                .ok_or_else(|| GsError::InvalidParameter {
                    locator: "allowed_area".to_owned(),
                    message: "GeoJSON MultiPolygon missing 'coordinates'".to_owned(),
                })?;
            let mut polys = Vec::with_capacity(coords.len());
            for poly_val in coords {
                let rings = poly_val
                    .as_array()
                    .ok_or_else(|| GsError::InvalidParameter {
                        locator: "allowed_area".to_owned(),
                        message: "GeoJSON MultiPolygon element must be an array of rings"
                            .to_owned(),
                    })?;
                polys.push(parse_geojson_polygon_coords(rings)?);
            }
            Ok(Geometry::MultiPolygon(MultiPolygon::new(polys)))
        }
        "GeometryCollection" => {
            let geoms = obj
                .get("geometries")
                .and_then(Value::as_array)
                .ok_or_else(|| GsError::InvalidParameter {
                    locator: "allowed_area".to_owned(),
                    message: "GeoJSON GeometryCollection missing 'geometries'".to_owned(),
                })?;
            let mut out = Vec::with_capacity(geoms.len());
            for g in geoms {
                out.push(geojson_value_to_geometry(g)?);
            }
            Ok(Geometry::GeometryCollection(GeometryCollection::new_from(
                out,
            )))
        }
        other => Err(GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: format!("unsupported GeoJSON geometry type '{other}' for allowed_area"),
        }),
    }
}

fn parse_geojson_polygon_coords(rings: &[Value]) -> GsResult<Polygon<f64>> {
    if rings.is_empty() {
        return Err(GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: "GeoJSON Polygon must have an exterior ring".to_owned(),
        });
    }
    let exterior = parse_geojson_ring(&rings[0])?;
    let mut interiors = Vec::with_capacity(rings.len().saturating_sub(1));
    for hole in &rings[1..] {
        interiors.push(parse_geojson_ring(hole)?);
    }
    Ok(Polygon::new(exterior, interiors))
}

fn parse_geojson_ring(ring_val: &Value) -> GsResult<LineString<f64>> {
    let pts = ring_val
        .as_array()
        .ok_or_else(|| GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: "GeoJSON ring must be an array of positions".to_owned(),
        })?;
    if pts.len() < 4 {
        return Err(GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: "GeoJSON linear ring must have at least 4 coordinates".to_owned(),
        });
    }
    let mut coords = Vec::with_capacity(pts.len());
    for pt in pts {
        let arr = pt.as_array().ok_or_else(|| GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: "GeoJSON position must be an array [x, y]".to_owned(),
        })?;
        if arr.len() < 2 {
            return Err(GsError::InvalidParameter {
                locator: "allowed_area".to_owned(),
                message: "GeoJSON position requires at least 2 numbers".to_owned(),
            });
        }
        let x = arr[0].as_f64().ok_or_else(|| GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: "GeoJSON x coordinate must be a finite number".to_owned(),
        })?;
        let y = arr[1].as_f64().ok_or_else(|| GsError::InvalidParameter {
            locator: "allowed_area".to_owned(),
            message: "GeoJSON y coordinate must be a finite number".to_owned(),
        })?;
        if !x.is_finite() || !y.is_finite() {
            return Err(GsError::InvalidParameter {
                locator: "allowed_area".to_owned(),
                message: "GeoJSON coordinates must be finite".to_owned(),
            });
        }
        coords.push(Coord { x, y });
    }
    Ok(LineString::new(coords))
}

/// Reproject an `AllowedArea` geometry from `source_crs` to `target_crs` when needed (`ACL-10`).
///
/// Uses the injected [`CrsRegistry`] when available, with a built-in exact fallback for
/// WGS84 (`EPSG:4326` / `OGC:CRS84`) <-> Web Mercator (`EPSG:3857`).
pub fn reproject_area_if_needed(
    area: &Geometry<f64>,
    source_crs: Option<&CrsRef>,
    target_crs: Option<&CrsRef>,
    crs_registry: Option<&dyn CrsRegistry>,
) -> GsResult<Geometry<f64>> {
    let (Some(src), Some(dst)) = (source_crs, target_crs) else {
        return Ok(area.clone());
    };
    if crs_equivalent(src, dst) {
        return Ok(area.clone());
    }
    if let Some(reg) = crs_registry {
        let tf = reg.transform(src, dst)?;
        return tf.transform_geometry(area);
    }
    // Built-in exact WGS84 <-> EPSG:3857 fallback for standalone/offline operation.
    if is_wgs84(src) && is_web_mercator(dst) {
        return Ok(area.map_coords(wgs84_to_3857));
    }
    if is_web_mercator(src) && is_wgs84(dst) {
        return Ok(area.map_coords(mercator_3857_to_wgs84));
    }
    Err(GsError::Crs {
        message: format!(
            "cannot transform ACL allowed_area from {src} to {dst} without a CrsRegistry"
        ),
        code: Some(dst.as_auth_code()),
    })
}

fn crs_equivalent(a: &CrsRef, b: &CrsRef) -> bool {
    a == b || (is_wgs84(a) && is_wgs84(b)) || (is_web_mercator(a) && is_web_mercator(b))
}

fn is_wgs84(crs: &CrsRef) -> bool {
    (crs.authority == "EPSG" && crs.code == "4326")
        || (crs.authority == "OGC" && crs.code == "CRS84")
}

fn is_web_mercator(crs: &CrsRef) -> bool {
    crs.authority == "EPSG" && matches!(crs.code.as_str(), "3857" | "900913")
}

const WEB_MERCATOR_R: f64 = 6_378_137.0;
const MAX_MERCATOR_LAT: f64 = 85.051_128_779_806_59;

fn wgs84_to_3857(c: Coord<f64>) -> Coord<f64> {
    let lon = c.x.clamp(-180.0, 180.0);
    let lat = c.y.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
    let x = WEB_MERCATOR_R * lon.to_radians();
    let y = WEB_MERCATOR_R
        * (std::f64::consts::FRAC_PI_4 + lat.to_radians() / 2.0)
            .tan()
            .ln();
    Coord { x, y }
}

fn mercator_3857_to_wgs84(c: Coord<f64>) -> Coord<f64> {
    let lon = (c.x / WEB_MERCATOR_R).to_degrees();
    let lat =
        (2.0 * (c.y / WEB_MERCATOR_R).exp().atan() - std::f64::consts::FRAC_PI_2).to_degrees();
    Coord { x: lon, y: lat }
}

/// Convert a polygon-like geometry into a [`MultiPolygon<f64>`] for boolean overlay operations.
#[must_use]
pub fn to_multipolygon(geom: &Geometry<f64>) -> Option<MultiPolygon<f64>> {
    match geom {
        Geometry::Polygon(p) => Some(MultiPolygon::new(vec![p.clone()])),
        Geometry::MultiPolygon(mp) => Some(mp.clone()),
        Geometry::Rect(r) => Some(MultiPolygon::new(vec![r.to_polygon()])),
        Geometry::Triangle(t) => Some(MultiPolygon::new(vec![t.to_polygon()])),
        Geometry::GeometryCollection(gc) => {
            let mut polys = Vec::new();
            for g in &gc.0 {
                if let Some(mp) = to_multipolygon(g) {
                    polys.extend(mp.0);
                }
            }
            if polys.is_empty() {
                None
            } else {
                Some(MultiPolygon::new(polys))
            }
        }
        _ => None,
    }
}

/// Intersect two polygonal spatial fences (`AllowedArea`). Returns `None` if disjoint.
pub fn intersect_allowed_areas(
    a: &Geometry<f64>,
    b: &Geometry<f64>,
) -> GsResult<Option<Geometry<f64>>> {
    let mp_a = to_multipolygon(a).ok_or_else(|| GsError::Validation {
        message: "spatial fence must be polygonal".to_owned(),
        locator: Some("allowed_area".to_owned()),
    })?;
    let mp_b = to_multipolygon(b).ok_or_else(|| GsError::Validation {
        message: "spatial fence must be polygonal".to_owned(),
        locator: Some("allowed_area".to_owned()),
    })?;
    let clipped = mp_a.intersection(&mp_b);
    if clipped.0.is_empty() {
        Ok(None)
    } else if clipped.0.len() == 1 {
        Ok(Some(Geometry::Polygon(clipped.0[0].clone())))
    } else {
        Ok(Some(Geometry::MultiPolygon(clipped)))
    }
}

/// Clip an arbitrary vector geometry against an `AllowedArea` spatial fence (`ACL-09`).
///
/// Returns `Ok(None)` when the geometry lies entirely outside the authorized polygon.
pub fn clip_geometry_to_allowed_area(
    geom: &Geometry<f64>,
    area: &Geometry<f64>,
) -> GsResult<Option<Geometry<f64>>> {
    let fence = to_multipolygon(area).ok_or_else(|| GsError::Validation {
        message: "allowed_area must be a Polygon, MultiPolygon, or Rect".to_owned(),
        locator: Some("allowed_area".to_owned()),
    })?;

    match geom {
        Geometry::Point(pt) => {
            if fence.intersects(pt) {
                Ok(Some(Geometry::Point(*pt)))
            } else {
                Ok(None)
            }
        }
        Geometry::MultiPoint(mp) => {
            let kept: Vec<Point<f64>> =
                mp.0.iter()
                    .copied()
                    .filter(|pt| fence.intersects(pt))
                    .collect();
            if kept.is_empty() {
                Ok(None)
            } else {
                Ok(Some(Geometry::MultiPoint(MultiPoint::new(kept))))
            }
        }
        Geometry::Polygon(p) => {
            let clipped = MultiPolygon::new(vec![p.clone()]).intersection(&fence);
            Ok(multipolygon_to_opt_geom(clipped))
        }
        Geometry::MultiPolygon(mp) => {
            let clipped = mp.intersection(&fence);
            Ok(multipolygon_to_opt_geom(clipped))
        }
        Geometry::Rect(r) => {
            let clipped = MultiPolygon::new(vec![r.to_polygon()]).intersection(&fence);
            Ok(multipolygon_to_opt_geom(clipped))
        }
        Geometry::Triangle(t) => {
            let clipped = MultiPolygon::new(vec![t.to_polygon()]).intersection(&fence);
            Ok(multipolygon_to_opt_geom(clipped))
        }
        Geometry::Line(line) => {
            let ls = LineString::new(vec![line.start, line.end]);
            let clipped = fence.clip(&MultiLineString::new(vec![ls]), false);
            Ok(multilinestring_to_opt_geom(clipped))
        }
        Geometry::LineString(ls) => {
            let clipped = fence.clip(&MultiLineString::new(vec![ls.clone()]), false);
            Ok(multilinestring_to_opt_geom(clipped))
        }
        Geometry::MultiLineString(mls) => {
            let clipped = fence.clip(mls, false);
            Ok(multilinestring_to_opt_geom(clipped))
        }
        Geometry::GeometryCollection(gc) => {
            let mut kept = Vec::new();
            for item in &gc.0 {
                if let Some(clipped) = clip_geometry_to_allowed_area(item, area)? {
                    kept.push(clipped);
                }
            }
            if kept.is_empty() {
                Ok(None)
            } else {
                Ok(Some(Geometry::GeometryCollection(
                    GeometryCollection::new_from(kept),
                )))
            }
        }
    }
}

fn multipolygon_to_opt_geom(mp: MultiPolygon<f64>) -> Option<Geometry<f64>> {
    if mp.0.is_empty() {
        None
    } else if mp.0.len() == 1 {
        Some(Geometry::Polygon(mp.0[0].clone()))
    } else {
        Some(Geometry::MultiPolygon(mp))
    }
}

fn multilinestring_to_opt_geom(mls: MultiLineString<f64>) -> Option<Geometry<f64>> {
    if mls.0.is_empty() {
        None
    } else if mls.0.len() == 1 {
        Some(Geometry::LineString(mls.0[0].clone()))
    } else {
        Some(Geometry::MultiLineString(mls))
    }
}

/// Check whether a candidate geometry for a write transaction (WFS-T) lies completely within
/// `allowed_area` (`WFST-09`, `ACL-09`).
#[must_use]
pub fn geometry_within_allowed_area(geom: &Geometry<f64>, area: &Geometry<f64>) -> bool {
    let Some(fence) = to_multipolygon(area) else {
        return false;
    };
    match geom {
        Geometry::Point(pt) => fence.contains(pt) || fence.intersects(pt),
        Geometry::MultiPoint(mp) => {
            mp.0.iter()
                .all(|pt| fence.contains(pt) || fence.intersects(pt))
        }
        Geometry::LineString(ls) => fence.contains(ls),
        Geometry::MultiLineString(mls) => mls.0.iter().all(|ls| fence.contains(ls)),
        Geometry::Polygon(p) => fence.contains(p),
        Geometry::MultiPolygon(mp) => mp.0.iter().all(|p| fence.contains(p)),
        Geometry::Rect(r) => fence.contains(&r.to_polygon()),
        Geometry::Triangle(t) => fence.contains(&t.to_polygon()),
        Geometry::Line(l) => fence.contains(&LineString::new(vec![l.start, l.end])),
        Geometry::GeometryCollection(gc) => {
            !gc.0.is_empty() && gc.0.iter().all(|g| geometry_within_allowed_area(g, area))
        }
    }
}

/// Rasterize an `AllowedArea` polygon into a row-major Alpha mask (`255` = inside, `0` = masked)
/// aligned with `bounds` and pixel dimensions `width x height` (`ACL-09`, `RRND-11`).
#[must_use]
pub fn rasterize_allowed_area_mask(
    bounds: BBox2D,
    width: u32,
    height: u32,
    area: &Geometry<f64>,
) -> Vec<u8> {
    let pixel_count = (width as usize).saturating_mul(height as usize);
    if pixel_count == 0 {
        return Vec::new();
    }
    let Some(fence) = to_multipolygon(area) else {
        return vec![0u8; pixel_count];
    };
    let Some(fence_rect) = fence.bounding_rect() else {
        return vec![0u8; pixel_count];
    };

    let dx = bounds.width() / f64::from(width);
    let dy = bounds.height() / f64::from(height);
    let mut mask = vec![0u8; pixel_count];

    for row in 0..height {
        // Row 0 is the northernmost (top) scanline in raster coordinates.
        let y = bounds.max_y - (f64::from(row) + 0.5) * dy;
        if y < fence_rect.min().y || y > fence_rect.max().y {
            continue;
        }
        let row_offset = (row as usize) * (width as usize);
        for col in 0..width {
            let x = bounds.min_x + (f64::from(col) + 0.5) * dx;
            if x < fence_rect.min().x || x > fence_rect.max().x {
                continue;
            }
            if fence.intersects(&Point::new(x, y)) {
                mask[row_offset + (col as usize)] = 255;
            }
        }
    }
    mask
}

/// Apply an `AllowedArea` spatial fence as an Alpha/NoData mask directly onto a [`RasterTileBuffer`]
/// (`ACL-09`, `RRND-11`).
///
/// Combines pixelwise (`min`) with any existing `alpha_mask` so previously transparent pixels
/// stay masked.
pub fn apply_allowed_area_mask(
    buffer: &mut RasterTileBuffer,
    area: &Geometry<f64>,
) -> GsResult<()> {
    let fence_mask = rasterize_allowed_area_mask(buffer.bounds, buffer.width, buffer.height, area);
    match buffer.alpha_mask.as_mut() {
        Some(existing) if existing.len() == fence_mask.len() => {
            for (e, f) in existing.iter_mut().zip(fence_mask.iter()) {
                *e = (*e).min(*f);
            }
        }
        _ => {
            buffer.alpha_mask = Some(fence_mask);
        }
    }
    Ok(())
}
