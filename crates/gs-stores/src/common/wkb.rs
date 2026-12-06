//! Clean-room OGC Well-Known Binary (ISO 13249-3 / OGC SFA 1.2), PostGIS EWKB,
//! and OGC GeoPackage 1.3 Binary Geometry (`StandardGeoPackageBinary`) codec.

use geo_types::{
    Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon,
    Point, Polygon,
};
use gs_geo::geometry_bbox;
use gs_kernel::{BBox2D, GsError, GsResult};

/// Maximum nesting depth for GeometryCollections to prevent stack exhaustion on hostile input.
const MAX_WKB_DEPTH: usize = 32;
/// Sanity upper bound on coordinate/ring counts per geometry to prevent OOM on corrupted blobs.
const MAX_WKB_ITEMS: usize = 10_000_000;

/// Parsed GeoPackage 1.3 binary geometry envelope & payload.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedGpkgGeometry {
    pub srs_id: i32,
    pub envelope: Option<BBox2D>,
    pub geometry: Option<Geometry<f64>>,
    pub is_empty: bool,
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, len: usize) -> GsResult<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| GsError::Store {
                message: "WKB cursor overflow".to_owned(),
            })?;
        if end > self.data.len() {
            return Err(GsError::Store {
                message: format!(
                    "unexpected EOF in WKB payload: needed {len} bytes at offset {}, total {}",
                    self.pos,
                    self.data.len()
                ),
            });
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> GsResult<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u32(&mut self, le: bool) -> GsResult<u32> {
        let b = self.read_bytes(4)?;
        let arr: [u8; 4] = [b[0], b[1], b[2], b[3]];
        Ok(if le {
            u32::from_le_bytes(arr)
        } else {
            u32::from_be_bytes(arr)
        })
    }

    fn read_i32(&mut self, le: bool) -> GsResult<i32> {
        let b = self.read_bytes(4)?;
        let arr: [u8; 4] = [b[0], b[1], b[2], b[3]];
        Ok(if le {
            i32::from_le_bytes(arr)
        } else {
            i32::from_be_bytes(arr)
        })
    }

    fn read_f64(&mut self, le: bool) -> GsResult<f64> {
        let b = self.read_bytes(8)?;
        let arr: [u8; 8] = [b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]];
        Ok(if le {
            f64::from_le_bytes(arr)
        } else {
            f64::from_be_bytes(arr)
        })
    }

    fn read_coord(&mut self, le: bool, has_z: bool, has_m: bool) -> GsResult<Coord<f64>> {
        let x = self.read_f64(le)?;
        let y = self.read_f64(le)?;
        if has_z {
            let _z = self.read_f64(le)?;
        }
        if has_m {
            let _m = self.read_f64(le)?;
        }
        Ok(Coord { x, y })
    }
}

/// Decode ISO WKB or PostGIS EWKB into a 2D [`Geometry<f64>`] and optional embedded SRID.
pub fn decode_wkb(bytes: &[u8]) -> GsResult<(Geometry<f64>, Option<i32>)> {
    let mut cursor = Cursor::new(bytes);
    decode_wkb_inner(&mut cursor, 0)
}

fn decode_wkb_inner(cursor: &mut Cursor<'_>, depth: usize) -> GsResult<(Geometry<f64>, Option<i32>)> {
    if depth > MAX_WKB_DEPTH {
        return Err(GsError::Store {
            message: "WKB geometry nesting exceeds maximum depth".to_owned(),
        });
    }

    let byte_order = cursor.read_u8()?;
    let le = match byte_order {
        0 => false,
        1 => true,
        other => {
            return Err(GsError::Store {
                message: format!("invalid WKB byte order flag: {other}"),
            })
        }
    };

    let raw_type = cursor.read_u32(le)?;
    let ewkb_z = (raw_type & 0x8000_0000) != 0;
    let ewkb_m = (raw_type & 0x4000_0000) != 0;
    let ewkb_srid = (raw_type & 0x2000_0000) != 0;
    let masked = raw_type & 0x1FFF_FFFF;

    let iso_dim = masked / 1000;
    let base_type = masked % 1000;
    let has_z = ewkb_z || iso_dim == 1 || iso_dim == 3;
    let has_m = ewkb_m || iso_dim == 2 || iso_dim == 3;

    let srid = if ewkb_srid {
        Some(cursor.read_i32(le)?)
    } else {
        None
    };

    let coord_stride = 16 + if has_z { 8 } else { 0 } + if has_m { 8 } else { 0 };

    let geom = match base_type {
        // Point
        1 => {
            let c = cursor.read_coord(le, has_z, has_m)?;
            Geometry::Point(Point(c))
        }
        // LineString
        2 => {
            let n = cursor.read_u32(le)? as usize;
            if n > MAX_WKB_ITEMS || n.saturating_mul(coord_stride) > cursor.remaining() {
                return Err(GsError::Store {
                    message: format!("invalid WKB LineString point count: {n}"),
                });
            }
            let mut coords = Vec::with_capacity(n);
            for _ in 0..n {
                coords.push(cursor.read_coord(le, has_z, has_m)?);
            }
            Geometry::LineString(LineString::new(coords))
        }
        // Polygon
        3 => {
            let num_rings = cursor.read_u32(le)? as usize;
            if num_rings > MAX_WKB_ITEMS {
                return Err(GsError::Store {
                    message: format!("invalid WKB Polygon ring count: {num_rings}"),
                });
            }
            if num_rings == 0 {
                Geometry::Polygon(Polygon::new(LineString::new(Vec::new()), Vec::new()))
            } else {
                let mut rings = Vec::with_capacity(num_rings);
                for _ in 0..num_rings {
                    let n = cursor.read_u32(le)? as usize;
                    if n > MAX_WKB_ITEMS || n.saturating_mul(coord_stride) > cursor.remaining() {
                        return Err(GsError::Store {
                            message: format!("invalid WKB Polygon ring vertex count: {n}"),
                        });
                    }
                    let mut coords = Vec::with_capacity(n);
                    for _ in 0..n {
                        coords.push(cursor.read_coord(le, has_z, has_m)?);
                    }
                    rings.push(LineString::new(coords));
                }
                let exterior = rings.remove(0);
                Geometry::Polygon(Polygon::new(exterior, rings))
            }
        }
        // MultiPoint
        4 => {
            let n = cursor.read_u32(le)? as usize;
            if n > MAX_WKB_ITEMS {
                return Err(GsError::Store {
                    message: format!("invalid WKB MultiPoint count: {n}"),
                });
            }
            let mut pts = Vec::with_capacity(n);
            for _ in 0..n {
                let (sub, _) = decode_wkb_inner(cursor, depth + 1)?;
                if let Geometry::Point(p) = sub {
                    pts.push(p);
                } else {
                    return Err(GsError::Store {
                        message: "expected Point inside WKB MultiPoint".to_owned(),
                    });
                }
            }
            Geometry::MultiPoint(MultiPoint::new(pts))
        }
        // MultiLineString
        5 => {
            let n = cursor.read_u32(le)? as usize;
            if n > MAX_WKB_ITEMS {
                return Err(GsError::Store {
                    message: format!("invalid WKB MultiLineString count: {n}"),
                });
            }
            let mut lines = Vec::with_capacity(n);
            for _ in 0..n {
                let (sub, _) = decode_wkb_inner(cursor, depth + 1)?;
                if let Geometry::LineString(ls) = sub {
                    lines.push(ls);
                } else {
                    return Err(GsError::Store {
                        message: "expected LineString inside WKB MultiLineString".to_owned(),
                    });
                }
            }
            Geometry::MultiLineString(MultiLineString::new(lines))
        }
        // MultiPolygon
        6 => {
            let n = cursor.read_u32(le)? as usize;
            if n > MAX_WKB_ITEMS {
                return Err(GsError::Store {
                    message: format!("invalid WKB MultiPolygon count: {n}"),
                });
            }
            let mut polys = Vec::with_capacity(n);
            for _ in 0..n {
                let (sub, _) = decode_wkb_inner(cursor, depth + 1)?;
                if let Geometry::Polygon(p) = sub {
                    polys.push(p);
                } else {
                    return Err(GsError::Store {
                        message: "expected Polygon inside WKB MultiPolygon".to_owned(),
                    });
                }
            }
            Geometry::MultiPolygon(MultiPolygon::new(polys))
        }
        // GeometryCollection
        7 => {
            let n = cursor.read_u32(le)? as usize;
            if n > MAX_WKB_ITEMS {
                return Err(GsError::Store {
                    message: format!("invalid WKB GeometryCollection count: {n}"),
                });
            }
            let mut items = Vec::with_capacity(n);
            for _ in 0..n {
                let (sub, _) = decode_wkb_inner(cursor, depth + 1)?;
                items.push(sub);
            }
            Geometry::GeometryCollection(GeometryCollection::new_from(items))
        }
        other => {
            return Err(GsError::Store {
                message: format!("unsupported WKB geometry type code: {other}"),
            })
        }
    };

    Ok((geom, srid))
}

/// Encode a 2D [`Geometry<f64>`] as Little-Endian ISO WKB.
#[must_use]
pub fn encode_wkb(geom: &Geometry<f64>) -> Vec<u8> {
    let mut out = Vec::new();
    encode_wkb_inner(geom, None, &mut out);
    out
}

/// Encode a 2D [`Geometry<f64>`] as Little-Endian PostGIS EWKB (with optional SRID).
#[must_use]
pub fn encode_ewkb(geom: &Geometry<f64>, srid: Option<i32>) -> Vec<u8> {
    let mut out = Vec::new();
    encode_wkb_inner(geom, srid, &mut out);
    out
}

fn encode_wkb_inner(geom: &Geometry<f64>, srid: Option<i32>, out: &mut Vec<u8>) {
    let write_header = |out: &mut Vec<u8>, base_type: u32, srid: Option<i32>| {
        out.push(1u8); // Little-endian
        let code = if srid.is_some() {
            base_type | 0x2000_0000
        } else {
            base_type
        };
        out.extend_from_slice(&code.to_le_bytes());
        if let Some(s) = srid {
            out.extend_from_slice(&s.to_le_bytes());
        }
    };

    match geom {
        Geometry::Point(p) => {
            write_header(out, 1, srid);
            out.extend_from_slice(&p.x().to_le_bytes());
            out.extend_from_slice(&p.y().to_le_bytes());
        }
        Geometry::Line(l) => {
            write_header(out, 2, srid);
            out.extend_from_slice(&2u32.to_le_bytes());
            out.extend_from_slice(&l.start.x.to_le_bytes());
            out.extend_from_slice(&l.start.y.to_le_bytes());
            out.extend_from_slice(&l.end.x.to_le_bytes());
            out.extend_from_slice(&l.end.y.to_le_bytes());
        }
        Geometry::LineString(ls) => {
            write_header(out, 2, srid);
            out.extend_from_slice(&(ls.0.len() as u32).to_le_bytes());
            for c in &ls.0 {
                out.extend_from_slice(&c.x.to_le_bytes());
                out.extend_from_slice(&c.y.to_le_bytes());
            }
        }
        Geometry::Polygon(poly) => {
            write_header(out, 3, srid);
            let ring_count = 1 + poly.interiors().len();
            out.extend_from_slice(&(ring_count as u32).to_le_bytes());
            write_ring(poly.exterior(), out);
            for ring in poly.interiors() {
                write_ring(ring, out);
            }
        }
        Geometry::Rect(r) => {
            let poly = r.to_polygon();
            encode_wkb_inner(&Geometry::Polygon(poly), srid, out);
        }
        Geometry::Triangle(t) => {
            let poly = t.to_polygon();
            encode_wkb_inner(&Geometry::Polygon(poly), srid, out);
        }
        Geometry::MultiPoint(mp) => {
            write_header(out, 4, srid);
            out.extend_from_slice(&(mp.0.len() as u32).to_le_bytes());
            for p in &mp.0 {
                encode_wkb_inner(&Geometry::Point(*p), None, out);
            }
        }
        Geometry::MultiLineString(mls) => {
            write_header(out, 5, srid);
            out.extend_from_slice(&(mls.0.len() as u32).to_le_bytes());
            for ls in &mls.0 {
                encode_wkb_inner(&Geometry::LineString(ls.clone()), None, out);
            }
        }
        Geometry::MultiPolygon(mp) => {
            write_header(out, 6, srid);
            out.extend_from_slice(&(mp.0.len() as u32).to_le_bytes());
            for p in &mp.0 {
                encode_wkb_inner(&Geometry::Polygon(p.clone()), None, out);
            }
        }
        Geometry::GeometryCollection(gc) => {
            write_header(out, 7, srid);
            out.extend_from_slice(&(gc.0.len() as u32).to_le_bytes());
            for item in &gc.0 {
                encode_wkb_inner(item, None, out);
            }
        }
    }
}

fn write_ring(ring: &LineString<f64>, out: &mut Vec<u8>) {
    out.extend_from_slice(&(ring.0.len() as u32).to_le_bytes());
    for c in &ring.0 {
        out.extend_from_slice(&c.x.to_le_bytes());
        out.extend_from_slice(&c.y.to_le_bytes());
    }
}

/// Decode an OGC GeoPackage 1.3 `GeoPackageBinary` geometry blob (Section 2.1.3).
///
/// Header layout:
/// - Bytes 0..2: Magic `'G'`, `'P'` (0x47, 0x50)
/// - Byte 2: Version (0)
/// - Byte 3: Flags:
///   - bit 0: byte order (0 = big-endian, 1 = little-endian)
///   - bits 1..3: envelope contents indicator (0=none, 1=XY[32B], 2=XYZ[48B], 3=XYM[48B], 4=XYZM[64B])
///   - bit 4: empty geometry flag
///   - bit 5: extended GeoPackageBinary type
/// - Bytes 4..8: `srs_id` (`i32` in header byte order)
/// - Optional envelope doubles (`minx, maxx, miny, maxy`, plus optional Z/M bounds)
/// - Standard ISO WKB geometry payload
pub fn decode_gpkg_geometry(blob: &[u8]) -> GsResult<DecodedGpkgGeometry> {
    if blob.len() < 8 {
        return Err(GsError::Store {
            message: format!(
                "GeoPackage geometry blob too short ({} bytes, expected >= 8)",
                blob.len()
            ),
        });
    }
    if blob[0] != b'G' || blob[1] != b'P' {
        return Err(GsError::Store {
            message: "invalid GeoPackage binary geometry magic bytes (expected 'GP')".to_owned(),
        });
    }
    let _version = blob[2];
    let flags = blob[3];
    let header_le = (flags & 0x01) != 0;
    let envelope_type = (flags >> 1) & 0x07;
    let is_empty = (flags & 0x10) != 0;

    let mut cursor = Cursor::new(blob);
    cursor.read_bytes(4)?; // magic + version + flags
    let srs_id = cursor.read_i32(header_le)?;

    let envelope = match envelope_type {
        0 => None,
        1 => {
            let min_x = cursor.read_f64(header_le)?;
            let max_x = cursor.read_f64(header_le)?;
            let min_y = cursor.read_f64(header_le)?;
            let max_y = cursor.read_f64(header_le)?;
            BBox2D::new(min_x, min_y, max_x, max_y)
        }
        2 | 3 => {
            let min_x = cursor.read_f64(header_le)?;
            let max_x = cursor.read_f64(header_le)?;
            let min_y = cursor.read_f64(header_le)?;
            let max_y = cursor.read_f64(header_le)?;
            let _min_zm = cursor.read_f64(header_le)?;
            let _max_zm = cursor.read_f64(header_le)?;
            BBox2D::new(min_x, min_y, max_x, max_y)
        }
        4 => {
            let min_x = cursor.read_f64(header_le)?;
            let max_x = cursor.read_f64(header_le)?;
            let min_y = cursor.read_f64(header_le)?;
            let max_y = cursor.read_f64(header_le)?;
            let _min_z = cursor.read_f64(header_le)?;
            let _max_z = cursor.read_f64(header_le)?;
            let _min_m = cursor.read_f64(header_le)?;
            let _max_m = cursor.read_f64(header_le)?;
            BBox2D::new(min_x, min_y, max_x, max_y)
        }
        other => {
            return Err(GsError::Store {
                message: format!("invalid GeoPackage envelope indicator code: {other}"),
            })
        }
    };

    if is_empty || cursor.remaining() == 0 {
        return Ok(DecodedGpkgGeometry {
            srs_id,
            envelope,
            geometry: None,
            is_empty: true,
        });
    }

    let (geom, _) = decode_wkb_inner(&mut cursor, 0)?;
    Ok(DecodedGpkgGeometry {
        srs_id,
        envelope,
        geometry: Some(geom),
        is_empty: false,
    })
}

/// Encode an optional 2D [`Geometry<f64>`] as a standard Little-Endian OGC GeoPackage 1.3 blob.
#[must_use]
pub fn encode_gpkg_geometry(geom: Option<&Geometry<f64>>, srs_id: i32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"GP");
    out.push(0u8); // version 0
    match geom {
        Some(g) => {
            if let Some(bb) = geometry_bbox(g) {
                // flags = 0x03 (little-endian header + XY envelope [minx, maxx, miny, maxy])
                out.push(0x03u8);
                out.extend_from_slice(&srs_id.to_le_bytes());
                out.extend_from_slice(&bb.min_x.to_le_bytes());
                out.extend_from_slice(&bb.max_x.to_le_bytes());
                out.extend_from_slice(&bb.min_y.to_le_bytes());
                out.extend_from_slice(&bb.max_y.to_le_bytes());
            } else {
                // flags = 0x01 (little-endian, no envelope)
                out.push(0x01u8);
                out.extend_from_slice(&srs_id.to_le_bytes());
            }
            encode_wkb_inner(g, None, &mut out);
        }
        None => {
            // flags = 0x11 (little-endian + empty flag + no envelope)
            out.push(0x11u8);
            out.extend_from_slice(&srs_id.to_le_bytes());
        }
    }
    out
}
