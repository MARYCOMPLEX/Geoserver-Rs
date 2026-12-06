//! Robust `i_overlay`-backed boolean overlay and tile/BBOX/polygon clipping (`GEO-08`, `GEO-09`).
//!
//! Uses `i_overlay`'s 64-bit integer snap-rounding engine (`FloatOverlay::<[f64; 2], i64>`)
//! with OGC contour extraction (`OverlayOptions::ogc`) for polygon boolean operations & clipping,
//! exact Liang-Barsky segment clipping for fast BBOX/tile line clipping, and `FloatClip` for
//! arbitrary concave/holed polygon line clipping.

use crate::model::{
    bbox_to_polygon, check_finite_coords, geometry_bbox, is_empty_point, is_geometry_empty,
};
use geo::{Covers, Intersects};
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Point, Polygon,
};
use gs_kernel::{BBox2D, GsError, GsResult};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::clip::FloatClip;
use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
use i_overlay::string::clip::ClipRule;

/// Safe coordinate magnitude ceiling well below `i_overlay`'s `2^500` f64 limit.
const MAX_OVERLAY_COORD: f64 = 1e150;

pub(crate) type OverlayContour = Vec<[f64; 2]>;
pub(crate) type OverlayShape = Vec<OverlayContour>;
pub(crate) type OverlayShapes = Vec<OverlayShape>;

/// Verify all coordinates are finite and within `i_overlay`'s panic-free floating-point domain.
pub(crate) fn ensure_overlay_coords_safe(geom: &GeoTypesGeometry<f64>) -> GsResult<()> {
    check_finite_coords(geom, true)?;
    let mut coords = Vec::new();
    crate::model::collect_coords_2d(geom, &mut coords);
    for c in coords {
        if c.x.abs() > MAX_OVERLAY_COORD || c.y.abs() > MAX_OVERLAY_COORD {
            return Err(GsError::Validation {
                message: format!(
                    "coordinate ({}, {}) exceeds overlay safe magnitude limit",
                    c.x, c.y
                ),
                locator: Some("geometry".to_owned()),
            });
        }
    }
    Ok(())
}

fn ring_to_contour(ring: &LineString<f64>) -> OverlayContour {
    let mut pts: Vec<[f64; 2]> = ring.0.iter().map(|c| [c.x, c.y]).collect();
    if pts.len() >= 2 && pts.first() == pts.last() {
        pts.pop();
    }
    pts
}

pub(crate) fn polygon_to_shape(poly: &Polygon<f64>) -> OverlayShape {
    if poly.exterior().0.len() < 3 {
        return Vec::new();
    }
    let mut shape = Vec::with_capacity(1 + poly.interiors().len());
    let ext = ring_to_contour(poly.exterior());
    if ext.len() >= 3 {
        shape.push(ext);
    } else {
        return Vec::new();
    }
    for hole in poly.interiors() {
        let c = ring_to_contour(hole);
        if c.len() >= 3 {
            shape.push(c);
        }
    }
    shape
}

pub(crate) fn multipolygon_to_shapes(mp: &MultiPolygon<f64>) -> OverlayShapes {
    let mut shapes = Vec::with_capacity(mp.0.len());
    for poly in &mp.0 {
        let s = polygon_to_shape(poly);
        if !s.is_empty() {
            shapes.push(s);
        }
    }
    shapes
}

fn geom_to_areal_shapes(geom: &GeoTypesGeometry<f64>) -> Option<OverlayShapes> {
    match geom {
        GeoTypesGeometry::Polygon(p) => {
            let s = polygon_to_shape(p);
            if s.is_empty() {
                Some(Vec::new())
            } else {
                Some(vec![s])
            }
        }
        GeoTypesGeometry::MultiPolygon(mp) => Some(multipolygon_to_shapes(mp)),
        GeoTypesGeometry::Rect(r) => {
            let s = polygon_to_shape(&r.to_polygon());
            Some(vec![s])
        }
        GeoTypesGeometry::Triangle(t) => {
            let s = polygon_to_shape(&t.to_polygon());
            Some(vec![s])
        }
        _ => None,
    }
}

fn contour_to_closed_ring(contour: Vec<[f64; 2]>) -> Option<LineString<f64>> {
    if contour.len() < 3 {
        return None;
    }
    let mut coords = Vec::with_capacity(contour.len() + 1);
    for p in contour {
        coords.push(Coord { x: p[0], y: p[1] });
    }
    if coords.first() != coords.last() {
        coords.push(coords[0]);
    }
    Some(LineString::new(coords))
}

pub(crate) fn shapes_to_geometry(shapes: OverlayShapes) -> Option<GeoTypesGeometry<f64>> {
    let mut polys = Vec::with_capacity(shapes.len());
    for shape in shapes {
        let mut iter = shape.into_iter();
        let Some(ext_raw) = iter.next() else {
            continue;
        };
        let Some(ext) = contour_to_closed_ring(ext_raw) else {
            continue;
        };
        let interiors: Vec<LineString<f64>> = iter.filter_map(contour_to_closed_ring).collect();
        polys.push(Polygon::new(ext, interiors));
    }
    match polys.len() {
        0 => None,
        1 => Some(GeoTypesGeometry::Polygon(polys.remove(0))),
        _ => Some(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys))),
    }
}

fn run_polygon_overlay(
    subj: &OverlayShapes,
    clip: &OverlayShapes,
    rule: OverlayRule,
) -> Option<GeoTypesGeometry<f64>> {
    if subj.is_empty() && clip.is_empty() {
        return None;
    }
    let shapes = FloatOverlay::<[f64; 2], i64>::from_subj_and_clip_custom(
        subj,
        clip,
        OverlayOptions::ogc(),
        Default::default(),
    )
    .overlay(rule, FillRule::EvenOdd);
    shapes_to_geometry(shapes)
}

// ============================================================================
// Clipping to BBOX / Tile / Arbitrary Polygon (`GEO-08`)
// ============================================================================

/// Clip any geometry (point, line, polygon, multi-*, collection) to an axis-aligned [`BBox2D`] (`GEO-08`).
pub fn clip_to_bbox(
    geom: &GeoTypesGeometry<f64>,
    bbox: BBox2D,
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    if is_geometry_empty(geom) {
        return Ok(None);
    }
    ensure_overlay_coords_safe(geom)?;

    if let Some(gb) = geometry_bbox(geom) {
        if !gb.intersects(&bbox) {
            return Ok(None);
        }
        // Fast path: completely inside BBOX (no clipping work needed).
        if gb.min_x >= bbox.min_x
            && gb.max_x <= bbox.max_x
            && gb.min_y >= bbox.min_y
            && gb.max_y <= bbox.max_y
        {
            return Ok(Some(geom.clone()));
        }
    }

    match geom {
        GeoTypesGeometry::Point(p) => {
            if point_in_bbox(p.0, bbox) {
                Ok(Some(GeoTypesGeometry::Point(*p)))
            } else {
                Ok(None)
            }
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            let kept: Vec<Point<f64>> =
                mp.0.iter()
                    .copied()
                    .filter(|p| !is_empty_point(p) && point_in_bbox(p.0, bbox))
                    .collect();
            if kept.is_empty() {
                Ok(None)
            } else {
                Ok(Some(GeoTypesGeometry::MultiPoint(MultiPoint(kept))))
            }
        }
        GeoTypesGeometry::Line(l) => {
            let clipped = clip_linestring_to_bbox(&LineString::new(vec![l.start, l.end]), bbox);
            Ok(lines_to_geom(clipped))
        }
        GeoTypesGeometry::LineString(ls) => {
            let clipped = clip_linestring_to_bbox(ls, bbox);
            Ok(lines_to_geom(clipped))
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            let mut all = Vec::new();
            for ls in &mls.0 {
                all.extend(clip_linestring_to_bbox(ls, bbox));
            }
            if all.is_empty() {
                Ok(None)
            } else {
                Ok(Some(GeoTypesGeometry::MultiLineString(MultiLineString(
                    all,
                ))))
            }
        }
        GeoTypesGeometry::Polygon(_)
        | GeoTypesGeometry::MultiPolygon(_)
        | GeoTypesGeometry::Rect(_)
        | GeoTypesGeometry::Triangle(_) => {
            let subj = geom_to_areal_shapes(geom).unwrap_or_default();
            let clip_shape = vec![polygon_to_shape(&bbox_to_polygon(bbox))];
            Ok(run_polygon_overlay(
                &subj,
                &clip_shape,
                OverlayRule::Intersect,
            ))
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            let mut out = Vec::new();
            for item in &gc.0 {
                if let Some(c) = clip_to_bbox(item, bbox)? {
                    out.push(c);
                }
            }
            if out.is_empty() {
                Ok(None)
            } else {
                Ok(Some(GeoTypesGeometry::GeometryCollection(
                    GeometryCollection(out),
                )))
            }
        }
    }
}

/// Clip a geometry to a rendering/MVT tile BBOX expanded by `buffer` coordinate units (`GEO-08`).
pub fn clip_to_tile(
    geom: &GeoTypesGeometry<f64>,
    tile_bbox: BBox2D,
    buffer: f64,
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    if !buffer.is_finite() || buffer < 0.0 {
        return Err(GsError::invalid_param(
            "buffer",
            format!("tile clip buffer must be finite and >= 0 (got {buffer})"),
        ));
    }
    clip_to_bbox(geom, tile_bbox.expand_by(buffer))
}

/// Clip any geometry against an arbitrary clipping [`Polygon<f64>`] (supports concave & holed masks) (`GEO-08`).
pub fn clip_to_polygon(
    geom: &GeoTypesGeometry<f64>,
    clip_poly: &Polygon<f64>,
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    clip_to_multipolygon(geom, &MultiPolygon(vec![clip_poly.clone()]))
}

/// Clip any geometry against an arbitrary [`MultiPolygon<f64>`] spatial fence (`GEO-08`, ACL `AllowedArea`).
pub fn clip_to_multipolygon(
    geom: &GeoTypesGeometry<f64>,
    clip_mp: &MultiPolygon<f64>,
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    if is_geometry_empty(geom) || clip_mp.0.is_empty() {
        return Ok(None);
    }
    ensure_overlay_coords_safe(geom)?;
    let clip_geom = GeoTypesGeometry::MultiPolygon(clip_mp.clone());
    ensure_overlay_coords_safe(&clip_geom)?;

    if let (Some(gb), Some(cb)) = (geometry_bbox(geom), geometry_bbox(&clip_geom)) {
        if !gb.intersects(&cb) {
            return Ok(None);
        }
    }

    let clip_shapes = multipolygon_to_shapes(clip_mp);
    if clip_shapes.is_empty() {
        return Ok(None);
    }

    match geom {
        GeoTypesGeometry::Point(p) => {
            if !is_empty_point(p) && clip_mp.covers(p) {
                Ok(Some(GeoTypesGeometry::Point(*p)))
            } else {
                Ok(None)
            }
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            let kept: Vec<Point<f64>> =
                mp.0.iter()
                    .copied()
                    .filter(|p| !is_empty_point(p) && clip_mp.covers(p))
                    .collect();
            if kept.is_empty() {
                Ok(None)
            } else {
                Ok(Some(GeoTypesGeometry::MultiPoint(MultiPoint(kept))))
            }
        }
        GeoTypesGeometry::Line(l) => {
            let ls = LineString::new(vec![l.start, l.end]);
            let clipped = clip_linestring_to_shapes(&ls, &clip_shapes);
            Ok(lines_to_geom(clipped))
        }
        GeoTypesGeometry::LineString(ls) => {
            let clipped = clip_linestring_to_shapes(ls, &clip_shapes);
            Ok(lines_to_geom(clipped))
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            let mut all = Vec::new();
            for ls in &mls.0 {
                all.extend(clip_linestring_to_shapes(ls, &clip_shapes));
            }
            if all.is_empty() {
                Ok(None)
            } else {
                Ok(Some(GeoTypesGeometry::MultiLineString(MultiLineString(
                    all,
                ))))
            }
        }
        GeoTypesGeometry::Polygon(_)
        | GeoTypesGeometry::MultiPolygon(_)
        | GeoTypesGeometry::Rect(_)
        | GeoTypesGeometry::Triangle(_) => {
            let subj = geom_to_areal_shapes(geom).unwrap_or_default();
            Ok(run_polygon_overlay(
                &subj,
                &clip_shapes,
                OverlayRule::Intersect,
            ))
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            let mut out = Vec::new();
            for item in &gc.0 {
                if let Some(c) = clip_to_multipolygon(item, clip_mp)? {
                    out.push(c);
                }
            }
            if out.is_empty() {
                Ok(None)
            } else {
                Ok(Some(GeoTypesGeometry::GeometryCollection(
                    GeometryCollection(out),
                )))
            }
        }
    }
}

fn clip_linestring_to_shapes(
    ls: &LineString<f64>,
    clip_shapes: &OverlayShapes,
) -> Vec<LineString<f64>> {
    if ls.0.len() < 2 {
        return Vec::new();
    }
    let path: Vec<[f64; 2]> = ls.0.iter().map(|c| [c.x, c.y]).collect();
    let clip_rule = ClipRule {
        invert: false,
        boundary_included: true,
    };
    let clipped_paths = path.clip_by_as::<i64>(clip_shapes, FillRule::EvenOdd, clip_rule);
    clipped_paths
        .into_iter()
        .filter(|p| p.len() >= 2)
        .map(|p| {
            LineString::new(
                p.into_iter()
                    .map(|xy| Coord { x: xy[0], y: xy[1] })
                    .collect(),
            )
        })
        .collect()
}

fn point_in_bbox(c: Coord<f64>, bbox: BBox2D) -> bool {
    c.x >= bbox.min_x && c.x <= bbox.max_x && c.y >= bbox.min_y && c.y <= bbox.max_y
}

/// Exact Liang-Barsky parametric segment clipping against an axis-aligned BBOX.
fn liang_barsky_segment(
    p0: Coord<f64>,
    p1: Coord<f64>,
    bbox: BBox2D,
) -> Option<(Coord<f64>, Coord<f64>)> {
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    let checks = [
        (-dx, p0.x - bbox.min_x),
        (dx, bbox.max_x - p0.x),
        (-dy, p0.y - bbox.min_y),
        (dy, bbox.max_y - p0.y),
    ];

    for (p, q) in checks {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }

    if t0 > t1 {
        return None;
    }

    let start = if t0 == 0.0 {
        p0
    } else {
        Coord {
            x: (p0.x + t0 * dx).clamp(bbox.min_x, bbox.max_x),
            y: (p0.y + t0 * dy).clamp(bbox.min_y, bbox.max_y),
        }
    };
    let end = if t1 == 1.0 {
        p1
    } else {
        Coord {
            x: (p0.x + t1 * dx).clamp(bbox.min_x, bbox.max_x),
            y: (p0.y + t1 * dy).clamp(bbox.min_y, bbox.max_y),
        }
    };
    Some((start, end))
}

fn clip_linestring_to_bbox(ls: &LineString<f64>, bbox: BBox2D) -> Vec<LineString<f64>> {
    if ls.0.len() < 2 {
        return Vec::new();
    }
    let mut out: Vec<LineString<f64>> = Vec::new();
    let mut current: Vec<Coord<f64>> = Vec::new();

    for win in ls.0.windows(2) {
        if let Some((a, b)) = liang_barsky_segment(win[0], win[1], bbox) {
            if let Some(&last) = current.last() {
                if (last.x - a.x).abs() <= 1e-12 && (last.y - a.y).abs() <= 1e-12 {
                    if (last.x - b.x).abs() > 1e-12 || (last.y - b.y).abs() > 1e-12 {
                        current.push(b);
                    }
                } else {
                    if current.len() >= 2 {
                        out.push(LineString::new(std::mem::take(&mut current)));
                    } else {
                        current.clear();
                    }
                    current.push(a);
                    if (a.x - b.x).abs() > 1e-12 || (a.y - b.y).abs() > 1e-12 {
                        current.push(b);
                    }
                }
            } else {
                current.push(a);
                if (a.x - b.x).abs() > 1e-12 || (a.y - b.y).abs() > 1e-12 {
                    current.push(b);
                }
            }
        } else if current.len() >= 2 {
            out.push(LineString::new(std::mem::take(&mut current)));
        } else {
            current.clear();
        }
    }

    if current.len() >= 2 {
        out.push(LineString::new(current));
    }
    out
}

fn lines_to_geom(mut lines: Vec<LineString<f64>>) -> Option<GeoTypesGeometry<f64>> {
    match lines.len() {
        0 => None,
        1 => Some(GeoTypesGeometry::LineString(lines.remove(0))),
        _ => Some(GeoTypesGeometry::MultiLineString(MultiLineString(lines))),
    }
}

// ============================================================================
// Boolean Operations: Intersect / Union / Difference / SymDifference (`GEO-09`)
// ============================================================================

/// Compute the boolean intersection `A ∩ B` using `i_overlay` (`GEO-09`).
pub fn boolean_intersect(
    a: &GeoTypesGeometry<f64>,
    b: &GeoTypesGeometry<f64>,
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    if is_geometry_empty(a) || is_geometry_empty(b) {
        return Ok(None);
    }
    ensure_overlay_coords_safe(a)?;
    ensure_overlay_coords_safe(b)?;

    if let (Some(ba), Some(bb)) = (geometry_bbox(a), geometry_bbox(b)) {
        if !ba.intersects(&bb) {
            return Ok(None);
        }
    }

    // Both areal -> direct i_overlay Intersect.
    if let (Some(sa), Some(sb)) = (geom_to_areal_shapes(a), geom_to_areal_shapes(b)) {
        return Ok(run_polygon_overlay(&sa, &sb, OverlayRule::Intersect));
    }

    // One side areal -> clip the other side against the areal mask.
    if let Some(mp_b) = as_multipolygon(b) {
        return clip_to_multipolygon(a, &mp_b);
    }
    if let Some(mp_a) = as_multipolygon(a) {
        return clip_to_multipolygon(b, &mp_a);
    }

    // Point vs Line/Point fallback using exact `geo::Intersects`.
    if let GeoTypesGeometry::Point(p) = a {
        return Ok(if b.intersects(p) {
            Some(GeoTypesGeometry::Point(*p))
        } else {
            None
        });
    }
    if let GeoTypesGeometry::Point(p) = b {
        return Ok(if a.intersects(p) {
            Some(GeoTypesGeometry::Point(*p))
        } else {
            None
        });
    }

    // GeometryCollection handling.
    if let GeoTypesGeometry::GeometryCollection(gc) = a {
        let mut results = Vec::new();
        for item in &gc.0 {
            if let Some(part) = boolean_intersect(item, b)? {
                results.push(part);
            }
        }
        return Ok(collapse_collection(results));
    }
    if let GeoTypesGeometry::GeometryCollection(gc) = b {
        let mut results = Vec::new();
        for item in &gc.0 {
            if let Some(part) = boolean_intersect(a, item)? {
                results.push(part);
            }
        }
        return Ok(collapse_collection(results));
    }

    // Line-Line intersection points.
    let pts = line_line_intersections(a, b);
    match pts.len() {
        0 => Ok(None),
        1 => Ok(Some(GeoTypesGeometry::Point(pts[0]))),
        _ => Ok(Some(GeoTypesGeometry::MultiPoint(MultiPoint(pts)))),
    }
}

/// Compute the boolean union `A ∪ B` using `i_overlay` (`GEO-09`).
pub fn boolean_union(
    a: &GeoTypesGeometry<f64>,
    b: &GeoTypesGeometry<f64>,
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    let a_empty = is_geometry_empty(a);
    let b_empty = is_geometry_empty(b);
    if a_empty && b_empty {
        return Ok(None);
    }
    if a_empty {
        ensure_overlay_coords_safe(b)?;
        return Ok(Some(b.clone()));
    }
    if b_empty {
        ensure_overlay_coords_safe(a)?;
        return Ok(Some(a.clone()));
    }

    ensure_overlay_coords_safe(a)?;
    ensure_overlay_coords_safe(b)?;

    if let (Some(sa), Some(sb)) = (geom_to_areal_shapes(a), geom_to_areal_shapes(b)) {
        return Ok(run_polygon_overlay(&sa, &sb, OverlayRule::Union));
    }

    match (a, b) {
        (GeoTypesGeometry::Point(pa), GeoTypesGeometry::Point(pb)) => {
            if pa == pb {
                Ok(Some(GeoTypesGeometry::Point(*pa)))
            } else {
                Ok(Some(GeoTypesGeometry::MultiPoint(MultiPoint(vec![
                    *pa, *pb,
                ]))))
            }
        }
        (GeoTypesGeometry::LineString(la), GeoTypesGeometry::LineString(lb)) => Ok(Some(
            GeoTypesGeometry::MultiLineString(MultiLineString(vec![la.clone(), lb.clone()])),
        )),
        _ => Ok(Some(GeoTypesGeometry::GeometryCollection(
            GeometryCollection(vec![a.clone(), b.clone()]),
        ))),
    }
}

/// Compute the boolean difference `A \ B` using `i_overlay` (`GEO-09`).
pub fn boolean_difference(
    a: &GeoTypesGeometry<f64>,
    b: &GeoTypesGeometry<f64>,
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    if is_geometry_empty(a) {
        return Ok(None);
    }
    ensure_overlay_coords_safe(a)?;
    if is_geometry_empty(b) {
        return Ok(Some(a.clone()));
    }
    ensure_overlay_coords_safe(b)?;

    if let (Some(ba), Some(bb)) = (geometry_bbox(a), geometry_bbox(b)) {
        if !ba.intersects(&bb) {
            return Ok(Some(a.clone()));
        }
    }

    if let (Some(sa), Some(sb)) = (geom_to_areal_shapes(a), geom_to_areal_shapes(b)) {
        return Ok(run_polygon_overlay(&sa, &sb, OverlayRule::Difference));
    }

    // Line / Point subtracted by Polygon/MultiPolygon via inverted clip.
    if let Some(clip_mp) = as_multipolygon(b) {
        let clip_shapes = multipolygon_to_shapes(&clip_mp);
        match a {
            GeoTypesGeometry::Point(p) => {
                return Ok(if clip_mp.covers(p) {
                    None
                } else {
                    Some(GeoTypesGeometry::Point(*p))
                });
            }
            GeoTypesGeometry::MultiPoint(mp) => {
                let kept: Vec<Point<f64>> =
                    mp.0.iter()
                        .copied()
                        .filter(|p| !is_empty_point(p) && !clip_mp.covers(p))
                        .collect();
                return Ok(if kept.is_empty() {
                    None
                } else {
                    Some(GeoTypesGeometry::MultiPoint(MultiPoint(kept)))
                });
            }
            GeoTypesGeometry::LineString(ls) => {
                let path: Vec<[f64; 2]> = ls.0.iter().map(|c| [c.x, c.y]).collect();
                let rule = ClipRule {
                    invert: true,
                    boundary_included: false,
                };
                let rem: Vec<LineString<f64>> = path
                    .clip_by_as::<i64>(&clip_shapes, FillRule::EvenOdd, rule)
                    .into_iter()
                    .filter(|p| p.len() >= 2)
                    .map(|p| {
                        LineString::new(
                            p.into_iter()
                                .map(|xy| Coord { x: xy[0], y: xy[1] })
                                .collect(),
                        )
                    })
                    .collect();
                return Ok(lines_to_geom(rem));
            }
            GeoTypesGeometry::MultiLineString(mls) => {
                let rule = ClipRule {
                    invert: true,
                    boundary_included: false,
                };
                let mut rem = Vec::new();
                for ls in &mls.0 {
                    if ls.0.len() < 2 {
                        continue;
                    }
                    let path: Vec<[f64; 2]> = ls.0.iter().map(|c| [c.x, c.y]).collect();
                    for p in path.clip_by_as::<i64>(&clip_shapes, FillRule::EvenOdd, rule) {
                        if p.len() >= 2 {
                            rem.push(LineString::new(
                                p.into_iter()
                                    .map(|xy| Coord { x: xy[0], y: xy[1] })
                                    .collect(),
                            ));
                        }
                    }
                }
                return Ok(lines_to_geom(rem));
            }
            _ => {}
        }
    }

    Ok(Some(a.clone()))
}

/// Compute the symmetric difference `(A \ B) ∪ (B \ A)` using `i_overlay` (`GEO-09`).
pub fn boolean_sym_difference(
    a: &GeoTypesGeometry<f64>,
    b: &GeoTypesGeometry<f64>,
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    if is_geometry_empty(a) {
        return Ok(if is_geometry_empty(b) {
            None
        } else {
            Some(b.clone())
        });
    }
    if is_geometry_empty(b) {
        return Ok(Some(a.clone()));
    }
    ensure_overlay_coords_safe(a)?;
    ensure_overlay_coords_safe(b)?;

    if let (Some(sa), Some(sb)) = (geom_to_areal_shapes(a), geom_to_areal_shapes(b)) {
        return Ok(run_polygon_overlay(&sa, &sb, OverlayRule::Xor));
    }

    let d1 = boolean_difference(a, b)?;
    let d2 = boolean_difference(b, a)?;
    match (d1, d2) {
        (Some(x), Some(y)) => boolean_union(&x, &y),
        (Some(x), None) | (None, Some(x)) => Ok(Some(x)),
        (None, None) => Ok(None),
    }
}

/// Compute the unary union (dissolve) of a slice of areal geometries in a single `i_overlay` pass (`GEO-09`).
pub fn unary_union_geometries(
    geoms: &[GeoTypesGeometry<f64>],
) -> GsResult<Option<GeoTypesGeometry<f64>>> {
    let mut all_shapes: OverlayShapes = Vec::new();
    for g in geoms {
        if is_geometry_empty(g) {
            continue;
        }
        ensure_overlay_coords_safe(g)?;
        if let Some(shapes) = geom_to_areal_shapes(g) {
            all_shapes.extend(shapes);
        }
    }
    if all_shapes.is_empty() {
        return Ok(None);
    }
    let merged = FloatOverlay::<[f64; 2], i64>::from_subj_custom(
        &all_shapes,
        OverlayOptions::ogc(),
        Default::default(),
    )
    .overlay(OverlayRule::Subject, FillRule::NonZero);
    Ok(shapes_to_geometry(merged))
}

fn as_multipolygon(geom: &GeoTypesGeometry<f64>) -> Option<MultiPolygon<f64>> {
    match geom {
        GeoTypesGeometry::Polygon(p) => Some(MultiPolygon(vec![p.clone()])),
        GeoTypesGeometry::MultiPolygon(mp) => Some(mp.clone()),
        GeoTypesGeometry::Rect(r) => Some(MultiPolygon(vec![r.to_polygon()])),
        GeoTypesGeometry::Triangle(t) => Some(MultiPolygon(vec![t.to_polygon()])),
        _ => None,
    }
}

fn collapse_collection(mut items: Vec<GeoTypesGeometry<f64>>) -> Option<GeoTypesGeometry<f64>> {
    match items.len() {
        0 => None,
        1 => Some(items.remove(0)),
        _ => Some(GeoTypesGeometry::GeometryCollection(GeometryCollection(
            items,
        ))),
    }
}

fn collect_segments(geom: &GeoTypesGeometry<f64>, out: &mut Vec<(Coord<f64>, Coord<f64>)>) {
    match geom {
        GeoTypesGeometry::Line(l) => out.push((l.start, l.end)),
        GeoTypesGeometry::LineString(ls) => {
            for w in ls.0.windows(2) {
                out.push((w[0], w[1]));
            }
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                for w in ls.0.windows(2) {
                    out.push((w[0], w[1]));
                }
            }
        }
        _ => {}
    }
}

fn line_line_intersections(
    a: &GeoTypesGeometry<f64>,
    b: &GeoTypesGeometry<f64>,
) -> Vec<Point<f64>> {
    let mut segs_a = Vec::new();
    let mut segs_b = Vec::new();
    collect_segments(a, &mut segs_a);
    collect_segments(b, &mut segs_b);

    let mut pts: Vec<Point<f64>> = Vec::new();
    for &(a0, a1) in &segs_a {
        for &(b0, b1) in &segs_b {
            if let Some(p) = segment_intersection_point(a0, a1, b0, b1) {
                if !pts
                    .iter()
                    .any(|q| (q.x() - p.x).abs() <= 1e-10 && (q.y() - p.y).abs() <= 1e-10)
                {
                    pts.push(Point(p));
                }
            }
        }
    }
    pts
}

fn segment_intersection_point(
    p: Coord<f64>,
    p2: Coord<f64>,
    q: Coord<f64>,
    q2: Coord<f64>,
) -> Option<Coord<f64>> {
    let rx = p2.x - p.x;
    let ry = p2.y - p.y;
    let sx = q2.x - q.x;
    let sy = q2.y - q.y;
    let denom = rx * sy - ry * sx;
    if denom.abs() <= 1e-15 {
        return None;
    }
    let qpx = q.x - p.x;
    let qpy = q.y - p.y;
    let t = (qpx * sy - qpy * sx) / denom;
    let u = (qpx * ry - qpy * rx) / denom;
    if (-1e-12..=1.0 + 1e-12).contains(&t) && (-1e-12..=1.0 + 1e-12).contains(&u) {
        let tc = t.clamp(0.0, 1.0);
        Some(Coord {
            x: p.x + tc * rx,
            y: p.y + tc * ry,
        })
    } else {
        None
    }
}
