//! Unified OGC geometry model with Z/M ordinate retention (`GEO-01`).
//!
//! Standards referenced:
//! - OGC Simple Feature Access - Part 1: Common Architecture (ISO 19125-1)
//! - ISO/IEC 13249-3 (SQL/MM Spatial) coordinate dimension conventions

use geo::BoundingRect;
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Point, Polygon,
};
use gs_kernel::{BBox2D, GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::fmt;

/// OGC Simple Features geometry type discriminant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum GeometryType {
    Point,
    LineString,
    Polygon,
    MultiPoint,
    MultiLineString,
    MultiPolygon,
    GeometryCollection,
    Geometry,
}

impl GeometryType {
    /// Detect the OGC geometry type of a [`geo_types::Geometry`].
    #[must_use]
    pub fn of_geometry(geom: &GeoTypesGeometry<f64>) -> Self {
        match geom {
            GeoTypesGeometry::Point(_) => Self::Point,
            GeoTypesGeometry::Line(_) | GeoTypesGeometry::LineString(_) => Self::LineString,
            GeoTypesGeometry::Polygon(_)
            | GeoTypesGeometry::Rect(_)
            | GeoTypesGeometry::Triangle(_) => Self::Polygon,
            GeoTypesGeometry::MultiPoint(_) => Self::MultiPoint,
            GeoTypesGeometry::MultiLineString(_) => Self::MultiLineString,
            GeoTypesGeometry::MultiPolygon(_) => Self::MultiPolygon,
            GeoTypesGeometry::GeometryCollection(_) => Self::GeometryCollection,
        }
    }

    /// Canonical OGC Simple Features name string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Point => "Point",
            Self::LineString => "LineString",
            Self::Polygon => "Polygon",
            Self::MultiPoint => "MultiPoint",
            Self::MultiLineString => "MultiLineString",
            Self::MultiPolygon => "MultiPolygon",
            Self::GeometryCollection => "GeometryCollection",
            Self::Geometry => "Geometry",
        }
    }

    /// ISO WKB base type code (1..=7), or `None` for the abstract [`Self::Geometry`].
    #[must_use]
    pub const fn wkb_base_code(self) -> Option<u32> {
        match self {
            Self::Point => Some(1),
            Self::LineString => Some(2),
            Self::Polygon => Some(3),
            Self::MultiPoint => Some(4),
            Self::MultiLineString => Some(5),
            Self::MultiPolygon => Some(6),
            Self::GeometryCollection => Some(7),
            Self::Geometry => None,
        }
    }

    /// Parse an ISO WKB base geometry type code (`1..=7`).
    #[must_use]
    pub const fn from_wkb_base_code(code: u32) -> Option<Self> {
        match code {
            1 => Some(Self::Point),
            2 => Some(Self::LineString),
            3 => Some(Self::Polygon),
            4 => Some(Self::MultiPoint),
            5 => Some(Self::MultiLineString),
            6 => Some(Self::MultiPolygon),
            7 => Some(Self::GeometryCollection),
            _ => None,
        }
    }

    /// Returns true if this type is a multi-geometry or collection.
    #[must_use]
    pub const fn is_collection(self) -> bool {
        matches!(
            self,
            Self::MultiPoint
                | Self::MultiLineString
                | Self::MultiPolygon
                | Self::GeometryCollection
        )
    }

    /// Returns true if this is a 0-dimensional puntal type.
    #[must_use]
    pub const fn is_puntal(self) -> bool {
        matches!(self, Self::Point | Self::MultiPoint)
    }

    /// Returns true if this is a 1-dimensional linear type.
    #[must_use]
    pub const fn is_linear(self) -> bool {
        matches!(self, Self::LineString | Self::MultiLineString)
    }

    /// Returns true if this is a 2-dimensional areal type.
    #[must_use]
    pub const fn is_areal(self) -> bool {
        matches!(self, Self::Polygon | Self::MultiPolygon)
    }
}

impl fmt::Display for GeometryType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Optional Z/M coordinate dimension metadata preserved alongside 2D geometries (`GEO-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum CoordDimension {
    #[default]
    Xy,
    Xyz,
    Xym,
    Xyzm,
}

impl CoordDimension {
    /// Construct from `(has_z, has_m)` flags.
    #[must_use]
    pub const fn from_zm(has_z: bool, has_m: bool) -> Self {
        match (has_z, has_m) {
            (false, false) => Self::Xy,
            (true, false) => Self::Xyz,
            (false, true) => Self::Xym,
            (true, true) => Self::Xyzm,
        }
    }

    /// Returns true if Z (elevation) ordinates are present.
    #[must_use]
    pub const fn has_z(self) -> bool {
        matches!(self, Self::Xyz | Self::Xyzm)
    }

    /// Returns true if M (measure) ordinates are present.
    #[must_use]
    pub const fn has_m(self) -> bool {
        matches!(self, Self::Xym | Self::Xyzm)
    }

    /// Total number of scalar ordinates per vertex (`2`, `3`, or `4`).
    #[must_use]
    pub const fn coord_len(self) -> usize {
        match self {
            Self::Xy => 2,
            Self::Xyz | Self::Xym => 3,
            Self::Xyzm => 4,
        }
    }

    /// ISO WKB dimension offset (`0`, `1000`, `2000`, `3000`).
    #[must_use]
    pub const fn iso_wkb_offset(self) -> u32 {
        match self {
            Self::Xy => 0,
            Self::Xyz => 1000,
            Self::Xym => 2000,
            Self::Xyzm => 3000,
        }
    }

    /// WKT dimension suffix (`""`, `" Z"`, `" M"`, `" ZM"`).
    #[must_use]
    pub const fn wkt_suffix(self) -> &'static str {
        match self {
            Self::Xy => "",
            Self::Xyz => " Z",
            Self::Xym => " M",
            Self::Xyzm => " ZM",
        }
    }
}

/// Policy controlling how Z and M ordinates are retained or stripped (`GEO-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ZmRetentionPolicy {
    /// Retain both Z and M ordinates intact.
    #[default]
    Preserve,
    /// Retain Z (elevation) if present, stripping M (measure) ordinates.
    KeepZDropM,
    /// Strip both Z and M ordinates, producing strictly 2D `XY` geometries.
    StripZm,
    /// Reject any geometry containing Z or M ordinates with a validation error.
    RejectZm,
}

/// Full 2D/3D/4D vertex coordinate carrying optional Z and M ordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CoordZm {
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub m: Option<f64>,
}

impl CoordZm {
    /// Construct a 2D coordinate.
    #[must_use]
    pub const fn xy(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            z: None,
            m: None,
        }
    }

    /// Construct a 3D XYZ coordinate.
    #[must_use]
    pub const fn xyz(x: f64, y: f64, z: f64) -> Self {
        Self {
            x,
            y,
            z: Some(z),
            m: None,
        }
    }

    /// Construct an XYM coordinate.
    #[must_use]
    pub const fn xym(x: f64, y: f64, m: f64) -> Self {
        Self {
            x,
            y,
            z: None,
            m: Some(m),
        }
    }

    /// Construct a 4D XYZM coordinate.
    #[must_use]
    pub const fn xyzm(x: f64, y: f64, z: f64, m: f64) -> Self {
        Self {
            x,
            y,
            z: Some(z),
            m: Some(m),
        }
    }

    /// Project to a 2D [`geo_types::Coord`].
    #[must_use]
    pub const fn to_coord2d(self) -> Coord<f64> {
        Coord {
            x: self.x,
            y: self.y,
        }
    }
}

/// Wrapper pairing a 2D [`geo_types::Geometry`] with optional SRID, dimension metadata,
/// and per-vertex Z/M ordinates stored in canonical preorder vertex traversal order (`GEO-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GsGeometry {
    pub geom: GeoTypesGeometry<f64>,
    pub srid: Option<i32>,
    pub dimension: CoordDimension,
    /// Per-vertex Z elevation ordinates aligned 1:1 with canonical vertex order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub z_values: Vec<f64>,
    /// Per-vertex M measure ordinates aligned 1:1 with canonical vertex order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub m_values: Vec<f64>,
}

impl GsGeometry {
    /// Construct a 2D [`GsGeometry`] with optional SRID.
    #[must_use]
    pub fn new(geom: GeoTypesGeometry<f64>, srid: Option<i32>) -> Self {
        Self {
            geom,
            srid,
            dimension: CoordDimension::Xy,
            z_values: Vec::new(),
            m_values: Vec::new(),
        }
    }

    /// Construct a 2D [`GsGeometry`] without an SRID.
    #[must_use]
    pub fn from_2d(geom: GeoTypesGeometry<f64>) -> Self {
        Self::new(geom, None)
    }

    /// Construct a [`GsGeometry`] with explicit Z/M ordinate vectors, validating alignment.
    pub fn with_zm(
        geom: GeoTypesGeometry<f64>,
        srid: Option<i32>,
        dimension: CoordDimension,
        z_values: Vec<f64>,
        m_values: Vec<f64>,
    ) -> GsResult<Self> {
        let n = geometry_vertex_count(&geom);
        if dimension.has_z() {
            if z_values.len() != n {
                return Err(GsError::invalid_param(
                    "z_values",
                    format!(
                        "Z ordinate count ({}) does not match geometry vertex count ({n})",
                        z_values.len()
                    ),
                ));
            }
        } else if !z_values.is_empty() {
            return Err(GsError::invalid_param(
                "z_values",
                "Z ordinates supplied for a dimension without Z",
            ));
        }

        if dimension.has_m() {
            if m_values.len() != n {
                return Err(GsError::invalid_param(
                    "m_values",
                    format!(
                        "M ordinate count ({}) does not match geometry vertex count ({n})",
                        m_values.len()
                    ),
                ));
            }
        } else if !m_values.is_empty() {
            return Err(GsError::invalid_param(
                "m_values",
                "M ordinates supplied for a dimension without M",
            ));
        }

        Ok(Self {
            geom,
            srid,
            dimension,
            z_values,
            m_values,
        })
    }

    /// Construct a 3D XYZ geometry with validated per-vertex Z ordinates.
    pub fn with_z(
        geom: GeoTypesGeometry<f64>,
        srid: Option<i32>,
        z_values: Vec<f64>,
    ) -> GsResult<Self> {
        Self::with_zm(geom, srid, CoordDimension::Xyz, z_values, Vec::new())
    }

    /// Construct an XYM geometry with validated per-vertex M ordinates.
    pub fn with_m(
        geom: GeoTypesGeometry<f64>,
        srid: Option<i32>,
        m_values: Vec<f64>,
    ) -> GsResult<Self> {
        Self::with_zm(geom, srid, CoordDimension::Xym, Vec::new(), m_values)
    }

    /// Builder-style SRID assignment.
    #[must_use]
    pub const fn with_srid(mut self, srid: Option<i32>) -> Self {
        self.srid = srid;
        self
    }

    /// OGC geometry type discriminant.
    #[must_use]
    pub fn geometry_type(&self) -> GeometryType {
        GeometryType::of_geometry(&self.geom)
    }

    /// 2D axis-aligned bounding box of this geometry.
    #[must_use]
    pub fn bbox(&self) -> Option<BBox2D> {
        geometry_bbox(&self.geom)
    }

    /// Total number of vertices in canonical traversal order.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        geometry_vertex_count(&self.geom)
    }

    /// Returns true if this geometry contains no vertices.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        is_geometry_empty(&self.geom)
    }

    /// Extract all vertices paired with their retained Z and M ordinates.
    #[must_use]
    pub fn coords_zm(&self) -> Vec<CoordZm> {
        let mut coords2d = Vec::with_capacity(self.vertex_count());
        collect_coords_2d(&self.geom, &mut coords2d);
        coords2d
            .into_iter()
            .enumerate()
            .map(|(i, c)| CoordZm {
                x: c.x,
                y: c.y,
                z: if self.dimension.has_z() {
                    self.z_values.get(i).copied()
                } else {
                    None
                },
                m: if self.dimension.has_m() {
                    self.m_values.get(i).copied()
                } else {
                    None
                },
            })
            .collect()
    }

    /// Apply a [`ZmRetentionPolicy`] to this geometry, returning a conforming copy or error.
    pub fn apply_zm_policy(&self, policy: ZmRetentionPolicy) -> GsResult<Self> {
        match policy {
            ZmRetentionPolicy::Preserve => Ok(self.clone()),
            ZmRetentionPolicy::KeepZDropM => Ok(Self {
                geom: self.geom.clone(),
                srid: self.srid,
                dimension: if self.dimension.has_z() {
                    CoordDimension::Xyz
                } else {
                    CoordDimension::Xy
                },
                z_values: if self.dimension.has_z() {
                    self.z_values.clone()
                } else {
                    Vec::new()
                },
                m_values: Vec::new(),
            }),
            ZmRetentionPolicy::StripZm => Ok(self.strip_zm()),
            ZmRetentionPolicy::RejectZm => {
                if self.dimension != CoordDimension::Xy {
                    Err(GsError::Validation {
                        message: format!(
                            "geometry has dimension {:?}, but policy requires strictly 2D XY",
                            self.dimension
                        ),
                        locator: Some("dimension".to_owned()),
                    })
                } else {
                    Ok(self.clone())
                }
            }
        }
    }

    /// Return a strictly 2D copy of this geometry preserving its SRID.
    #[must_use]
    pub fn strip_zm(&self) -> Self {
        Self {
            geom: self.geom.clone(),
            srid: self.srid,
            dimension: CoordDimension::Xy,
            z_values: Vec::new(),
            m_values: Vec::new(),
        }
    }

    /// Normalize non-OGC `geo_types` variants (`Line`, `Rect`, `Triangle`) into canonical
    /// OGC Simple Features variants (`LineString`, `Polygon`) while retaining SRID and Z/M.
    #[must_use]
    pub fn normalize_ogc(&self) -> Self {
        Self {
            geom: normalize_ogc_geometry(&self.geom),
            srid: self.srid,
            dimension: self.dimension,
            z_values: self.z_values.clone(),
            m_values: self.m_values.clone(),
        }
    }

    /// Consume into the underlying 2D [`geo_types::Geometry<f64>`].
    #[must_use]
    pub fn into_geo_types(self) -> GeoTypesGeometry<f64> {
        self.geom
    }
}

impl From<GeoTypesGeometry<f64>> for GsGeometry {
    fn from(geom: GeoTypesGeometry<f64>) -> Self {
        Self::new(geom, None)
    }
}

impl From<GsGeometry> for GeoTypesGeometry<f64> {
    fn from(gs: GsGeometry) -> Self {
        gs.geom
    }
}

/// Returns true if `p` encodes an ISO/OGC `POINT EMPTY` sentinel (`(NaN, NaN)`).
#[must_use]
pub fn is_empty_point(p: &Point<f64>) -> bool {
    p.x().is_nan() && p.y().is_nan()
}

/// Construct the canonical `POINT EMPTY` sentinel (`Point(NaN, NaN)`).
#[must_use]
pub const fn empty_point() -> Point<f64> {
    Point(Coord {
        x: f64::NAN,
        y: f64::NAN,
    })
}

/// Compute the 2D axis-aligned bounding box of a [`geo_types::Geometry`].
#[must_use]
pub fn geometry_bbox(geom: &GeoTypesGeometry<f64>) -> Option<BBox2D> {
    if is_geometry_empty(geom) {
        return None;
    }
    geom.bounding_rect()
        .and_then(|r| BBox2D::new(r.min().x, r.min().y, r.max().x, r.max().y))
}

/// Count vertices in canonical preorder traversal order (matching WKB/WKT/GeoJSON/GML order).
#[must_use]
pub fn geometry_vertex_count(geom: &GeoTypesGeometry<f64>) -> usize {
    match geom {
        GeoTypesGeometry::Point(p) => usize::from(!is_empty_point(p)),
        GeoTypesGeometry::Line(_) => 2,
        GeoTypesGeometry::LineString(ls) => ls.0.len(),
        GeoTypesGeometry::Polygon(poly) => {
            poly.exterior().0.len() + poly.interiors().iter().map(|r| r.0.len()).sum::<usize>()
        }
        GeoTypesGeometry::MultiPoint(mp) => mp.0.iter().filter(|p| !is_empty_point(p)).count(),
        GeoTypesGeometry::MultiLineString(mls) => mls.0.iter().map(|ls| ls.0.len()).sum(),
        GeoTypesGeometry::MultiPolygon(mp) => mp
            .0
            .iter()
            .map(|p| p.exterior().0.len() + p.interiors().iter().map(|r| r.0.len()).sum::<usize>())
            .sum(),
        GeoTypesGeometry::GeometryCollection(gc) => {
            gc.0.iter().map(geometry_vertex_count).sum()
        }
        GeoTypesGeometry::Rect(_) => 5,
        GeoTypesGeometry::Triangle(_) => 4,
    }
}

/// Collect all 2D coordinates in canonical preorder traversal order.
pub(crate) fn collect_coords_2d(geom: &GeoTypesGeometry<f64>, out: &mut Vec<Coord<f64>>) {
    match geom {
        GeoTypesGeometry::Point(p) => {
            if !is_empty_point(p) {
                out.push(p.0);
            }
        }
        GeoTypesGeometry::Line(l) => {
            out.push(l.start);
            out.push(l.end);
        }
        GeoTypesGeometry::LineString(ls) => out.extend_from_slice(&ls.0),
        GeoTypesGeometry::Polygon(poly) => {
            out.extend_from_slice(&poly.exterior().0);
            for ring in poly.interiors() {
                out.extend_from_slice(&ring.0);
            }
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            for p in &mp.0 {
                if !is_empty_point(p) {
                    out.push(p.0);
                }
            }
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                out.extend_from_slice(&ls.0);
            }
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            for poly in &mp.0 {
                out.extend_from_slice(&poly.exterior().0);
                for ring in poly.interiors() {
                    out.extend_from_slice(&ring.0);
                }
            }
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            for item in &gc.0 {
                collect_coords_2d(item, out);
            }
        }
        GeoTypesGeometry::Rect(r) => {
            let poly = r.to_polygon();
            out.extend_from_slice(&poly.exterior().0);
        }
        GeoTypesGeometry::Triangle(t) => {
            let poly = t.to_polygon();
            out.extend_from_slice(&poly.exterior().0);
        }
    }
}

/// Returns true if the geometry contains no coordinates or only empty sub-geometries.
#[must_use]
pub fn is_geometry_empty(geom: &GeoTypesGeometry<f64>) -> bool {
    match geom {
        GeoTypesGeometry::Point(p) => is_empty_point(p),
        GeoTypesGeometry::Line(_) | GeoTypesGeometry::Rect(_) | GeoTypesGeometry::Triangle(_) => {
            false
        }
        GeoTypesGeometry::LineString(ls) => ls.0.is_empty(),
        GeoTypesGeometry::Polygon(p) => p.exterior().0.is_empty(),
        GeoTypesGeometry::MultiPoint(mp) => mp.0.iter().all(is_empty_point),
        GeoTypesGeometry::MultiLineString(mls) => mls.0.iter().all(|ls| ls.0.is_empty()),
        GeoTypesGeometry::MultiPolygon(mp) => mp.0.iter().all(|p| p.exterior().0.is_empty()),
        GeoTypesGeometry::GeometryCollection(gc) => gc.0.iter().all(is_geometry_empty),
    }
}

/// Compute the maximum nesting depth of a geometry (1 for primitives, 1 + max child for collections).
#[must_use]
pub fn geometry_depth(geom: &GeoTypesGeometry<f64>) -> usize {
    match geom {
        GeoTypesGeometry::GeometryCollection(gc) => {
            1 + gc.0.iter().map(geometry_depth).max().unwrap_or(0)
        }
        _ => 1,
    }
}

/// Convert `Line`, `Rect`, and `Triangle` variants into canonical OGC Simple Features variants.
#[must_use]
pub fn normalize_ogc_geometry(geom: &GeoTypesGeometry<f64>) -> GeoTypesGeometry<f64> {
    match geom {
        GeoTypesGeometry::Point(p) => GeoTypesGeometry::Point(*p),
        GeoTypesGeometry::Line(l) => {
            GeoTypesGeometry::LineString(LineString::new(vec![l.start, l.end]))
        }
        GeoTypesGeometry::LineString(ls) => GeoTypesGeometry::LineString(ls.clone()),
        GeoTypesGeometry::Polygon(p) => GeoTypesGeometry::Polygon(p.clone()),
        GeoTypesGeometry::MultiPoint(mp) => GeoTypesGeometry::MultiPoint(MultiPoint(mp.0.clone())),
        GeoTypesGeometry::MultiLineString(mls) => {
            GeoTypesGeometry::MultiLineString(MultiLineString(mls.0.clone()))
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            GeoTypesGeometry::MultiPolygon(MultiPolygon(mp.0.clone()))
        }
        GeoTypesGeometry::GeometryCollection(gc) => GeoTypesGeometry::GeometryCollection(
            GeometryCollection(gc.0.iter().map(normalize_ogc_geometry).collect()),
        ),
        GeoTypesGeometry::Rect(r) => GeoTypesGeometry::Polygon(r.to_polygon()),
        GeoTypesGeometry::Triangle(t) => GeoTypesGeometry::Polygon(t.to_polygon()),
    }
}

/// Verify that all coordinates in a geometry are finite (`!is_nan() && !is_infinite()`).
///
/// Empty points (`(NaN, NaN)`) are allowed when `allow_empty_point` is `true`.
pub fn check_finite_coords(geom: &GeoTypesGeometry<f64>, allow_empty_point: bool) -> GsResult<()> {
    fn check_c(c: Coord<f64>) -> GsResult<()> {
        if !c.x.is_finite() || !c.y.is_finite() {
            return Err(GsError::Validation {
                message: format!("non-finite coordinate ({}, {})", c.x, c.y),
                locator: Some("geometry".to_owned()),
            });
        }
        Ok(())
    }

    match geom {
        GeoTypesGeometry::Point(p) => {
            if allow_empty_point && is_empty_point(p) {
                return Ok(());
            }
            check_c(p.0)
        }
        GeoTypesGeometry::Line(l) => {
            check_c(l.start)?;
            check_c(l.end)
        }
        GeoTypesGeometry::LineString(ls) => ls.0.iter().copied().try_for_each(check_c),
        GeoTypesGeometry::Polygon(p) => {
            p.exterior().0.iter().copied().try_for_each(check_c)?;
            for ring in p.interiors() {
                ring.0.iter().copied().try_for_each(check_c)?;
            }
            Ok(())
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            for p in &mp.0 {
                if allow_empty_point && is_empty_point(p) {
                    continue;
                }
                check_c(p.0)?;
            }
            Ok(())
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                ls.0.iter().copied().try_for_each(check_c)?;
            }
            Ok(())
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            for p in &mp.0 {
                p.exterior().0.iter().copied().try_for_each(check_c)?;
                for ring in p.interiors() {
                    ring.0.iter().copied().try_for_each(check_c)?;
                }
            }
            Ok(())
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            for g in &gc.0 {
                check_finite_coords(g, allow_empty_point)?;
            }
            Ok(())
        }
        GeoTypesGeometry::Rect(r) => {
            check_c(r.min())?;
            check_c(r.max())
        }
        GeoTypesGeometry::Triangle(t) => {
            check_c(t.v1())?;
            check_c(t.v2())?;
            check_c(t.v3())
        }
    }
}

/// Convert a [`BBox2D`] into a closed CCW [`Polygon<f64>`].
#[must_use]
pub fn bbox_to_polygon(bbox: BBox2D) -> Polygon<f64> {
    Polygon::new(
        LineString::new(vec![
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
            Coord {
                x: bbox.min_x,
                y: bbox.min_y,
            },
        ]),
        Vec::new(),
    )
}
