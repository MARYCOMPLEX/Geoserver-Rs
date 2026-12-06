//! OGC WKT and PostGIS EWKT codec with Z/M retention and curved WKT support (`GEO-03`).
//!
//! Standards referenced:
//! - OGC Simple Feature Access - Part 1 (ISO 19125-1) Well-Known Text grammar
//! - ISO/IEC 13249-3 (SQL/MM Spatial) Z/M/ZM dimension tags and curve types
//! - PostGIS EWKT `SRID=<n>;<WKT>` prefix convention

use crate::curve::{parse_and_linearize_curved_wkt, LinearizationOptions};
use crate::guard::{check_encoded_size, check_geometry_limits, GeometryLimits};
use crate::model::{empty_point, is_empty_point, CoordDimension, GsGeometry};
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Point, Polygon,
};
use gs_kernel::{GsError, GsResult};
use std::fmt::Write as _;
use std::str::FromStr;
use wkt::types::Dimension as WktDimension;
use wkt::Wkt;

/// Parse WKT into a [`geo_types::Geometry<f64>`] (`GEO-03`).
///
/// Supports standard OGC WKT, EWKT (`SRID=...;` prefix stripped), Z/M coordinates (projected to 2D),
/// and curved WKT (`CIRCULARSTRING`, `COMPOUNDCURVE`, `CURVEPOLYGON`, `MULTICURVE`, `MULTISURFACE`,
/// linearized with default precision).
pub fn from_wkt(input: &str) -> GsResult<GeoTypesGeometry<f64>> {
    from_wkt_gs(input).map(|g| g.geom)
}

/// Format a [`geo_types::Geometry<f64>`] to OGC WKT (`GEO-03`).
#[must_use]
pub fn to_wkt(geom: &GeoTypesGeometry<f64>) -> String {
    to_wkt_gs(&GsGeometry::from_2d(geom.clone()))
}

/// Parse WKT or EWKT (`SRID=4326;POINT Z (1 2 3)`) into a [`GsGeometry`] retaining SRID and Z/M.
pub fn from_wkt_gs(input: &str) -> GsResult<GsGeometry> {
    from_wkt_with_limits(input, &GeometryLimits::default())
}

/// Parse WKT or EWKT enforcing [`GeometryLimits`].
pub fn from_wkt_with_limits(input: &str, limits: &GeometryLimits) -> GsResult<GsGeometry> {
    check_encoded_size(input.len(), limits)?;
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(GsError::invalid_param("wkt", "WKT input is empty"));
    }

    // Parse optional EWKT `SRID=<integer>;` prefix.
    let (srid, body) = parse_ewkt_srid(trimmed)?;
    let body = body.trim();
    if body.is_empty() {
        return Err(GsError::invalid_param(
            "wkt",
            "WKT body after SRID is empty",
        ));
    }

    // Detect curved WKT keywords and route to curve parser/linearizer.
    let upper_prefix: String = body
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if matches!(
        upper_prefix.as_str(),
        "CIRCULARSTRING"
            | "CIRCULARSTRINGZ"
            | "CIRCULARSTRINGM"
            | "CIRCULARSTRINGZM"
            | "COMPOUNDCURVE"
            | "COMPOUNDCURVEZ"
            | "COMPOUNDCURVEM"
            | "COMPOUNDCURVEZM"
            | "CURVEPOLYGON"
            | "CURVEPOLYGONZ"
            | "CURVEPOLYGONM"
            | "CURVEPOLYGONZM"
            | "MULTICURVE"
            | "MULTICURVEZ"
            | "MULTICURVEM"
            | "MULTICURVEZM"
            | "MULTISURFACE"
            | "MULTISURFACEZ"
            | "MULTISURFACEM"
            | "MULTISURFACEZM"
    ) {
        let geom = parse_and_linearize_curved_wkt(body, LinearizationOptions::default())?;
        check_geometry_limits(&geom, limits)?;
        return Ok(GsGeometry::new(geom, srid));
    }

    let parsed = Wkt::<f64>::from_str(body)
        .map_err(|e| GsError::invalid_param("wkt", format!("failed to parse WKT: {e}")))?;

    let mut acc = ZmAccumulator::new(map_wkt_dimension(parsed.dimension()));
    let geom = convert_wkt_to_geo(&parsed, &mut acc)?;
    check_geometry_limits(&geom, limits)?;

    let dim = CoordDimension::from_zm(acc.has_z, acc.has_m);
    let z_vals = if dim.has_z() { acc.z } else { Vec::new() };
    let m_vals = if dim.has_m() { acc.m } else { Vec::new() };
    GsGeometry::with_zm(geom, srid, dim, z_vals, m_vals)
}

/// Format a [`GsGeometry`] to ISO OGC WKT, preserving Z/M dimension tags and ordinates.
#[must_use]
pub fn to_wkt_gs(gs: &GsGeometry) -> String {
    let norm = gs.normalize_ogc();
    let mut out = String::with_capacity(64 + norm.vertex_count() * 24);
    let mut cursor = 0usize;
    write_wkt_geometry(
        &norm.geom,
        norm.dimension,
        &norm.z_values,
        &norm.m_values,
        &mut cursor,
        &mut out,
    );
    out
}

/// Format a [`GsGeometry`] as PostGIS EWKT (`SRID=<id>;<WKT>` when SRID is present).
#[must_use]
pub fn to_ewkt(gs: &GsGeometry) -> String {
    let body = to_wkt_gs(gs);
    match gs.srid {
        Some(srid) => format!("SRID={srid};{body}"),
        None => body,
    }
}

fn parse_ewkt_srid(input: &str) -> GsResult<(Option<i32>, &str)> {
    let bytes = input.as_bytes();
    if bytes.len() >= 5 && input[..5].eq_ignore_ascii_case("SRID=") {
        let Some(semi) = input.find(';') else {
            return Err(GsError::invalid_param(
                "wkt",
                "EWKT SRID prefix missing ';' separator",
            ));
        };
        let srid_str = input[5..semi].trim();
        let srid = srid_str.parse::<i32>().map_err(|_| {
            GsError::invalid_param("wkt", format!("invalid EWKT SRID '{srid_str}'"))
        })?;
        Ok((Some(srid), &input[semi + 1..]))
    } else {
        Ok((None, input))
    }
}

fn map_wkt_dimension(dim: WktDimension) -> CoordDimension {
    match dim {
        WktDimension::XY => CoordDimension::Xy,
        WktDimension::XYZ => CoordDimension::Xyz,
        WktDimension::XYM => CoordDimension::Xym,
        WktDimension::XYZM => CoordDimension::Xyzm,
    }
}

struct ZmAccumulator {
    has_z: bool,
    has_m: bool,
    z: Vec<f64>,
    m: Vec<f64>,
}

impl ZmAccumulator {
    fn new(dim: CoordDimension) -> Self {
        Self {
            has_z: dim.has_z(),
            has_m: dim.has_m(),
            z: Vec::new(),
            m: Vec::new(),
        }
    }

    fn record(&mut self, c: &wkt::types::Coord<f64>) -> Coord<f64> {
        if self.has_z {
            self.z.push(c.z.unwrap_or(0.0));
        }
        if self.has_m {
            self.m.push(c.m.unwrap_or(0.0));
        }
        Coord { x: c.x, y: c.y }
    }
}

fn convert_wkt_to_geo(w: &Wkt<f64>, acc: &mut ZmAccumulator) -> GsResult<GeoTypesGeometry<f64>> {
    match w {
        Wkt::Point(p) => match p.coord() {
            Some(c) => Ok(GeoTypesGeometry::Point(Point(acc.record(c)))),
            None => Ok(GeoTypesGeometry::Point(empty_point())),
        },
        Wkt::LineString(ls) => {
            let coords: Vec<Coord<f64>> = ls.coords().iter().map(|c| acc.record(c)).collect();
            Ok(GeoTypesGeometry::LineString(LineString::new(coords)))
        }
        Wkt::Polygon(poly) => Ok(GeoTypesGeometry::Polygon(convert_wkt_polygon(poly, acc))),
        Wkt::MultiPoint(mp) => {
            let pts: Vec<Point<f64>> = mp
                .points()
                .iter()
                .map(|p| match p.coord() {
                    Some(c) => Point(acc.record(c)),
                    None => empty_point(),
                })
                .collect();
            Ok(GeoTypesGeometry::MultiPoint(MultiPoint(pts)))
        }
        Wkt::MultiLineString(mls) => {
            let lines: Vec<LineString<f64>> = mls
                .line_strings()
                .iter()
                .map(|ls| LineString::new(ls.coords().iter().map(|c| acc.record(c)).collect()))
                .collect();
            Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
        }
        Wkt::MultiPolygon(mp) => {
            let polys: Vec<Polygon<f64>> = mp
                .polygons()
                .iter()
                .map(|p| convert_wkt_polygon(p, acc))
                .collect();
            Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
        }
        Wkt::GeometryCollection(gc) => {
            let mut items = Vec::with_capacity(gc.geometries().len());
            for child in gc.geometries() {
                items.push(convert_wkt_to_geo(child, acc)?);
            }
            Ok(GeoTypesGeometry::GeometryCollection(GeometryCollection(
                items,
            )))
        }
    }
}

fn convert_wkt_polygon(poly: &wkt::types::Polygon<f64>, acc: &mut ZmAccumulator) -> Polygon<f64> {
    let rings = poly.rings();
    if rings.is_empty() {
        return Polygon::new(LineString::new(Vec::new()), Vec::new());
    }
    let ext = LineString::new(rings[0].coords().iter().map(|c| acc.record(c)).collect());
    let interiors = rings[1..]
        .iter()
        .map(|r| LineString::new(r.coords().iter().map(|c| acc.record(c)).collect()))
        .collect();
    Polygon::new(ext, interiors)
}

fn write_wkt_coord(
    c: Coord<f64>,
    dim: CoordDimension,
    z_vals: &[f64],
    m_vals: &[f64],
    cursor: &mut usize,
    out: &mut String,
) {
    let _ = write!(out, "{} {}", c.x, c.y);
    if dim.has_z() {
        let zv = z_vals.get(*cursor).copied().unwrap_or(0.0);
        let _ = write!(out, " {zv}");
    }
    if dim.has_m() {
        let mv = m_vals.get(*cursor).copied().unwrap_or(0.0);
        let _ = write!(out, " {mv}");
    }
    *cursor += 1;
}

fn write_wkt_ring(
    coords: &[Coord<f64>],
    dim: CoordDimension,
    z_vals: &[f64],
    m_vals: &[f64],
    cursor: &mut usize,
    out: &mut String,
) {
    out.push('(');
    for (i, &c) in coords.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write_wkt_coord(c, dim, z_vals, m_vals, cursor, out);
    }
    out.push(')');
}

fn write_wkt_geometry(
    geom: &GeoTypesGeometry<f64>,
    dim: CoordDimension,
    z_vals: &[f64],
    m_vals: &[f64],
    cursor: &mut usize,
    out: &mut String,
) {
    let suffix = dim.wkt_suffix();
    match geom {
        GeoTypesGeometry::Point(p) => {
            out.push_str("POINT");
            out.push_str(suffix);
            if is_empty_point(p) {
                out.push_str(" EMPTY");
            } else {
                out.push('(');
                write_wkt_coord(p.0, dim, z_vals, m_vals, cursor, out);
                out.push(')');
            }
        }
        GeoTypesGeometry::LineString(ls) => {
            out.push_str("LINESTRING");
            out.push_str(suffix);
            if ls.0.is_empty() {
                out.push_str(" EMPTY");
            } else {
                write_wkt_ring(&ls.0, dim, z_vals, m_vals, cursor, out);
            }
        }
        GeoTypesGeometry::Polygon(poly) => {
            out.push_str("POLYGON");
            out.push_str(suffix);
            if poly.exterior().0.is_empty() {
                out.push_str(" EMPTY");
            } else {
                out.push('(');
                write_wkt_ring(&poly.exterior().0, dim, z_vals, m_vals, cursor, out);
                for ring in poly.interiors() {
                    out.push_str(", ");
                    write_wkt_ring(&ring.0, dim, z_vals, m_vals, cursor, out);
                }
                out.push(')');
            }
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            out.push_str("MULTIPOINT");
            out.push_str(suffix);
            if mp.0.is_empty() {
                out.push_str(" EMPTY");
            } else {
                out.push('(');
                for (i, p) in mp.0.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if is_empty_point(p) {
                        out.push_str("EMPTY");
                    } else {
                        out.push('(');
                        write_wkt_coord(p.0, dim, z_vals, m_vals, cursor, out);
                        out.push(')');
                    }
                }
                out.push(')');
            }
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            out.push_str("MULTILINESTRING");
            out.push_str(suffix);
            if mls.0.is_empty() {
                out.push_str(" EMPTY");
            } else {
                out.push('(');
                for (i, ls) in mls.0.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if ls.0.is_empty() {
                        out.push_str("EMPTY");
                    } else {
                        write_wkt_ring(&ls.0, dim, z_vals, m_vals, cursor, out);
                    }
                }
                out.push(')');
            }
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            out.push_str("MULTIPOLYGON");
            out.push_str(suffix);
            if mp.0.is_empty() {
                out.push_str(" EMPTY");
            } else {
                out.push('(');
                for (i, poly) in mp.0.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if poly.exterior().0.is_empty() {
                        out.push_str("EMPTY");
                    } else {
                        out.push('(');
                        write_wkt_ring(&poly.exterior().0, dim, z_vals, m_vals, cursor, out);
                        for ring in poly.interiors() {
                            out.push_str(", ");
                            write_wkt_ring(&ring.0, dim, z_vals, m_vals, cursor, out);
                        }
                        out.push(')');
                    }
                }
                out.push(')');
            }
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            out.push_str("GEOMETRYCOLLECTION");
            out.push_str(suffix);
            if gc.0.is_empty() {
                out.push_str(" EMPTY");
            } else {
                out.push('(');
                for (i, item) in gc.0.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write_wkt_geometry(item, dim, z_vals, m_vals, cursor, out);
                }
                out.push(')');
            }
        }
        GeoTypesGeometry::Line(l) => {
            let ls = LineString::new(vec![l.start, l.end]);
            write_wkt_geometry(
                &GeoTypesGeometry::LineString(ls),
                dim,
                z_vals,
                m_vals,
                cursor,
                out,
            );
        }
        GeoTypesGeometry::Rect(r) => {
            write_wkt_geometry(
                &GeoTypesGeometry::Polygon(r.to_polygon()),
                dim,
                z_vals,
                m_vals,
                cursor,
                out,
            );
        }
        GeoTypesGeometry::Triangle(t) => {
            write_wkt_geometry(
                &GeoTypesGeometry::Polygon(t.to_polygon()),
                dim,
                z_vals,
                m_vals,
                cursor,
                out,
            );
        }
    }
}
