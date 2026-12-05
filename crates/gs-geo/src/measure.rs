//! Planar (Cartesian) and WGS84 ellipsoidal area, length, perimeter, and distance (`GEO-12`).
//!
//! Ellipsoidal computations use Karney (2013) geodesic algorithms on the WGS84 ellipsoid
//! via `geo::Geodesic` and `geo::GeodesicArea`. Polygon rings are automatically normalized
//! to standard OGC winding (CCW exterior, CW holes) prior to geodesic area integration so
//! clockwise inputs never yield complementary Earth-surface areas.

use geo::orient::{Direction, Orient};
use geo::{Area, Distance, Euclidean, Geodesic, GeodesicArea, Length};
use geo_types::{Geometry as GeoTypesGeometry, Point};

/// Compute unsigned planar (Cartesian) area of any geometry in squared coordinate units (`GEO-12`).
#[must_use]
pub fn planar_area(geom: &GeoTypesGeometry<f64>) -> f64 {
    geom.unsigned_area()
}

/// Compute signed planar (Cartesian) area of any geometry (`GEO-12`).
#[must_use]
pub fn planar_signed_area(geom: &GeoTypesGeometry<f64>) -> f64 {
    geom.signed_area()
}

/// Compute planar Euclidean length of linear geometries (`Line`, `LineString`, `MultiLineString`,
/// or linear members of `GeometryCollection`). Returns `0.0` for points and polygons.
#[must_use]
pub fn planar_length(geom: &GeoTypesGeometry<f64>) -> f64 {
    match geom {
        GeoTypesGeometry::Line(l) => Euclidean.length(l),
        GeoTypesGeometry::LineString(ls) => Euclidean.length(ls),
        GeoTypesGeometry::MultiLineString(mls) => Euclidean.length(mls),
        GeoTypesGeometry::GeometryCollection(gc) => gc.0.iter().map(planar_length).sum(),
        _ => 0.0,
    }
}

/// Compute planar perimeter of areal geometries (exterior + interior rings) or length of lines.
#[must_use]
pub fn planar_perimeter(geom: &GeoTypesGeometry<f64>) -> f64 {
    match geom {
        GeoTypesGeometry::Line(l) => Euclidean.length(l),
        GeoTypesGeometry::LineString(ls) => Euclidean.length(ls),
        GeoTypesGeometry::MultiLineString(mls) => Euclidean.length(mls),
        GeoTypesGeometry::Polygon(p) => {
            Euclidean.length(p.exterior())
                + p.interiors()
                    .iter()
                    .map(|r| Euclidean.length(r))
                    .sum::<f64>()
        }
        GeoTypesGeometry::MultiPolygon(mp) => mp
            .0
            .iter()
            .map(|p| planar_perimeter(&GeoTypesGeometry::Polygon(p.clone())))
            .sum(),
        GeoTypesGeometry::Rect(r) => 2.0 * (r.width() + r.height()),
        GeoTypesGeometry::Triangle(t) => {
            let p = t.to_polygon();
            Euclidean.length(p.exterior())
        }
        GeoTypesGeometry::GeometryCollection(gc) => gc.0.iter().map(planar_perimeter).sum(),
        GeoTypesGeometry::Point(_) | GeoTypesGeometry::MultiPoint(_) => 0.0,
    }
}

/// Compute planar Euclidean distance between two 2D points (`GEO-12`).
#[must_use]
pub fn planar_point_distance(a: Point<f64>, b: Point<f64>) -> f64 {
    Euclidean.distance(a, b)
}

/// Compute WGS84 ellipsoidal area in square meters (`m²`) using Karney (2013) (`GEO-12`).
///
/// Input coordinates must be geographic longitude/latitude in decimal degrees `(lon, lat)`.
/// Polygon ring orientation is automatically normalized to OGC standard CCW exterior / CW holes.
#[must_use]
pub fn ellipsoidal_area(geom: &GeoTypesGeometry<f64>) -> f64 {
    match geom {
        GeoTypesGeometry::Polygon(p) => {
            if p.exterior().0.len() < 4 {
                return 0.0;
            }
            let oriented = p.orient(Direction::Default);
            oriented.geodesic_area_unsigned()
        }
        GeoTypesGeometry::MultiPolygon(mp) => mp
            .0
            .iter()
            .map(|p| ellipsoidal_area(&GeoTypesGeometry::Polygon(p.clone())))
            .sum(),
        GeoTypesGeometry::Rect(r) => {
            ellipsoidal_area(&GeoTypesGeometry::Polygon(r.to_polygon()))
        }
        GeoTypesGeometry::Triangle(t) => {
            ellipsoidal_area(&GeoTypesGeometry::Polygon(t.to_polygon()))
        }
        GeoTypesGeometry::GeometryCollection(gc) => gc.0.iter().map(ellipsoidal_area).sum(),
        _ => 0.0,
    }
}

/// Compute WGS84 ellipsoidal geodesic length in meters (`m`) for linear geometries (`GEO-12`).
///
/// Input coordinates must be geographic longitude/latitude in decimal degrees `(lon, lat)`.
#[must_use]
pub fn ellipsoidal_length(geom: &GeoTypesGeometry<f64>) -> f64 {
    match geom {
        GeoTypesGeometry::Line(l) => Geodesic.length(l),
        GeoTypesGeometry::LineString(ls) => Geodesic.length(ls),
        GeoTypesGeometry::MultiLineString(mls) => Geodesic.length(mls),
        GeoTypesGeometry::GeometryCollection(gc) => gc.0.iter().map(ellipsoidal_length).sum(),
        _ => 0.0,
    }
}

/// Compute WGS84 ellipsoidal perimeter in meters (`m`) for areal geometries or length for lines (`GEO-12`).
#[must_use]
pub fn ellipsoidal_perimeter(geom: &GeoTypesGeometry<f64>) -> f64 {
    match geom {
        GeoTypesGeometry::Line(l) => Geodesic.length(l),
        GeoTypesGeometry::LineString(ls) => Geodesic.length(ls),
        GeoTypesGeometry::MultiLineString(mls) => Geodesic.length(mls),
        GeoTypesGeometry::Polygon(p) => p.geodesic_perimeter(),
        GeoTypesGeometry::MultiPolygon(mp) => mp.geodesic_perimeter(),
        GeoTypesGeometry::Rect(r) => r.to_polygon().geodesic_perimeter(),
        GeoTypesGeometry::Triangle(t) => t.to_polygon().geodesic_perimeter(),
        GeoTypesGeometry::GeometryCollection(gc) => gc.0.iter().map(ellipsoidal_perimeter).sum(),
        GeoTypesGeometry::Point(_) | GeoTypesGeometry::MultiPoint(_) => 0.0,
    }
}

/// Compute WGS84 ellipsoidal geodesic distance in meters (`m`) between two `(lon, lat)` points (`GEO-12`).
#[must_use]
pub fn ellipsoidal_point_distance(a: Point<f64>, b: Point<f64>) -> f64 {
    Geodesic.distance(a, b)
}
