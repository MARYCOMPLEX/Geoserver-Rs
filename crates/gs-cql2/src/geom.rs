//! Spatial geometry & temporal interval helpers for CQL2/FES parsing, evaluation,
//! and serialization (`EXP-08`, `EXP-09`).
//!
//! Standards referenced:
//! - OGC Simple Feature Access (ISO 19125-1) & DE-9IM topological predicates
//! - RFC 7946 (GeoJSON geometry objects)
//! - OGC 21-065r2 §7.14 (CQL2 Temporal Operators / Allen's Interval Algebra)

use crate::ast::{Literal, SpatialOp, TemporalOp};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use geo::{BoundingRect, Distance, Euclidean, Intersects, Relate};
use geo_types::{
    Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon,
    Point, Polygon,
};
use gs_kernel::{parse_iso8601_instant, BBox2D, GsError, GsResult, Iso8601Temporal};
use serde_json::{json, Map, Value};

/// Parse a WKT (or EWKT `SRID=...;...`) string into a 2D [`Geometry<f64>`].
pub fn parse_wkt(input: &str) -> GsResult<Geometry<f64>> {
    let trimmed = input.trim();
    let body = if trimmed.len() > 5 && trimmed[..5].eq_ignore_ascii_case("SRID=") {
        match trimmed.find(';') {
            Some(idx) => trimmed[idx + 1..].trim(),
            None => {
                return Err(GsError::Filter {
                    message: format!("malformed EWKT geometry: '{input}'"),
                });
            }
        }
    } else {
        trimmed
    };

    gs_geo::from_wkt(body).map_err(|e| GsError::Filter {
        message: format!("invalid WKT geometry '{input}': {e}"),
    })
}

/// Format a [`Geometry<f64>`] as canonical WKT.
#[must_use]
pub fn format_wkt(geom: &Geometry<f64>) -> String {
    gs_geo::to_wkt(geom)
}

/// Convert a [`BBox2D`] into a closed counter-clockwise 5-vertex [`Polygon<f64>`].
#[must_use]
pub fn bbox_to_polygon(b: BBox2D) -> Polygon<f64> {
    Polygon::new(
        LineString::from(vec![
            Coord {
                x: b.min_x,
                y: b.min_y,
            },
            Coord {
                x: b.max_x,
                y: b.min_y,
            },
            Coord {
                x: b.max_x,
                y: b.max_y,
            },
            Coord {
                x: b.min_x,
                y: b.max_y,
            },
            Coord {
                x: b.min_x,
                y: b.min_y,
            },
        ]),
        vec![],
    )
}

/// Compute the 2D bounding box of a [`Geometry<f64>`].
#[must_use]
pub fn geometry_bbox(geom: &Geometry<f64>) -> Option<BBox2D> {
    geom.bounding_rect()
        .and_then(|r| BBox2D::new(r.min().x, r.min().y, r.max().x, r.max().y))
}

/// Extract a [`Geometry<f64>`] from a [`Literal`] (`Geometry`, `BBox`, or WKT `String`).
pub fn literal_to_geometry(lit: &Literal) -> GsResult<Option<Geometry<f64>>> {
    match lit {
        Literal::Null => Ok(None),
        Literal::Geometry(g) => Ok(Some(g.clone())),
        Literal::BBox(b) => Ok(Some(Geometry::Polygon(bbox_to_polygon(*b)))),
        Literal::String(s) => parse_wkt(s).map(Some),
        other => Err(GsError::Filter {
            message: format!("expected geometry or bbox literal, found {other:?}"),
        }),
    }
}

/// Convert a distance with optional OGC / CQL unit name into a normalized numeric threshold.
///
/// Planar projected coordinates are assumed to be in meters when metric units are supplied;
/// `degrees` compares directly against coordinate distance.
pub fn normalize_distance(distance: f64, units: Option<&str>) -> GsResult<f64> {
    if !distance.is_finite() || distance < 0.0 {
        return Err(GsError::Filter {
            message: format!("spatial distance must be finite and non-negative, got {distance}"),
        });
    }
    let Some(u) = units else {
        return Ok(distance);
    };
    let factor = match u.trim().to_ascii_lowercase().as_str() {
        "" | "m" | "meter" | "meters" | "metre" | "metres" | "urn:ogc:def:uom:ogc::m" => 1.0,
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => 1_000.0,
        "cm" | "centimeter" | "centimeters" => 0.01,
        "mm" | "millimeter" | "millimeters" => 0.001,
        "ft" | "foot" | "feet" => 0.3048,
        "mi" | "mile" | "miles" | "statute miles" => 1_609.344,
        "nm" | "nautical mile" | "nautical miles" => 1_852.0,
        "deg" | "degree" | "degrees" | "dd" => 1.0,
        other => {
            return Err(GsError::Filter {
                message: format!("unsupported spatial distance unit '{other}'"),
            });
        }
    };
    Ok(distance * factor)
}

/// Compute minimum Euclidean distance between two [`Geometry<f64>`] values.
#[must_use]
pub fn geometry_distance(a: &Geometry<f64>, b: &Geometry<f64>) -> f64 {
    if a.intersects(b) {
        return 0.0;
    }
    match (a, b) {
        (Geometry::GeometryCollection(gc), other) => {
            gc.0.iter()
                .map(|g| geometry_distance(g, other))
                .fold(f64::INFINITY, f64::min)
        }
        (other, Geometry::GeometryCollection(gc)) => {
            gc.0.iter()
                .map(|g| geometry_distance(other, g))
                .fold(f64::INFINITY, f64::min)
        }
        _ => Euclidean.distance(a, b),
    }
}

/// Evaluate an OGC spatial predicate (`EXP-08`) on two literals.
pub fn eval_spatial_op(
    op: SpatialOp,
    left: &Literal,
    right: &Literal,
    distance: Option<f64>,
    units: Option<&str>,
) -> GsResult<Literal> {
    if left.is_null() || right.is_null() {
        return Ok(Literal::Null);
    }

    if op == SpatialOp::BBox {
        if let (Literal::BBox(a), Literal::BBox(b)) = (left, right) {
            return Ok(Literal::Bool(a.intersects(b)));
        }
        let Some(g_left) = literal_to_geometry(left)? else {
            return Ok(Literal::Null);
        };
        let Some(g_right) = literal_to_geometry(right)? else {
            return Ok(Literal::Null);
        };
        return Ok(Literal::Bool(g_left.intersects(&g_right)));
    }

    let Some(g1) = literal_to_geometry(left)? else {
        return Ok(Literal::Null);
    };
    let Some(g2) = literal_to_geometry(right)? else {
        return Ok(Literal::Null);
    };

    let matched = match op {
        SpatialOp::BBox => unreachable!(),
        SpatialOp::Intersects => g1.intersects(&g2),
        SpatialOp::Disjoint => !g1.intersects(&g2),
        SpatialOp::Contains => g1.relate(&g2).is_contains(),
        SpatialOp::Within => g1.relate(&g2).is_within(),
        SpatialOp::Touches => g1.relate(&g2).is_touches(),
        SpatialOp::Overlaps => g1.relate(&g2).is_overlaps(),
        SpatialOp::Crosses => g1.relate(&g2).is_crosses(),
        SpatialOp::Equals => g1.relate(&g2).is_equal_topo(),
        SpatialOp::DWithin => {
            let d = distance.ok_or_else(|| GsError::Filter {
                message: "DWITHIN requires a distance parameter".to_owned(),
            })?;
            let threshold = normalize_distance(d, units)?;
            geometry_distance(&g1, &g2) <= threshold
        }
        SpatialOp::Beyond => {
            let d = distance.ok_or_else(|| GsError::Filter {
                message: "BEYOND requires a distance parameter".to_owned(),
            })?;
            let threshold = normalize_distance(d, units)?;
            geometry_distance(&g1, &g2) > threshold
        }
    };
    Ok(Literal::Bool(matched))
}

// ---------------------------------------------------------------------------
// RFC 7946 GeoJSON Geometry <-> geo_types::Geometry<f64>
// ---------------------------------------------------------------------------

fn parse_coord(val: &Value) -> GsResult<Coord<f64>> {
    let arr = val.as_array().ok_or_else(|| GsError::Filter {
        message: "GeoJSON position must be an array of numbers".to_owned(),
    })?;
    if arr.len() < 2 {
        return Err(GsError::Filter {
            message: "GeoJSON position must contain at least [x, y]".to_owned(),
        });
    }
    let x = arr[0].as_f64().ok_or_else(|| GsError::Filter {
        message: "GeoJSON x coordinate must be a finite number".to_owned(),
    })?;
    let y = arr[1].as_f64().ok_or_else(|| GsError::Filter {
        message: "GeoJSON y coordinate must be a finite number".to_owned(),
    })?;
    if !x.is_finite() || !y.is_finite() {
        return Err(GsError::Filter {
            message: "GeoJSON coordinates must be finite".to_owned(),
        });
    }
    Ok(Coord { x, y })
}

fn parse_coord_seq(val: &Value) -> GsResult<Vec<Coord<f64>>> {
    let arr = val.as_array().ok_or_else(|| GsError::Filter {
        message: "GeoJSON coordinate sequence must be an array".to_owned(),
    })?;
    arr.iter().map(parse_coord).collect()
}

fn parse_polygon_coords(val: &Value) -> GsResult<Polygon<f64>> {
    let rings = val.as_array().ok_or_else(|| GsError::Filter {
        message: "GeoJSON Polygon coordinates must be an array of rings".to_owned(),
    })?;
    if rings.is_empty() {
        return Ok(Polygon::new(LineString::new(vec![]), vec![]));
    }
    let exterior = LineString::from(parse_coord_seq(&rings[0])?);
    let mut interiors = Vec::with_capacity(rings.len().saturating_sub(1));
    for ring in &rings[1..] {
        interiors.push(LineString::from(parse_coord_seq(ring)?));
    }
    Ok(Polygon::new(exterior, interiors))
}

/// Parse an RFC 7946 GeoJSON geometry JSON object into a [`Geometry<f64>`].
pub fn geojson_value_to_geometry(
    val: &Value,
    depth: usize,
    max_depth: usize,
) -> GsResult<Geometry<f64>> {
    if depth > max_depth {
        return Err(GsError::Filter {
            message: format!("GeoJSON GeometryCollection nesting exceeded max_depth {max_depth}"),
        });
    }
    let obj = val.as_object().ok_or_else(|| GsError::Filter {
        message: "GeoJSON geometry must be a JSON object".to_owned(),
    })?;
    let geom_type = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| GsError::Filter {
            message: "GeoJSON geometry missing string 'type'".to_owned(),
        })?;

    match geom_type {
        "Point" => {
            let coords = obj.get("coordinates").ok_or_else(|| GsError::Filter {
                message: "GeoJSON Point missing 'coordinates'".to_owned(),
            })?;
            Ok(Geometry::Point(Point(parse_coord(coords)?)))
        }
        "LineString" => {
            let coords = obj.get("coordinates").ok_or_else(|| GsError::Filter {
                message: "GeoJSON LineString missing 'coordinates'".to_owned(),
            })?;
            Ok(Geometry::LineString(LineString::from(parse_coord_seq(
                coords,
            )?)))
        }
        "Polygon" => {
            let coords = obj.get("coordinates").ok_or_else(|| GsError::Filter {
                message: "GeoJSON Polygon missing 'coordinates'".to_owned(),
            })?;
            Ok(Geometry::Polygon(parse_polygon_coords(coords)?))
        }
        "MultiPoint" => {
            let coords = obj.get("coordinates").ok_or_else(|| GsError::Filter {
                message: "GeoJSON MultiPoint missing 'coordinates'".to_owned(),
            })?;
            let pts: Vec<Point<f64>> = parse_coord_seq(coords)?.into_iter().map(Point).collect();
            Ok(Geometry::MultiPoint(MultiPoint::new(pts)))
        }
        "MultiLineString" => {
            let coords = obj
                .get("coordinates")
                .and_then(Value::as_array)
                .ok_or_else(|| GsError::Filter {
                    message: "GeoJSON MultiLineString missing 'coordinates' array".to_owned(),
                })?;
            let mut lines = Vec::with_capacity(coords.len());
            for item in coords {
                lines.push(LineString::from(parse_coord_seq(item)?));
            }
            Ok(Geometry::MultiLineString(MultiLineString::new(lines)))
        }
        "MultiPolygon" => {
            let coords = obj
                .get("coordinates")
                .and_then(Value::as_array)
                .ok_or_else(|| GsError::Filter {
                    message: "GeoJSON MultiPolygon missing 'coordinates' array".to_owned(),
                })?;
            let mut polys = Vec::with_capacity(coords.len());
            for item in coords {
                polys.push(parse_polygon_coords(item)?);
            }
            Ok(Geometry::MultiPolygon(MultiPolygon::new(polys)))
        }
        "GeometryCollection" => {
            let geoms = obj
                .get("geometries")
                .and_then(Value::as_array)
                .ok_or_else(|| GsError::Filter {
                    message: "GeoJSON GeometryCollection missing 'geometries' array".to_owned(),
                })?;
            let mut out = Vec::with_capacity(geoms.len());
            for item in geoms {
                out.push(geojson_value_to_geometry(item, depth + 1, max_depth)?);
            }
            Ok(Geometry::GeometryCollection(GeometryCollection::new_from(
                out,
            )))
        }
        other => Err(GsError::Filter {
            message: format!("unsupported GeoJSON geometry type '{other}'"),
        }),
    }
}

fn coord_to_json(c: Coord<f64>) -> Value {
    json!([c.x, c.y])
}

fn linestring_coords_to_json(ls: &LineString<f64>) -> Value {
    Value::Array(ls.0.iter().copied().map(coord_to_json).collect())
}

fn polygon_coords_to_json(poly: &Polygon<f64>) -> Value {
    let mut rings = Vec::with_capacity(1 + poly.interiors().len());
    rings.push(linestring_coords_to_json(poly.exterior()));
    for inner in poly.interiors() {
        rings.push(linestring_coords_to_json(inner));
    }
    Value::Array(rings)
}

/// Serialize a [`Geometry<f64>`] as an RFC 7946 GeoJSON geometry JSON object.
#[must_use]
pub fn geometry_to_geojson_value(geom: &Geometry<f64>) -> Value {
    let mut obj = Map::new();
    match geom {
        Geometry::Point(p) => {
            obj.insert("type".to_owned(), Value::String("Point".to_owned()));
            obj.insert("coordinates".to_owned(), coord_to_json(p.0));
        }
        Geometry::Line(l) => {
            obj.insert("type".to_owned(), Value::String("LineString".to_owned()));
            obj.insert(
                "coordinates".to_owned(),
                Value::Array(vec![coord_to_json(l.start), coord_to_json(l.end)]),
            );
        }
        Geometry::LineString(ls) => {
            obj.insert("type".to_owned(), Value::String("LineString".to_owned()));
            obj.insert("coordinates".to_owned(), linestring_coords_to_json(ls));
        }
        Geometry::Polygon(p) => {
            obj.insert("type".to_owned(), Value::String("Polygon".to_owned()));
            obj.insert("coordinates".to_owned(), polygon_coords_to_json(p));
        }
        Geometry::Rect(r) => {
            let poly = r.to_polygon();
            obj.insert("type".to_owned(), Value::String("Polygon".to_owned()));
            obj.insert("coordinates".to_owned(), polygon_coords_to_json(&poly));
        }
        Geometry::Triangle(t) => {
            let poly = t.to_polygon();
            obj.insert("type".to_owned(), Value::String("Polygon".to_owned()));
            obj.insert("coordinates".to_owned(), polygon_coords_to_json(&poly));
        }
        Geometry::MultiPoint(mp) => {
            obj.insert("type".to_owned(), Value::String("MultiPoint".to_owned()));
            obj.insert(
                "coordinates".to_owned(),
                Value::Array(mp.0.iter().map(|p| coord_to_json(p.0)).collect()),
            );
        }
        Geometry::MultiLineString(mls) => {
            obj.insert(
                "type".to_owned(),
                Value::String("MultiLineString".to_owned()),
            );
            obj.insert(
                "coordinates".to_owned(),
                Value::Array(mls.0.iter().map(linestring_coords_to_json).collect()),
            );
        }
        Geometry::MultiPolygon(mp) => {
            obj.insert("type".to_owned(), Value::String("MultiPolygon".to_owned()));
            obj.insert(
                "coordinates".to_owned(),
                Value::Array(mp.0.iter().map(polygon_coords_to_json).collect()),
            );
        }
        Geometry::GeometryCollection(gc) => {
            obj.insert(
                "type".to_owned(),
                Value::String("GeometryCollection".to_owned()),
            );
            obj.insert(
                "geometries".to_owned(),
                Value::Array(gc.0.iter().map(geometry_to_geojson_value).collect()),
            );
        }
    }
    Value::Object(obj)
}

/// Check if a JSON object represents a GeoJSON geometry type.
#[must_use]
pub fn is_geojson_geometry_type(ty: &str) -> bool {
    matches!(
        ty,
        "Point"
            | "LineString"
            | "Polygon"
            | "MultiPoint"
            | "MultiLineString"
            | "MultiPolygon"
            | "GeometryCollection"
    )
}

// ---------------------------------------------------------------------------
// Temporal Parsing & Allen's 13+2 Interval Algebra (OGC 21-065r2 §7.14)
// ---------------------------------------------------------------------------

/// Parse a `YYYY-MM-DD` date string into [`NaiveDate`].
pub fn parse_date_literal(raw: &str) -> GsResult<NaiveDate> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").map_err(|_| GsError::Filter {
        message: format!("invalid ISO 8601 date literal '{raw}' (expected YYYY-MM-DD)"),
    })
}

/// Parse an ISO 8601 / RFC 3339 timestamp string into UTC [`DateTime<Utc>`].
pub fn parse_timestamp_literal(raw: &str) -> GsResult<DateTime<Utc>> {
    parse_iso8601_instant(raw).map_err(|e| GsError::Filter {
        message: format!("invalid ISO 8601 timestamp literal '{raw}': {e}"),
    })
}

/// Parse a CQL2 temporal interval bound (`".."` or empty -> `None`, date/timestamp -> `Some(dt)`).
pub fn parse_interval_bound(raw: &str, is_end: bool) -> GsResult<Option<DateTime<Utc>>> {
    let s = raw.trim();
    if s == ".." || s.is_empty() {
        return Ok(None);
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(Some(dt.with_timezone(&Utc)));
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let naive = if is_end {
            d.and_hms_nano_opt(23, 59, 59, 999_999_999)
                .unwrap_or_else(|| d.and_hms_opt(0, 0, 0).expect("midnight valid"))
        } else {
            d.and_hms_opt(0, 0, 0).expect("midnight valid")
        };
        return Ok(Some(Utc.from_utc_datetime(&naive)));
    }
    parse_timestamp_literal(s).map(Some)
}

/// Validate and construct a `Literal::Interval`.
pub fn make_interval(
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
) -> GsResult<Literal> {
    if start.is_none() && end.is_none() {
        return Err(GsError::Filter {
            message: "temporal interval ('..', '..') must bound at least one endpoint".to_owned(),
        });
    }
    if let (Some(s), Some(e)) = (start, end) {
        if s > e {
            return Err(GsError::Filter {
                message: format!("temporal interval start {s} is after end {e}"),
            });
        }
    }
    Ok(Literal::Interval { start, end })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TimeBound {
    NegInf,
    At(DateTime<Utc>),
    PosInf,
}

impl TimeBound {
    const fn is_finite(self) -> bool {
        matches!(self, Self::At(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TemporalSpan {
    start: TimeBound,
    end: TimeBound,
}

impl TemporalSpan {
    fn from_literal(lit: &Literal) -> GsResult<Option<Self>> {
        match lit {
            Literal::Null => Ok(None),
            Literal::Timestamp(dt) => Ok(Some(Self {
                start: TimeBound::At(*dt),
                end: TimeBound::At(*dt),
            })),
            Literal::Date(d) => {
                let start = Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).expect("valid midnight"));
                let end = Utc.from_utc_datetime(
                    &d.and_hms_nano_opt(23, 59, 59, 999_999_999)
                        .expect("valid end of day"),
                );
                Ok(Some(Self {
                    start: TimeBound::At(start),
                    end: TimeBound::At(end),
                }))
            }
            Literal::Interval { start, end } => Ok(Some(Self {
                start: start.map_or(TimeBound::NegInf, TimeBound::At),
                end: end.map_or(TimeBound::PosInf, TimeBound::At),
            })),
            Literal::String(s) => {
                let trimmed = s.trim();
                if let Ok(d) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
                    return Self::from_literal(&Literal::Date(d));
                }
                if trimmed.contains('/') {
                    let parsed = Iso8601Temporal::parse(trimmed).map_err(|e| GsError::Filter {
                        message: format!("invalid temporal literal '{s}': {e}"),
                    })?;
                    return match parsed {
                        Iso8601Temporal::Instant(dt) => Ok(Some(Self {
                            start: TimeBound::At(dt),
                            end: TimeBound::At(dt),
                        })),
                        Iso8601Temporal::Interval { start, end } => Ok(Some(Self {
                            start: start.map_or(TimeBound::NegInf, TimeBound::At),
                            end: end.map_or(TimeBound::PosInf, TimeBound::At),
                        })),
                        Iso8601Temporal::Periodic { start, end, .. } => Ok(Some(Self {
                            start: TimeBound::At(start),
                            end: TimeBound::At(end),
                        })),
                    };
                }
                let dt = parse_timestamp_literal(trimmed)?;
                Ok(Some(Self {
                    start: TimeBound::At(dt),
                    end: TimeBound::At(dt),
                }))
            }
            other => Err(GsError::Filter {
                message: format!("expected temporal value, found {other:?}"),
            }),
        }
    }

    fn is_proper_interval(self) -> bool {
        self.start < self.end
    }
}

/// Evaluate an OGC CQL2 temporal predicate (`EXP-09`) using Allen's interval algebra.
pub fn eval_temporal_op(op: TemporalOp, left: &Literal, right: &Literal) -> GsResult<Literal> {
    let Some(a) = TemporalSpan::from_literal(left)? else {
        return Ok(Literal::Null);
    };
    let Some(b) = TemporalSpan::from_literal(right)? else {
        return Ok(Literal::Null);
    };

    let matched = match op {
        TemporalOp::TBefore => a.end < b.start,
        TemporalOp::TAfter => a.start > b.end,
        TemporalOp::TMeets => {
            a.is_proper_interval()
                && b.is_proper_interval()
                && a.end.is_finite()
                && a.end == b.start
        }
        TemporalOp::TMetBy => {
            a.is_proper_interval()
                && b.is_proper_interval()
                && a.start.is_finite()
                && a.start == b.end
        }
        TemporalOp::TOverlaps => a.start < b.start && b.start < a.end && a.end < b.end,
        TemporalOp::TOverlappedBy => b.start < a.start && a.start < b.end && b.end < a.end,
        TemporalOp::TBegins => a.start == b.start && a.end < b.end,
        TemporalOp::TBegunBy => a.start == b.start && a.end > b.end,
        TemporalOp::TDuring => a.start > b.start && a.end < b.end,
        TemporalOp::TContains => a.start < b.start && a.end > b.end,
        TemporalOp::TEnds => a.start > b.start && a.end == b.end,
        TemporalOp::TEndedBy => a.start < b.start && a.end == b.end,
        TemporalOp::TEquals => a.start == b.start && a.end == b.end,
        TemporalOp::TDisjoint => a.end < b.start || a.start > b.end,
        TemporalOp::TIntersects => !(a.end < b.start || a.start > b.end),
    };
    Ok(Literal::Bool(matched))
}
