//! Unified [`SpatialOps`] contract, [`DefaultSpatialOps`] engine, topology-preserving
//! simplification (`GEO-07`), and configurable buffering (`GEO-10`).

use crate::guard::{check_geometry_limits, GeometryLimits};
use crate::label::label_anchor;
use crate::measure::{ellipsoidal_area, ellipsoidal_length, planar_area, planar_length};
use crate::model::{check_finite_coords, is_geometry_empty};
use crate::overlay::{
    boolean_difference, boolean_intersect, boolean_sym_difference, boolean_union, clip_to_bbox,
    clip_to_polygon, ensure_overlay_coords_safe,
};
use crate::validate::{is_valid_geometry, repair_geometry};
use geo::algorithm::buffer::{Buffer, BufferStyle, LineCap, LineJoin};
use geo::{Simplify, SimplifyVwPreserve};
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, LineString, MultiLineString,
    MultiPolygon, Polygon,
};
use gs_kernel::{BBox2D, GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::f64::consts::FRAC_PI_2;

/// End-cap style for linear and point buffers (`GEO-10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BufferCapStyle {
    #[default]
    Round,
    Flat,
    Square,
}

/// Corner join style for buffers (`GEO-10`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BufferJoinStyle {
    #[default]
    Round,
    Bevel,
    /// Miter join with miter-ratio limit (typically `2.0`..`5.0`).
    Miter(f64),
}

/// Full configuration for [`buffer_with_options`] (`GEO-10`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BufferOptions {
    /// Signed buffer distance (positive expands, negative erodes polygons).
    pub distance: f64,
    /// Number of segments per 90-degree quadrant for round caps/joins (default: `8`).
    pub quadrant_segments: usize,
    pub cap_style: BufferCapStyle,
    pub join_style: BufferJoinStyle,
}

impl BufferOptions {
    /// Construct default round buffer options for `distance`.
    #[must_use]
    pub const fn new(distance: f64) -> Self {
        Self {
            distance,
            quadrant_segments: 8,
            cap_style: BufferCapStyle::Round,
            join_style: BufferJoinStyle::Round,
        }
    }
}

/// Spatial boolean / overlay / clipping / simplification contract trait (`GEO-06`..`GEO-12`).
///
/// The five core methods match the frozen workspace contract; additional spatial methods
/// carry default implementations so downstream trait implementors remain source-compatible.
pub trait SpatialOps: Send + Sync {
    fn clip_to_bbox(
        &self,
        geom: &GeoTypesGeometry<f64>,
        bbox: BBox2D,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>>;

    fn intersect(
        &self,
        a: &GeoTypesGeometry<f64>,
        b: &GeoTypesGeometry<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>>;

    fn simplify_preserve_topology(
        &self,
        geom: &GeoTypesGeometry<f64>,
        tolerance: f64,
    ) -> GsResult<GeoTypesGeometry<f64>>;

    fn buffer(
        &self,
        geom: &GeoTypesGeometry<f64>,
        distance: f64,
        segments: usize,
    ) -> GsResult<GeoTypesGeometry<f64>>;

    fn label_anchor(&self, geom: &GeoTypesGeometry<f64>) -> Option<Coord<f64>>;

    /// Clip a geometry against an arbitrary clipping polygon (`GEO-08`).
    fn clip_to_polygon(
        &self,
        geom: &GeoTypesGeometry<f64>,
        clip_poly: &Polygon<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        clip_to_polygon(geom, clip_poly)
    }

    /// Boolean union `A ∪ B` (`GEO-09`).
    fn union(
        &self,
        a: &GeoTypesGeometry<f64>,
        b: &GeoTypesGeometry<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        boolean_union(a, b)
    }

    /// Boolean difference `A \ B` (`GEO-09`).
    fn difference(
        &self,
        a: &GeoTypesGeometry<f64>,
        b: &GeoTypesGeometry<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        boolean_difference(a, b)
    }

    /// Boolean symmetric difference `(A \ B) ∪ (B \ A)` (`GEO-09`).
    fn sym_difference(
        &self,
        a: &GeoTypesGeometry<f64>,
        b: &GeoTypesGeometry<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        boolean_sym_difference(a, b)
    }

    /// OGC Simple Features validity check (`GEO-06`).
    fn is_valid(&self, geom: &GeoTypesGeometry<f64>) -> bool {
        is_valid_geometry(geom)
    }

    /// Repair invalid / self-intersecting geometries (`GEO-06`).
    fn repair(&self, geom: &GeoTypesGeometry<f64>) -> GsResult<GeoTypesGeometry<f64>> {
        repair_geometry(geom)
    }

    /// Planar unsigned area (`GEO-12`).
    fn planar_area(&self, geom: &GeoTypesGeometry<f64>) -> f64 {
        planar_area(geom)
    }

    /// WGS84 ellipsoidal area in square meters (`GEO-12`).
    fn ellipsoidal_area(&self, geom: &GeoTypesGeometry<f64>) -> f64 {
        ellipsoidal_area(geom)
    }

    /// Planar linear length (`GEO-12`).
    fn planar_length(&self, geom: &GeoTypesGeometry<f64>) -> f64 {
        planar_length(geom)
    }

    /// WGS84 ellipsoidal geodesic length in meters (`GEO-12`).
    fn ellipsoidal_length(&self, geom: &GeoTypesGeometry<f64>) -> f64 {
        ellipsoidal_length(geom)
    }
}

/// Default production [`SpatialOps`] implementation backed by `i_overlay`, `geo`, and guardrails.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultSpatialOps {
    pub limits: GeometryLimits,
}

impl DefaultSpatialOps {
    /// Create a [`DefaultSpatialOps`] engine with custom [`GeometryLimits`].
    #[must_use]
    pub const fn with_limits(limits: GeometryLimits) -> Self {
        Self { limits }
    }
}

impl SpatialOps for DefaultSpatialOps {
    fn clip_to_bbox(
        &self,
        geom: &GeoTypesGeometry<f64>,
        bbox: BBox2D,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        check_geometry_limits(geom, &self.limits)?;
        clip_to_bbox(geom, bbox)
    }

    fn intersect(
        &self,
        a: &GeoTypesGeometry<f64>,
        b: &GeoTypesGeometry<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        check_geometry_limits(a, &self.limits)?;
        check_geometry_limits(b, &self.limits)?;
        boolean_intersect(a, b)
    }

    fn simplify_preserve_topology(
        &self,
        geom: &GeoTypesGeometry<f64>,
        tolerance: f64,
    ) -> GsResult<GeoTypesGeometry<f64>> {
        check_geometry_limits(geom, &self.limits)?;
        simplify_preserve_topology(geom, tolerance)
    }

    fn buffer(
        &self,
        geom: &GeoTypesGeometry<f64>,
        distance: f64,
        segments: usize,
    ) -> GsResult<GeoTypesGeometry<f64>> {
        check_geometry_limits(geom, &self.limits)?;
        buffer_with_options(
            geom,
            BufferOptions {
                distance,
                quadrant_segments: segments.max(1),
                cap_style: BufferCapStyle::Round,
                join_style: BufferJoinStyle::Round,
            },
        )
    }

    fn label_anchor(&self, geom: &GeoTypesGeometry<f64>) -> Option<Coord<f64>> {
        label_anchor(geom)
    }

    fn clip_to_polygon(
        &self,
        geom: &GeoTypesGeometry<f64>,
        clip_poly: &Polygon<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        check_geometry_limits(geom, &self.limits)?;
        clip_to_polygon(geom, clip_poly)
    }

    fn union(
        &self,
        a: &GeoTypesGeometry<f64>,
        b: &GeoTypesGeometry<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        check_geometry_limits(a, &self.limits)?;
        check_geometry_limits(b, &self.limits)?;
        boolean_union(a, b)
    }

    fn difference(
        &self,
        a: &GeoTypesGeometry<f64>,
        b: &GeoTypesGeometry<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        check_geometry_limits(a, &self.limits)?;
        check_geometry_limits(b, &self.limits)?;
        boolean_difference(a, b)
    }

    fn sym_difference(
        &self,
        a: &GeoTypesGeometry<f64>,
        b: &GeoTypesGeometry<f64>,
    ) -> GsResult<Option<GeoTypesGeometry<f64>>> {
        check_geometry_limits(a, &self.limits)?;
        check_geometry_limits(b, &self.limits)?;
        boolean_sym_difference(a, b)
    }

    fn repair(&self, geom: &GeoTypesGeometry<f64>) -> GsResult<GeoTypesGeometry<f64>> {
        check_geometry_limits(geom, &self.limits)?;
        repair_geometry(geom)
    }
}

// ============================================================================
// Topology-Preserving & RDP Simplification (`GEO-07`)
// ============================================================================

/// Simplify any geometry by screen/map `tolerance` while preserving topology (`GEO-07`).
///
/// Uses Visvalingam-Whyatt topology-preserving simplification (`geo::SimplifyVwPreserve`)
/// where area epsilon is derived from `tolerance` (`tolerance * tolerance`) for linear
/// pixel-tolerance semantics. Guarantees that polygons never self-intersect or collapse
/// into invalid rings.
pub fn simplify_preserve_topology(
    geom: &GeoTypesGeometry<f64>,
    tolerance: f64,
) -> GsResult<GeoTypesGeometry<f64>> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(GsError::invalid_param(
            "tolerance",
            format!("simplification tolerance must be finite and >= 0 (got {tolerance})"),
        ));
    }
    if tolerance == 0.0 || is_geometry_empty(geom) {
        return Ok(geom.clone());
    }
    check_finite_coords(geom, true)?;

    // Convert linear screen tolerance to Visvalingam-Whyatt triangle-area threshold.
    let area_eps = tolerance * tolerance;

    Ok(match geom {
        GeoTypesGeometry::Point(p) => GeoTypesGeometry::Point(*p),
        GeoTypesGeometry::MultiPoint(mp) => GeoTypesGeometry::MultiPoint(mp.clone()),
        GeoTypesGeometry::Line(l) => GeoTypesGeometry::Line(*l),
        GeoTypesGeometry::Rect(r) => GeoTypesGeometry::Rect(*r),
        GeoTypesGeometry::Triangle(t) => GeoTypesGeometry::Triangle(*t),
        GeoTypesGeometry::LineString(ls) => {
            if ls.0.len() <= 2 {
                GeoTypesGeometry::LineString(ls.clone())
            } else {
                GeoTypesGeometry::LineString(ls.simplify_vw_preserve(area_eps))
            }
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            GeoTypesGeometry::MultiLineString(MultiLineString(
                mls.0
                    .iter()
                    .map(|ls| {
                        if ls.0.len() <= 2 {
                            ls.clone()
                        } else {
                            ls.simplify_vw_preserve(area_eps)
                        }
                    })
                    .collect(),
            ))
        }
        GeoTypesGeometry::Polygon(poly) => {
            if poly.exterior().0.len() <= 4 && poly.interiors().is_empty() {
                GeoTypesGeometry::Polygon(poly.clone())
            } else {
                GeoTypesGeometry::Polygon(poly.simplify_vw_preserve(area_eps))
            }
        }
        GeoTypesGeometry::MultiPolygon(mp) => GeoTypesGeometry::MultiPolygon(MultiPolygon(
            mp.0.iter()
                .map(|poly| {
                    if poly.exterior().0.len() <= 4 && poly.interiors().is_empty() {
                        poly.clone()
                    } else {
                        poly.simplify_vw_preserve(area_eps)
                    }
                })
                .collect(),
        )),
        GeoTypesGeometry::GeometryCollection(gc) => {
            let mut items = Vec::with_capacity(gc.0.len());
            for item in &gc.0 {
                items.push(simplify_preserve_topology(item, tolerance)?);
            }
            GeoTypesGeometry::GeometryCollection(GeometryCollection(items))
        }
    })
}

/// Fast Ramer-Douglas-Peucker simplification (non-topology-preserving, linear tolerance) (`GEO-07`).
pub fn simplify_rdp(
    geom: &GeoTypesGeometry<f64>,
    tolerance: f64,
) -> GsResult<GeoTypesGeometry<f64>> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(GsError::invalid_param(
            "tolerance",
            format!("simplification tolerance must be finite and >= 0 (got {tolerance})"),
        ));
    }
    if tolerance == 0.0 || is_geometry_empty(geom) {
        return Ok(geom.clone());
    }
    check_finite_coords(geom, true)?;

    Ok(match geom {
        GeoTypesGeometry::Point(p) => GeoTypesGeometry::Point(*p),
        GeoTypesGeometry::MultiPoint(mp) => GeoTypesGeometry::MultiPoint(mp.clone()),
        GeoTypesGeometry::Line(l) => GeoTypesGeometry::Line(*l),
        GeoTypesGeometry::Rect(r) => GeoTypesGeometry::Rect(*r),
        GeoTypesGeometry::Triangle(t) => GeoTypesGeometry::Triangle(*t),
        GeoTypesGeometry::LineString(ls) => GeoTypesGeometry::LineString(ls.simplify(tolerance)),
        GeoTypesGeometry::MultiLineString(mls) => {
            GeoTypesGeometry::MultiLineString(mls.simplify(tolerance))
        }
        GeoTypesGeometry::Polygon(poly) => GeoTypesGeometry::Polygon(poly.simplify(tolerance)),
        GeoTypesGeometry::MultiPolygon(mp) => {
            GeoTypesGeometry::MultiPolygon(mp.simplify(tolerance))
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            let mut items = Vec::with_capacity(gc.0.len());
            for item in &gc.0 {
                items.push(simplify_rdp(item, tolerance)?);
            }
            GeoTypesGeometry::GeometryCollection(GeometryCollection(items))
        }
    })
}

// ============================================================================
// Buffer Approximation (`GEO-10`)
// ============================================================================

/// Compute an offset buffer polygon around any geometry using `BufferOptions` (`GEO-10`).
///
/// - Positive `distance` expands points into circles, lines into rounded/capped corridors,
///   and polygons outward.
/// - Negative `distance` erodes polygons inward (returning an empty polygon for points/lines
///   or when eroded completely away).
/// - Zero `distance` returns the polygon/multipolygon cleaned or an empty polygon for 0D/1D inputs.
pub fn buffer_with_options(
    geom: &GeoTypesGeometry<f64>,
    options: BufferOptions,
) -> GsResult<GeoTypesGeometry<f64>> {
    if !options.distance.is_finite() {
        return Err(GsError::invalid_param(
            "distance",
            format!("buffer distance must be finite (got {})", options.distance),
        ));
    }
    if is_geometry_empty(geom) {
        return Ok(GeoTypesGeometry::Polygon(Polygon::new(
            LineString::new(Vec::new()),
            Vec::new(),
        )));
    }
    ensure_overlay_coords_safe(geom)?;

    if options.distance == 0.0 {
        return Ok(match geom {
            GeoTypesGeometry::Polygon(p) => GeoTypesGeometry::Polygon(p.clone()),
            GeoTypesGeometry::MultiPolygon(mp) => GeoTypesGeometry::MultiPolygon(mp.clone()),
            GeoTypesGeometry::Rect(r) => GeoTypesGeometry::Polygon(r.to_polygon()),
            GeoTypesGeometry::Triangle(t) => GeoTypesGeometry::Polygon(t.to_polygon()),
            _ => GeoTypesGeometry::Polygon(Polygon::new(LineString::new(Vec::new()), Vec::new())),
        });
    }

    let quad_segs = options.quadrant_segments.clamp(1, 256);
    let round_angle = FRAC_PI_2 / quad_segs as f64;

    let cap = match options.cap_style {
        BufferCapStyle::Round => LineCap::Round(round_angle),
        BufferCapStyle::Flat => LineCap::Butt,
        BufferCapStyle::Square => LineCap::Square,
    };
    let join = match options.join_style {
        BufferJoinStyle::Round => LineJoin::Round(round_angle),
        BufferJoinStyle::Bevel => LineJoin::Bevel,
        BufferJoinStyle::Miter(limit) => {
            let safe_limit = if limit.is_finite() && limit > 0.0 {
                limit
            } else {
                2.0
            };
            LineJoin::Miter(safe_limit)
        }
    };

    let style = BufferStyle::new(options.distance)
        .line_cap(cap)
        .line_join(join);

    let mut mp = geom.buffer_with_style(style);
    match mp.0.len() {
        0 => Ok(GeoTypesGeometry::Polygon(Polygon::new(
            LineString::new(Vec::new()),
            Vec::new(),
        ))),
        1 => Ok(GeoTypesGeometry::Polygon(mp.0.remove(0))),
        _ => Ok(GeoTypesGeometry::MultiPolygon(mp)),
    }
}
