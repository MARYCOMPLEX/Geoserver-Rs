//! Protocol-aware axis-order rules table and coordinate/geometry axis-flip helpers (`CRS-04`).
//!
//! Clean-room implementation from:
//! - OGC WMS 1.1.1 §6.5.5 (always East-North / Longitude-Latitude)
//! - OGC WMS 1.3.0 §6.7.3 (honors EPSG authoritative axis order; `CRS:84` is Lon-Lat)
//! - OGC WFS 1.0.0 (always East-North)
//! - OGC WFS 1.1.0 §9.2 & OGC 06-121r3 (URN/HTTP URI -> authority axis order; `EPSG:x` -> East-North)
//! - OGC WFS 2.0.0 §7.9.2.4 (URN/HTTP URI -> authority axis order; configurable policy for `EPSG:x`)
//! - OGC WCS 2.0.1 (honors CRS URI / EPSG authority axis order)
//! - OGC WMTS 1.0.0 (TileMatrix TopLeftCorner honors CRS authority axis order)
//! - OGC API Features Part 2 (CRS) / Maps / Tiles (default `OGC:CRS84` is Lon-Lat; EPSG URIs honor authority order)

use crate::id::{CrsIdentifierFormat, CrsRef, ParsedCrsId};
use geo_types::{
    Coord, Geometry, GeometryCollection, Line, LineString, MultiLineString, MultiPoint,
    MultiPolygon, Point, Polygon, Rect, Triangle,
};
use gs_kernel::{BBox2D, GsError, GsResult};
use serde::{Deserialize, Serialize};

/// Axis order semantics (`CRS-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum AxisOrder {
    /// Easting/Northing or Longitude/Latitude (`X, Y`).
    En,
    /// Northing/Easting or Latitude/Longitude (`Y, X`, e.g. EPSG:4326 in WMS 1.3.0).
    Ne,
}

impl AxisOrder {
    /// Alias for [`AxisOrder::En`] (East-North / Longitude-Latitude).
    pub const EAST_NORTH: Self = Self::En;
    /// Alias for [`AxisOrder::Ne`] (North-East / Latitude-Longitude).
    pub const NORTH_EAST: Self = Self::Ne;

    /// Returns `true` when external coordinates are swapped relative to internal `(X/Lon, Y/Lat)` order.
    #[must_use]
    pub const fn needs_swap(self) -> bool {
        matches!(self, Self::Ne)
    }

    /// Parse from `"EN"`, `"NE"`, `"EastNorth"`, `"NorthEast"`, `"lonlat"`, `"latlon"`.
    pub fn parse(raw: &str) -> GsResult<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "EN" | "EAST_NORTH" | "EASTNORTH" | "LONLAT" | "XY" => Ok(Self::En),
            "NE" | "NORTH_EAST" | "NORTHEAST" | "LATLON" | "YX" => Ok(Self::Ne),
            other => Err(GsError::Crs {
                message: format!("invalid axis order '{other}'"),
                code: None,
            }),
        }
    }
}

/// OGC service protocol version determining how CRS axis order is interpreted (`CRS-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OgcProtocol {
    /// OGC WMS 1.1.1 (always East-North / Lon-Lat).
    Wms111,
    /// OGC WMS 1.3.0 (honors EPSG authority axis order; `CRS:84` is Lon-Lat).
    Wms130,
    /// OGC WFS 1.0.0 (always East-North / Lon-Lat).
    Wfs100,
    /// OGC WFS 1.1.0 (URN/URI honors authority order; shorthand `EPSG:x` uses East-North).
    Wfs110,
    /// OGC WFS 2.0.0 / 2.0.2 (URN/URI honors authority order; shorthand controlled by [`AxisOrderPolicy`]).
    Wfs200,
    /// OGC WCS 2.0.1 (honors CRS authority axis order).
    Wcs20,
    /// OGC WMTS 1.0.0 (honors CRS authority axis order for TileMatrix corners).
    Wmts10,
    /// OGC API Features / Maps / Tiles / Coverages (CRS URIs honor authority order; default `OGC:CRS84` is Lon-Lat).
    OgcApi,
}

/// Policy controlling shorthand `EPSG:xxxx` interpretation in WFS 2.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisOrderPolicy {
    /// Interoperability mode: `urn:` and `http://` URIs strictly use authority order,
    /// while legacy shorthand `EPSG:4326` in WFS 1.1/2.0 KVP stays East-North.
    #[default]
    OgcInterop,
    /// Strict CITE / ISO mode: WFS 2.0 honors authority axis order even for shorthand `EPSG:xxxx`.
    StrictAuthority,
}

/// Protocol-aware axis-order resolver table (`CRS-04`).
#[derive(Debug, Clone, Copy, Default)]
pub struct AxisOrderRules {
    pub policy: AxisOrderPolicy,
}

impl AxisOrderRules {
    /// Default rules using OGC interoperability policy.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            policy: AxisOrderPolicy::OgcInterop,
        }
    }

    /// Rules configured with an explicit [`AxisOrderPolicy`].
    #[must_use]
    pub const fn with_policy(policy: AxisOrderPolicy) -> Self {
        Self { policy }
    }

    /// Resolve the effective wire axis order for a parsed CRS identifier under the given OGC protocol.
    ///
    /// `authority_order` is the authoritative EPSG/OGC axis order from the CRS registry
    /// (e.g. `Ne` for `EPSG:4326` / `EPSG:4490` / `EPSG:4527`, `En` for `OGC:CRS84` / `EPSG:3857` / `EPSG:32650`).
    #[must_use]
    pub fn resolve(
        &self,
        protocol: OgcProtocol,
        parsed: &ParsedCrsId,
        authority_order: AxisOrder,
    ) -> AxisOrder {
        self.resolve_parts(protocol, &parsed.crs, parsed.format, authority_order)
    }

    /// Resolve effective wire axis order from explicit CRS reference, identifier format, and registry axis order.
    #[must_use]
    pub fn resolve_parts(
        &self,
        protocol: OgcProtocol,
        crs: &CrsRef,
        format: CrsIdentifierFormat,
        authority_order: AxisOrder,
    ) -> AxisOrder {
        // CRS:84 / OGC:CRS84 is defined as longitude-latitude (East-North) in every OGC specification.
        if crs.is_crs84() {
            return AxisOrder::En;
        }

        match protocol {
            OgcProtocol::Wms111 | OgcProtocol::Wfs100 => AxisOrder::En,
            OgcProtocol::Wms130
            | OgcProtocol::Wcs20
            | OgcProtocol::Wmts10
            | OgcProtocol::OgcApi => authority_order,
            OgcProtocol::Wfs110 => {
                if format.mandates_authority_axis_order() {
                    authority_order
                } else {
                    AxisOrder::En
                }
            }
            OgcProtocol::Wfs200 => match self.policy {
                AxisOrderPolicy::OgcInterop => {
                    if format.mandates_authority_axis_order() {
                        authority_order
                    } else {
                        AxisOrder::En
                    }
                }
                AxisOrderPolicy::StrictAuthority => authority_order,
            },
        }
    }
}

/// Swap the X and Y components of a 2D coordinate.
#[inline]
#[must_use]
pub const fn swap_coord(c: Coord<f64>) -> Coord<f64> {
    Coord { x: c.y, y: c.x }
}

/// Swap the X and Y axes of a 2D bounding box (`[min_x, min_y, max_x, max_y]` -> `[min_y, min_x, max_y, max_x]`).
#[inline]
#[must_use]
pub const fn swap_bbox(b: BBox2D) -> BBox2D {
    BBox2D {
        min_x: b.min_y,
        min_y: b.min_x,
        max_x: b.max_y,
        max_y: b.max_x,
    }
}

/// Convert a coordinate from an external protocol [`AxisOrder`] into internal normalized `En` (`X/Lon, Y/Lat`).
#[inline]
#[must_use]
pub const fn to_internal_en_coord(coord: Coord<f64>, external: AxisOrder) -> Coord<f64> {
    match external {
        AxisOrder::En => coord,
        AxisOrder::Ne => swap_coord(coord),
    }
}

/// Convert a coordinate from internal normalized `En` (`X/Lon, Y/Lat`) into an external protocol [`AxisOrder`].
#[inline]
#[must_use]
pub const fn from_internal_en_coord(coord: Coord<f64>, external: AxisOrder) -> Coord<f64> {
    to_internal_en_coord(coord, external)
}

/// Convert a bounding box from external protocol [`AxisOrder`] into internal normalized `En`.
#[inline]
#[must_use]
pub const fn to_internal_en_bbox(bbox: BBox2D, external: AxisOrder) -> BBox2D {
    match external {
        AxisOrder::En => bbox,
        AxisOrder::Ne => swap_bbox(bbox),
    }
}

/// Convert a bounding box from internal normalized `En` into external protocol [`AxisOrder`].
#[inline]
#[must_use]
pub const fn from_internal_en_bbox(bbox: BBox2D, external: AxisOrder) -> BBox2D {
    to_internal_en_bbox(bbox, external)
}

/// Swap the X and Y coordinates of every vertex in a [`Geometry<f64>`].
#[must_use]
pub fn swap_geometry(geom: &Geometry<f64>) -> Geometry<f64> {
    map_geometry_coords_infallible(geom, swap_coord)
}

/// Convert a geometry from external protocol [`AxisOrder`] into internal normalized `En`.
#[must_use]
pub fn to_internal_en_geometry(geom: &Geometry<f64>, external: AxisOrder) -> Geometry<f64> {
    match external {
        AxisOrder::En => geom.clone(),
        AxisOrder::Ne => swap_geometry(geom),
    }
}

/// Convert a geometry from internal normalized `En` into external protocol [`AxisOrder`].
#[must_use]
pub fn from_internal_en_geometry(geom: &Geometry<f64>, external: AxisOrder) -> Geometry<f64> {
    to_internal_en_geometry(geom, external)
}

/// Apply an infallible coordinate mapping across all variants of [`Geometry<f64>`].
pub(crate) fn map_geometry_coords_infallible<F>(geom: &Geometry<f64>, f: F) -> Geometry<f64>
where
    F: Fn(Coord<f64>) -> Coord<f64> + Copy,
{
    match geom {
        Geometry::Point(p) => Geometry::Point(Point::from(f(p.0))),
        Geometry::Line(l) => Geometry::Line(Line::new(f(l.start), f(l.end))),
        Geometry::LineString(ls) => {
            Geometry::LineString(LineString::new(ls.0.iter().copied().map(f).collect()))
        }
        Geometry::Polygon(poly) => Geometry::Polygon(map_polygon_infallible(poly, f)),
        Geometry::MultiPoint(mp) => Geometry::MultiPoint(MultiPoint::new(
            mp.0.iter().map(|p| Point::from(f(p.0))).collect(),
        )),
        Geometry::MultiLineString(mls) => Geometry::MultiLineString(MultiLineString::new(
            mls.0
                .iter()
                .map(|ls| LineString::new(ls.0.iter().copied().map(f).collect()))
                .collect(),
        )),
        Geometry::MultiPolygon(mpoly) => Geometry::MultiPolygon(MultiPolygon::new(
            mpoly
                .0
                .iter()
                .map(|p| map_polygon_infallible(p, f))
                .collect(),
        )),
        Geometry::GeometryCollection(gc) => {
            Geometry::GeometryCollection(GeometryCollection::new_from(
                gc.0.iter()
                    .map(|g| map_geometry_coords_infallible(g, f))
                    .collect(),
            ))
        }
        Geometry::Rect(r) => Geometry::Rect(Rect::new(f(r.min()), f(r.max()))),
        Geometry::Triangle(t) => Geometry::Triangle(Triangle::new(f(t.v1()), f(t.v2()), f(t.v3()))),
    }
}

fn map_polygon_infallible<F>(poly: &Polygon<f64>, f: F) -> Polygon<f64>
where
    F: Fn(Coord<f64>) -> Coord<f64> + Copy,
{
    let ext = LineString::new(poly.exterior().0.iter().copied().map(f).collect());
    let ints = poly
        .interiors()
        .iter()
        .map(|ring| LineString::new(ring.0.iter().copied().map(f).collect()))
        .collect();
    Polygon::new(ext, ints)
}
