//! GeoServer-RS Geometry & Spatial Operators (`gs-geo`).
//!
//! Clean-room implementation based on OGC Simple Feature Access (ISO 19125-1),
//! GeoJSON (RFC 7946), and GML 3.1/3.2 specifications.

use geo_types::{Coord, Geometry as GeoTypesGeometry};
use gs_kernel::{BBox2D, GsError, GsResult};
use serde::{Deserialize, Serialize};

pub use geo;
pub use geo_types;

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

/// Wrapper pairing a 2D [`geo_types::Geometry`] with optional SRID and dimension policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GsGeometry {
    pub geom: GeoTypesGeometry<f64>,
    pub srid: Option<i32>,
    pub dimension: CoordDimension,
}

impl GsGeometry {
    #[must_use]
    pub fn new(geom: GeoTypesGeometry<f64>, srid: Option<i32>) -> Self {
        Self {
            geom,
            srid,
            dimension: CoordDimension::Xy,
        }
    }

    #[must_use]
    pub fn geometry_type(&self) -> GeometryType {
        GeometryType::of_geometry(&self.geom)
    }

    #[must_use]
    pub fn bbox(&self) -> Option<BBox2D> {
        geometry_bbox(&self.geom)
    }
}

/// Compute the 2D axis-aligned bounding box of a [`geo_types::Geometry`].
#[must_use]
pub fn geometry_bbox(geom: &GeoTypesGeometry<f64>) -> Option<BBox2D> {
    use geo::BoundingRect;
    geom.bounding_rect().and_then(|r| {
        BBox2D::new(r.min().x, r.min().y, r.max().x, r.max().y)
    })
}

/// Parse WKT into a [`geo_types::Geometry<f64>`] (`GEO-03`).
pub fn from_wkt(input: &str) -> GsResult<GeoTypesGeometry<f64>> {
    use wkt::TryFromWkt;
    GeoTypesGeometry::<f64>::try_from_wkt_str(input).map_err(|e| GsError::InvalidParameter {
        locator: "wkt".to_owned(),
        message: format!("failed to parse WKT: {e}"),
    })
}

/// Format a [`geo_types::Geometry<f64>`] to WKT (`GEO-03`).
#[must_use]
pub fn to_wkt(geom: &GeoTypesGeometry<f64>) -> String {
    use wkt::ToWkt;
    geom.wkt_string()
}

/// Spatial boolean / overlay / clipping / simplification contract trait (`GEO-06`..`GEO-12`).
pub trait SpatialOps: Send + Sync {
    fn clip_to_bbox(&self, geom: &GeoTypesGeometry<f64>, bbox: BBox2D) -> GsResult<Option<GeoTypesGeometry<f64>>>;
    fn intersect(&self, a: &GeoTypesGeometry<f64>, b: &GeoTypesGeometry<f64>) -> GsResult<Option<GeoTypesGeometry<f64>>>;
    fn simplify_preserve_topology(&self, geom: &GeoTypesGeometry<f64>, tolerance: f64) -> GsResult<GeoTypesGeometry<f64>>;
    fn buffer(&self, geom: &GeoTypesGeometry<f64>, distance: f64, segments: usize) -> GsResult<GeoTypesGeometry<f64>>;
    fn label_anchor(&self, geom: &GeoTypesGeometry<f64>) -> Option<Coord<f64>>;
}
