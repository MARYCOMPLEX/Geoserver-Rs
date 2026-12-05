//! Cached `proj4rs` coordinate transformer, densified BBOX transform (anti-meridian & polar safe),
//! validity domain checking, and coordinate rounding (`CRS-09`, `CRS-10`, `CRS-15`, `CRS-17`, `CRS-18`, `CRS-20`).

use crate::axis::{
    from_internal_en_bbox, from_internal_en_coord, from_internal_en_geometry,
    map_geometry_coords_infallible, to_internal_en_bbox, to_internal_en_coord,
    to_internal_en_geometry, AxisOrder,
};
use crate::id::CrsRef;
use crate::types::{CrsDefinition, CrsUnit};
use crate::vertical::{reject_3d_transform, validate_2d_crs_ref, validate_2d_proj4};
use geo_types::{
    Coord, Geometry, GeometryCollection, Line, LineString, MultiLineString, MultiPoint,
    MultiPolygon, Point, Polygon, Triangle,
};
use gs_kernel::{BBox2D, GsError, GsResult};
use proj4rs::Proj;
use serde::{Deserialize, Serialize};
use std::f64::consts::FRAC_PI_2;
use std::fmt;

/// Maximum safe latitude in degrees for Web Mercator (`EPSG:3857`, `atan(sinh(pi))`).
pub const WEB_MERCATOR_MAX_LAT: f64 = 85.051_128_779_806_59;

/// Default number of sample segments along each edge of a bounding box during reprojection.
const DEFAULT_BBOX_EDGE_SAMPLES: usize = 32;

/// Default interior grid resolution (`N x N`) sampled inside a bounding box during reprojection.
const DEFAULT_BBOX_INTERIOR_GRID: usize = 5;

/// Coordinate transformation contract (`CRS-09`, `CRS-10`).
///
/// All coordinates accepted and returned by trait methods use internal normalized
/// East-North (`X/Lon, Y/Lat`) axis order and degrees for geographic CRSs.
/// Use the helpers in [`crate::axis`] or [`ProjTransform::transform_coord_with_axes`]
/// when adapting protocol-specific wire axis orders (e.g. WMS 1.3.0 `EPSG:4326`).
pub trait CoordTransform: Send + Sync {
    fn source_crs(&self) -> &CrsRef;
    fn target_crs(&self) -> &CrsRef;
    fn transform_coord(&self, coord: Coord<f64>) -> GsResult<Coord<f64>>;
    fn transform_bbox(&self, bbox: BBox2D) -> GsResult<BBox2D>;
    fn transform_geometry(&self, geom: &Geometry<f64>) -> GsResult<Geometry<f64>>;
}

/// Pure-Rust `proj4rs`-backed 2D coordinate transformer handling radian↔degree conversion,
/// densified anti-meridian & polar-safe BBOX transforms, and explicit 3D rejection.
pub struct ProjTransform {
    source_def: CrsDefinition,
    target_def: CrsDefinition,
    src_proj: Proj,
    dst_proj: Proj,
    is_identity: bool,
}

impl fmt::Debug for ProjTransform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjTransform")
            .field("source_crs", &self.source_def.crs)
            .field("target_crs", &self.target_def.crs)
            .field("is_identity", &self.is_identity)
            .finish()
    }
}

impl ProjTransform {
    /// Construct a new 2D coordinate transformer between two [`CrsDefinition`]s.
    ///
    /// Rejects any 3D/vertical/compound CRS or vertical PROJ directive per `CRS-18` (Risk R1).
    pub fn try_new(source_def: CrsDefinition, target_def: CrsDefinition) -> GsResult<Self> {
        validate_2d_crs_ref(&source_def.crs)?;
        validate_2d_crs_ref(&target_def.crs)?;
        validate_2d_proj4(&source_def.proj4)?;
        validate_2d_proj4(&target_def.proj4)?;

        let src_proj = Proj::from_proj_string(&source_def.proj4).map_err(|e| GsError::Crs {
            message: format!(
                "failed to compile source CRS '{}' PROJ string '{}': {e}",
                source_def.crs, source_def.proj4
            ),
            code: Some(source_def.crs.as_auth_code()),
        })?;
        let dst_proj = Proj::from_proj_string(&target_def.proj4).map_err(|e| GsError::Crs {
            message: format!(
                "failed to compile target CRS '{}' PROJ string '{}': {e}",
                target_def.crs, target_def.proj4
            ),
            code: Some(target_def.crs.as_auth_code()),
        })?;

        let is_identity = source_def.crs == target_def.crs
            || normalize_proj4_for_eq(&source_def.proj4)
                == normalize_proj4_for_eq(&target_def.proj4);

        Ok(Self {
            source_def,
            target_def,
            src_proj,
            dst_proj,
            is_identity,
        })
    }

    /// Source CRS metadata.
    #[must_use]
    pub fn source_definition(&self) -> &CrsDefinition {
        &self.source_def
    }

    /// Target CRS metadata.
    #[must_use]
    pub fn target_definition(&self) -> &CrsDefinition {
        &self.target_def
    }

    /// Returns `true` if source and target share identical projection mathematics.
    #[must_use]
    pub const fn is_identity(&self) -> bool {
        self.is_identity
    }

    /// Transform a single internal `En` coordinate (degrees for geographic CRSs).
    #[inline]
    pub fn transform_xy(&self, x: f64, y: f64) -> GsResult<(f64, f64)> {
        if !x.is_finite() || !y.is_finite() {
            return Err(GsError::Crs {
                message: format!("non-finite input coordinate ({x}, {y})"),
                code: Some(self.source_def.crs.as_auth_code()),
            });
        }
        if self.is_identity {
            return Ok((x, y));
        }

        let mut pt = if self.src_proj.is_latlong() {
            (x.to_radians(), y.to_radians(), 0.0)
        } else {
            (x, y, 0.0)
        };

        proj4rs::transform::transform(&self.src_proj, &self.dst_proj, &mut pt).map_err(|e| {
            GsError::Crs {
                message: format!(
                    "coordinate transform {} -> {} failed at ({x}, {y}): {e}",
                    self.source_def.crs, self.target_def.crs
                ),
                code: Some(self.target_def.crs.as_auth_code()),
            }
        })?;

        let (ox, oy) = if self.dst_proj.is_latlong() {
            (pt.0.to_degrees(), pt.1.to_degrees())
        } else {
            (pt.0, pt.1)
        };

        if !ox.is_finite() || !oy.is_finite() {
            return Err(GsError::Crs {
                message: format!(
                    "coordinate transform {} -> {} produced non-finite output ({ox}, {oy}) for ({x}, {y})",
                    self.source_def.crs, self.target_def.crs
                ),
                code: Some(self.target_def.crs.as_auth_code()),
            });
        }

        Ok((ox, oy))
    }

    /// Transform a slice of internal `En` coordinates in-place (`GEO-13` support).
    pub fn transform_coords_in_place(&self, coords: &mut [Coord<f64>]) -> GsResult<()> {
        if self.is_identity {
            for c in coords.iter() {
                if !c.x.is_finite() || !c.y.is_finite() {
                    return Err(GsError::Crs {
                        message: format!("non-finite input coordinate ({}, {})", c.x, c.y),
                        code: Some(self.source_def.crs.as_auth_code()),
                    });
                }
            }
            return Ok(());
        }

        for c in coords.iter_mut() {
            let (ox, oy) = self.transform_xy(c.x, c.y)?;
            c.x = ox;
            c.y = oy;
        }
        Ok(())
    }

    /// Transform a coordinate with explicit external wire [`AxisOrder`]s on input and output.
    pub fn transform_coord_with_axes(
        &self,
        coord: Coord<f64>,
        src_axis: AxisOrder,
        dst_axis: AxisOrder,
    ) -> GsResult<Coord<f64>> {
        let internal_in = to_internal_en_coord(coord, src_axis);
        let internal_out = self.transform_coord(internal_in)?;
        Ok(from_internal_en_coord(internal_out, dst_axis))
    }

    /// Transform a bounding box with explicit external wire [`AxisOrder`]s on input and output.
    pub fn transform_bbox_with_axes(
        &self,
        bbox: BBox2D,
        src_axis: AxisOrder,
        dst_axis: AxisOrder,
    ) -> GsResult<BBox2D> {
        let internal_in = to_internal_en_bbox(bbox, src_axis);
        let internal_out = self.transform_bbox(internal_in)?;
        Ok(from_internal_en_bbox(internal_out, dst_axis))
    }

    /// Transform a geometry with explicit external wire [`AxisOrder`]s on input and output.
    pub fn transform_geometry_with_axes(
        &self,
        geom: &Geometry<f64>,
        src_axis: AxisOrder,
        dst_axis: AxisOrder,
    ) -> GsResult<Geometry<f64>> {
        let internal_in = to_internal_en_geometry(geom, src_axis);
        let internal_out = self.transform_geometry(&internal_in)?;
        Ok(from_internal_en_geometry(&internal_out, dst_axis))
    }

    /// Explicitly reject any 3D coordinate transformation request (`CRS-18`, Risk R1).
    ///
    /// GeoServer-RS never silently drops or ignores vertical heights on 3D transformation requests.
    pub fn transform_coord_3d(&self, _x: f64, _y: f64, _z: f64) -> GsResult<(f64, f64, f64)> {
        Err(reject_3d_transform(&self.source_def.crs, &self.target_def.crs))
    }

    /// Densified bounding box transformation that returns 1 or 2 boxes when the result
    /// crosses the anti-meridian (`±180°`) in a geographic target CRS (`CRS-10`, `CRS-20`).
    pub fn transform_bbox_split(&self, bbox: BBox2D) -> GsResult<Vec<BBox2D>> {
        if self.is_identity {
            if self.target_def.is_geographic && (bbox.max_x > 180.0 || bbox.min_x < -180.0) {
                return Ok(split_antimeridian_bbox(bbox));
            }
            return Ok(vec![bbox]);
        }

        let effective_src = self.clamp_source_bbox_for_target_singularity(bbox);
        let perimeter = self.sample_and_transform_perimeter(effective_src, DEFAULT_BBOX_EDGE_SAMPLES);
        let interior = self.sample_and_transform_interior(effective_src, DEFAULT_BBOX_INTERIOR_GRID);

        let all_pts: Vec<(f64, f64)> = perimeter
            .iter()
            .filter_map(|p| *p)
            .chain(interior)
            .collect();

        if all_pts.is_empty() {
            return Err(GsError::Crs {
                message: format!(
                    "no valid sample points when transforming bbox {:?} from {} to {}",
                    bbox, self.source_def.crs, self.target_def.crs
                ),
                code: Some(self.target_def.crs.as_auth_code()),
            });
        }

        // Check polar inclusion when projecting into a geographic CRS
        if self.dst_proj.is_latlong() {
            let contains_north_pole = self.bbox_encloses_pole(effective_src, 90.0);
            let contains_south_pole = self.bbox_encloses_pole(effective_src, -90.0);

            if contains_north_pole || contains_south_pole {
                let mut min_lat = f64::INFINITY;
                let mut max_lat = f64::NEG_INFINITY;
                for &(_, lat) in &all_pts {
                    min_lat = min_lat.min(lat);
                    max_lat = max_lat.max(lat);
                }
                if contains_north_pole {
                    max_lat = 90.0;
                }
                if contains_south_pole {
                    min_lat = -90.0;
                }
                let out = BBox2D::new(-180.0, min_lat.max(-90.0), 180.0, max_lat.min(90.0))
                    .ok_or_else(|| GsError::Crs {
                        message: "failed to construct polar geographic bbox".to_owned(),
                        code: Some(self.target_def.crs.as_auth_code()),
                    })?;
                return Ok(vec![out]);
            }

            // Detect anti-meridian crossing on consecutive perimeter samples
            let crosses_antimeridian = detect_perimeter_antimeridian_jump(&perimeter);
            if crosses_antimeridian {
                let mut min_lat = f64::INFINITY;
                let mut max_lat = f64::NEG_INFINITY;
                let mut u_min = f64::INFINITY;
                let mut u_max = f64::NEG_INFINITY;

                for &(lon, lat) in &all_pts {
                    min_lat = min_lat.min(lat);
                    max_lat = max_lat.max(lat);
                    let u = if lon < 0.0 { lon + 360.0 } else { lon };
                    u_min = u_min.min(u);
                    u_max = u_max.max(u);
                }

                // If unwrapped span covers < 359.9° and crosses 180°, split into two clean boxes!
                if u_min < 180.0 && u_max > 180.0 && (u_max - u_min) < 359.9 {
                    let east_box = BBox2D::new(
                        u_min.clamp(-180.0, 180.0),
                        min_lat.max(-90.0),
                        180.0,
                        max_lat.min(90.0),
                    );
                    let west_box = BBox2D::new(
                        -180.0,
                        min_lat.max(-90.0),
                        (u_max - 360.0).clamp(-180.0, 180.0),
                        max_lat.min(90.0),
                    );
                    let mut boxes = Vec::with_capacity(2);
                    if let Some(b) = east_box {
                        boxes.push(b);
                    }
                    if let Some(b) = west_box {
                        boxes.push(b);
                    }
                    if !boxes.is_empty() {
                        return Ok(boxes);
                    }
                }

                // Otherwise span covers the whole globe in longitude
                let out = BBox2D::new(-180.0, min_lat.max(-90.0), 180.0, max_lat.min(90.0))
                    .ok_or_else(|| GsError::Crs {
                        message: "failed to construct global anti-meridian bbox".to_owned(),
                        code: Some(self.target_def.crs.as_auth_code()),
                    })?;
                return Ok(vec![out]);
            }
        }

        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for &(x, y) in &all_pts {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }

        let out = BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| GsError::Crs {
            message: format!(
                "transformed bbox is invalid ({min_x}, {min_y}, {max_x}, {max_y})"
            ),
            code: Some(self.target_def.crs.as_auth_code()),
        })?;
        Ok(vec![out])
    }

    fn clamp_source_bbox_for_target_singularity(&self, bbox: BBox2D) -> BBox2D {
        // Mercator projections diverge to +/-infinity at +/-90° latitude.
        if self.src_proj.is_latlong() && self.dst_proj.projname() == "merc" {
            let max_lat = if is_web_mercator_crs(&self.target_def) {
                WEB_MERCATOR_MAX_LAT
            } else {
                89.5
            };
            let min_y = bbox.min_y.clamp(-max_lat, max_lat);
            let max_y = bbox.max_y.clamp(-max_lat, max_lat);
            if min_y <= max_y {
                return BBox2D {
                    min_x: bbox.min_x,
                    min_y,
                    max_x: bbox.max_x,
                    max_y,
                };
            }
        }
        bbox
    }

    fn sample_and_transform_perimeter(&self, bbox: BBox2D, segments: usize) -> Vec<Option<(f64, f64)>> {
        let mut out = Vec::with_capacity(segments * 4);
        let seg_f = segments as f64;
        // Bottom edge: (min_x -> max_x, min_y)
        for i in 0..segments {
            let t = i as f64 / seg_f;
            let x = bbox.min_x + t * bbox.width();
            out.push(self.transform_xy(x, bbox.min_y).ok());
        }
        // Right edge: (max_x, min_y -> max_y)
        for i in 0..segments {
            let t = i as f64 / seg_f;
            let y = bbox.min_y + t * bbox.height();
            out.push(self.transform_xy(bbox.max_x, y).ok());
        }
        // Top edge: (max_x -> min_x, max_y)
        for i in 0..segments {
            let t = i as f64 / seg_f;
            let x = bbox.max_x - t * bbox.width();
            out.push(self.transform_xy(x, bbox.max_y).ok());
        }
        // Left edge: (min_x, max_y -> min_y)
        for i in 0..segments {
            let t = i as f64 / seg_f;
            let y = bbox.max_y - t * bbox.height();
            out.push(self.transform_xy(bbox.min_x, y).ok());
        }
        out
    }

    fn sample_and_transform_interior(&self, bbox: BBox2D, grid: usize) -> Vec<(f64, f64)> {
        let mut out = Vec::with_capacity(grid * grid);
        let denom = (grid + 1) as f64;
        for ix in 1..=grid {
            let tx = ix as f64 / denom;
            let x = bbox.min_x + tx * bbox.width();
            for iy in 1..=grid {
                let ty = iy as f64 / denom;
                let y = bbox.min_y + ty * bbox.height();
                if let Ok(pt) = self.transform_xy(x, y) {
                    out.push(pt);
                }
            }
        }
        out
    }

    /// Determine whether a projected source bbox encloses the North (`+90`) or South (`-90`) pole.
    fn bbox_encloses_pole(&self, src_bbox: BBox2D, pole_lat_deg: f64) -> bool {
        if self.src_proj.is_latlong() || !self.dst_proj.is_latlong() {
            return false;
        }
        let mut pole = (
            0.0_f64,
            if pole_lat_deg > 0.0 {
                FRAC_PI_2
            } else {
                -FRAC_PI_2
            },
            0.0_f64,
        );
        if proj4rs::transform::transform(&self.dst_proj, &self.src_proj, &mut pole).is_err() {
            return false;
        }
        let (px, py) = (pole.0, pole.1);
        if !px.is_finite() || !py.is_finite() {
            return false;
        }
        if !(px >= src_bbox.min_x
            && px <= src_bbox.max_x
            && py >= src_bbox.min_y
            && py <= src_bbox.max_y)
        {
            return false;
        }
        // Double-check by inverse-transforming back to target geographic coordinates
        match self.transform_xy(px, py) {
            Ok((_, lat)) => (lat - pole_lat_deg).abs() < 0.05,
            Err(_) => false,
        }
    }
}

impl CoordTransform for ProjTransform {
    fn source_crs(&self) -> &CrsRef {
        &self.source_def.crs
    }

    fn target_crs(&self) -> &CrsRef {
        &self.target_def.crs
    }

    fn transform_coord(&self, coord: Coord<f64>) -> GsResult<Coord<f64>> {
        let (x, y) = self.transform_xy(coord.x, coord.y)?;
        Ok(Coord { x, y })
    }

    fn transform_bbox(&self, bbox: BBox2D) -> GsResult<BBox2D> {
        let boxes = self.transform_bbox_split(bbox)?;
        match boxes.as_slice() {
            [single] => Ok(*single),
            [first, rest @ ..] => {
                // Two split boxes straddling the anti-meridian: return safe enclosing [-180, 180]
                // single-bbox union so downstream spatial queries never drop features on the dateline.
                let mut min_y = first.min_y;
                let mut max_y = first.max_y;
                for b in rest {
                    min_y = min_y.min(b.min_y);
                    max_y = max_y.max(b.max_y);
                }
                if self.dst_proj.is_latlong() {
                    BBox2D::new(-180.0, min_y, 180.0, max_y).ok_or_else(|| GsError::Crs {
                        message: "invalid union bbox across anti-meridian".to_owned(),
                        code: Some(self.target_def.crs.as_auth_code()),
                    })
                } else {
                    let mut u = *first;
                    for b in rest {
                        u = u.union(b);
                    }
                    Ok(u)
                }
            }
            [] => Err(GsError::Crs {
                message: "empty transformed bbox".to_owned(),
                code: Some(self.target_def.crs.as_auth_code()),
            }),
        }
    }

    fn transform_geometry(&self, geom: &Geometry<f64>) -> GsResult<Geometry<f64>> {
        if self.is_identity {
            return Ok(geom.clone());
        }
        transform_geometry_with(geom, |c| self.transform_coord(c))
    }
}

fn transform_geometry_with<F>(geom: &Geometry<f64>, f: F) -> GsResult<Geometry<f64>>
where
    F: Fn(Coord<f64>) -> GsResult<Coord<f64>> + Copy,
{
    Ok(match geom {
        Geometry::Point(p) => Geometry::Point(Point::from(f(p.0)?)),
        Geometry::Line(l) => Geometry::Line(Line::new(f(l.start)?, f(l.end)?)),
        Geometry::LineString(ls) => Geometry::LineString(transform_linestring(ls, f)?),
        Geometry::Polygon(poly) => Geometry::Polygon(transform_polygon(poly, f)?),
        Geometry::MultiPoint(mp) => {
            let pts: GsResult<Vec<Point<f64>>> =
                mp.0.iter().map(|p| f(p.0).map(Point::from)).collect();
            Geometry::MultiPoint(MultiPoint::new(pts?))
        }
        Geometry::MultiLineString(mls) => {
            let lines: GsResult<Vec<LineString<f64>>> = mls
                .0
                .iter()
                .map(|ls| transform_linestring(ls, f))
                .collect();
            Geometry::MultiLineString(MultiLineString::new(lines?))
        }
        Geometry::MultiPolygon(mpoly) => {
            let polys: GsResult<Vec<Polygon<f64>>> = mpoly
                .0
                .iter()
                .map(|p| transform_polygon(p, f))
                .collect();
            Geometry::MultiPolygon(MultiPolygon::new(polys?))
        }
        Geometry::GeometryCollection(gc) => {
            let geoms: GsResult<Vec<Geometry<f64>>> = gc
                .0
                .iter()
                .map(|g| transform_geometry_with(g, f))
                .collect();
            Geometry::GeometryCollection(GeometryCollection::new_from(geoms?))
        }
        Geometry::Rect(r) => {
            // Reprojecting an axis-aligned rectangle produces a general quadrilateral polygon.
            let min = r.min();
            let max = r.max();
            let c0 = f(Coord { x: min.x, y: min.y })?;
            let c1 = f(Coord { x: max.x, y: min.y })?;
            let c2 = f(Coord { x: max.x, y: max.y })?;
            let c3 = f(Coord { x: min.x, y: max.y })?;
            Geometry::Polygon(Polygon::new(LineString::new(vec![c0, c1, c2, c3, c0]), vec![]))
        }
        Geometry::Triangle(t) => Geometry::Triangle(Triangle::new(f(t.v1())?, f(t.v2())?, f(t.v3())?)),
    })
}

fn transform_linestring<F>(ls: &LineString<f64>, f: F) -> GsResult<LineString<f64>>
where
    F: Fn(Coord<f64>) -> GsResult<Coord<f64>> + Copy,
{
    let coords: GsResult<Vec<Coord<f64>>> = ls.0.iter().copied().map(f).collect();
    Ok(LineString::new(coords?))
}

fn transform_polygon<F>(poly: &Polygon<f64>, f: F) -> GsResult<Polygon<f64>>
where
    F: Fn(Coord<f64>) -> GsResult<Coord<f64>> + Copy,
{
    let exterior = transform_linestring(poly.exterior(), f)?;
    let interiors: GsResult<Vec<LineString<f64>>> = poly
        .interiors()
        .iter()
        .map(|ring| transform_linestring(ring, f))
        .collect();
    Ok(Polygon::new(exterior, interiors?))
}

fn detect_perimeter_antimeridian_jump(perimeter: &[Option<(f64, f64)>]) -> bool {
    let valid: Vec<(f64, f64)> = perimeter.iter().filter_map(|p| *p).collect();
    if valid.len() < 2 {
        return false;
    }
    for pair in valid.windows(2) {
        if (pair[1].0 - pair[0].0).abs() > 180.0 {
            return true;
        }
    }
    if let (Some(first), Some(last)) = (valid.first(), valid.last()) {
        if (first.0 - last.0).abs() > 180.0 {
            return true;
        }
    }
    false
}

fn is_web_mercator_crs(def: &CrsDefinition) -> bool {
    matches!(def.crs.epsg_code(), Some(3857 | 3785 | 900913 | 102100))
        || (def.proj4.contains("+proj=merc")
            && def.proj4.contains("+a=6378137")
            && def.proj4.contains("+b=6378137"))
}

fn normalize_proj4_for_eq(s: &str) -> Vec<String> {
    let mut toks: Vec<String> = s
        .split_whitespace()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| t != "+no_defs" && t != "+type=crs")
        .collect();
    toks.sort();
    toks
}

// ============================================================================
// Anti-Meridian Utilities (`CRS-20`)
// ============================================================================

/// Normalize a longitude in degrees into the canonical `[-180.0, 180.0]` interval.
#[must_use]
pub fn normalize_longitude(lon_deg: f64) -> f64 {
    if !lon_deg.is_finite() {
        return lon_deg;
    }
    if (-180.0..=180.0).contains(&lon_deg) {
        return lon_deg;
    }
    let mut x = (lon_deg + 180.0).rem_euclid(360.0) - 180.0;
    if x == -180.0 && lon_deg > 0.0 {
        x = 180.0;
    }
    x
}

/// Split an extended geographic bounding box that crosses the anti-meridian
/// (e.g. `[170, -10, 190, 10]` or `[-190, -10, -170, 10]`) into 1 or 2 canonical
/// `[-180, 180]` bounding boxes (`CRS-20`).
#[must_use]
pub fn split_antimeridian_bbox(bbox: BBox2D) -> Vec<BBox2D> {
    if bbox.width() >= 360.0 {
        return vec![BBox2D {
            min_x: -180.0,
            min_y: bbox.min_y.max(-90.0),
            max_x: 180.0,
            max_y: bbox.max_y.min(90.0),
        }];
    }
    if bbox.min_x >= -180.0 && bbox.max_x <= 180.0 {
        return vec![bbox];
    }

    let min_lon = normalize_longitude(bbox.min_x);
    let max_lon = normalize_longitude(bbox.max_x);
    let min_lat = bbox.min_y.max(-90.0);
    let max_lat = bbox.max_y.min(90.0);

    if min_lon <= max_lon {
        BBox2D::new(min_lon, min_lat, max_lon, max_lat)
            .into_iter()
            .collect()
    } else {
        let mut out = Vec::with_capacity(2);
        if let Some(east) = BBox2D::new(min_lon, min_lat, 180.0, max_lat) {
            out.push(east);
        }
        if let Some(west) = BBox2D::new(-180.0, min_lat, max_lon, max_lat) {
            out.push(west);
        }
        out
    }
}

/// Split a geographic [`LineString<f64>`] at any segment crossing the anti-meridian (`|Δlon| > 180°`)
/// by interpolating the crossing latitude on `±180°` (`CRS-20`).
#[must_use]
pub fn split_antimeridian_linestring(ls: &LineString<f64>) -> MultiLineString<f64> {
    if ls.0.len() < 2 {
        return MultiLineString::new(vec![ls.clone()]);
    }

    let mut segments: Vec<LineString<f64>> = Vec::new();
    let mut current: Vec<Coord<f64>> = vec![ls.0[0]];

    for pair in ls.0.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dlon = b.x - a.x;

        if dlon.abs() > 180.0 {
            // Crossing from East (+180) to West (-180) or vice versa
            let (edge_a, edge_b, b_unwrapped) = if dlon < -180.0 {
                // e.g. 175 -> -175 (unwrapped b is +185)
                (180.0, -180.0, b.x + 360.0)
            } else {
                // e.g. -175 -> 175 (unwrapped b is -185)
                (-180.0, 180.0, b.x - 360.0)
            };
            let denom = b_unwrapped - a.x;
            let t = if denom.abs() > 1e-12 {
                ((edge_a - a.x) / denom).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let cross_lat = a.y + t * (b.y - a.y);

            current.push(Coord {
                x: edge_a,
                y: cross_lat,
            });
            segments.push(LineString::new(current));
            current = vec![
                Coord {
                    x: edge_b,
                    y: cross_lat,
                },
                b,
            ];
        } else {
            current.push(b);
        }
    }

    if !current.is_empty() {
        segments.push(LineString::new(current));
    }
    MultiLineString::new(segments)
}

// ============================================================================
// Validity Domain Checking (`CRS-15`)
// ============================================================================

/// Outcome of checking whether a coordinate or bounding box lies inside a CRS's valid area of use.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum DomainCheckResult {
    /// Coordinate/bbox lies completely inside the CRS area of use.
    WithinDomain,
    /// Coordinate/bbox falls outside (or only partially overlaps) the CRS area of use.
    OutsideDomain { domain: BBox2D },
    /// CRS has no declared `area_bbox`.
    UnknownDomain,
}

/// Handling strategy when an input coordinate falls outside a CRS's valid domain (`CRS-15`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutOfBoundsPolicy {
    /// Allow out-of-domain coordinates through without clamping.
    #[default]
    Allow,
    /// Clamp out-of-domain WGS 84 coordinates to the CRS's `area_bbox`.
    ClampToDomain,
    /// Return a `GsError::Crs` error when outside the CRS's valid `area_bbox`.
    Reject,
}

/// Check whether a WGS 84 `(lon, lat)` coordinate falls within `def.area_bbox` (`CRS-15`).
#[must_use]
pub fn check_wgs84_coord_in_domain(def: &CrsDefinition, lon_lat: Coord<f64>) -> DomainCheckResult {
    match def.area_bbox {
        None => DomainCheckResult::UnknownDomain,
        Some(domain) => {
            if lon_lat.x >= domain.min_x
                && lon_lat.x <= domain.max_x
                && lon_lat.y >= domain.min_y
                && lon_lat.y <= domain.max_y
            {
                DomainCheckResult::WithinDomain
            } else {
                DomainCheckResult::OutsideDomain { domain }
            }
        }
    }
}

/// Check whether a WGS 84 bounding box is fully contained inside `def.area_bbox` (`CRS-15`).
#[must_use]
pub fn check_wgs84_bbox_in_domain(def: &CrsDefinition, bbox_wgs84: BBox2D) -> DomainCheckResult {
    match def.area_bbox {
        None => DomainCheckResult::UnknownDomain,
        Some(domain) => {
            if bbox_wgs84.min_x >= domain.min_x
                && bbox_wgs84.max_x <= domain.max_x
                && bbox_wgs84.min_y >= domain.min_y
                && bbox_wgs84.max_y <= domain.max_y
            {
                DomainCheckResult::WithinDomain
            } else {
                DomainCheckResult::OutsideDomain { domain }
            }
        }
    }
}

/// Apply an [`OutOfBoundsPolicy`] to a WGS 84 `(lon, lat)` coordinate relative to `def.area_bbox`.
pub fn apply_domain_policy_wgs84(
    def: &CrsDefinition,
    lon_lat: Coord<f64>,
    policy: OutOfBoundsPolicy,
) -> GsResult<Coord<f64>> {
    match check_wgs84_coord_in_domain(def, lon_lat) {
        DomainCheckResult::WithinDomain | DomainCheckResult::UnknownDomain => Ok(lon_lat),
        DomainCheckResult::OutsideDomain { domain } => match policy {
            OutOfBoundsPolicy::Allow => Ok(lon_lat),
            OutOfBoundsPolicy::ClampToDomain => Ok(Coord {
                x: lon_lat.x.clamp(domain.min_x, domain.max_x),
                y: lon_lat.y.clamp(domain.min_y, domain.max_y),
            }),
            OutOfBoundsPolicy::Reject => Err(GsError::Crs {
                message: format!(
                    "coordinate ({}, {}) lies outside valid domain [{}, {}, {}, {}] of {}",
                    lon_lat.x,
                    lon_lat.y,
                    domain.min_x,
                    domain.min_y,
                    domain.max_x,
                    domain.max_y,
                    def.crs
                ),
                code: Some(def.crs.as_auth_code()),
            }),
        },
    }
}

// ============================================================================
// Output Coordinate Rounding (`CRS-17`)
// ============================================================================

/// Precision settings for rounding output coordinates (`CRS-17`, `CFG-10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CoordPrecision {
    /// Maximum decimal digits after the decimal point (clamped to `0..=15`).
    pub decimals: u32,
}

impl CoordPrecision {
    /// Construct a precision policy with `decimals` fractional digits (max 15).
    #[must_use]
    pub const fn new(decimals: u32) -> Self {
        Self {
            decimals: if decimals > 15 { 15 } else { decimals },
        }
    }

    /// Sensible default decimal precision for a given [`CrsUnit`] (8 for degrees ~1.1 mm, 3 for metres/feet ~1 mm).
    #[must_use]
    pub const fn default_for_unit(unit: CrsUnit) -> Self {
        match unit {
            CrsUnit::Degree => Self { decimals: 8 },
            CrsUnit::Metre | CrsUnit::Foot | CrsUnit::UsSurveyFoot => Self { decimals: 3 },
        }
    }

    /// Round a scalar floating-point coordinate value.
    #[inline]
    #[must_use]
    pub fn round_f64(self, value: f64) -> f64 {
        round_f64(value, self.decimals)
    }

    /// Round a 2D coordinate.
    #[inline]
    #[must_use]
    pub fn round_coord(self, coord: Coord<f64>) -> Coord<f64> {
        round_coord(coord, self.decimals)
    }

    /// Round a 2D bounding box.
    #[inline]
    #[must_use]
    pub fn round_bbox(self, bbox: BBox2D) -> BBox2D {
        round_bbox(bbox, self.decimals)
    }

    /// Round every vertex of a [`Geometry<f64>`].
    #[must_use]
    pub fn round_geometry(self, geom: &Geometry<f64>) -> Geometry<f64> {
        round_geometry(geom, self.decimals)
    }
}

/// Round a single `f64` to `decimals` fractional places (clamped to `<= 15`, avoids `-0.0`).
#[inline]
#[must_use]
pub fn round_f64(value: f64, decimals: u32) -> f64 {
    if !value.is_finite() {
        return value;
    }
    let d = decimals.min(15) as i32;
    let factor = 10_f64.powi(d);
    let rounded = (value * factor).round() / factor;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// Round both components of a [`Coord<f64>`] to `decimals` fractional places (`CRS-17`).
#[inline]
#[must_use]
pub fn round_coord(coord: Coord<f64>, decimals: u32) -> Coord<f64> {
    Coord {
        x: round_f64(coord.x, decimals),
        y: round_f64(coord.y, decimals),
    }
}

/// Round all four bounds of a [`BBox2D`] to `decimals` fractional places (`CRS-17`).
#[inline]
#[must_use]
pub fn round_bbox(bbox: BBox2D, decimals: u32) -> BBox2D {
    BBox2D {
        min_x: round_f64(bbox.min_x, decimals),
        min_y: round_f64(bbox.min_y, decimals),
        max_x: round_f64(bbox.max_x, decimals),
        max_y: round_f64(bbox.max_y, decimals),
    }
}

/// Round every vertex of a [`Geometry<f64>`] to `decimals` fractional places (`CRS-17`).
#[must_use]
pub fn round_geometry(geom: &Geometry<f64>, decimals: u32) -> Geometry<f64> {
    map_geometry_coords_infallible(geom, |c| round_coord(c, decimals))
}

// Compile-time assertion that ProjTransform is thread-safe for DashMap caching.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ProjTransform>();
};
