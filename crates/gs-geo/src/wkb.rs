//! WKB, PostGIS EWKB, GeoPackage Binary, and TWKB codecs (`GEO-02`).
//!
//! Standards referenced:
//! - OGC Simple Feature Access - Part 1 (ISO 19125-1) WKB grammar
//! - ISO/IEC 13249-3 (SQL/MM Spatial) Z/M/ZM (+1000/+2000/+3000) and curve type codes (8..12)
//! - PostGIS EWKB extension flags (`0x80000000` Z, `0x40000000` M, `0x20000000` SRID)
//! - OGC GeoPackage 1.3 §2.1.3 StandardGeoPackageBinary header
//! - TWKB (Tiny Well-Known Binary) specification v1

use crate::curve::{
    linearize_circular_string, linearize_compound_curve, linearize_curve_polygon, CircularString,
    CompoundCurve, CurveComponent, CurvePolygon, LinearizationOptions,
};
use crate::guard::{check_encoded_size, GeometryLimits};
use crate::model::{
    empty_point, geometry_bbox, is_empty_point, is_geometry_empty, CoordDimension, GsGeometry,
};
use bytes::{BufMut, BytesMut};
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Point, Polygon,
};
use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};

const EWKB_Z_FLAG: u32 = 0x8000_0000;
const EWKB_M_FLAG: u32 = 0x4000_0000;
const EWKB_SRID_FLAG: u32 = 0x2000_0000;
const EWKB_TYPE_MASK: u32 = 0x1FFF_FFFF;

/// Wire byte order for WKB/EWKB encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ByteOrder {
    BigEndian = 0,
    #[default]
    LittleEndian = 1,
}

impl ByteOrder {
    fn from_byte(b: u8) -> GsResult<Self> {
        match b {
            0 => Ok(Self::BigEndian),
            1 => Ok(Self::LittleEndian),
            other => Err(GsError::invalid_param(
                "wkb",
                format!("invalid WKB byte order tag: {other}"),
            )),
        }
    }
}

/// WKB dialect for serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum WkbFlavor {
    /// Strict ISO/IEC 13249-3 WKB (`+1000` Z, `+2000` M, `+3000` ZM; no inline SRID).
    #[default]
    Iso,
    /// PostGIS EWKB (high-bit Z/M/SRID flags; writes SRID on outer geometry when present).
    Ewkb,
}

/// Options controlling WKB / EWKB serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WkbWriteOptions {
    pub byte_order: ByteOrder,
    pub flavor: WkbFlavor,
}

/// Options controlling TWKB serialization (`GEO-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwkbWriteOptions {
    /// Decimal digits of XY precision in `[-7, 7]` (default: `6`).
    pub xy_precision: i8,
    /// Decimal digits of Z precision in `[0, 7]` (default: `3`).
    pub z_precision: u8,
    /// Decimal digits of M precision in `[0, 7]` (default: `3`).
    pub m_precision: u8,
    /// Whether to write the optional TWKB bounding box header.
    pub include_bbox: bool,
    /// Whether to write the optional TWKB body size varint.
    pub include_size: bool,
}

impl Default for TwkbWriteOptions {
    fn default() -> Self {
        Self {
            xy_precision: 6,
            z_precision: 3,
            m_precision: 3,
            include_bbox: false,
            include_size: false,
        }
    }
}

// ============================================================================
// Public WKB / EWKB API
// ============================================================================

/// Decode ISO WKB or PostGIS EWKB bytes into a 2D [`geo_types::Geometry<f64>`].
pub fn from_wkb(bytes: &[u8]) -> GsResult<GeoTypesGeometry<f64>> {
    from_wkb_gs(bytes).map(|g| g.geom)
}

/// Decode ISO WKB or PostGIS EWKB bytes into a [`GsGeometry`] preserving SRID and Z/M ordinates.
pub fn from_wkb_gs(bytes: &[u8]) -> GsResult<GsGeometry> {
    from_wkb_with_limits(bytes, &GeometryLimits::default())
}

/// Decode ISO WKB or PostGIS EWKB bytes enforcing [`GeometryLimits`].
pub fn from_wkb_with_limits(bytes: &[u8], limits: &GeometryLimits) -> GsResult<GsGeometry> {
    check_encoded_size(bytes.len(), limits)?;
    let mut reader = WkbReader::new(bytes, limits);
    reader.read_root()
}

/// Encode a 2D [`geo_types::Geometry<f64>`] as little-endian ISO WKB.
#[must_use]
pub fn to_wkb(geom: &GeoTypesGeometry<f64>) -> Vec<u8> {
    to_wkb_gs(
        &GsGeometry::from_2d(geom.clone()),
        WkbWriteOptions::default(),
    )
}

/// Encode a [`GsGeometry`] as WKB or EWKB using `options`.
#[must_use]
pub fn to_wkb_gs(gs: &GsGeometry, options: WkbWriteOptions) -> Vec<u8> {
    let norm = gs.normalize_ogc();
    let mut buf =
        BytesMut::with_capacity(64 + norm.vertex_count() * norm.dimension.coord_len() * 8);
    let mut zm_cursor = 0usize;
    write_wkb_geometry(
        &norm.geom,
        norm.dimension,
        &norm.z_values,
        &norm.m_values,
        &mut zm_cursor,
        if options.flavor == WkbFlavor::Ewkb {
            norm.srid
        } else {
            None
        },
        options,
        &mut buf,
    );
    buf.to_vec()
}

/// Encode a 2D [`geo_types::Geometry<f64>`] with optional SRID as little-endian PostGIS EWKB.
#[must_use]
pub fn to_ewkb(geom: &GeoTypesGeometry<f64>, srid: Option<i32>) -> Vec<u8> {
    to_ewkb_gs(
        &GsGeometry::new(geom.clone(), srid),
        ByteOrder::LittleEndian,
    )
}

/// Encode a [`GsGeometry`] (including SRID and Z/M ordinates) as PostGIS EWKB.
#[must_use]
pub fn to_ewkb_gs(gs: &GsGeometry, byte_order: ByteOrder) -> Vec<u8> {
    to_wkb_gs(
        gs,
        WkbWriteOptions {
            byte_order,
            flavor: WkbFlavor::Ewkb,
        },
    )
}

/// Decode a hex-encoded WKB/EWKB string (e.g. PostGIS text output) into a [`GsGeometry`].
pub fn from_ewkb_hex(hex_str: &str) -> GsResult<GsGeometry> {
    let trimmed = hex_str.trim();
    let clean = trimmed
        .strip_prefix("\\x")
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    let bytes = decode_hex(clean)?;
    from_wkb_gs(&bytes)
}

/// Encode a [`GsGeometry`] into an uppercase hex EWKB string.
#[must_use]
pub fn to_ewkb_hex(gs: &GsGeometry) -> String {
    encode_hex_upper(&to_ewkb_gs(gs, ByteOrder::LittleEndian))
}

// ============================================================================
// GeoPackage Binary (OGC GeoPackage 1.3 §2.1.3)
// ============================================================================

/// Decode an OGC GeoPackage StandardGeoPackageBinary blob (`GP` header + WKB) into [`GsGeometry`].
pub fn from_gpkg_binary(bytes: &[u8]) -> GsResult<GsGeometry> {
    from_gpkg_binary_with_limits(bytes, &GeometryLimits::default())
}

/// Decode an OGC GeoPackage binary blob enforcing [`GeometryLimits`].
pub fn from_gpkg_binary_with_limits(bytes: &[u8], limits: &GeometryLimits) -> GsResult<GsGeometry> {
    check_encoded_size(bytes.len(), limits)?;
    if bytes.len() < 8 {
        return Err(GsError::invalid_param(
            "gpkg",
            "GeoPackage binary geometry shorter than 8-byte header",
        ));
    }
    if bytes[0] != b'G' || bytes[1] != b'P' {
        return Err(GsError::invalid_param(
            "gpkg",
            "GeoPackage binary geometry missing 'GP' magic header",
        ));
    }
    let version = bytes[2];
    if version != 0 {
        return Err(GsError::UnsupportedFormat {
            format: format!("gpkg-v{version}"),
            message: format!("unsupported GeoPackage binary geometry version {version}"),
        });
    }
    let flags = bytes[3];
    let little_endian = (flags & 0x01) == 1;
    let envelope_indicator = (flags >> 1) & 0x07;
    let envelope_bytes: usize = match envelope_indicator {
        0 => 0,
        1 => 32,
        2 | 3 => 48,
        4 => 64,
        other => {
            return Err(GsError::invalid_param(
                "gpkg",
                format!("invalid GeoPackage envelope indicator {other}"),
            ));
        }
    };
    let srs_id = if little_endian {
        i32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]])
    } else {
        i32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]])
    };
    let wkb_offset = 8 + envelope_bytes;
    if bytes.len() <= wkb_offset {
        return Err(GsError::invalid_param(
            "gpkg",
            "GeoPackage binary geometry truncated before WKB payload",
        ));
    }
    let mut gs = from_wkb_with_limits(&bytes[wkb_offset..], limits)?;
    if gs.srid.is_none() && srs_id != 0 {
        gs.srid = Some(srs_id);
    }
    Ok(gs)
}

/// Encode a [`GsGeometry`] as an OGC GeoPackage StandardGeoPackageBinary blob (little-endian).
#[must_use]
pub fn to_gpkg_binary(gs: &GsGeometry, include_envelope: bool) -> Vec<u8> {
    let empty = gs.is_empty();
    let bbox = if include_envelope && !empty {
        geometry_bbox(&gs.geom)
    } else {
        None
    };
    let env_code: u8 = if bbox.is_some() { 1 } else { 0 };
    let empty_bit: u8 = if empty { 1 << 4 } else { 0 };
    let flags: u8 = 0x01 | (env_code << 1) | empty_bit; // little-endian
    let srs_id = gs.srid.unwrap_or(0);
    let wkb = to_wkb_gs(
        gs,
        WkbWriteOptions {
            byte_order: ByteOrder::LittleEndian,
            flavor: WkbFlavor::Iso,
        },
    );

    let mut out = Vec::with_capacity(8 + if bbox.is_some() { 32 } else { 0 } + wkb.len());
    out.push(b'G');
    out.push(b'P');
    out.push(0); // version 0
    out.push(flags);
    out.extend_from_slice(&srs_id.to_le_bytes());
    if let Some(b) = bbox {
        out.extend_from_slice(&b.min_x.to_le_bytes());
        out.extend_from_slice(&b.max_x.to_le_bytes());
        out.extend_from_slice(&b.min_y.to_le_bytes());
        out.extend_from_slice(&b.max_y.to_le_bytes());
    }
    out.extend_from_slice(&wkb);
    out
}

// ============================================================================
// WKB / EWKB Reader Implementation
// ============================================================================

struct WkbReader<'a> {
    data: &'a [u8],
    pos: usize,
    limits: &'a GeometryLimits,
    total_vertices: usize,
    total_rings: usize,
    total_parts: usize,
    srid: Option<i32>,
    has_z: bool,
    has_m: bool,
    z_values: Vec<f64>,
    m_values: Vec<f64>,
    linearize_opts: LinearizationOptions,
}

impl<'a> WkbReader<'a> {
    fn new(data: &'a [u8], limits: &'a GeometryLimits) -> Self {
        Self {
            data,
            pos: 0,
            limits,
            total_vertices: 0,
            total_rings: 0,
            total_parts: 0,
            srid: None,
            has_z: false,
            has_m: false,
            z_values: Vec::new(),
            m_values: Vec::new(),
            linearize_opts: LinearizationOptions::default(),
        }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_u8(&mut self) -> GsResult<u8> {
        if self.pos >= self.data.len() {
            return Err(GsError::invalid_param("wkb", "unexpected end of WKB input"));
        }
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }

    fn read_u32(&mut self, order: ByteOrder) -> GsResult<u32> {
        if self.remaining() < 4 {
            return Err(GsError::invalid_param(
                "wkb",
                "unexpected end of WKB input reading u32",
            ));
        }
        let arr: [u8; 4] = [
            self.data[self.pos],
            self.data[self.pos + 1],
            self.data[self.pos + 2],
            self.data[self.pos + 3],
        ];
        self.pos += 4;
        Ok(match order {
            ByteOrder::LittleEndian => u32::from_le_bytes(arr),
            ByteOrder::BigEndian => u32::from_be_bytes(arr),
        })
    }

    fn read_i32(&mut self, order: ByteOrder) -> GsResult<i32> {
        self.read_u32(order).map(|v| v as i32)
    }

    fn read_f64(&mut self, order: ByteOrder) -> GsResult<f64> {
        if self.remaining() < 8 {
            return Err(GsError::invalid_param(
                "wkb",
                "unexpected end of WKB input reading f64",
            ));
        }
        let arr: [u8; 8] = [
            self.data[self.pos],
            self.data[self.pos + 1],
            self.data[self.pos + 2],
            self.data[self.pos + 3],
            self.data[self.pos + 4],
            self.data[self.pos + 5],
            self.data[self.pos + 6],
            self.data[self.pos + 7],
        ];
        self.pos += 8;
        Ok(match order {
            ByteOrder::LittleEndian => f64::from_le_bytes(arr),
            ByteOrder::BigEndian => f64::from_be_bytes(arr),
        })
    }

    fn reserve_vertices(&mut self, count: usize, dim: CoordDimension) -> GsResult<()> {
        let bytes_needed = count
            .checked_mul(dim.coord_len())
            .and_then(|v| v.checked_mul(8))
            .ok_or_else(|| GsError::invalid_param("wkb", "WKB vertex count overflow"))?;
        if bytes_needed > self.remaining() {
            return Err(GsError::invalid_param(
                "wkb",
                format!(
                    "WKB claims {count} vertices ({bytes_needed} bytes), only {} bytes remain",
                    self.remaining()
                ),
            ));
        }
        let next_total = self.total_vertices.saturating_add(count);
        if next_total > self.limits.max_vertices {
            return Err(GsError::Validation {
                message: format!(
                    "WKB vertex count {next_total} exceeds limit {}",
                    self.limits.max_vertices
                ),
                locator: Some("wkb".to_owned()),
            });
        }
        self.total_vertices = next_total;
        Ok(())
    }

    fn reserve_rings(&mut self, count: usize) -> GsResult<()> {
        if count.saturating_mul(4) > self.remaining() {
            return Err(GsError::invalid_param(
                "wkb",
                format!("WKB claims {count} rings exceeding remaining buffer"),
            ));
        }
        let next = self.total_rings.saturating_add(count);
        if next > self.limits.max_rings {
            return Err(GsError::Validation {
                message: format!(
                    "WKB ring count {next} exceeds limit {}",
                    self.limits.max_rings
                ),
                locator: Some("wkb".to_owned()),
            });
        }
        self.total_rings = next;
        Ok(())
    }

    fn reserve_parts(&mut self, count: usize) -> GsResult<()> {
        // Every nested WKB geometry is at least 5 bytes (1 byte order + 4 type).
        if count.saturating_mul(5) > self.remaining() {
            return Err(GsError::invalid_param(
                "wkb",
                format!("WKB claims {count} child geometries exceeding remaining buffer"),
            ));
        }
        let next = self.total_parts.saturating_add(count);
        if next > self.limits.max_parts {
            return Err(GsError::Validation {
                message: format!(
                    "WKB part count {next} exceeds limit {}",
                    self.limits.max_parts
                ),
                locator: Some("wkb".to_owned()),
            });
        }
        self.total_parts = next;
        Ok(())
    }

    fn read_header(&mut self) -> GsResult<(ByteOrder, u32, CoordDimension, Option<i32>)> {
        let order = ByteOrder::from_byte(self.read_u8()?)?;
        let type_word = self.read_u32(order)?;

        let ewkb_z = (type_word & EWKB_Z_FLAG) != 0;
        let ewkb_m = (type_word & EWKB_M_FLAG) != 0;
        let ewkb_srid = (type_word & EWKB_SRID_FLAG) != 0;

        let raw_type = type_word & EWKB_TYPE_MASK;
        let iso_dim = raw_type / 1000;
        let base_type = raw_type % 1000;

        let (iso_z, iso_m) = match iso_dim {
            0 => (false, false),
            1 => (true, false),
            2 => (false, true),
            3 => (true, true),
            other => {
                return Err(GsError::invalid_param(
                    "wkb",
                    format!("unsupported ISO WKB dimension prefix {other}000"),
                ));
            }
        };

        let dim = CoordDimension::from_zm(ewkb_z || iso_z, ewkb_m || iso_m);
        let srid = if ewkb_srid {
            Some(self.read_i32(order)?)
        } else {
            None
        };

        Ok((order, base_type, dim, srid))
    }

    fn read_coord(
        &mut self,
        order: ByteOrder,
        dim: CoordDimension,
        record_zm: bool,
    ) -> GsResult<(Coord<f64>, Option<f64>, Option<f64>)> {
        let x = self.read_f64(order)?;
        let y = self.read_f64(order)?;
        let z = if dim.has_z() {
            Some(self.read_f64(order)?)
        } else {
            None
        };
        let m = if dim.has_m() {
            Some(self.read_f64(order)?)
        } else {
            None
        };
        if record_zm {
            if let Some(zv) = z {
                self.z_values.push(zv);
            }
            if let Some(mv) = m {
                self.m_values.push(mv);
            }
        }
        Ok((Coord { x, y }, z, m))
    }

    fn read_coord_seq(
        &mut self,
        order: ByteOrder,
        dim: CoordDimension,
        record_zm: bool,
    ) -> GsResult<Vec<Coord<f64>>> {
        let n = self.read_u32(order)? as usize;
        self.reserve_vertices(n, dim)?;
        let mut coords = Vec::with_capacity(n);
        for _ in 0..n {
            let (c, _, _) = self.read_coord(order, dim, record_zm)?;
            coords.push(c);
        }
        Ok(coords)
    }

    fn read_root(&mut self) -> GsResult<GsGeometry> {
        let geom = self.read_geometry(1, true)?;
        let dim = CoordDimension::from_zm(self.has_z, self.has_m);
        let vcount = crate::model::geometry_vertex_count(&geom);
        // If curved geometries were linearized, Z/M counts won't match linearized vertex count;
        // gracefully downgrade to 2D in that case.
        let (final_dim, z_vals, m_vals) = if (dim.has_z() && self.z_values.len() != vcount)
            || (dim.has_m() && self.m_values.len() != vcount)
        {
            (CoordDimension::Xy, Vec::new(), Vec::new())
        } else {
            (
                dim,
                if dim.has_z() {
                    std::mem::take(&mut self.z_values)
                } else {
                    Vec::new()
                },
                if dim.has_m() {
                    std::mem::take(&mut self.m_values)
                } else {
                    Vec::new()
                },
            )
        };
        GsGeometry::with_zm(geom, self.srid, final_dim, z_vals, m_vals)
    }

    fn read_geometry(&mut self, depth: usize, record_zm: bool) -> GsResult<GeoTypesGeometry<f64>> {
        if depth > self.limits.max_collection_depth {
            return Err(GsError::Validation {
                message: format!(
                    "WKB nesting depth {depth} exceeds limit {}",
                    self.limits.max_collection_depth
                ),
                locator: Some("wkb".to_owned()),
            });
        }

        let (order, base_type, dim, srid) = self.read_header()?;
        if self.srid.is_none() && srid.is_some() {
            self.srid = srid;
        }
        if record_zm && depth == 1 {
            self.has_z = dim.has_z();
            self.has_m = dim.has_m();
        }

        match base_type {
            1 => {
                // Point
                self.reserve_vertices(1, dim)?;
                let (c, z, m) = self.read_coord(order, dim, false)?;
                if c.x.is_nan() && c.y.is_nan() {
                    Ok(GeoTypesGeometry::Point(empty_point()))
                } else {
                    if record_zm {
                        if self.has_z {
                            self.z_values.push(z.unwrap_or(0.0));
                        }
                        if self.has_m {
                            self.m_values.push(m.unwrap_or(0.0));
                        }
                    }
                    Ok(GeoTypesGeometry::Point(Point(c)))
                }
            }
            2 => {
                // LineString
                let coords = self.read_coord_seq(order, dim, record_zm)?;
                Ok(GeoTypesGeometry::LineString(LineString::new(coords)))
            }
            3 => {
                // Polygon
                let poly = self.read_polygon_body(order, dim, record_zm)?;
                Ok(GeoTypesGeometry::Polygon(poly))
            }
            4 => {
                // MultiPoint
                let n = self.read_u32(order)? as usize;
                self.reserve_parts(n)?;
                let mut pts = Vec::with_capacity(n);
                for _ in 0..n {
                    match self.read_geometry(depth + 1, record_zm)? {
                        GeoTypesGeometry::Point(p) => pts.push(p),
                        other => {
                            return Err(GsError::invalid_param(
                                "wkb",
                                format!("expected Point in MultiPoint, got {other:?}"),
                            ));
                        }
                    }
                }
                Ok(GeoTypesGeometry::MultiPoint(MultiPoint(pts)))
            }
            5 => {
                // MultiLineString
                let n = self.read_u32(order)? as usize;
                self.reserve_parts(n)?;
                let mut lines = Vec::with_capacity(n);
                for _ in 0..n {
                    match self.read_geometry(depth + 1, record_zm)? {
                        GeoTypesGeometry::LineString(ls) => lines.push(ls),
                        other => {
                            return Err(GsError::invalid_param(
                                "wkb",
                                format!("expected LineString in MultiLineString, got {other:?}"),
                            ));
                        }
                    }
                }
                Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
            }
            6 => {
                // MultiPolygon
                let n = self.read_u32(order)? as usize;
                self.reserve_parts(n)?;
                let mut polys = Vec::with_capacity(n);
                for _ in 0..n {
                    match self.read_geometry(depth + 1, record_zm)? {
                        GeoTypesGeometry::Polygon(p) => polys.push(p),
                        other => {
                            return Err(GsError::invalid_param(
                                "wkb",
                                format!("expected Polygon in MultiPolygon, got {other:?}"),
                            ));
                        }
                    }
                }
                Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
            }
            7 => {
                // GeometryCollection
                let n = self.read_u32(order)? as usize;
                self.reserve_parts(n)?;
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push(self.read_geometry(depth + 1, record_zm)?);
                }
                Ok(GeoTypesGeometry::GeometryCollection(GeometryCollection(
                    items,
                )))
            }
            8 => {
                // ISO CircularString -> linearize into LineString
                let coords = self.read_coord_seq(order, dim, false)?;
                let cs = CircularString::new(coords)?;
                let ls = linearize_circular_string(&cs, self.linearize_opts)?;
                Ok(GeoTypesGeometry::LineString(ls))
            }
            9 => {
                // ISO CompoundCurve -> linearize into LineString
                let cc = self.read_compound_curve_body(order, depth)?;
                let ls = linearize_compound_curve(&cc, self.linearize_opts)?;
                Ok(GeoTypesGeometry::LineString(ls))
            }
            10 => {
                // ISO CurvePolygon -> linearize into Polygon
                let cp = self.read_curve_polygon_body(order, depth)?;
                let poly = linearize_curve_polygon(&cp, self.linearize_opts)?;
                Ok(GeoTypesGeometry::Polygon(poly))
            }
            11 => {
                // ISO MultiCurve -> linearize into MultiLineString
                let n = self.read_u32(order)? as usize;
                self.reserve_parts(n)?;
                let mut lines = Vec::with_capacity(n);
                for _ in 0..n {
                    match self.read_geometry(depth + 1, false)? {
                        GeoTypesGeometry::LineString(ls) => lines.push(ls),
                        other => {
                            return Err(GsError::invalid_param(
                                "wkb",
                                format!("expected curve in MultiCurve, got {other:?}"),
                            ));
                        }
                    }
                }
                Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
            }
            12 => {
                // ISO MultiSurface -> linearize into MultiPolygon
                let n = self.read_u32(order)? as usize;
                self.reserve_parts(n)?;
                let mut polys = Vec::with_capacity(n);
                for _ in 0..n {
                    match self.read_geometry(depth + 1, false)? {
                        GeoTypesGeometry::Polygon(p) => polys.push(p),
                        other => {
                            return Err(GsError::invalid_param(
                                "wkb",
                                format!("expected surface in MultiSurface, got {other:?}"),
                            ));
                        }
                    }
                }
                Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
            }
            other => Err(GsError::UnsupportedFormat {
                format: format!("wkb-type-{other}"),
                message: format!("unsupported WKB geometry type code {other}"),
            }),
        }
    }

    fn read_polygon_body(
        &mut self,
        order: ByteOrder,
        dim: CoordDimension,
        record_zm: bool,
    ) -> GsResult<Polygon<f64>> {
        let nrings = self.read_u32(order)? as usize;
        self.reserve_rings(nrings)?;
        if nrings == 0 {
            return Ok(Polygon::new(LineString::new(Vec::new()), Vec::new()));
        }
        let ext = LineString::new(self.read_coord_seq(order, dim, record_zm)?);
        let mut interiors = Vec::with_capacity(nrings - 1);
        for _ in 1..nrings {
            interiors.push(LineString::new(self.read_coord_seq(order, dim, record_zm)?));
        }
        Ok(Polygon::new(ext, interiors))
    }

    fn read_compound_curve_body(
        &mut self,
        order: ByteOrder,
        depth: usize,
    ) -> GsResult<CompoundCurve> {
        let n = self.read_u32(order)? as usize;
        self.reserve_parts(n)?;
        let mut components = Vec::with_capacity(n);
        for _ in 0..n {
            if depth + 1 > self.limits.max_collection_depth {
                return Err(GsError::Validation {
                    message: "WKB nesting depth exceeded in CompoundCurve".to_owned(),
                    locator: Some("wkb".to_owned()),
                });
            }
            let (child_order, child_type, child_dim, _) = self.read_header()?;
            let coords = self.read_coord_seq(child_order, child_dim, false)?;
            match child_type {
                2 => components.push(CurveComponent::Linear(LineString::new(coords))),
                8 => components.push(CurveComponent::Circular(CircularString::new(coords)?)),
                other => {
                    return Err(GsError::invalid_param(
                        "wkb",
                        format!("invalid component type {other} in CompoundCurve"),
                    ));
                }
            }
        }
        Ok(CompoundCurve { components })
    }

    fn read_curve_polygon_body(
        &mut self,
        order: ByteOrder,
        depth: usize,
    ) -> GsResult<CurvePolygon> {
        let nrings = self.read_u32(order)? as usize;
        self.reserve_rings(nrings)?;
        if nrings == 0 {
            return Ok(CurvePolygon {
                exterior: CompoundCurve {
                    components: Vec::new(),
                },
                interiors: Vec::new(),
            });
        }
        let mut rings = Vec::with_capacity(nrings);
        for _ in 0..nrings {
            let (child_order, child_type, child_dim, _) = self.read_header()?;
            let cc = match child_type {
                2 => CompoundCurve {
                    components: vec![CurveComponent::Linear(LineString::new(
                        self.read_coord_seq(child_order, child_dim, false)?,
                    ))],
                },
                8 => CompoundCurve {
                    components: vec![CurveComponent::Circular(CircularString::new(
                        self.read_coord_seq(child_order, child_dim, false)?,
                    )?)],
                },
                9 => self.read_compound_curve_body(child_order, depth + 1)?,
                other => {
                    return Err(GsError::invalid_param(
                        "wkb",
                        format!("invalid ring type {other} in CurvePolygon"),
                    ));
                }
            };
            rings.push(cc);
        }
        let exterior = rings.remove(0);
        Ok(CurvePolygon {
            exterior,
            interiors: rings,
        })
    }
}

// ============================================================================
// WKB / EWKB Writer Implementation
// ============================================================================

fn put_u32(buf: &mut BytesMut, order: ByteOrder, v: u32) {
    match order {
        ByteOrder::LittleEndian => buf.put_u32_le(v),
        ByteOrder::BigEndian => buf.put_u32(v),
    }
}

fn put_i32(buf: &mut BytesMut, order: ByteOrder, v: i32) {
    match order {
        ByteOrder::LittleEndian => buf.put_i32_le(v),
        ByteOrder::BigEndian => buf.put_i32(v),
    }
}

fn put_f64(buf: &mut BytesMut, order: ByteOrder, v: f64) {
    match order {
        ByteOrder::LittleEndian => buf.put_f64_le(v),
        ByteOrder::BigEndian => buf.put_f64(v),
    }
}

fn write_wkb_header(
    buf: &mut BytesMut,
    base_type: u32,
    dim: CoordDimension,
    srid: Option<i32>,
    options: WkbWriteOptions,
) {
    buf.put_u8(options.byte_order as u8);
    let mut code = base_type;
    match options.flavor {
        WkbFlavor::Iso => {
            code += dim.iso_wkb_offset();
        }
        WkbFlavor::Ewkb => {
            if dim.has_z() {
                code |= EWKB_Z_FLAG;
            }
            if dim.has_m() {
                code |= EWKB_M_FLAG;
            }
            if srid.is_some() {
                code |= EWKB_SRID_FLAG;
            }
        }
    }
    put_u32(buf, options.byte_order, code);
    if options.flavor == WkbFlavor::Ewkb {
        if let Some(s) = srid {
            put_i32(buf, options.byte_order, s);
        }
    }
}

fn write_wkb_coord(
    buf: &mut BytesMut,
    c: Coord<f64>,
    dim: CoordDimension,
    z_values: &[f64],
    m_values: &[f64],
    zm_cursor: &mut usize,
    order: ByteOrder,
) {
    put_f64(buf, order, c.x);
    put_f64(buf, order, c.y);
    if dim.has_z() {
        put_f64(buf, order, z_values.get(*zm_cursor).copied().unwrap_or(0.0));
    }
    if dim.has_m() {
        put_f64(buf, order, m_values.get(*zm_cursor).copied().unwrap_or(0.0));
    }
    *zm_cursor += 1;
}

#[allow(clippy::too_many_arguments)]
fn write_wkb_geometry(
    geom: &GeoTypesGeometry<f64>,
    dim: CoordDimension,
    z_values: &[f64],
    m_values: &[f64],
    zm_cursor: &mut usize,
    srid: Option<i32>,
    options: WkbWriteOptions,
    buf: &mut BytesMut,
) {
    let order = options.byte_order;
    match geom {
        GeoTypesGeometry::Point(p) => {
            write_wkb_header(buf, 1, dim, srid, options);
            if is_empty_point(p) {
                put_f64(buf, order, f64::NAN);
                put_f64(buf, order, f64::NAN);
                if dim.has_z() {
                    put_f64(buf, order, f64::NAN);
                }
                if dim.has_m() {
                    put_f64(buf, order, f64::NAN);
                }
            } else {
                write_wkb_coord(buf, p.0, dim, z_values, m_values, zm_cursor, order);
            }
        }
        GeoTypesGeometry::Line(l) => {
            write_wkb_header(buf, 2, dim, srid, options);
            put_u32(buf, order, 2);
            write_wkb_coord(buf, l.start, dim, z_values, m_values, zm_cursor, order);
            write_wkb_coord(buf, l.end, dim, z_values, m_values, zm_cursor, order);
        }
        GeoTypesGeometry::LineString(ls) => {
            write_wkb_header(buf, 2, dim, srid, options);
            put_u32(buf, order, ls.0.len() as u32);
            for &c in &ls.0 {
                write_wkb_coord(buf, c, dim, z_values, m_values, zm_cursor, order);
            }
        }
        GeoTypesGeometry::Polygon(poly) => {
            write_wkb_header(buf, 3, dim, srid, options);
            if poly.exterior().0.is_empty() {
                put_u32(buf, order, 0);
            } else {
                put_u32(buf, order, (1 + poly.interiors().len()) as u32);
                put_u32(buf, order, poly.exterior().0.len() as u32);
                for &c in &poly.exterior().0 {
                    write_wkb_coord(buf, c, dim, z_values, m_values, zm_cursor, order);
                }
                for ring in poly.interiors() {
                    put_u32(buf, order, ring.0.len() as u32);
                    for &c in &ring.0 {
                        write_wkb_coord(buf, c, dim, z_values, m_values, zm_cursor, order);
                    }
                }
            }
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            write_wkb_header(buf, 4, dim, srid, options);
            put_u32(buf, order, mp.0.len() as u32);
            for p in &mp.0 {
                write_wkb_geometry(
                    &GeoTypesGeometry::Point(*p),
                    dim,
                    z_values,
                    m_values,
                    zm_cursor,
                    None,
                    options,
                    buf,
                );
            }
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            write_wkb_header(buf, 5, dim, srid, options);
            put_u32(buf, order, mls.0.len() as u32);
            for ls in &mls.0 {
                write_wkb_geometry(
                    &GeoTypesGeometry::LineString(ls.clone()),
                    dim,
                    z_values,
                    m_values,
                    zm_cursor,
                    None,
                    options,
                    buf,
                );
            }
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            write_wkb_header(buf, 6, dim, srid, options);
            put_u32(buf, order, mp.0.len() as u32);
            for p in &mp.0 {
                write_wkb_geometry(
                    &GeoTypesGeometry::Polygon(p.clone()),
                    dim,
                    z_values,
                    m_values,
                    zm_cursor,
                    None,
                    options,
                    buf,
                );
            }
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            write_wkb_header(buf, 7, dim, srid, options);
            put_u32(buf, order, gc.0.len() as u32);
            for item in &gc.0 {
                write_wkb_geometry(item, dim, z_values, m_values, zm_cursor, None, options, buf);
            }
        }
        GeoTypesGeometry::Rect(r) => {
            write_wkb_geometry(
                &GeoTypesGeometry::Polygon(r.to_polygon()),
                dim,
                z_values,
                m_values,
                zm_cursor,
                srid,
                options,
                buf,
            );
        }
        GeoTypesGeometry::Triangle(t) => {
            write_wkb_geometry(
                &GeoTypesGeometry::Polygon(t.to_polygon()),
                dim,
                z_values,
                m_values,
                zm_cursor,
                srid,
                options,
                buf,
            );
        }
    }
}

// ============================================================================
// TWKB (Tiny Well-Known Binary) Codec (`GEO-02`)
// ============================================================================

/// Decode a TWKB v1 byte buffer into a 2D [`geo_types::Geometry<f64>`].
pub fn from_twkb(bytes: &[u8]) -> GsResult<GeoTypesGeometry<f64>> {
    from_twkb_gs(bytes).map(|g| g.geom)
}

/// Decode a TWKB v1 byte buffer into a [`GsGeometry`] preserving Z/M ordinates.
pub fn from_twkb_gs(bytes: &[u8]) -> GsResult<GsGeometry> {
    from_twkb_with_limits(bytes, &GeometryLimits::default())
}

/// Decode a TWKB v1 byte buffer enforcing [`GeometryLimits`].
pub fn from_twkb_with_limits(bytes: &[u8], limits: &GeometryLimits) -> GsResult<GsGeometry> {
    check_encoded_size(bytes.len(), limits)?;
    let mut r = TwkbReader::new(bytes, limits);
    r.read_root()
}

/// Encode a 2D [`geo_types::Geometry<f64>`] into TWKB v1 with default precision (`6` decimal digits).
pub fn to_twkb(geom: &GeoTypesGeometry<f64>) -> GsResult<Vec<u8>> {
    to_twkb_gs(
        &GsGeometry::from_2d(geom.clone()),
        TwkbWriteOptions::default(),
    )
}

/// Encode a [`GsGeometry`] into TWKB v1 with configurable precision and headers.
pub fn to_twkb_gs(gs: &GsGeometry, options: TwkbWriteOptions) -> GsResult<Vec<u8>> {
    if !(-7..=7).contains(&options.xy_precision) {
        return Err(GsError::invalid_param(
            "xy_precision",
            "TWKB xy_precision must be in range -7..=7",
        ));
    }
    if options.z_precision > 7 || options.m_precision > 7 {
        return Err(GsError::invalid_param(
            "precision",
            "TWKB z_precision and m_precision must be in range 0..=7",
        ));
    }
    let norm = gs.normalize_ogc();
    let mut zm_cursor = 0usize;
    let mut out = Vec::with_capacity(64);
    write_twkb_geometry(
        &norm.geom,
        norm.dimension,
        &norm.z_values,
        &norm.m_values,
        &mut zm_cursor,
        options,
        &mut out,
    )?;
    Ok(out)
}

#[inline]
fn zigzag_encode(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

#[inline]
fn zigzag_decode(v: u64) -> i64 {
    ((v >> 1) as i64) ^ (-((v & 1) as i64))
}

#[inline]
fn zigzag_encode_i8(v: i8) -> u8 {
    ((v << 1) ^ (v >> 7)) as u8
}

#[inline]
fn zigzag_decode_nibble(nibble: u8) -> i8 {
    let u = nibble & 0x0F;
    ((u >> 1) as i8) ^ (-((u & 1) as i8))
}

fn write_uvarint(buf: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        buf.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn write_svarint(buf: &mut Vec<u8>, val: i64) {
    write_uvarint(buf, zigzag_encode(val));
}

fn twkb_scale(precision: i8) -> f64 {
    10f64.powi(i32::from(precision))
}

fn quantize_coord(val: f64, scale: f64) -> GsResult<i64> {
    if !val.is_finite() {
        return Err(GsError::Validation {
            message: format!("cannot encode non-finite coordinate {val} into TWKB"),
            locator: Some("twkb".to_owned()),
        });
    }
    let scaled = (val * scale).round();
    if scaled < (i64::MIN / 2) as f64 || scaled > (i64::MAX / 2) as f64 {
        return Err(GsError::Validation {
            message: format!("coordinate {val} overflows TWKB integer range at scale {scale}"),
            locator: Some("twkb".to_owned()),
        });
    }
    Ok(scaled as i64)
}

#[allow(clippy::too_many_arguments)]
fn write_twkb_geometry(
    geom: &GeoTypesGeometry<f64>,
    dim: CoordDimension,
    z_values: &[f64],
    m_values: &[f64],
    zm_cursor: &mut usize,
    options: TwkbWriteOptions,
    out: &mut Vec<u8>,
) -> GsResult<()> {
    let type_code: u8 = match geom {
        GeoTypesGeometry::Point(_) => 1,
        GeoTypesGeometry::LineString(_) | GeoTypesGeometry::Line(_) => 2,
        GeoTypesGeometry::Polygon(_)
        | GeoTypesGeometry::Rect(_)
        | GeoTypesGeometry::Triangle(_) => 3,
        GeoTypesGeometry::MultiPoint(_) => 4,
        GeoTypesGeometry::MultiLineString(_) => 5,
        GeoTypesGeometry::MultiPolygon(_) => 6,
        GeoTypesGeometry::GeometryCollection(_) => 7,
    };

    let empty = is_geometry_empty(geom);
    let prec_nibble = zigzag_encode_i8(options.xy_precision) & 0x0F;
    out.push((prec_nibble << 4) | (type_code & 0x0F));

    let has_ext_dims = dim != CoordDimension::Xy;
    let has_bbox = options.include_bbox && !empty;
    let mut meta: u8 = 0;
    if has_bbox {
        meta |= 0x01;
    }
    if options.include_size {
        meta |= 0x02;
    }
    if has_ext_dims {
        meta |= 0x08;
    }
    if empty {
        meta |= 0x10;
    }
    out.push(meta);

    if has_ext_dims {
        let mut ext: u8 = 0;
        if dim.has_z() {
            ext |= 0x01 | ((options.z_precision & 0x07) << 2);
        }
        if dim.has_m() {
            ext |= 0x02 | ((options.m_precision & 0x07) << 5);
        }
        out.push(ext);
    }

    if empty {
        if options.include_size {
            write_uvarint(out, 0);
        }
        return Ok(());
    }

    let xy_scale = twkb_scale(options.xy_precision);
    let z_scale = twkb_scale(options.z_precision as i8);
    let m_scale = twkb_scale(options.m_precision as i8);

    let mut body = Vec::with_capacity(64);
    let mut ref_pt = [0i64; 4];
    let mut bbox_min = [i64::MAX; 4];
    let mut bbox_max = [i64::MIN; 4];

    let mut write_pt = |c: Coord<f64>,
                        z_vals: &[f64],
                        m_vals: &[f64],
                        cursor: &mut usize,
                        dst: &mut Vec<u8>,
                        prev: &mut [i64; 4]|
     -> GsResult<()> {
        let qx = quantize_coord(c.x, xy_scale)?;
        let qy = quantize_coord(c.y, xy_scale)?;
        write_svarint(dst, qx - prev[0]);
        write_svarint(dst, qy - prev[1]);
        prev[0] = qx;
        prev[1] = qy;
        bbox_min[0] = bbox_min[0].min(qx);
        bbox_max[0] = bbox_max[0].max(qx);
        bbox_min[1] = bbox_min[1].min(qy);
        bbox_max[1] = bbox_max[1].max(qy);
        if dim.has_z() {
            let qz = quantize_coord(z_vals.get(*cursor).copied().unwrap_or(0.0), z_scale)?;
            write_svarint(dst, qz - prev[2]);
            prev[2] = qz;
            bbox_min[2] = bbox_min[2].min(qz);
            bbox_max[2] = bbox_max[2].max(qz);
        }
        if dim.has_m() {
            let qm = quantize_coord(m_vals.get(*cursor).copied().unwrap_or(0.0), m_scale)?;
            write_svarint(dst, qm - prev[3]);
            prev[3] = qm;
            bbox_min[3] = bbox_min[3].min(qm);
            bbox_max[3] = bbox_max[3].max(qm);
        }
        *cursor += 1;
        Ok(())
    };

    let mut body_geom = Vec::with_capacity(64);
    match geom {
        GeoTypesGeometry::Point(p) => {
            write_pt(
                p.0,
                z_values,
                m_values,
                zm_cursor,
                &mut body_geom,
                &mut ref_pt,
            )?;
        }
        GeoTypesGeometry::LineString(ls) => {
            write_uvarint(&mut body_geom, ls.0.len() as u64);
            for &c in &ls.0 {
                write_pt(
                    c,
                    z_values,
                    m_values,
                    zm_cursor,
                    &mut body_geom,
                    &mut ref_pt,
                )?;
            }
        }
        GeoTypesGeometry::Polygon(poly) => {
            write_uvarint(&mut body_geom, (1 + poly.interiors().len()) as u64);
            write_uvarint(&mut body_geom, poly.exterior().0.len() as u64);
            for &c in &poly.exterior().0 {
                write_pt(
                    c,
                    z_values,
                    m_values,
                    zm_cursor,
                    &mut body_geom,
                    &mut ref_pt,
                )?;
            }
            for ring in poly.interiors() {
                write_uvarint(&mut body_geom, ring.0.len() as u64);
                for &c in &ring.0 {
                    write_pt(
                        c,
                        z_values,
                        m_values,
                        zm_cursor,
                        &mut body_geom,
                        &mut ref_pt,
                    )?;
                }
            }
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            write_uvarint(&mut body_geom, mp.0.len() as u64);
            for p in &mp.0 {
                write_pt(
                    p.0,
                    z_values,
                    m_values,
                    zm_cursor,
                    &mut body_geom,
                    &mut ref_pt,
                )?;
            }
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            write_uvarint(&mut body_geom, mls.0.len() as u64);
            for ls in &mls.0 {
                write_uvarint(&mut body_geom, ls.0.len() as u64);
                for &c in &ls.0 {
                    write_pt(
                        c,
                        z_values,
                        m_values,
                        zm_cursor,
                        &mut body_geom,
                        &mut ref_pt,
                    )?;
                }
            }
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            write_uvarint(&mut body_geom, mp.0.len() as u64);
            for poly in &mp.0 {
                if poly.exterior().0.is_empty() {
                    write_uvarint(&mut body_geom, 0);
                } else {
                    write_uvarint(&mut body_geom, (1 + poly.interiors().len()) as u64);
                    write_uvarint(&mut body_geom, poly.exterior().0.len() as u64);
                    for &c in &poly.exterior().0 {
                        write_pt(
                            c,
                            z_values,
                            m_values,
                            zm_cursor,
                            &mut body_geom,
                            &mut ref_pt,
                        )?;
                    }
                    for ring in poly.interiors() {
                        write_uvarint(&mut body_geom, ring.0.len() as u64);
                        for &c in &ring.0 {
                            write_pt(
                                c,
                                z_values,
                                m_values,
                                zm_cursor,
                                &mut body_geom,
                                &mut ref_pt,
                            )?;
                        }
                    }
                }
            }
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            write_uvarint(&mut body_geom, gc.0.len() as u64);
            let child_opts = TwkbWriteOptions {
                include_bbox: false,
                include_size: false,
                ..options
            };
            for item in &gc.0 {
                write_twkb_geometry(
                    item,
                    dim,
                    z_values,
                    m_values,
                    zm_cursor,
                    child_opts,
                    &mut body_geom,
                )?;
            }
            if has_bbox {
                // Recompute bbox from normalized geom for collection.
                if let Some(b) = geometry_bbox(geom) {
                    bbox_min[0] = quantize_coord(b.min_x, xy_scale)?;
                    bbox_max[0] = quantize_coord(b.max_x, xy_scale)?;
                    bbox_min[1] = quantize_coord(b.min_y, xy_scale)?;
                    bbox_max[1] = quantize_coord(b.max_y, xy_scale)?;
                }
            }
        }
        GeoTypesGeometry::Line(_) | GeoTypesGeometry::Rect(_) | GeoTypesGeometry::Triangle(_) => {
            unreachable!("normalized before TWKB encoding")
        }
    }

    if has_bbox {
        write_svarint(&mut body, bbox_min[0]);
        write_svarint(&mut body, bbox_max[0] - bbox_min[0]);
        write_svarint(&mut body, bbox_min[1]);
        write_svarint(&mut body, bbox_max[1] - bbox_min[1]);
        if dim.has_z() {
            let zmin = if bbox_min[2] == i64::MAX {
                0
            } else {
                bbox_min[2]
            };
            let zmax = if bbox_max[2] == i64::MIN {
                0
            } else {
                bbox_max[2]
            };
            write_svarint(&mut body, zmin);
            write_svarint(&mut body, zmax - zmin);
        }
        if dim.has_m() {
            let mmin = if bbox_min[3] == i64::MAX {
                0
            } else {
                bbox_min[3]
            };
            let mmax = if bbox_max[3] == i64::MIN {
                0
            } else {
                bbox_max[3]
            };
            write_svarint(&mut body, mmin);
            write_svarint(&mut body, mmax - mmin);
        }
    }
    body.extend_from_slice(&body_geom);

    if options.include_size {
        write_uvarint(out, body.len() as u64);
    }
    out.extend_from_slice(&body);
    Ok(())
}

struct TwkbReader<'a> {
    data: &'a [u8],
    pos: usize,
    limits: &'a GeometryLimits,
    total_vertices: usize,
    total_rings: usize,
    total_parts: usize,
    has_z: bool,
    has_m: bool,
    z_values: Vec<f64>,
    m_values: Vec<f64>,
}

impl<'a> TwkbReader<'a> {
    fn new(data: &'a [u8], limits: &'a GeometryLimits) -> Self {
        Self {
            data,
            pos: 0,
            limits,
            total_vertices: 0,
            total_rings: 0,
            total_parts: 0,
            has_z: false,
            has_m: false,
            z_values: Vec::new(),
            m_values: Vec::new(),
        }
    }

    fn read_u8(&mut self) -> GsResult<u8> {
        if self.pos >= self.data.len() {
            return Err(GsError::invalid_param(
                "twkb",
                "unexpected end of TWKB input",
            ));
        }
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }

    fn read_uvarint(&mut self) -> GsResult<u64> {
        let mut result: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            let b = self.read_u8()?;
            if shift >= 64 {
                return Err(GsError::invalid_param("twkb", "TWKB varint overflow"));
            }
            result |= u64::from(b & 0x7F) << shift;
            if (b & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
    }

    fn read_svarint(&mut self) -> GsResult<i64> {
        self.read_uvarint().map(zigzag_decode)
    }

    fn read_root(&mut self) -> GsResult<GsGeometry> {
        let geom = self.read_geometry(1)?;
        let dim = CoordDimension::from_zm(self.has_z, self.has_m);
        let z_vals = if dim.has_z() {
            std::mem::take(&mut self.z_values)
        } else {
            Vec::new()
        };
        let m_vals = if dim.has_m() {
            std::mem::take(&mut self.m_values)
        } else {
            Vec::new()
        };
        GsGeometry::with_zm(geom, None, dim, z_vals, m_vals)
    }

    fn read_point(
        &mut self,
        prev: &mut [i64; 4],
        xy_scale: f64,
        z_scale: f64,
        m_scale: f64,
        dim: CoordDimension,
    ) -> GsResult<Coord<f64>> {
        self.total_vertices += 1;
        if self.total_vertices > self.limits.max_vertices {
            return Err(GsError::Validation {
                message: format!(
                    "TWKB vertex count {} exceeds limit {}",
                    self.total_vertices, self.limits.max_vertices
                ),
                locator: Some("twkb".to_owned()),
            });
        }
        prev[0] = prev[0]
            .checked_add(self.read_svarint()?)
            .ok_or_else(|| GsError::invalid_param("twkb", "TWKB X delta overflow"))?;
        prev[1] = prev[1]
            .checked_add(self.read_svarint()?)
            .ok_or_else(|| GsError::invalid_param("twkb", "TWKB Y delta overflow"))?;
        if dim.has_z() {
            prev[2] = prev[2]
                .checked_add(self.read_svarint()?)
                .ok_or_else(|| GsError::invalid_param("twkb", "TWKB Z delta overflow"))?;
            if self.has_z {
                self.z_values.push(prev[2] as f64 / z_scale);
            }
        } else if self.has_z {
            self.z_values.push(0.0);
        }
        if dim.has_m() {
            prev[3] = prev[3]
                .checked_add(self.read_svarint()?)
                .ok_or_else(|| GsError::invalid_param("twkb", "TWKB M delta overflow"))?;
            if self.has_m {
                self.m_values.push(prev[3] as f64 / m_scale);
            }
        } else if self.has_m {
            self.m_values.push(0.0);
        }
        Ok(Coord {
            x: prev[0] as f64 / xy_scale,
            y: prev[1] as f64 / xy_scale,
        })
    }

    fn read_coord_seq(
        &mut self,
        prev: &mut [i64; 4],
        xy_scale: f64,
        z_scale: f64,
        m_scale: f64,
        dim: CoordDimension,
    ) -> GsResult<Vec<Coord<f64>>> {
        let n = self.read_uvarint()? as usize;
        if n > self.limits.max_vertices {
            return Err(GsError::Validation {
                message: format!("TWKB point sequence {n} exceeds vertex limit"),
                locator: Some("twkb".to_owned()),
            });
        }
        let mut coords = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            coords.push(self.read_point(prev, xy_scale, z_scale, m_scale, dim)?);
        }
        Ok(coords)
    }

    fn read_geometry(&mut self, depth: usize) -> GsResult<GeoTypesGeometry<f64>> {
        if depth > self.limits.max_collection_depth {
            return Err(GsError::Validation {
                message: format!(
                    "TWKB nesting depth {depth} exceeds limit {}",
                    self.limits.max_collection_depth
                ),
                locator: Some("twkb".to_owned()),
            });
        }

        let type_and_prec = self.read_u8()?;
        let geom_type = type_and_prec & 0x0F;
        let xy_prec = zigzag_decode_nibble(type_and_prec >> 4);
        let xy_scale = twkb_scale(xy_prec);

        let meta = self.read_u8()?;
        let has_bbox = (meta & 0x01) != 0;
        let has_size = (meta & 0x02) != 0;
        let has_idlist = (meta & 0x04) != 0;
        let has_ext_dims = (meta & 0x08) != 0;
        let is_empty = (meta & 0x10) != 0;

        let (has_z, has_m, z_scale, m_scale) = if has_ext_dims {
            let ext = self.read_u8()?;
            let z = (ext & 0x01) != 0;
            let m = (ext & 0x02) != 0;
            let z_prec = ((ext >> 2) & 0x07) as i8;
            let m_prec = ((ext >> 5) & 0x07) as i8;
            (z, m, twkb_scale(z_prec), twkb_scale(m_prec))
        } else {
            (false, false, 1.0, 1.0)
        };

        let dim = CoordDimension::from_zm(has_z, has_m);
        if depth == 1 {
            self.has_z = has_z;
            self.has_m = has_m;
        }

        if has_size {
            let _size = self.read_uvarint()?;
        }

        if is_empty {
            return Ok(match geom_type {
                1 => GeoTypesGeometry::Point(empty_point()),
                2 => GeoTypesGeometry::LineString(LineString::new(Vec::new())),
                3 => {
                    GeoTypesGeometry::Polygon(Polygon::new(LineString::new(Vec::new()), Vec::new()))
                }
                4 => GeoTypesGeometry::MultiPoint(MultiPoint(Vec::new())),
                5 => GeoTypesGeometry::MultiLineString(MultiLineString(Vec::new())),
                6 => GeoTypesGeometry::MultiPolygon(MultiPolygon(Vec::new())),
                7 => GeoTypesGeometry::GeometryCollection(GeometryCollection(Vec::new())),
                other => {
                    return Err(GsError::invalid_param(
                        "twkb",
                        format!("unknown TWKB geometry type {other}"),
                    ));
                }
            });
        }

        if has_bbox {
            // Skip bbox min/delta pairs for each active dimension.
            for _ in 0..dim.coord_len() {
                let _min = self.read_svarint()?;
                let _delta = self.read_svarint()?;
            }
        }

        let mut prev = [0i64; 4];
        match geom_type {
            1 => {
                let c = self.read_point(&mut prev, xy_scale, z_scale, m_scale, dim)?;
                Ok(GeoTypesGeometry::Point(Point(c)))
            }
            2 => {
                let coords = self.read_coord_seq(&mut prev, xy_scale, z_scale, m_scale, dim)?;
                Ok(GeoTypesGeometry::LineString(LineString::new(coords)))
            }
            3 => {
                let nrings = self.read_uvarint()? as usize;
                self.total_rings = self.total_rings.saturating_add(nrings);
                if self.total_rings > self.limits.max_rings {
                    return Err(GsError::Validation {
                        message: "TWKB ring limit exceeded".to_owned(),
                        locator: Some("twkb".to_owned()),
                    });
                }
                if nrings == 0 {
                    return Ok(GeoTypesGeometry::Polygon(Polygon::new(
                        LineString::new(Vec::new()),
                        Vec::new(),
                    )));
                }
                let ext = LineString::new(
                    self.read_coord_seq(&mut prev, xy_scale, z_scale, m_scale, dim)?,
                );
                let mut interiors = Vec::with_capacity(nrings.saturating_sub(1).min(256));
                for _ in 1..nrings {
                    interiors.push(LineString::new(
                        self.read_coord_seq(&mut prev, xy_scale, z_scale, m_scale, dim)?,
                    ));
                }
                Ok(GeoTypesGeometry::Polygon(Polygon::new(ext, interiors)))
            }
            4 => {
                let n = self.read_uvarint()? as usize;
                self.check_parts(n)?;
                if has_idlist {
                    for _ in 0..n {
                        let _ = self.read_svarint()?;
                    }
                }
                let mut pts = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    pts.push(Point(
                        self.read_point(&mut prev, xy_scale, z_scale, m_scale, dim)?,
                    ));
                }
                Ok(GeoTypesGeometry::MultiPoint(MultiPoint(pts)))
            }
            5 => {
                let n = self.read_uvarint()? as usize;
                self.check_parts(n)?;
                if has_idlist {
                    for _ in 0..n {
                        let _ = self.read_svarint()?;
                    }
                }
                let mut lines = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    lines.push(LineString::new(
                        self.read_coord_seq(&mut prev, xy_scale, z_scale, m_scale, dim)?,
                    ));
                }
                Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
            }
            6 => {
                let n = self.read_uvarint()? as usize;
                self.check_parts(n)?;
                if has_idlist {
                    for _ in 0..n {
                        let _ = self.read_svarint()?;
                    }
                }
                let mut polys = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    let nrings = self.read_uvarint()? as usize;
                    self.total_rings = self.total_rings.saturating_add(nrings);
                    if self.total_rings > self.limits.max_rings {
                        return Err(GsError::Validation {
                            message: "TWKB ring limit exceeded".to_owned(),
                            locator: Some("twkb".to_owned()),
                        });
                    }
                    if nrings == 0 {
                        polys.push(Polygon::new(LineString::new(Vec::new()), Vec::new()));
                    } else {
                        let ext = LineString::new(
                            self.read_coord_seq(&mut prev, xy_scale, z_scale, m_scale, dim)?,
                        );
                        let mut interiors = Vec::with_capacity(nrings.saturating_sub(1).min(256));
                        for _ in 1..nrings {
                            interiors.push(LineString::new(
                                self.read_coord_seq(&mut prev, xy_scale, z_scale, m_scale, dim)?,
                            ));
                        }
                        polys.push(Polygon::new(ext, interiors));
                    }
                }
                Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
            }
            7 => {
                let n = self.read_uvarint()? as usize;
                self.check_parts(n)?;
                if has_idlist {
                    for _ in 0..n {
                        let _ = self.read_svarint()?;
                    }
                }
                let mut items = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    items.push(self.read_geometry(depth + 1)?);
                }
                Ok(GeoTypesGeometry::GeometryCollection(GeometryCollection(
                    items,
                )))
            }
            other => Err(GsError::invalid_param(
                "twkb",
                format!("unknown TWKB geometry type {other}"),
            )),
        }
    }

    fn check_parts(&mut self, n: usize) -> GsResult<()> {
        self.total_parts = self.total_parts.saturating_add(n);
        if self.total_parts > self.limits.max_parts {
            return Err(GsError::Validation {
                message: format!(
                    "TWKB part count {} exceeds limit {}",
                    self.total_parts, self.limits.max_parts
                ),
                locator: Some("twkb".to_owned()),
            });
        }
        Ok(())
    }
}

// ============================================================================
// Pure-Rust Hex Helpers
// ============================================================================

fn decode_hex(s: &str) -> GsResult<Vec<u8>> {
    if s.len() % 2 != 0 {
        return Err(GsError::invalid_param(
            "wkb_hex",
            "hex WKB string must have an even number of characters",
        ));
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let hi = hex_nibble(chunk[0])?;
        let lo = hex_nibble(chunk[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> GsResult<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(GsError::invalid_param(
            "wkb_hex",
            format!("invalid hex digit '{}'", b as char),
        )),
    }
}

fn encode_hex_upper(bytes: &[u8]) -> String {
    const TABLE: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(TABLE[(b >> 4) as usize] as char);
        out.push(TABLE[(b & 0x0F) as usize] as char);
    }
    out
}
