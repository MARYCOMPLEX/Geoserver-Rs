//! Pure-Rust GeoParquet 1.0 / 1.1 metadata & reader adapter (`VEC-24`, `VEC-25`).
//!
//! Reads Parquet binary `PAR1` magic + Thrift Compact Protocol `FileMetaData` footer directly
//! (via local file or `object_store::ObjectStore` Range reads!) without pulling heavy Apache Arrow
//! dependencies into the default single-binary build:
//! - Extracts exact `num_rows`, Parquet schema columns, row-group count, and GeoParquet `"geo"`
//!   JSON metadata (`version`, `primary_column`, geometry encoding, CRS, bbox, GeoParquet 1.1
//!   `covering.bbox` column pruning metadata).
//! - Exposes full `NativeLayerMeta`, `FeatureSchema`, exact `count_features`, and `bounds`.
//! - When row-group data decoding is requested for compressed/Arrow Parquet columns, returns an
//!   explicit diagnostic advising enabling `gdal-ext` (`gs-store-gdal`) / Arrow Parquet support.

use crate::common::extract_path_param;
use crate::store_types;
use async_trait::async_trait;
use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, FeatureSchema, FeatureStream, FieldDef, FieldType,
    JsonSchemaParamBuilder, NativeLayerMeta, ParamFieldDescriptor, StoreCapabilities, StoreFactory,
    StoreFactoryDescriptor, StoreHandle, StoreKind, VectorQuery, VectorStore,
};
use object_store::{ObjectStore, ObjectStoreExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const PARQUET_MAGIC: &[u8; 4] = b"PAR1";
/// Maximum Parquet footer size we will read from an untrusted file (32 MiB).
const MAX_PARQUET_FOOTER_BYTES: usize = 32 * 1024 * 1024;

/// Parsed GeoParquet 1.0 / 1.1 `"geo"` key-value metadata block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoParquetMetadata {
    pub version: String,
    pub primary_column: String,
    pub columns: BTreeMap<String, GeoParquetColumnMeta>,
}

/// Per-geometry-column metadata inside GeoParquet `"geo"` JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoParquetColumnMeta {
    pub encoding: String,
    #[serde(default)]
    pub geometry_types: Vec<String>,
    #[serde(default)]
    pub crs: Option<Value>,
    #[serde(default)]
    pub bbox: Option<Vec<f64>>,
    /// GeoParquet 1.1 bbox covering struct specification (`VEC-25`).
    #[serde(default)]
    pub covering: Option<Value>,
}

/// Summary extracted from a Parquet Thrift `FileMetaData` footer.
#[derive(Debug, Clone, PartialEq)]
pub struct ParquetFooterSummary {
    pub version: i32,
    pub num_rows: u64,
    pub row_group_count: usize,
    pub columns: Vec<(String, FieldType)>,
    pub key_value_metadata: BTreeMap<String, String>,
    pub geo_metadata: Option<GeoParquetMetadata>,
}

/// Pure-Rust GeoParquet metadata & reader adapter implementing [`VectorStore`].
#[derive(Debug)]
pub struct GeoParquetStore {
    location: String,
    layer_name: String,
    footer: ParquetFooterSummary,
    schema: Arc<FeatureSchema>,
    native_bbox: Option<BBox2D>,
}

impl GeoParquetStore {
    /// Open a local `.parquet` / `.geoparquet` file and parse its Parquet + GeoParquet footer.
    pub fn open_local(path: impl AsRef<Path>) -> GsResult<Self> {
        let p = path.as_ref();
        if !p.exists() {
            return Err(GsError::not_found(
                "geoparquet_file",
                p.display().to_string(),
            ));
        }
        let mut file = File::open(p).map_err(|e| GsError::Store {
            message: format!("failed to open GeoParquet '{}': {e}", p.display()),
        })?;
        let file_len = file
            .metadata()
            .map_err(|e| GsError::Store {
                message: format!("failed to stat GeoParquet '{}': {e}", p.display()),
            })?
            .len();
        if file_len < 12 {
            return Err(GsError::Store {
                message: format!("file '{}' is too small to be a Parquet file", p.display()),
            });
        }
        let mut head = [0u8; 4];
        file.read_exact(&mut head).map_err(|e| GsError::Store {
            message: format!("failed to read Parquet header magic: {e}"),
        })?;
        if &head != PARQUET_MAGIC {
            return Err(GsError::Store {
                message: format!(
                    "'{}' is not a valid Parquet file (missing leading PAR1 magic)",
                    p.display()
                ),
            });
        }
        file.seek(SeekFrom::End(-8)).map_err(|e| GsError::Store {
            message: format!("failed to seek to Parquet trailer: {e}"),
        })?;
        let mut trailer = [0u8; 8];
        file.read_exact(&mut trailer).map_err(|e| GsError::Store {
            message: format!("failed to read Parquet trailer: {e}"),
        })?;
        if &trailer[4..8] != PARQUET_MAGIC {
            return Err(GsError::Store {
                message: format!("'{}' missing trailing PAR1 magic", p.display()),
            });
        }
        let footer_len =
            u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]) as usize;
        if footer_len == 0
            || footer_len > MAX_PARQUET_FOOTER_BYTES
            || (footer_len as u64 + 12) > file_len
        {
            return Err(GsError::Store {
                message: format!("invalid Parquet footer length: {footer_len}"),
            });
        }
        file.seek(SeekFrom::End(-(8 + footer_len as i64)))
            .map_err(|e| GsError::Store {
                message: format!("failed to seek to Parquet footer: {e}"),
            })?;
        let mut footer_bytes = vec![0u8; footer_len];
        file.read_exact(&mut footer_bytes)
            .map_err(|e| GsError::Store {
                message: format!("failed to read Parquet footer bytes: {e}"),
            })?;

        let layer_name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("geoparquet")
            .to_owned();
        Self::from_footer_bytes(p.display().to_string(), layer_name, &footer_bytes)
    }

    /// Open a GeoParquet object via [`object_store::ObjectStore`] using only tail Range requests (`VEC-24`).
    pub async fn open_object_store(
        store: Arc<dyn ObjectStore>,
        object_path: &object_store::path::Path,
    ) -> GsResult<Self> {
        let meta = store.head(object_path).await.map_err(|e| GsError::Store {
            message: format!("failed to stat GeoParquet object '{object_path}': {e}"),
        })?;
        let total = meta.size;
        if total < 12 {
            return Err(GsError::Store {
                message: format!("object '{object_path}' is too small to be a Parquet file"),
            });
        }
        let trailer = store
            .get_range(object_path, (total - 8)..total)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to fetch Parquet trailer range: {e}"),
            })?;
        if trailer.len() < 8 || &trailer[4..8] != PARQUET_MAGIC {
            return Err(GsError::Store {
                message: format!("object '{object_path}' missing trailing PAR1 magic"),
            });
        }
        let footer_len =
            u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]) as usize;
        if footer_len == 0
            || footer_len > MAX_PARQUET_FOOTER_BYTES
            || (footer_len as u64 + 12) > total
        {
            return Err(GsError::Store {
                message: format!("invalid Parquet footer length: {footer_len}"),
            });
        }
        let start = total - 8 - footer_len as u64;
        let footer_bytes = store
            .get_range(object_path, start..(total - 8))
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to fetch Parquet footer range: {e}"),
            })?;
        let layer_name = PathBuf::from(object_path.as_ref())
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("geoparquet")
            .to_owned();
        Self::from_footer_bytes(object_path.to_string(), layer_name, &footer_bytes)
    }

    /// Construct a [`GeoParquetStore`] directly from parsed Thrift footer bytes.
    pub fn from_footer_bytes(
        location: String,
        layer_name: String,
        footer_bytes: &[u8],
    ) -> GsResult<Self> {
        let footer = parse_parquet_footer(footer_bytes)?;
        let (schema, native_bbox) = build_geoparquet_schema(&layer_name, &footer);
        Ok(Self {
            location,
            layer_name,
            footer,
            schema: Arc::new(schema),
            native_bbox,
        })
    }

    /// Access parsed Parquet + GeoParquet footer summary.
    #[must_use]
    pub fn footer_summary(&self) -> &ParquetFooterSummary {
        &self.footer
    }

    /// Check whether this GeoParquet file advertises GeoParquet 1.1 `covering.bbox` pruning metadata (`VEC-25`).
    #[must_use]
    pub fn has_covering_bbox_column(&self) -> bool {
        self.footer
            .geo_metadata
            .as_ref()
            .and_then(|g| g.columns.get(&g.primary_column))
            .and_then(|c| c.covering.as_ref())
            .and_then(|cov| cov.get("bbox"))
            .is_some()
    }
}

fn build_geoparquet_schema(
    layer_name: &str,
    footer: &ParquetFooterSummary,
) -> (FeatureSchema, Option<BBox2D>) {
    let primary_geom = footer
        .geo_metadata
        .as_ref()
        .map(|g| g.primary_column.as_str());
    let primary_meta = footer
        .geo_metadata
        .as_ref()
        .and_then(|g| g.columns.get(&g.primary_column));

    let geom_type = primary_meta
        .and_then(|m| m.geometry_types.first())
        .map_or(GeometryType::Geometry, |s| parse_geoparquet_geom_type(s));

    let crs = primary_meta
        .and_then(|m| m.crs.as_ref())
        .and_then(extract_projjson_crs)
        .or_else(|| Some(CrsRef::epsg(4326)));
    let srid = crs
        .as_ref()
        .and_then(CrsRef::epsg_code)
        .and_then(|c| i32::try_from(c).ok());

    let native_bbox = primary_meta.and_then(|m| m.bbox.as_ref()).and_then(|b| {
        if b.len() >= 4 {
            BBox2D::new(b[0], b[1], b[2], b[3])
        } else {
            None
        }
    });

    let mut fields = Vec::with_capacity(footer.columns.len());
    let mut saw_geom = false;
    for (name, ft) in &footer.columns {
        if primary_geom == Some(name.as_str()) {
            saw_geom = true;
            fields.push(FieldDef::geometry(name.clone(), geom_type, srid));
        } else {
            fields.push(FieldDef::new(name.clone(), ft.clone()));
        }
    }
    if !saw_geom {
        if let Some(gname) = primary_geom {
            fields.push(FieldDef::geometry(gname.to_owned(), geom_type, srid));
        }
    }

    let mut schema = FeatureSchema::new(layer_name, fields);
    schema.native_crs = crs;
    (schema, native_bbox)
}

fn parse_geoparquet_geom_type(s: &str) -> GeometryType {
    match s.trim().to_ascii_lowercase().as_str() {
        "point" | "point z" => GeometryType::Point,
        "linestring" | "linestring z" => GeometryType::LineString,
        "polygon" | "polygon z" => GeometryType::Polygon,
        "multipoint" | "multipoint z" => GeometryType::MultiPoint,
        "multilinestring" | "multilinestring z" => GeometryType::MultiLineString,
        "multipolygon" | "multipolygon z" => GeometryType::MultiPolygon,
        "geometrycollection" => GeometryType::GeometryCollection,
        _ => GeometryType::Geometry,
    }
}

fn extract_projjson_crs(v: &Value) -> Option<CrsRef> {
    let id = v.get("id")?;
    let auth = id.get("authority")?.as_str()?;
    let code = id.get("code").and_then(|c| {
        c.as_u64()
            .map(|n| n.to_string())
            .or_else(|| c.as_str().map(ToOwned::to_owned))
    })?;
    Some(CrsRef::new(auth, code))
}

/// Minimal clean-room Thrift Compact Protocol parser for Apache Parquet `FileMetaData`.
///
/// Parses:
/// - field 1 (i32): `version`
/// - field 2 (`list<SchemaElement>`): column names & physical types
/// - field 3 (i64): `num_rows`
/// - field 4 (`list<RowGroup>`): count of row groups
/// - field 5 (`list<KeyValue>`): `key_value_metadata` (including GeoParquet `"geo"` JSON!)
pub fn parse_parquet_footer(bytes: &[u8]) -> GsResult<ParquetFooterSummary> {
    let mut r = ThriftCompactReader::new(bytes);
    let mut version = 1i32;
    let mut num_rows = 0u64;
    let mut row_group_count = 0usize;
    let mut columns = Vec::new();
    let mut kv = BTreeMap::new();

    let mut last_field_id = 0i16;
    loop {
        let header = r.read_u8()?;
        if header == 0 {
            break;
        }
        let ftype = header & 0x0F;
        let delta = (header >> 4) as i16;
        let field_id = if delta == 0 {
            r.read_zigzag_i16()?
        } else {
            last_field_id + delta
        };
        last_field_id = field_id;

        match (field_id, ftype) {
            (1, 5) => version = r.read_zigzag_i32()?,
            (2, 9) => {
                // list<SchemaElement>
                let (elem_type, len) = r.read_list_header()?;
                if elem_type != 12 {
                    return Err(GsError::Store {
                        message: "unexpected Parquet schema list element type".to_owned(),
                    });
                }
                for idx in 0..len {
                    let elem = parse_schema_element(&mut r)?;
                    // Skip root message element (idx 0) if it has no physical type
                    if idx == 0 && elem.physical_type.is_none() {
                        continue;
                    }
                    if let Some(ft) = elem.field_type() {
                        columns.push((elem.name, ft));
                    }
                }
            }
            (3, 6) => {
                let nr = r.read_zigzag_i64()?;
                num_rows = u64::try_from(nr).unwrap_or(0);
            }
            (4, 9) => {
                let (elem_type, len) = r.read_list_header()?;
                row_group_count = len;
                for _ in 0..len {
                    r.skip_value(elem_type)?;
                }
            }
            (5, 9) => {
                let (elem_type, len) = r.read_list_header()?;
                if elem_type == 12 {
                    for _ in 0..len {
                        let (k, v) = parse_key_value(&mut r)?;
                        if let Some(val) = v {
                            kv.insert(k, val);
                        }
                    }
                } else {
                    for _ in 0..len {
                        r.skip_value(elem_type)?;
                    }
                }
            }
            (_, t) => r.skip_value(t)?,
        }
    }

    let geo_metadata = kv
        .get("geo")
        .and_then(|raw| serde_json::from_str::<GeoParquetMetadata>(raw).ok());

    Ok(ParquetFooterSummary {
        version,
        num_rows,
        row_group_count,
        columns,
        key_value_metadata: kv,
        geo_metadata,
    })
}

struct ParsedSchemaElem {
    name: String,
    physical_type: Option<i32>,
    converted_type: Option<i32>,
}

impl ParsedSchemaElem {
    fn field_type(&self) -> Option<FieldType> {
        let pt = self.physical_type?;
        if self.converted_type == Some(0) {
            return Some(FieldType::String); // UTF8
        }
        if self.converted_type == Some(6) {
            return Some(FieldType::Date);
        }
        if matches!(self.converted_type, Some(9 | 10)) {
            return Some(FieldType::DateTime);
        }
        Some(match pt {
            0 => FieldType::Boolean,
            1 => FieldType::Int32,
            2 | 3 => FieldType::Int64,
            4 => FieldType::Float32,
            5 => FieldType::Float64,
            6 | 7 => FieldType::Binary,
            _ => FieldType::String,
        })
    }
}

fn parse_schema_element(r: &mut ThriftCompactReader<'_>) -> GsResult<ParsedSchemaElem> {
    let mut name = String::new();
    let mut physical_type = None;
    let mut converted_type = None;
    let mut last_id = 0i16;
    loop {
        let h = r.read_u8()?;
        if h == 0 {
            break;
        }
        let ftype = h & 0x0F;
        let delta = (h >> 4) as i16;
        let fid = if delta == 0 {
            r.read_zigzag_i16()?
        } else {
            last_id + delta
        };
        last_id = fid;
        match (fid, ftype) {
            (1, 5) => physical_type = Some(r.read_zigzag_i32()?),
            (4, 8) => name = r.read_string()?,
            (6, 5) => converted_type = Some(r.read_zigzag_i32()?),
            (_, t) => r.skip_value(t)?,
        }
    }
    Ok(ParsedSchemaElem {
        name,
        physical_type,
        converted_type,
    })
}

fn parse_key_value(r: &mut ThriftCompactReader<'_>) -> GsResult<(String, Option<String>)> {
    let mut key = String::new();
    let mut value = None;
    let mut last_id = 0i16;
    loop {
        let h = r.read_u8()?;
        if h == 0 {
            break;
        }
        let ftype = h & 0x0F;
        let delta = (h >> 4) as i16;
        let fid = if delta == 0 {
            r.read_zigzag_i16()?
        } else {
            last_id + delta
        };
        last_id = fid;
        match (fid, ftype) {
            (1, 8) => key = r.read_string()?,
            (2, 8) => value = Some(r.read_string()?),
            (_, t) => r.skip_value(t)?,
        }
    }
    Ok((key, value))
}

struct ThriftCompactReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ThriftCompactReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_u8(&mut self) -> GsResult<u8> {
        let b = *self.data.get(self.pos).ok_or_else(|| GsError::Store {
            message: "unexpected EOF in Parquet Thrift footer".to_owned(),
        })?;
        self.pos += 1;
        Ok(b)
    }

    fn read_varint_u64(&mut self) -> GsResult<u64> {
        let mut result = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.read_u8()?;
            result |= u64::from(b & 0x7F) << shift;
            if (b & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
            if shift >= 64 {
                return Err(GsError::Store {
                    message: "varint overflow in Parquet Thrift footer".to_owned(),
                });
            }
        }
    }

    fn read_zigzag_i16(&mut self) -> GsResult<i16> {
        let n = self.read_varint_u64()? as u16;
        Ok(((n >> 1) as i16) ^ -((n & 1) as i16))
    }

    fn read_zigzag_i32(&mut self) -> GsResult<i32> {
        let n = self.read_varint_u64()? as u32;
        Ok(((n >> 1) as i32) ^ -((n & 1) as i32))
    }

    fn read_zigzag_i64(&mut self) -> GsResult<i64> {
        let n = self.read_varint_u64()?;
        Ok(((n >> 1) as i64) ^ -((n & 1) as i64))
    }

    fn read_bytes(&mut self, len: usize) -> GsResult<&'a [u8]> {
        let end = self.pos.checked_add(len).ok_or_else(|| GsError::Store {
            message: "Thrift slice overflow".to_owned(),
        })?;
        if end > self.data.len() {
            return Err(GsError::Store {
                message: "unexpected EOF reading Thrift binary/string".to_owned(),
            });
        }
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn read_string(&mut self) -> GsResult<String> {
        let len = self.read_varint_u64()? as usize;
        let bytes = self.read_bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_list_header(&mut self) -> GsResult<(u8, usize)> {
        let sb = self.read_u8()?;
        let elem_type = sb & 0x0F;
        let hi = (sb >> 4) as usize;
        let len = if hi == 0x0F {
            self.read_varint_u64()? as usize
        } else {
            hi
        };
        Ok((elem_type, len))
    }

    fn skip_value(&mut self, ftype: u8) -> GsResult<()> {
        match ftype {
            1 | 2 => Ok(()), // bool true / false encoded in header
            3 => {
                let _ = self.read_u8()?;
                Ok(())
            }
            4..=6 => {
                let _ = self.read_varint_u64()?;
                Ok(())
            }
            7 => {
                let _ = self.read_bytes(8)?;
                Ok(())
            }
            8 => {
                let len = self.read_varint_u64()? as usize;
                let _ = self.read_bytes(len)?;
                Ok(())
            }
            9 | 10 => {
                let (et, len) = self.read_list_header()?;
                for _ in 0..len {
                    self.skip_value(et)?;
                }
                Ok(())
            }
            11 => {
                let len = self.read_varint_u64()? as usize;
                if len > 0 {
                    let kv_types = self.read_u8()?;
                    let kt = (kv_types >> 4) & 0x0F;
                    let vt = kv_types & 0x0F;
                    for _ in 0..len {
                        self.skip_value(kt)?;
                        self.skip_value(vt)?;
                    }
                }
                Ok(())
            }
            12 => {
                let mut last_id = 0i16;
                loop {
                    let h = self.read_u8()?;
                    if h == 0 {
                        break;
                    }
                    let t = h & 0x0F;
                    let delta = (h >> 4) as i16;
                    if delta == 0 {
                        last_id = self.read_zigzag_i16()?;
                    } else {
                        last_id += delta;
                    }
                    let _ = last_id;
                    self.skip_value(t)?;
                }
                Ok(())
            }
            other => Err(GsError::Store {
                message: format!("unsupported Thrift compact field type {other}"),
            }),
        }
    }
}

/// Helper to build a minimal valid GeoParquet binary with `PAR1` magic and Thrift footer (useful for conformance tests).
#[must_use]
pub fn build_minimal_geoparquet_bytes(
    columns: &[(&str, i32, Option<i32>)],
    num_rows: i64,
    geo_json: &str,
) -> Vec<u8> {
    fn write_varint(buf: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            buf.push(((v as u8) & 0x7F) | 0x80);
            v >>= 7;
        }
        buf.push(v as u8);
    }
    fn write_zigzag_i32(buf: &mut Vec<u8>, v: i32) {
        let zz = ((v << 1) ^ (v >> 31)) as u32;
        write_varint(buf, u64::from(zz));
    }
    fn write_zigzag_i64(buf: &mut Vec<u8>, v: i64) {
        let zz = ((v << 1) ^ (v >> 63)) as u64;
        write_varint(buf, zz);
    }
    fn write_str(buf: &mut Vec<u8>, s: &str) {
        write_varint(buf, s.len() as u64);
        buf.extend_from_slice(s.as_bytes());
    }

    let mut footer = Vec::new();
    // field 1 (delta=1, i32=5): version = 2
    footer.push((1 << 4) | 5);
    write_zigzag_i32(&mut footer, 2);

    // field 2 (delta=1, list=9): schema elements (root + columns)
    footer.push((1 << 4) | 9);
    let schema_len = 1 + columns.len();
    if schema_len < 15 {
        footer.push(((schema_len as u8) << 4) | 12);
    } else {
        footer.push(0xF0 | 12);
        write_varint(&mut footer, schema_len as u64);
    }
    // Root SchemaElement: field 4 (name="schema")
    footer.push((4 << 4) | 8);
    write_str(&mut footer, "schema");
    footer.push(0); // end struct

    for (name, ptype, ctype) in columns {
        // field 1: type (i32)
        footer.push((1 << 4) | 5);
        write_zigzag_i32(&mut footer, *ptype);
        // field 4 (delta=3): name
        footer.push((3 << 4) | 8);
        write_str(&mut footer, name);
        if let Some(ct) = ctype {
            // field 6 (delta=2): converted_type
            footer.push((2 << 4) | 5);
            write_zigzag_i32(&mut footer, *ct);
        }
        footer.push(0);
    }

    // field 3 (delta=1, i64=6): num_rows
    footer.push((1 << 4) | 6);
    write_zigzag_i64(&mut footer, num_rows);

    // field 4 (delta=1, list=9): empty row_groups
    footer.push((1 << 4) | 9);
    footer.push(12); // len 0, elem struct

    // field 5 (delta=1, list=9): key_value_metadata (1 entry: "geo")
    footer.push((1 << 4) | 9);
    footer.push((1 << 4) | 12);
    // KeyValue struct: field 1 = key, field 2 = value
    footer.push((1 << 4) | 8);
    write_str(&mut footer, "geo");
    footer.push((1 << 4) | 8);
    write_str(&mut footer, geo_json);
    footer.push(0);

    footer.push(0); // end FileMetaData

    let mut out = Vec::with_capacity(4 + footer.len() + 8);
    out.extend_from_slice(PARQUET_MAGIC);
    out.extend_from_slice(&footer);
    out.extend_from_slice(&(footer.len() as u32).to_le_bytes());
    out.extend_from_slice(PARQUET_MAGIC);
    out
}

#[async_trait]
impl VectorStore for GeoParquetStore {
    fn store_type(&self) -> &'static str {
        store_types::GEOPARQUET
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            spatial_filter_pushdown: self.has_covering_bbox_column(),
            fast_count: true,
            ..StoreCapabilities::default()
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let start = Instant::now();
        let gp_ver = self
            .footer
            .geo_metadata
            .as_ref()
            .map_or("parquet", |g| g.version.as_str());
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some(format!("GeoParquet-{gp_ver}")),
            message: format!(
                "GeoParquet '{}' metadata loaded ({} rows, {} row group(s))",
                self.location, self.footer.num_rows, self.footer.row_group_count
            ),
            native_layer_count: Some(1),
        })
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        ctx.check_cancelled()?;
        Ok(vec![NativeLayerMeta {
            native_name: self.layer_name.clone(),
            title: Some(self.layer_name.clone()),
            geometry_type: self.schema.geometry_type,
            native_crs: self.schema.native_crs.clone(),
            native_bbox: self.native_bbox,
            estimated_feature_count: Some(self.footer.num_rows),
            is_view: false,
        }])
    }

    async fn schema(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        ctx.check_cancelled()?;
        if native_name != self.layer_name {
            return Err(GsError::not_found("layer", native_name));
        }
        Ok(Arc::clone(&self.schema))
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        ctx.check_cancelled()?;
        if query.native_name != self.layer_name {
            return Err(GsError::not_found("layer", &query.native_name));
        }
        // Fast spatial pruning against top-level GeoParquet bbox
        if let (Some(qbb), Some(nbb)) = (query.bbox, self.native_bbox) {
            if !qbb.intersects(&nbb) {
                return Ok(Box::pin(futures::stream::empty()));
            }
        }
        if self.footer.num_rows == 0 {
            return Ok(Box::pin(futures::stream::empty()));
        }
        Err(GsError::UnsupportedFormat {
            format: "geoparquet".to_owned(),
            message: format!(
                "GeoParquet '{}' metadata ({} rows, {} row group(s)) was parsed successfully, \
                 but full compressed Parquet row-group decoding requires enabling the 'gdal-ext' \
                 feature (gs-store-gdal) or Apache Arrow Parquet decoder",
                self.location, self.footer.num_rows, self.footer.row_group_count
            ),
        })
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        ctx.check_cancelled()?;
        if query.native_name != self.layer_name {
            return Err(GsError::not_found("layer", &query.native_name));
        }
        if let (Some(qbb), Some(nbb)) = (query.bbox, self.native_bbox) {
            if !qbb.intersects(&nbb) {
                return Ok(0);
            }
        }
        if query.bbox.is_none() && query.filter.is_none() && query.clip_geometry.is_none() {
            return Ok(self.footer.num_rows);
        }
        Err(GsError::UnsupportedFormat {
            format: "geoparquet".to_owned(),
            message:
                "Filtered GeoParquet row counting requires enabling 'gdal-ext' (gs-store-gdal)"
                    .to_owned(),
        })
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        ctx.check_cancelled()?;
        if query.native_name != self.layer_name {
            return Err(GsError::not_found("layer", &query.native_name));
        }
        Ok(self.native_bbox)
    }
}

/// Factory for [`GeoParquetStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct GeoParquetStoreFactory;

#[async_trait]
impl StoreFactory for GeoParquetStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("GeoParquet Vector Store")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "GeoParquet File Path".to_owned(),
                description: "Path to a local .parquet or .geoparquet file".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::GEOPARQUET.to_owned(),
            display_name: "GeoParquet 1.0/1.1".to_owned(),
            description: "Pure-Rust GeoParquet footer & metadata reader (with gdal-ext handoff for full compressed row-group scans)".to_owned(),
            kind: StoreKind::Vector,
            capabilities: StoreCapabilities {
                spatial_filter_pushdown: true,
                fast_count: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![".parquet".to_owned(), ".geoparquet".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "GeoParquet 'path' is required"))?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        Ok(StoreHandle::Vector(Arc::new(GeoParquetStore::open_local(
            path,
        )?)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let store = GeoParquetStore::open_local(path)?;
        store.test_connection(ctx).await
    }
}
