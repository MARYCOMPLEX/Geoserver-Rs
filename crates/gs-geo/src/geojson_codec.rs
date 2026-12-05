//! RFC 7946 GeoJSON geometry codec with Z/M retention and right-hand rule support (`GEO-04`).
//!
//! Standards referenced:
//! - IETF RFC 7946 (The GeoJSON Format), §3.1 Geometry Object, §3.1.6 Polygon ring winding

use crate::guard::{check_encoded_size, check_geometry_limits, GeometryLimits};
use crate::model::{
    empty_point, geometry_bbox, is_empty_point, CoordDimension, GsGeometry,
};
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Point, Polygon,
};
use geojson::{Geometry as GeoJsonGeometry, GeometryValue, Position};
use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

/// Options controlling GeoJSON geometry serialization (`GEO-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GeoJsonWriteOptions {
    /// Enforce RFC 7946 §3.1.6 right-hand rule (exterior rings CCW, interior holes CW).
    pub enforce_right_hand_rule: bool,
    /// Emit a `"bbox"` array on the serialized GeoJSON geometry object.
    pub include_bbox: bool,
    /// Optional decimal precision for rounding coordinates during output.
    pub precision: Option<u8>,
}

/// Decode a GeoJSON Geometry JSON string into a 2D [`geo_types::Geometry<f64>`].
pub fn from_geojson(input: &str) -> GsResult<GeoTypesGeometry<f64>> {
    from_geojson_gs(input).map(|g| g.geom)
}

/// Decode a GeoJSON Geometry JSON string into a [`GsGeometry`] preserving Z/M ordinates.
pub fn from_geojson_gs(input: &str) -> GsResult<GsGeometry> {
    from_geojson_with_limits(input, &GeometryLimits::default())
}

/// Decode a GeoJSON Geometry JSON string enforcing [`GeometryLimits`].
pub fn from_geojson_with_limits(input: &str, limits: &GeometryLimits) -> GsResult<GsGeometry> {
    check_encoded_size(input.len(), limits)?;
    let gj: GeoJsonGeometry = serde_json::from_str(input).map_err(|e| {
        GsError::invalid_param("geojson", format!("failed to parse GeoJSON geometry: {e}"))
    })?;
    geojson_geom_to_gs(&gj, limits)
}

/// Decode a [`serde_json::Value`] representing a GeoJSON Geometry into a [`GsGeometry`].
pub fn from_geojson_value(value: &JsonValue) -> GsResult<GsGeometry> {
    let gj: GeoJsonGeometry = serde_json::from_value(value.clone()).map_err(|e| {
        GsError::invalid_param("geojson", format!("failed to parse GeoJSON geometry: {e}"))
    })?;
    geojson_geom_to_gs(&gj, &GeometryLimits::default())
}

/// Serialize a 2D [`geo_types::Geometry<f64>`] into a compact RFC 7946 GeoJSON string.
#[must_use]
pub fn to_geojson(geom: &GeoTypesGeometry<f64>) -> String {
    to_geojson_gs(
        &GsGeometry::from_2d(geom.clone()),
        GeoJsonWriteOptions::default(),
    )
}

/// Serialize a [`GsGeometry`] (preserving Z/M ordinates) into a GeoJSON string.
#[must_use]
pub fn to_geojson_gs(gs: &GsGeometry, options: GeoJsonWriteOptions) -> String {
    let gj = gs_to_geojson_geom(gs, options);
    serde_json::to_string(&gj).unwrap_or_else(|_| "null".to_owned())
}

/// Serialize a [`GsGeometry`] into a [`serde_json::Value`].
#[must_use]
pub fn to_geojson_value(gs: &GsGeometry, options: GeoJsonWriteOptions) -> JsonValue {
    let gj = gs_to_geojson_geom(gs, options);
    serde_json::to_value(&gj).unwrap_or(JsonValue::Null)
}

// ============================================================================
// Internal Conversion Helpers
// ============================================================================

struct GeoJsonZmCollector {
    max_len: usize,
    coords_z: Vec<Option<f64>>,
    coords_m: Vec<Option<f64>>,
    depth: usize,
    max_depth: usize,
}

impl GeoJsonZmCollector {
    fn new(max_depth: usize) -> Self {
        Self {
            max_len: 2,
            coords_z: Vec::new(),
            coords_m: Vec::new(),
            depth: 0,
            max_depth,
        }
    }

    fn parse_pos(&mut self, pos: &Position) -> GsResult<Coord<f64>> {
        let pos = pos.as_slice();
        if pos.len() < 2 {
            return Err(GsError::invalid_param(
                "geojson",
                format!("GeoJSON position must have at least 2 ordinates, got {}", pos.len()),
            ));
        }
        let x = pos[0];
        let y = pos[1];
        if !x.is_finite() || !y.is_finite() {
            return Err(GsError::Validation {
                message: format!("non-finite GeoJSON coordinate ({x}, {y})"),
                locator: Some("geojson".to_owned()),
            });
        }
        if pos.len() > self.max_len {
            self.max_len = pos.len().min(4);
        }
        self.coords_z.push(pos.get(2).copied());
        self.coords_m.push(pos.get(3).copied());
        Ok(Coord { x, y })
    }

    fn convert_value(&mut self, val: &GeometryValue) -> GsResult<GeoTypesGeometry<f64>> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(GsError::Validation {
                message: format!(
                    "GeoJSON geometry nesting depth {} exceeds limit {}",
                    self.depth, self.max_depth
                ),
                locator: Some("geojson".to_owned()),
            });
        }
        let res = match val {
            GeometryValue::Point { coordinates } => {
                if coordinates.is_empty() {
                    Ok(GeoTypesGeometry::Point(empty_point()))
                } else {
                    Ok(GeoTypesGeometry::Point(Point(self.parse_pos(coordinates)?)))
                }
            }
            GeometryValue::MultiPoint { coordinates } => {
                let mut pts = Vec::with_capacity(coordinates.len());
                for pos in coordinates {
                    pts.push(Point(self.parse_pos(pos)?));
                }
                Ok(GeoTypesGeometry::MultiPoint(MultiPoint(pts)))
            }
            GeometryValue::LineString { coordinates } => {
                let mut coords = Vec::with_capacity(coordinates.len());
                for pos in coordinates {
                    coords.push(self.parse_pos(pos)?);
                }
                Ok(GeoTypesGeometry::LineString(LineString::new(coords)))
            }
            GeometryValue::MultiLineString { coordinates } => {
                let mut lines = Vec::with_capacity(coordinates.len());
                for line in coordinates {
                    let mut coords = Vec::with_capacity(line.len());
                    for pos in line {
                        coords.push(self.parse_pos(pos)?);
                    }
                    lines.push(LineString::new(coords));
                }
                Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
            }
            GeometryValue::Polygon { coordinates } => {
                Ok(GeoTypesGeometry::Polygon(self.convert_polygon(coordinates)?))
            }
            GeometryValue::MultiPolygon { coordinates } => {
                let mut polys = Vec::with_capacity(coordinates.len());
                for poly in coordinates {
                    polys.push(self.convert_polygon(poly)?);
                }
                Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
            }
            GeometryValue::GeometryCollection { geometries } => {
                let mut items = Vec::with_capacity(geometries.len());
                for g in geometries {
                    items.push(self.convert_value(&g.value)?);
                }
                Ok(GeoTypesGeometry::GeometryCollection(GeometryCollection(
                    items,
                )))
            }
        };
        self.depth -= 1;
        res
    }

    fn convert_polygon(&mut self, rings: &[Vec<Position>]) -> GsResult<Polygon<f64>> {
        if rings.is_empty() {
            return Ok(Polygon::new(LineString::new(Vec::new()), Vec::new()));
        }
        let mut ext = Vec::with_capacity(rings[0].len());
        for pos in &rings[0] {
            ext.push(self.parse_pos(pos)?);
        }
        let mut interiors = Vec::with_capacity(rings.len().saturating_sub(1));
        for ring in &rings[1..] {
            let mut r = Vec::with_capacity(ring.len());
            for pos in ring {
                r.push(self.parse_pos(pos)?);
            }
            interiors.push(LineString::new(r));
        }
        Ok(Polygon::new(LineString::new(ext), interiors))
    }
}

fn geojson_geom_to_gs(gj: &GeoJsonGeometry, limits: &GeometryLimits) -> GsResult<GsGeometry> {
    let mut collector = GeoJsonZmCollector::new(limits.max_collection_depth);
    let geom = collector.convert_value(&gj.value)?;
    check_geometry_limits(&geom, limits)?;

    let has_z = collector.max_len >= 3;
    let has_m = collector.max_len >= 4;
    let dim = CoordDimension::from_zm(has_z, has_m);
    let z_vals = if has_z {
        collector
            .coords_z
            .into_iter()
            .map(|v| v.unwrap_or(0.0))
            .collect()
    } else {
        Vec::new()
    };
    let m_vals = if has_m {
        collector
            .coords_m
            .into_iter()
            .map(|v| v.unwrap_or(0.0))
            .collect()
    } else {
        Vec::new()
    };

    GsGeometry::with_zm(geom, None, dim, z_vals, m_vals)
}

fn round_val(v: f64, precision: Option<u8>) -> f64 {
    match precision {
        Some(p) => {
            let factor = 10f64.powi(i32::from(p));
            (v * factor).round() / factor
        }
        None => v,
    }
}

fn gs_to_geojson_geom(gs: &GsGeometry, options: GeoJsonWriteOptions) -> GeoJsonGeometry {
    let mut norm = gs.normalize_ogc();
    if options.enforce_right_hand_rule {
        let mut cursor = 0usize;
        orient_right_hand_rule_with_zm(
            &mut norm.geom,
            &mut norm.z_values,
            &mut norm.m_values,
            &mut cursor,
        );
    }

    let mut cursor = 0usize;
    let value = build_geojson_value(
        &norm.geom,
        norm.dimension,
        &norm.z_values,
        &norm.m_values,
        &mut cursor,
        options.precision,
    );

    let bbox = if options.include_bbox {
        geometry_bbox(&norm.geom).map(|b| {
            let mut arr = vec![
                round_val(b.min_x, options.precision),
                round_val(b.min_y, options.precision),
            ];
            if norm.dimension.has_z() && !norm.z_values.is_empty() {
                let min_z = norm
                    .z_values
                    .iter()
                    .copied()
                    .fold(f64::INFINITY, f64::min);
                let max_z = norm
                    .z_values
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max);
                arr.push(round_val(min_z, options.precision));
                arr.push(round_val(b.max_x, options.precision));
                arr.push(round_val(b.max_y, options.precision));
                arr.push(round_val(max_z, options.precision));
            } else {
                arr.push(round_val(b.max_x, options.precision));
                arr.push(round_val(b.max_y, options.precision));
            }
            arr
        })
    } else {
        None
    };

    GeoJsonGeometry {
        bbox,
        value,
        foreign_members: None,
    }
}

fn ring_signed_area(coords: &[Coord<f64>]) -> f64 {
    if coords.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for w in coords.windows(2) {
        sum += w[0].x * w[1].y - w[1].x * w[0].y;
    }
    0.5 * sum
}

fn orient_polygon_with_zm(
    poly: &mut Polygon<f64>,
    z_vals: &mut [f64],
    m_vals: &mut [f64],
    cursor: &mut usize,
) {
    let ext_len = poly.exterior().0.len();
    let flip_ext = ring_signed_area(&poly.exterior().0) < 0.0;
    let mut new_ext = poly.exterior().0.clone();
    if flip_ext {
        new_ext.reverse();
        if *cursor + ext_len <= z_vals.len() {
            z_vals[*cursor..*cursor + ext_len].reverse();
        }
        if *cursor + ext_len <= m_vals.len() {
            m_vals[*cursor..*cursor + ext_len].reverse();
        }
    }
    *cursor += ext_len;

    let mut new_interiors = Vec::with_capacity(poly.interiors().len());
    for ring in poly.interiors() {
        let rlen = ring.0.len();
        let flip_hole = ring_signed_area(&ring.0) > 0.0;
        let mut r = ring.0.clone();
        if flip_hole {
            r.reverse();
            if *cursor + rlen <= z_vals.len() {
                z_vals[*cursor..*cursor + rlen].reverse();
            }
            if *cursor + rlen <= m_vals.len() {
                m_vals[*cursor..*cursor + rlen].reverse();
            }
        }
        *cursor += rlen;
        new_interiors.push(LineString::new(r));
    }
    *poly = Polygon::new(LineString::new(new_ext), new_interiors);
}

fn orient_right_hand_rule_with_zm(
    geom: &mut GeoTypesGeometry<f64>,
    z_vals: &mut [f64],
    m_vals: &mut [f64],
    cursor: &mut usize,
) {
    match geom {
        GeoTypesGeometry::Point(p) => {
            if !is_empty_point(p) {
                *cursor += 1;
            }
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            *cursor += mp.0.iter().filter(|p| !is_empty_point(p)).count();
        }
        GeoTypesGeometry::LineString(ls) => {
            *cursor += ls.0.len();
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                *cursor += ls.0.len();
            }
        }
        GeoTypesGeometry::Polygon(p) => {
            orient_polygon_with_zm(p, z_vals, m_vals, cursor);
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            for p in &mut mp.0 {
                orient_polygon_with_zm(p, z_vals, m_vals, cursor);
            }
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            for item in &mut gc.0 {
                orient_right_hand_rule_with_zm(item, z_vals, m_vals, cursor);
            }
        }
        GeoTypesGeometry::Line(_) | GeoTypesGeometry::Rect(_) | GeoTypesGeometry::Triangle(_) => {
            unreachable!("normalized before right-hand-rule orientation")
        }
    }
}

fn make_pos(
    c: Coord<f64>,
    dim: CoordDimension,
    z_vals: &[f64],
    m_vals: &[f64],
    cursor: &mut usize,
    precision: Option<u8>,
) -> Position {
    let mut v = Vec::with_capacity(dim.coord_len());
    v.push(round_val(c.x, precision));
    v.push(round_val(c.y, precision));
    if dim.has_z() {
        v.push(round_val(
            z_vals.get(*cursor).copied().unwrap_or(0.0),
            precision,
        ));
    }
    if dim.has_m() {
        if !dim.has_z() {
            // RFC 7946 positions are positional: index 2 is Z/altitude, index 3 is M.
            v.push(0.0);
        }
        v.push(round_val(
            m_vals.get(*cursor).copied().unwrap_or(0.0),
            precision,
        ));
    }
    *cursor += 1;
    Position::from(v)
}

fn build_geojson_value(
    geom: &GeoTypesGeometry<f64>,
    dim: CoordDimension,
    z_vals: &[f64],
    m_vals: &[f64],
    cursor: &mut usize,
    precision: Option<u8>,
) -> GeometryValue {
    match geom {
        GeoTypesGeometry::Point(p) => {
            if is_empty_point(p) {
                GeometryValue::Point {
                    coordinates: Position::from(Vec::<f64>::new()),
                }
            } else {
                GeometryValue::Point {
                    coordinates: make_pos(p.0, dim, z_vals, m_vals, cursor, precision),
                }
            }
        }
        GeoTypesGeometry::MultiPoint(mp) => GeometryValue::MultiPoint {
            coordinates: mp
                .0
                .iter()
                .filter(|p| !is_empty_point(p))
                .map(|p| make_pos(p.0, dim, z_vals, m_vals, cursor, precision))
                .collect(),
        },
        GeoTypesGeometry::LineString(ls) => GeometryValue::LineString {
            coordinates: ls
                .0
                .iter()
                .map(|&c| make_pos(c, dim, z_vals, m_vals, cursor, precision))
                .collect(),
        },
        GeoTypesGeometry::MultiLineString(mls) => GeometryValue::MultiLineString {
            coordinates: mls
                .0
                .iter()
                .map(|ls| {
                    ls.0.iter()
                        .map(|&c| make_pos(c, dim, z_vals, m_vals, cursor, precision))
                        .collect()
                })
                .collect(),
        },
        GeoTypesGeometry::Polygon(poly) => GeometryValue::Polygon {
            coordinates: build_poly_coords(poly, dim, z_vals, m_vals, cursor, precision),
        },
        GeoTypesGeometry::MultiPolygon(mp) => GeometryValue::MultiPolygon {
            coordinates: mp
                .0
                .iter()
                .map(|poly| build_poly_coords(poly, dim, z_vals, m_vals, cursor, precision))
                .collect(),
        },
        GeoTypesGeometry::GeometryCollection(gc) => GeometryValue::GeometryCollection {
            geometries: gc
                .0
                .iter()
                .map(|item| GeoJsonGeometry {
                    bbox: None,
                    value: build_geojson_value(item, dim, z_vals, m_vals, cursor, precision),
                    foreign_members: None,
                })
                .collect(),
        },
        GeoTypesGeometry::Line(_) | GeoTypesGeometry::Rect(_) | GeoTypesGeometry::Triangle(_) => {
            unreachable!("normalized before GeoJSON serialization")
        }
    }
}

fn build_poly_coords(
    poly: &Polygon<f64>,
    dim: CoordDimension,
    z_vals: &[f64],
    m_vals: &[f64],
    cursor: &mut usize,
    precision: Option<u8>,
) -> Vec<Vec<Position>> {
    if poly.exterior().0.is_empty() {
        return Vec::new();
    }
    let mut rings = Vec::with_capacity(1 + poly.interiors().len());
    rings.push(
        poly.exterior()
            .0
            .iter()
            .map(|&c| make_pos(c, dim, z_vals, m_vals, cursor, precision))
            .collect(),
    );
    for ring in poly.interiors() {
        rings.push(
            ring.0
                .iter()
                .map(|&c| make_pos(c, dim, z_vals, m_vals, cursor, precision))
                .collect(),
        );
    }
    rings
}
