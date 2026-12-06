//! Clean-room Mapbox Vector Tile (MVT) Specification v2.1 Protobuf encoder & decoder
//! via `prost` (`ENC-11`, `WMTS-08`).
//!
//! Standards referenced:
//! - Mapbox Vector Tile Specification v2.1 (<https://github.com/mapbox/vector-tile-spec/tree/master/2.1>)
//!   - Protobuf schema (`Tile`, `Layer`, `Feature`, `Value`, `GeomType`)
//!   - Command integers: `MoveTo` (1), `LineTo` (2), `ClosePath` (7)
//!   - ZigZag delta parameter encoding: `(n << 1) ^ (n >> 31)`
//!   - Polygon ring winding normalization (CW exterior, CCW interior holes in screen Y-down space)
//!   - Tile-extent clipping with configurable buffer margin

use bytes::Bytes;
use geo::Simplify;
use geo_types::{Geometry, LineString, Polygon};
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_store_api::{Feature, PropertyValue};
use prost::Message;
use std::collections::HashMap;
use tokio_util::sync::CancellationToken;

const CMD_MOVE_TO: u32 = 1;
const CMD_LINE_TO: u32 = 2;
const CMD_CLOSE_PATH: u32 = 7;

/// MVT Geometry type enumeration (Mapbox Vector Tile Spec v2.1 §4.3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, prost::Enumeration)]
#[repr(i32)]
pub enum MvtGeomType {
    Unknown = 0,
    Point = 1,
    Linestring = 2,
    Polygon = 3,
}

/// MVT Property Value message (Spec v2.1 `Tile.Value`).
#[derive(Clone, PartialEq, Message)]
pub struct MvtValue {
    #[prost(string, optional, tag = "1")]
    pub string_value: Option<String>,
    #[prost(float, optional, tag = "2")]
    pub float_value: Option<f32>,
    #[prost(double, optional, tag = "3")]
    pub double_value: Option<f64>,
    #[prost(int64, optional, tag = "4")]
    pub int_value: Option<i64>,
    #[prost(uint64, optional, tag = "5")]
    pub uint_value: Option<u64>,
    #[prost(sint64, optional, tag = "6")]
    pub sint_value: Option<i64>,
    #[prost(bool, optional, tag = "7")]
    pub bool_value: Option<bool>,
}

/// MVT Feature message (Spec v2.1 `Tile.Feature`).
#[derive(Clone, PartialEq, Message)]
pub struct MvtFeature {
    #[prost(uint64, optional, tag = "1")]
    pub id: Option<u64>,
    #[prost(uint32, repeated, packed = "true", tag = "2")]
    pub tags: Vec<u32>,
    #[prost(enumeration = "MvtGeomType", optional, tag = "3")]
    pub r#type: Option<i32>,
    #[prost(uint32, repeated, packed = "true", tag = "4")]
    pub geometry: Vec<u32>,
}

/// MVT Layer message (Spec v2.1 `Tile.Layer`).
#[derive(Clone, PartialEq, Message)]
pub struct MvtLayer {
    #[prost(uint32, tag = "15")]
    pub version: u32,
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(message, repeated, tag = "2")]
    pub features: Vec<MvtFeature>,
    #[prost(string, repeated, tag = "3")]
    pub keys: Vec<String>,
    #[prost(message, repeated, tag = "4")]
    pub values: Vec<MvtValue>,
    #[prost(uint32, optional, tag = "5")]
    pub extent: Option<u32>,
}

/// MVT Root Tile message (Spec v2.1 `Tile`).
#[derive(Clone, PartialEq, Message)]
pub struct MvtTile {
    #[prost(message, repeated, tag = "3")]
    pub layers: Vec<MvtLayer>,
}

/// Configuration for MVT encoding (`ENC-11`, `WMTS-08`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MvtOptions {
    /// Tile coordinate extent (default `4096` per MVT v2.1).
    pub extent: u32,
    /// Clipping buffer beyond `[0, extent]` in tile coordinate units (default `64`).
    pub buffer: i32,
    /// Optional simplification tolerance in tile coordinate units (default `1.0`).
    pub simplify_tol_tile_units: f64,
}

impl Default for MvtOptions {
    fn default() -> Self {
        Self {
            extent: 4096,
            buffer: 64,
            simplify_tol_tile_units: 0.5,
        }
    }
}

/// Input slice for one source-layer inside an MVT tile.
#[derive(Debug, Clone)]
pub struct MvtLayerInput<'a> {
    pub name: &'a str,
    pub features: &'a [Feature],
    pub allowed_properties: Option<&'a [String]>,
}

/// Encode one or more vector layers into a Mapbox Vector Tile v2.1 Protobuf payload (`ENC-11`).
pub fn encode_mvt_layers(
    layers_in: &[MvtLayerInput<'_>],
    tile_bbox: BBox2D,
    opts: MvtOptions,
    cancel_token: &CancellationToken,
) -> GsResult<Bytes> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let extent = opts.extent.max(256);
    let bw = tile_bbox.width();
    let bh = tile_bbox.height();
    if !bw.is_finite() || !bh.is_finite() || bw <= 0.0 || bh <= 0.0 {
        return Err(GsError::invalid_param(
            "tile_bbox",
            "MVT tile_bbox must have positive finite dimensions",
        ));
    }

    let min_c = -(opts.buffer.max(0)) as f64;
    let max_c = (extent as i32 + opts.buffer.max(0)) as f64;
    let scale_x = f64::from(extent) / bw;
    let scale_y = f64::from(extent) / bh;

    let mut tile = MvtTile {
        layers: Vec::with_capacity(layers_in.len()),
    };

    for layer_in in layers_in {
        if cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }

        let mut keys: Vec<String> = Vec::new();
        let mut key_map: HashMap<String, u32> = HashMap::new();
        let mut values: Vec<MvtValue> = Vec::new();
        let mut value_map: HashMap<ValueHashKey, u32> = HashMap::new();
        let mut mvt_features: Vec<MvtFeature> = Vec::new();

        for (idx, feat) in layer_in.features.iter().enumerate() {
            if idx % 128 == 0 && cancel_token.is_cancelled() {
                return Err(GsError::Cancelled);
            }
            let Some(geom) = &feat.geometry else {
                continue;
            };
            let Some((geom_type, encoded_geom)) = encode_geometry_to_mvt(
                geom,
                tile_bbox,
                scale_x,
                scale_y,
                min_c,
                max_c,
                opts.simplify_tol_tile_units,
            ) else {
                continue;
            };

            let mut tags = Vec::with_capacity(feat.properties.len() * 2);
            for (k, v) in &feat.properties {
                if let Some(allowed) = layer_in.allowed_properties {
                    if !allowed.iter().any(|a| a == k) {
                        continue;
                    }
                }
                let Some((val_key, mvt_val)) = property_to_mvt_value(v) else {
                    continue;
                };
                let k_idx = *key_map.entry(k.clone()).or_insert_with(|| {
                    let i = keys.len() as u32;
                    keys.push(k.clone());
                    i
                });
                let v_idx = *value_map.entry(val_key).or_insert_with(|| {
                    let i = values.len() as u32;
                    values.push(mvt_val);
                    i
                });
                tags.push(k_idx);
                tags.push(v_idx);
            }

            let numeric_id = feat
                .id
                .parse::<u64>()
                .ok()
                .or_else(|| Some((idx + 1) as u64));

            mvt_features.push(MvtFeature {
                id: numeric_id,
                tags,
                r#type: Some(geom_type as i32),
                geometry: encoded_geom,
            });
        }

        if !mvt_features.is_empty() {
            tile.layers.push(MvtLayer {
                version: 2,
                name: layer_in.name.to_owned(),
                features: mvt_features,
                keys,
                values,
                extent: Some(extent),
            });
        }
    }

    let mut buf = Vec::with_capacity(tile.encoded_len());
    tile.encode(&mut buf).map_err(|e| GsError::Render {
        message: format!("failed to encode MVT protobuf: {e}"),
    })?;
    Ok(Bytes::from(buf))
}

/// Decode raw MVT protobuf bytes back into [`MvtTile`].
pub fn decode_mvt(bytes: &[u8]) -> GsResult<MvtTile> {
    MvtTile::decode(bytes).map_err(|e| GsError::Render {
        message: format!("failed to decode MVT protobuf: {e}"),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ValueHashKey {
    Str(String),
    Int(i64),
    FloatBits(u64),
    Bool(bool),
}

fn property_to_mvt_value(val: &PropertyValue) -> Option<(ValueHashKey, MvtValue)> {
    match val {
        PropertyValue::Null => None,
        PropertyValue::Bool(b) => Some((
            ValueHashKey::Bool(*b),
            MvtValue {
                bool_value: Some(*b),
                ..Default::default()
            },
        )),
        PropertyValue::Int(i) => Some((
            ValueHashKey::Int(*i),
            MvtValue {
                sint_value: Some(*i),
                ..Default::default()
            },
        )),
        PropertyValue::Float(f) if f.is_finite() => Some((
            ValueHashKey::FloatBits(f.to_bits()),
            MvtValue {
                double_value: Some(*f),
                ..Default::default()
            },
        )),
        PropertyValue::Float(_) => None,
        PropertyValue::String(s) => Some((
            ValueHashKey::Str(s.clone()),
            MvtValue {
                string_value: Some(s.clone()),
                ..Default::default()
            },
        )),
        other => {
            let s = crate::context::property_to_display_string(other);
            Some((
                ValueHashKey::Str(s.clone()),
                MvtValue {
                    string_value: Some(s),
                    ..Default::default()
                },
            ))
        }
    }
}

#[inline]
fn cmd_int(id: u32, count: u32) -> u32 {
    (id & 0x7) | (count << 3)
}

#[inline]
fn zigzag(n: i32) -> u32 {
    ((n << 1) ^ (n >> 31)) as u32
}

fn encode_geometry_to_mvt(
    geom: &Geometry<f64>,
    bbox: BBox2D,
    scale_x: f64,
    scale_y: f64,
    min_c: f64,
    max_c: f64,
    simplify_tol: f64,
) -> Option<(MvtGeomType, Vec<u32>)> {
    let to_tile =
        |x: f64, y: f64| -> (f64, f64) { ((x - bbox.min_x) * scale_x, (bbox.max_y - y) * scale_y) };

    match geom {
        Geometry::Point(p) => {
            let (tx, ty) = to_tile(p.x(), p.y());
            if tx < min_c || tx > max_c || ty < min_c || ty > max_c {
                return None;
            }
            let ix = tx.round() as i32;
            let iy = ty.round() as i32;
            Some((
                MvtGeomType::Point,
                vec![cmd_int(CMD_MOVE_TO, 1), zigzag(ix), zigzag(iy)],
            ))
        }
        Geometry::MultiPoint(mp) => {
            let mut pts = Vec::new();
            for p in &mp.0 {
                let (tx, ty) = to_tile(p.x(), p.y());
                if tx >= min_c && tx <= max_c && ty >= min_c && ty <= max_c {
                    pts.push((tx.round() as i32, ty.round() as i32));
                }
            }
            if pts.is_empty() {
                return None;
            }
            let mut cmds = Vec::with_capacity(1 + pts.len() * 2);
            cmds.push(cmd_int(CMD_MOVE_TO, pts.len() as u32));
            let mut cx = 0i32;
            let mut cy = 0i32;
            for (x, y) in pts {
                cmds.push(zigzag(x - cx));
                cmds.push(zigzag(y - cy));
                cx = x;
                cy = y;
            }
            Some((MvtGeomType::Point, cmds))
        }
        Geometry::Line(l) => {
            let ls = LineString(vec![l.start, l.end]);
            encode_linestrings(&[ls], &to_tile, min_c, max_c, simplify_tol)
        }
        Geometry::LineString(ls) => encode_linestrings(
            std::slice::from_ref(ls),
            &to_tile,
            min_c,
            max_c,
            simplify_tol,
        ),
        Geometry::MultiLineString(mls) => {
            encode_linestrings(&mls.0, &to_tile, min_c, max_c, simplify_tol)
        }
        Geometry::Polygon(poly) => encode_polygons(
            std::slice::from_ref(poly),
            &to_tile,
            min_c,
            max_c,
            simplify_tol,
        ),
        Geometry::MultiPolygon(mp) => encode_polygons(&mp.0, &to_tile, min_c, max_c, simplify_tol),
        Geometry::Rect(r) => {
            encode_polygons(&[r.to_polygon()], &to_tile, min_c, max_c, simplify_tol)
        }
        Geometry::Triangle(t) => {
            encode_polygons(&[t.to_polygon()], &to_tile, min_c, max_c, simplify_tol)
        }
        Geometry::GeometryCollection(gc) => gc.0.iter().find_map(|g| {
            encode_geometry_to_mvt(g, bbox, scale_x, scale_y, min_c, max_c, simplify_tol)
        }),
    }
}

fn encode_linestrings<F: Fn(f64, f64) -> (f64, f64)>(
    lines: &[LineString<f64>],
    to_tile: &F,
    min_c: f64,
    max_c: f64,
    simplify_tol: f64,
) -> Option<(MvtGeomType, Vec<u32>)> {
    let mut cmds = Vec::new();
    let mut cursor_x = 0i32;
    let mut cursor_y = 0i32;

    for ls in lines {
        let tile_pts: Vec<(f64, f64)> = ls.0.iter().map(|c| to_tile(c.x, c.y)).collect();
        let clipped_chains = clip_polyline_to_rect(&tile_pts, min_c, min_c, max_c, max_c);
        for chain in clipped_chains {
            let simplified = maybe_simplify_chain(&chain, simplify_tol);
            let dedup = round_and_dedup(&simplified, false);
            if dedup.len() < 2 {
                continue;
            }
            let (x0, y0) = dedup[0];
            cmds.push(cmd_int(CMD_MOVE_TO, 1));
            cmds.push(zigzag(x0 - cursor_x));
            cmds.push(zigzag(y0 - cursor_y));
            cursor_x = x0;
            cursor_y = y0;

            cmds.push(cmd_int(CMD_LINE_TO, (dedup.len() - 1) as u32));
            for &(x, y) in &dedup[1..] {
                cmds.push(zigzag(x - cursor_x));
                cmds.push(zigzag(y - cursor_y));
                cursor_x = x;
                cursor_y = y;
            }
        }
    }

    if cmds.is_empty() {
        None
    } else {
        Some((MvtGeomType::Linestring, cmds))
    }
}

fn encode_polygons<F: Fn(f64, f64) -> (f64, f64)>(
    polys: &[Polygon<f64>],
    to_tile: &F,
    min_c: f64,
    max_c: f64,
    simplify_tol: f64,
) -> Option<(MvtGeomType, Vec<u32>)> {
    let mut cmds = Vec::new();
    let mut cursor_x = 0i32;
    let mut cursor_y = 0i32;

    for poly in polys {
        let ext_raw: Vec<(f64, f64)> = poly
            .exterior()
            .0
            .iter()
            .map(|c| to_tile(c.x, c.y))
            .collect();
        let ext_clipped = clip_polygon_ring_to_rect(&ext_raw, min_c, min_c, max_c, max_c);
        let ext_simp = maybe_simplify_chain(&ext_clipped, simplify_tol);
        let mut ext_pts = round_and_dedup(&ext_simp, true);
        if ext_pts.len() < 3 {
            continue;
        }
        // MVT v2.1 §4.3.4.4: exterior ring MUST have positive signed area (CW in Y-down space)
        let ext_area = signed_area_2x(&ext_pts);
        if ext_area == 0 {
            continue;
        }
        if ext_area < 0 {
            ext_pts.reverse();
        }
        emit_ring(&mut cmds, &ext_pts, &mut cursor_x, &mut cursor_y);

        for hole in poly.interiors() {
            let h_raw: Vec<(f64, f64)> = hole.0.iter().map(|c| to_tile(c.x, c.y)).collect();
            let h_clipped = clip_polygon_ring_to_rect(&h_raw, min_c, min_c, max_c, max_c);
            let h_simp = maybe_simplify_chain(&h_clipped, simplify_tol);
            let mut h_pts = round_and_dedup(&h_simp, true);
            if h_pts.len() < 3 {
                continue;
            }
            // MVT v2.1 §4.3.4.4: interior hole ring MUST have negative signed area (CCW in Y-down space)
            let h_area = signed_area_2x(&h_pts);
            if h_area == 0 {
                continue;
            }
            if h_area > 0 {
                h_pts.reverse();
            }
            emit_ring(&mut cmds, &h_pts, &mut cursor_x, &mut cursor_y);
        }
    }

    if cmds.is_empty() {
        None
    } else {
        Some((MvtGeomType::Polygon, cmds))
    }
}

fn emit_ring(cmds: &mut Vec<u32>, pts: &[(i32, i32)], cursor_x: &mut i32, cursor_y: &mut i32) {
    let (x0, y0) = pts[0];
    cmds.push(cmd_int(CMD_MOVE_TO, 1));
    cmds.push(zigzag(x0 - *cursor_x));
    cmds.push(zigzag(y0 - *cursor_y));
    *cursor_x = x0;
    *cursor_y = y0;

    cmds.push(cmd_int(CMD_LINE_TO, (pts.len() - 1) as u32));
    for &(x, y) in &pts[1..] {
        cmds.push(zigzag(x - *cursor_x));
        cmds.push(zigzag(y - *cursor_y));
        *cursor_x = x;
        *cursor_y = y;
    }
    cmds.push(cmd_int(CMD_CLOSE_PATH, 1));
}

/// Twice the shoelace signed area in Y-down coordinates (> 0 is clockwise on screen).
fn signed_area_2x(pts: &[(i32, i32)]) -> i64 {
    let n = pts.len();
    if n < 3 {
        return 0;
    }
    let mut sum = 0i64;
    for i in 0..n {
        let (x1, y1) = pts[i];
        let (x2, y2) = pts[(i + 1) % n];
        sum += i64::from(x1) * i64::from(y2) - i64::from(x2) * i64::from(y1);
    }
    sum
}

fn maybe_simplify_chain(pts: &[(f64, f64)], tol: f64) -> Vec<(f64, f64)> {
    if tol <= 0.0 || pts.len() <= 4 {
        return pts.to_vec();
    }
    let ls = LineString::from(pts.to_vec());
    ls.simplify(tol).0.into_iter().map(|c| (c.x, c.y)).collect()
}

fn round_and_dedup(pts: &[(f64, f64)], is_ring: bool) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = Vec::with_capacity(pts.len());
    for &(x, y) in pts {
        let ix = x.round() as i32;
        let iy = y.round() as i32;
        if out.last() != Some(&(ix, iy)) {
            out.push((ix, iy));
        }
    }
    if is_ring && out.len() >= 2 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// Liang-Barsky clipping of a polyline against `[min_x, max_x] × [min_y, max_y]`.
fn clip_polyline_to_rect(
    pts: &[(f64, f64)],
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
) -> Vec<Vec<(f64, f64)>> {
    let mut chains: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::new();

    for seg in pts.windows(2) {
        let (x0, y0) = seg[0];
        let (x1, y1) = seg[1];
        if let Some((cx0, cy0, cx1, cy1, clipped_end)) =
            liang_barsky(x0, y0, x1, y1, min_x, min_y, max_x, max_y)
        {
            if current.is_empty() {
                current.push((cx0, cy0));
            } else if let Some(&(lx, ly)) = current.last() {
                if (lx - cx0).abs() > 1e-6 || (ly - cy0).abs() > 1e-6 {
                    if current.len() >= 2 {
                        chains.push(std::mem::take(&mut current));
                    } else {
                        current.clear();
                    }
                    current.push((cx0, cy0));
                }
            }
            current.push((cx1, cy1));
            if clipped_end {
                if current.len() >= 2 {
                    chains.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
            }
        } else if current.len() >= 2 {
            chains.push(std::mem::take(&mut current));
        } else {
            current.clear();
        }
    }
    if current.len() >= 2 {
        chains.push(current);
    }
    chains
}

#[allow(clippy::too_many_arguments)]
fn liang_barsky(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
) -> Option<(f64, f64, f64, f64, bool)> {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    let checks = [
        (-dx, x0 - min_x),
        (dx, max_x - x0),
        (-dy, y0 - min_y),
        (dy, max_y - y0),
    ];
    for (p, q) in checks {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    Some((
        x0 + t0 * dx,
        y0 + t0 * dy,
        x0 + t1 * dx,
        y0 + t1 * dy,
        t1 < 1.0 - 1e-9,
    ))
}

/// Sutherland-Hodgman 4-edge polygon ring clipping against `[min_x, max_x] × [min_y, max_y]`.
fn clip_polygon_ring_to_rect(
    ring: &[(f64, f64)],
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
) -> Vec<(f64, f64)> {
    let mut pts = ring.to_vec();
    if pts.len() >= 2 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 3 {
        return Vec::new();
    }

    pts = clip_edge(&pts, |p| p.0 >= min_x, |a, b| intersect_x(a, b, min_x));
    pts = clip_edge(&pts, |p| p.0 <= max_x, |a, b| intersect_x(a, b, max_x));
    pts = clip_edge(&pts, |p| p.1 >= min_y, |a, b| intersect_y(a, b, min_y));
    pts = clip_edge(&pts, |p| p.1 <= max_y, |a, b| intersect_y(a, b, max_y));
    pts
}

fn clip_edge<FIn, FInt>(pts: &[(f64, f64)], inside: FIn, intersect: FInt) -> Vec<(f64, f64)>
where
    FIn: Fn((f64, f64)) -> bool,
    FInt: Fn((f64, f64), (f64, f64)) -> (f64, f64),
{
    let Some(&last_pt) = pts.last() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(pts.len() + 2);
    let mut prev = last_pt;
    let mut prev_in = inside(prev);

    for &curr in pts {
        let curr_in = inside(curr);
        if curr_in {
            if !prev_in {
                out.push(intersect(prev, curr));
            }
            out.push(curr);
        } else if prev_in {
            out.push(intersect(prev, curr));
        }
        prev = curr;
        prev_in = curr_in;
    }
    out
}

fn intersect_x(a: (f64, f64), b: (f64, f64), x: f64) -> (f64, f64) {
    let dx = b.0 - a.0;
    let t = if dx.abs() < 1e-12 {
        0.5
    } else {
        (x - a.0) / dx
    };
    (x, a.1 + t * (b.1 - a.1))
}

fn intersect_y(a: (f64, f64), b: (f64, f64), y: f64) -> (f64, f64) {
    let dy = b.1 - a.1;
    let t = if dy.abs() < 1e-12 {
        0.5
    } else {
        (y - a.1) / dy
    };
    (a.0 + t * (b.0 - a.0), y)
}
