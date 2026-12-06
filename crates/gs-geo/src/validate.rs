//! OGC Simple Features geometry validity check and self-intersection repair (`GEO-06`).
//!
//! Standards referenced:
//! - OGC Simple Feature Access - Part 1 (ISO 19125-1) §6.1.11 Polygon validity
//! - Ledoux, Arroyo Ohori & Meijers (2014) prepair constrained Delaunay triangulation (`geo::MakeValid`)
//! - `i_overlay` OGC contour extraction (`OverlayOptions::ogc`) fallback

use crate::model::{is_empty_point, is_geometry_empty};
use crate::overlay::{
    ensure_overlay_coords_safe, multipolygon_to_shapes, polygon_to_shape, shapes_to_geometry,
};
use geo::orient::{Direction, Orient};
use geo::{MakeValid, Validation};
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Polygon,
};
use gs_kernel::{GsError, GsResult};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
use serde::{Deserialize, Serialize};

/// Structured OGC geometry validity report (`GEO-06`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    pub is_valid: bool,
    pub errors: Vec<String>,
}

impl ValidationReport {
    /// Construct a valid report with zero errors.
    #[must_use]
    pub const fn valid() -> Self {
        Self {
            is_valid: true,
            errors: Vec::new(),
        }
    }
}

/// Check OGC Simple Features validity of a [`geo_types::Geometry<f64>`], returning all reasons if invalid.
#[must_use]
pub fn validate_geometry(geom: &GeoTypesGeometry<f64>) -> ValidationReport {
    // Special case: canonical POINT EMPTY sentinel `(NaN, NaN)` is considered empty/valid.
    if let GeoTypesGeometry::Point(p) = geom {
        if is_empty_point(p) {
            return ValidationReport::valid();
        }
    }

    let errors: Vec<String> = geom
        .validation_errors()
        .into_iter()
        .map(|e| e.to_string())
        .collect();
    ValidationReport {
        is_valid: errors.is_empty(),
        errors,
    }
}

/// Fast boolean validity check (`GEO-06`).
#[must_use]
pub fn is_valid_geometry(geom: &GeoTypesGeometry<f64>) -> bool {
    if let GeoTypesGeometry::Point(p) = geom {
        if is_empty_point(p) {
            return true;
        }
    }
    geom.is_valid()
}

/// Repair an invalid geometry (self-intersecting / bowtie polygons, unclosed rings,
/// inverted holes, overlapping MultiPolygon parts, duplicate consecutive vertices) (`GEO-06`).
pub fn repair_geometry(geom: &GeoTypesGeometry<f64>) -> GsResult<GeoTypesGeometry<f64>> {
    match geom {
        GeoTypesGeometry::Point(p) => {
            if is_empty_point(p) || (p.x().is_finite() && p.y().is_finite()) {
                Ok(GeoTypesGeometry::Point(*p))
            } else {
                Err(GsError::Validation {
                    message: format!(
                        "cannot repair point with non-finite coord ({}, {})",
                        p.x(),
                        p.y()
                    ),
                    locator: Some("geometry".to_owned()),
                })
            }
        }
        GeoTypesGeometry::Line(l) => {
            if !l.start.x.is_finite()
                || !l.start.y.is_finite()
                || !l.end.x.is_finite()
                || !l.end.y.is_finite()
            {
                return Err(GsError::Validation {
                    message: "cannot repair line with non-finite endpoints".to_owned(),
                    locator: Some("geometry".to_owned()),
                });
            }
            Ok(GeoTypesGeometry::Line(*l))
        }
        GeoTypesGeometry::LineString(ls) => Ok(GeoTypesGeometry::LineString(clean_linestring(ls))),
        GeoTypesGeometry::MultiPoint(mp) => {
            let pts =
                mp.0.iter()
                    .copied()
                    .filter(|p| p.x().is_finite() && p.y().is_finite())
                    .collect();
            Ok(GeoTypesGeometry::MultiPoint(MultiPoint(pts)))
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            let lines = mls
                .0
                .iter()
                .map(clean_linestring)
                .filter(|ls| !ls.0.is_empty())
                .collect();
            Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
        }
        GeoTypesGeometry::Polygon(poly) => repair_polygon(poly),
        GeoTypesGeometry::MultiPolygon(mp) => repair_multipolygon(mp),
        GeoTypesGeometry::Rect(r) => {
            let poly = r.to_polygon();
            repair_polygon(&poly)
        }
        GeoTypesGeometry::Triangle(t) => {
            let poly = t.to_polygon();
            repair_polygon(&poly)
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            let mut repaired = Vec::with_capacity(gc.0.len());
            for item in &gc.0 {
                let g = repair_geometry(item)?;
                if !is_geometry_empty(&g) {
                    repaired.push(g);
                }
            }
            Ok(GeoTypesGeometry::GeometryCollection(GeometryCollection(
                repaired,
            )))
        }
    }
}

fn clean_linestring(ls: &LineString<f64>) -> LineString<f64> {
    let mut coords: Vec<Coord<f64>> = Vec::with_capacity(ls.0.len());
    for &c in &ls.0 {
        if !c.x.is_finite() || !c.y.is_finite() {
            continue;
        }
        if coords.last() != Some(&c) {
            coords.push(c);
        }
    }
    if coords.len() == 1 {
        // OGC LineString must be empty or have >= 2 points.
        coords.clear();
    }
    LineString::new(coords)
}

fn clean_ring(ring: &LineString<f64>) -> Option<LineString<f64>> {
    let mut coords: Vec<Coord<f64>> = Vec::with_capacity(ring.0.len() + 1);
    for &c in &ring.0 {
        if !c.x.is_finite() || !c.y.is_finite() {
            continue;
        }
        if coords.last() != Some(&c) {
            coords.push(c);
        }
    }
    if coords.len() < 3 {
        return None;
    }
    if coords.first() != coords.last() {
        coords.push(coords[0]);
    }
    if coords.len() < 4 {
        return None;
    }
    Some(LineString::new(coords))
}

fn preclean_polygon(poly: &Polygon<f64>) -> Option<Polygon<f64>> {
    let ext = clean_ring(poly.exterior())?;
    let interiors: Vec<LineString<f64>> = poly.interiors().iter().filter_map(clean_ring).collect();
    Some(Polygon::new(ext, interiors))
}

fn repair_polygon(poly: &Polygon<f64>) -> GsResult<GeoTypesGeometry<f64>> {
    let Some(cleaned) = preclean_polygon(poly) else {
        return Ok(GeoTypesGeometry::Polygon(Polygon::new(
            LineString::new(Vec::new()),
            Vec::new(),
        )));
    };

    if cleaned.is_valid() {
        return Ok(GeoTypesGeometry::Polygon(
            cleaned.orient(Direction::Default),
        ));
    }

    // Primary repair: constrained Delaunay triangulation (prepair).
    if let Ok(repaired_mp) = cleaned.make_valid() {
        let oriented = repaired_mp.orient(Direction::Default);
        if oriented.is_valid() {
            return Ok(collapse_multipolygon(oriented));
        }
    }

    // Secondary fallback: i_overlay OGC contour resolution (handles collinear / overlapping rings).
    let cleaned_geom = GeoTypesGeometry::Polygon(cleaned.clone());
    ensure_overlay_coords_safe(&cleaned_geom)?;
    let shape = polygon_to_shape(&cleaned);
    let shapes = FloatOverlay::<[f64; 2], i64>::from_subj_custom(
        &shape,
        OverlayOptions::ogc(),
        Default::default(),
    )
    .overlay(OverlayRule::Subject, FillRule::EvenOdd);

    Ok(shapes_to_geometry(shapes).unwrap_or_else(|| {
        GeoTypesGeometry::Polygon(Polygon::new(LineString::new(Vec::new()), Vec::new()))
    }))
}

fn repair_multipolygon(mp: &MultiPolygon<f64>) -> GsResult<GeoTypesGeometry<f64>> {
    let cleaned_polys: Vec<Polygon<f64>> = mp.0.iter().filter_map(preclean_polygon).collect();
    if cleaned_polys.is_empty() {
        return Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(Vec::new())));
    }
    let cleaned_mp = MultiPolygon(cleaned_polys);
    if cleaned_mp.is_valid() {
        return Ok(GeoTypesGeometry::MultiPolygon(
            cleaned_mp.orient(Direction::Default),
        ));
    }

    if let Ok(repaired_mp) = cleaned_mp.make_valid() {
        let oriented = repaired_mp.orient(Direction::Default);
        if oriented.is_valid() {
            return Ok(GeoTypesGeometry::MultiPolygon(oriented));
        }
    }

    let cleaned_geom = GeoTypesGeometry::MultiPolygon(cleaned_mp.clone());
    ensure_overlay_coords_safe(&cleaned_geom)?;
    let shapes_in = multipolygon_to_shapes(&cleaned_mp);
    let shapes = FloatOverlay::<[f64; 2], i64>::from_subj_custom(
        &shapes_in,
        OverlayOptions::ogc(),
        Default::default(),
    )
    .overlay(OverlayRule::Subject, FillRule::EvenOdd);

    match shapes_to_geometry(shapes) {
        Some(GeoTypesGeometry::Polygon(p)) => {
            Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(vec![p])))
        }
        Some(GeoTypesGeometry::MultiPolygon(res)) => Ok(GeoTypesGeometry::MultiPolygon(res)),
        _ => Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(Vec::new()))),
    }
}

fn collapse_multipolygon(mut mp: MultiPolygon<f64>) -> GeoTypesGeometry<f64> {
    match mp.0.len() {
        0 => GeoTypesGeometry::Polygon(Polygon::new(LineString::new(Vec::new()), Vec::new())),
        1 => GeoTypesGeometry::Polygon(mp.0.remove(0)),
        _ => GeoTypesGeometry::MultiPolygon(mp),
    }
}
