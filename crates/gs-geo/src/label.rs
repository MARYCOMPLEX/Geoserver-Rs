//! Label placement anchors: centroid, interior point, and Polylabel pole of inaccessibility (`GEO-11`).
//!
//! References:
//! - Garcia-Castellanos & Lombardo (2007), "Poles of Inaccessibility: A Calculation Algorithm for
//!   the Remotest Places on Earth", Scottish Geographical Journal 123(3):227-233.

use crate::model::{is_empty_point, is_geometry_empty};
use geo::{Area, BoundingRect, Centroid, Euclidean, InteriorPoint, InterpolateLine, Length};
use geo_types::{Coord, Geometry as GeoTypesGeometry, LineString, Polygon};
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// Compute the geometric centroid of a [`geo_types::Geometry<f64>`] (`GEO-11`).
#[must_use]
pub fn centroid(geom: &GeoTypesGeometry<f64>) -> Option<Coord<f64>> {
    if is_geometry_empty(geom) {
        return None;
    }
    geom.centroid().map(|p| p.0)
}

/// Compute a representative point guaranteed to intersect/lie inside the geometry (`GEO-11`).
#[must_use]
pub fn interior_point(geom: &GeoTypesGeometry<f64>) -> Option<Coord<f64>> {
    if is_geometry_empty(geom) {
        return None;
    }
    geom.interior_point().map(|p| p.0)
}

/// Compute the pole of inaccessibility (visual center maximizing distance to all edges and holes)
/// of a [`Polygon<f64>`] using quadtree branch-and-bound search (`GEO-11`).
///
/// `precision` specifies the stopping tolerance in coordinate units; when `precision <= 0.0`,
/// an adaptive tolerance of `1%` of the polygon's bounding-box side length is used.
#[must_use]
pub fn polylabel_polygon(poly: &Polygon<f64>, precision: f64) -> Option<(Coord<f64>, f64)> {
    let rect = poly.bounding_rect()?;
    let min_x = rect.min().x;
    let min_y = rect.min().y;
    let max_x = rect.max().x;
    let max_y = rect.max().y;
    let width = max_x - min_x;
    let height = max_y - min_y;
    let cell_size = width.min(height);

    if !cell_size.is_finite() || cell_size <= 0.0 {
        return poly
            .interior_point()
            .or_else(|| poly.centroid())
            .map(|p| (p.0, 0.0));
    }

    let tol = if precision.is_finite() && precision > 0.0 {
        precision
    } else {
        (cell_size * 0.01).max(1e-9)
    };

    let mut heap = BinaryHeap::new();
    let h = cell_size * 0.5;

    // Seed grid covering the polygon's bounding box.
    let mut x = min_x;
    while x < max_x {
        let mut y = min_y;
        while y < max_y {
            heap.push(Cell::new(x + h, y + h, h, poly));
            y += cell_size;
        }
        x += cell_size;
    }

    // Start with centroid as initial candidate, plus bbox center as fallback.
    let mut best = poly
        .centroid()
        .map(|c| Cell::new(c.x(), c.y(), 0.0, poly))
        .unwrap_or_else(|| Cell::new(min_x + width * 0.5, min_y + height * 0.5, 0.0, poly));

    let bbox_cell = Cell::new(min_x + width * 0.5, min_y + height * 0.5, 0.0, poly);
    if bbox_cell.dist > best.dist {
        best = bbox_cell;
    }

    // Hard iteration safety cap for degenerate inputs.
    let mut iterations = 0usize;
    const MAX_ITERATIONS: usize = 10_000;

    while let Some(cell) = heap.pop() {
        if cell.dist > best.dist {
            best = cell;
        }
        if cell.max_dist - best.dist <= tol {
            continue;
        }
        iterations += 1;
        if iterations >= MAX_ITERATIONS {
            break;
        }

        let nh = cell.h * 0.5;
        if nh <= 1e-15 {
            continue;
        }
        heap.push(Cell::new(cell.x - nh, cell.y - nh, nh, poly));
        heap.push(Cell::new(cell.x + nh, cell.y - nh, nh, poly));
        heap.push(Cell::new(cell.x - nh, cell.y + nh, nh, poly));
        heap.push(Cell::new(cell.x + nh, cell.y + nh, nh, poly));
    }

    if best.dist >= 0.0 {
        Some((
            Coord {
                x: best.x,
                y: best.y,
            },
            best.dist,
        ))
    } else {
        // Fallback if polygon was zero-area or degenerate.
        poly.interior_point()
            .or_else(|| poly.centroid())
            .map(|p| (p.0, 0.0))
    }
}

/// Compute the pole-of-inaccessibility / optimal interior label anchor for any geometry (`GEO-11`).
///
/// - `Point`: returns the point itself
/// - `LineString` / `Line`: returns the midpoint along arc length
/// - `Polygon`: returns [`polylabel_polygon`] visual center strictly inside the exterior and outside holes
/// - `MultiPolygon`: returns the pole of inaccessibility with largest inscribed radius across parts
/// - `MultiLineString`: returns the midpoint of the longest constituent line
/// - `MultiPoint` / `GeometryCollection`: picks the best representative anchor across members
#[must_use]
pub fn polylabel(geom: &GeoTypesGeometry<f64>, precision: f64) -> Option<Coord<f64>> {
    if is_geometry_empty(geom) {
        return None;
    }
    match geom {
        GeoTypesGeometry::Point(p) => (!is_empty_point(p)).then_some(p.0),
        GeoTypesGeometry::Line(l) => Some(Coord {
            x: 0.5 * (l.start.x + l.end.x),
            y: 0.5 * (l.start.y + l.end.y),
        }),
        GeoTypesGeometry::LineString(ls) => linestring_midpoint(ls),
        GeoTypesGeometry::Polygon(poly) => polylabel_polygon(poly, precision).map(|(c, _)| c),
        GeoTypesGeometry::Rect(r) => Some(r.center()),
        GeoTypesGeometry::Triangle(t) => Some(t.centroid().0),
        GeoTypesGeometry::MultiPoint(mp) => {
            mp.interior_point().or_else(|| mp.centroid()).map(|p| p.0)
        }
        GeoTypesGeometry::MultiLineString(mls) => mls
            .0
            .iter()
            .filter(|ls| !ls.0.is_empty())
            .max_by(|a, b| {
                Euclidean
                    .length(*a)
                    .partial_cmp(&Euclidean.length(*b))
                    .unwrap_or(Ordering::Equal)
            })
            .and_then(linestring_midpoint),
        GeoTypesGeometry::MultiPolygon(mp) => {
            mp.0.iter()
                .filter_map(|p| polylabel_polygon(p, precision))
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
                .map(|(c, _)| c)
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            // Prefer highest-dimensional non-empty child (areal > linear > puntal).
            let best_areal =
                gc.0.iter()
                    .filter(|g| {
                        matches!(
                            g,
                            GeoTypesGeometry::Polygon(_)
                                | GeoTypesGeometry::MultiPolygon(_)
                                | GeoTypesGeometry::Rect(_)
                                | GeoTypesGeometry::Triangle(_)
                        )
                    })
                    .max_by(|a, b| {
                        a.unsigned_area()
                            .partial_cmp(&b.unsigned_area())
                            .unwrap_or(Ordering::Equal)
                    })
                    .and_then(|g| polylabel(g, precision));
            best_areal.or_else(|| gc.0.iter().find_map(|g| polylabel(g, precision)))
        }
    }
}

/// Default cartographic label anchor (adaptive Polylabel with interior-point / centroid fallback).
#[must_use]
pub fn label_anchor(geom: &GeoTypesGeometry<f64>) -> Option<Coord<f64>> {
    polylabel(geom, 0.0)
        .or_else(|| interior_point(geom))
        .or_else(|| centroid(geom))
}

fn linestring_midpoint(ls: &LineString<f64>) -> Option<Coord<f64>> {
    match ls.0.len() {
        0 => None,
        1 => Some(ls.0[0]),
        _ => Euclidean
            .point_at_ratio_from_start(ls, 0.5)
            .map(|p| p.0)
            .or_else(|| Some(ls.0[ls.0.len() / 2])),
    }
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    x: f64,
    y: f64,
    h: f64,
    dist: f64,
    max_dist: f64,
}

impl Cell {
    fn new(x: f64, y: f64, h: f64, poly: &Polygon<f64>) -> Self {
        let dist = signed_distance_to_polygon(x, y, poly);
        let max_dist = dist + h * std::f64::consts::SQRT_2;
        Self {
            x,
            y,
            h,
            dist,
            max_dist,
        }
    }
}

impl PartialEq for Cell {
    fn eq(&self, other: &Self) -> bool {
        self.max_dist.to_bits() == other.max_dist.to_bits()
    }
}

impl Eq for Cell {}

impl PartialOrd for Cell {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Cell {
    fn cmp(&self, other: &Self) -> Ordering {
        self.max_dist
            .partial_cmp(&other.max_dist)
            .unwrap_or(Ordering::Equal)
    }
}

/// Signed distance from `(x, y)` to polygon outline (positive inside, negative outside).
fn signed_distance_to_polygon(x: f64, y: f64, poly: &Polygon<f64>) -> f64 {
    let mut inside = false;
    let mut min_dist_sq = f64::INFINITY;

    let rings = std::iter::once(poly.exterior()).chain(poly.interiors().iter());
    for ring in rings {
        let coords = &ring.0;
        if coords.len() < 2 {
            continue;
        }
        let mut j = coords.len() - 1;
        for i in 0..coords.len() {
            let a = coords[i];
            let b = coords[j];

            // Ray-casting parity check (even-odd across exterior + holes).
            if (a.y > y) != (b.y > y) && x < (b.x - a.x) * (y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }

            let d2 = point_to_segment_dist_sq(x, y, a, b);
            if d2 < min_dist_sq {
                min_dist_sq = d2;
            }
            j = i;
        }
    }

    let dist = if min_dist_sq.is_finite() {
        min_dist_sq.sqrt()
    } else {
        0.0
    };
    if inside {
        dist
    } else {
        -dist
    }
}

fn point_to_segment_dist_sq(px: f64, py: f64, a: Coord<f64>, b: Coord<f64>) -> f64 {
    let mut x = a.x;
    let mut y = a.y;
    let dx = b.x - x;
    let dy = b.y - y;
    if dx != 0.0 || dy != 0.0 {
        let t = ((px - x) * dx + (py - y) * dy) / (dx * dx + dy * dy);
        if t > 1.0 {
            x = b.x;
            y = b.y;
        } else if t > 0.0 {
            x += dx * t;
            y += dy * t;
        }
    }
    let ex = px - x;
    let ey = py - y;
    ex * ex + ey * ey
}
