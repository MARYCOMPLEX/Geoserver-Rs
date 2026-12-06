//! FlatGeobuf vector store supporting both local files and SSRF-guarded HTTP Range
//! reading via FlatGeobuf's built-in packed Hilbert R-tree spatial index (`VEC-23`).

use crate::common::query_eval::{apply_query_pipeline, features_to_stream};
use crate::common::{compute_field_stats, extract_path_param, DefaultOutboundUrlGuard};
use crate::store_types;
use async_trait::async_trait;
use chrono::DateTime;
use dashmap::DashMap;
use flatgeobuf::geozero::{
    ColumnValue, FeatureProcessor, FeatureProperties, GeomProcessor, GeozeroGeometry,
    PropertyProcessor,
};
use flatgeobuf::{
    ColumnType, FallibleStreamingIterator, FgbReader, FgbWriter, FgbWriterOptions,
    GeometryType as FgbGeomType,
};
use geo_types::{
    Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon,
    Point, Polygon,
};
use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_security::OutboundUrlGuard;
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureSchema, FeatureStream, FieldDef, FieldStats, FieldType,
    JsonSchemaParamBuilder, NativeLayerMeta, ParamFieldDescriptor, PropertyValue,
    StoreCapabilities, StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind, VectorQuery,
    VectorStore,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

/// Backing source for [`FlatGeobufStore`].
#[derive(Clone)]
enum FgbSource {
    Local(PathBuf),
    HttpRange {
        url: Url,
        client: reqwest::Client,
        guard: Arc<dyn OutboundUrlGuard>,
        block_cache: Arc<DashMap<u64, bytes::Bytes>>,
    },
}

/// Chunk size (64 KiB) for HTTP Range reads so packed R-tree traversal stays minimal.
const HTTP_RANGE_BLOCK_SIZE: u64 = 65_536;
const MAX_CACHED_HTTP_BLOCKS: usize = 256;

/// FlatGeobuf vector store supporting local files and SSRF-checked HTTP Range requests.
pub struct FlatGeobufStore {
    source: FgbSource,
    layer_name: String,
    schema: Arc<FeatureSchema>,
    feature_count: Option<u64>,
    native_bbox: Option<BBox2D>,
    has_spatial_index: bool,
}

impl std::fmt::Debug for FlatGeobufStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlatGeobufStore")
            .field("layer_name", &self.layer_name)
            .field("feature_count", &self.feature_count)
            .field("has_spatial_index", &self.has_spatial_index)
            .finish()
    }
}

impl FlatGeobufStore {
    /// Open a local `.fgb` file and inspect its FlatGeobuf header.
    pub fn open_local(path: impl AsRef<Path>) -> GsResult<Self> {
        let path_buf = path.as_ref().to_path_buf();
        if !path_buf.exists() {
            return Err(GsError::not_found(
                "flatgeobuf_file",
                path_buf.display().to_string(),
            ));
        }
        let file = File::open(&path_buf).map_err(|e| GsError::Store {
            message: format!("failed to open FlatGeobuf '{}': {e}", path_buf.display()),
        })?;
        let reader = FgbReader::open(BufReader::new(file)).map_err(|e| GsError::Store {
            message: format!("invalid FlatGeobuf header in '{}': {e}", path_buf.display()),
        })?;

        let default_name = path_buf
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("flatgeobuf")
            .to_owned();
        let (layer_name, schema, feature_count, native_bbox, has_spatial_index) =
            extract_fgb_metadata(&reader, &default_name);

        Ok(Self {
            source: FgbSource::Local(path_buf),
            layer_name,
            schema: Arc::new(schema),
            feature_count,
            native_bbox,
            has_spatial_index,
        })
    }

    /// Open a remote HTTP/HTTPS `.fgb` resource using HTTP Range requests, validated by `guard`.
    pub async fn open_http(url_str: &str, guard: Arc<dyn OutboundUrlGuard>) -> GsResult<Self> {
        let url = Url::parse(url_str).map_err(|e| {
            GsError::invalid_param("url", format!("invalid FlatGeobuf URL '{url_str}': {e}"))
        })?;
        guard.validate_url(&url)?;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| GsError::Store {
                message: format!("failed to build HTTP client: {e}"),
            })?;
        let block_cache = Arc::new(DashMap::new());

        let default_name = url
            .path_segments()
            .and_then(|mut s| s.next_back())
            .and_then(|seg| seg.strip_suffix(".fgb").or(Some(seg)))
            .filter(|s| !s.is_empty())
            .unwrap_or("flatgeobuf")
            .to_owned();

        let url_clone = url.clone();
        let client_clone = client.clone();
        let cache_clone = block_cache.clone();
        let handle = tokio::runtime::Handle::current();

        let (layer_name, schema, feature_count, native_bbox, has_spatial_index) =
            tokio::task::spawn_blocking(move || -> GsResult<_> {
                let range_reader =
                    HttpRangeSeekReader::new(url_clone, client_clone, cache_clone, handle)?;
                let reader = FgbReader::open(range_reader).map_err(|e| GsError::Store {
                    message: format!("failed to read remote FlatGeobuf header: {e}"),
                })?;
                Ok(extract_fgb_metadata(&reader, &default_name))
            })
            .await
            .map_err(|e| GsError::internal(format!("FlatGeobuf header task panicked: {e}")))??;

        Ok(Self {
            source: FgbSource::HttpRange {
                url,
                client,
                guard,
                block_cache,
            },
            layer_name,
            schema: Arc::new(schema),
            feature_count,
            native_bbox,
            has_spatial_index,
        })
    }

    fn ensure_layer(&self, native_name: &str) -> GsResult<()> {
        if native_name == self.layer_name {
            Ok(())
        } else {
            Err(GsError::not_found("layer", native_name))
        }
    }

    async fn read_candidates(&self, bbox: Option<BBox2D>) -> GsResult<Vec<Feature>> {
        match &self.source {
            FgbSource::Local(path) => {
                let p = path.clone();
                let has_idx = self.has_spatial_index;
                tokio::task::spawn_blocking(move || -> GsResult<Vec<Feature>> {
                    let file = File::open(&p).map_err(|e| GsError::Store {
                        message: format!("failed to open '{}': {e}", p.display()),
                    })?;
                    let reader =
                        FgbReader::open(BufReader::new(file)).map_err(|e| GsError::Store {
                            message: format!("failed to open FlatGeobuf: {e}"),
                        })?;
                    collect_fgb_features(reader, bbox, has_idx)
                })
                .await
                .map_err(|e| GsError::internal(format!("FlatGeobuf read task error: {e}")))?
            }
            FgbSource::HttpRange {
                url,
                client,
                guard,
                block_cache,
            } => {
                guard.validate_url(url)?;
                let url_c = url.clone();
                let client_c = client.clone();
                let cache_c = block_cache.clone();
                let has_idx = self.has_spatial_index;
                let handle = tokio::runtime::Handle::current();
                tokio::task::spawn_blocking(move || -> GsResult<Vec<Feature>> {
                    let range_reader = HttpRangeSeekReader::new(url_c, client_c, cache_c, handle)?;
                    let reader = FgbReader::open(range_reader).map_err(|e| GsError::Store {
                        message: format!("failed to open remote FlatGeobuf: {e}"),
                    })?;
                    collect_fgb_features(reader, bbox, has_idx)
                })
                .await
                .map_err(|e| GsError::internal(format!("FlatGeobuf HTTP read task error: {e}")))?
            }
        }
    }
}

fn extract_fgb_metadata<R: Read>(
    reader: &FgbReader<R>,
    default_name: &str,
) -> (String, FeatureSchema, Option<u64>, Option<BBox2D>, bool) {
    let header = reader.header();
    let layer_name = header
        .name()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_name)
        .to_owned();

    let geom_type = match header.geometry_type() {
        FgbGeomType::Point => GeometryType::Point,
        FgbGeomType::LineString => GeometryType::LineString,
        FgbGeomType::Polygon => GeometryType::Polygon,
        FgbGeomType::MultiPoint => GeometryType::MultiPoint,
        FgbGeomType::MultiLineString => GeometryType::MultiLineString,
        FgbGeomType::MultiPolygon => GeometryType::MultiPolygon,
        FgbGeomType::GeometryCollection => GeometryType::GeometryCollection,
        _ => GeometryType::Geometry,
    };

    let crs = header.crs().and_then(|c| {
        let code = c.code();
        if code > 0 {
            let org = c.org().unwrap_or("EPSG");
            Some(CrsRef::new(org, code.to_string()))
        } else {
            None
        }
    });
    let srid = crs
        .as_ref()
        .and_then(CrsRef::epsg_code)
        .and_then(|c| i32::try_from(c).ok());

    let mut fields = Vec::new();
    if let Some(cols) = header.columns() {
        for i in 0..cols.len() {
            let col = cols.get(i);
            let ft = match col.type_() {
                ColumnType::Bool => FieldType::Boolean,
                ColumnType::Byte
                | ColumnType::UByte
                | ColumnType::Short
                | ColumnType::UShort
                | ColumnType::Int => FieldType::Int32,
                ColumnType::UInt | ColumnType::Long | ColumnType::ULong => FieldType::Int64,
                ColumnType::Float => FieldType::Float32,
                ColumnType::Double => FieldType::Float64,
                ColumnType::String => FieldType::String,
                ColumnType::Json => FieldType::Json,
                ColumnType::DateTime => FieldType::DateTime,
                ColumnType::Binary => FieldType::Binary,
                _ => FieldType::String,
            };
            let mut fd = FieldDef::new(col.name().to_owned(), ft);
            fd.nullable = col.nullable();
            fields.push(fd);
        }
    }
    fields.push(FieldDef::geometry("geometry", geom_type, srid));

    let mut schema = FeatureSchema::new(layer_name.clone(), fields);
    schema.native_crs = crs.or_else(|| Some(CrsRef::epsg(4326)));

    let feature_count = if header.features_count() > 0 {
        Some(header.features_count())
    } else {
        None
    };

    let native_bbox = header.envelope().and_then(|env| {
        if env.len() >= 4 {
            BBox2D::new(env.get(0), env.get(1), env.get(2), env.get(3))
        } else {
            None
        }
    });

    let has_index = header.index_node_size() > 0 && header.features_count() > 0;
    (layer_name, schema, feature_count, native_bbox, has_index)
}

fn collect_fgb_features<R: Read + Seek>(
    reader: FgbReader<R>,
    bbox: Option<BBox2D>,
    has_spatial_index: bool,
) -> GsResult<Vec<Feature>> {
    let mut iter = match (bbox, has_spatial_index) {
        (Some(bb), true) => reader
            .select_bbox(bb.min_x, bb.min_y, bb.max_x, bb.max_y)
            .map_err(|e| GsError::Store {
                message: format!("FlatGeobuf spatial index query failed: {e}"),
            })?,
        _ => reader.select_all().map_err(|e| GsError::Store {
            message: format!("FlatGeobuf sequential scan failed: {e}"),
        })?,
    };

    let mut out = Vec::new();
    let mut seq = 1usize;
    while let Some(fgb_feat) = iter.next().map_err(|e| GsError::Store {
        message: format!("FlatGeobuf feature decode error: {e}"),
    })? {
        let mut geom_builder = GeoTypesBuilder::default();
        let geometry = if fgb_feat.geometry().is_some() {
            fgb_feat
                .process_geom(&mut geom_builder)
                .map_err(|e| GsError::Store {
                    message: format!("FlatGeobuf geometry conversion error: {e}"),
                })?;
            geom_builder.into_geometry()
        } else {
            None
        };

        let mut prop_collector = PropertyCollector::default();
        fgb_feat
            .process_properties(&mut prop_collector)
            .map_err(|e| GsError::Store {
                message: format!("FlatGeobuf properties decode error: {e}"),
            })?;

        let id = prop_collector
            .props
            .get("id")
            .and_then(PropertyValue::as_str)
            .map_or_else(|| seq.to_string(), ToOwned::to_owned);
        seq += 1;
        out.push(Feature {
            id,
            geometry,
            properties: prop_collector.props,
        });
    }
    Ok(out)
}

/// Custom `geozero::GeomProcessor` converting FlatGeobuf geometries directly to `geo_types::Geometry<f64>`.
#[derive(Default)]
struct GeoTypesBuilder {
    coords: Vec<Coord<f64>>,
    lines: Vec<LineString<f64>>,
    rings: Vec<LineString<f64>>,
    polys: Vec<Polygon<f64>>,
    points: Vec<Point<f64>>,
    collection: Vec<Geometry<f64>>,
    in_multipoint: bool,
    in_multilinestring: bool,
    in_polygon: bool,
    in_multipolygon: bool,
    in_collection: bool,
    result: Option<Geometry<f64>>,
}

impl GeoTypesBuilder {
    fn emit(&mut self, geom: Geometry<f64>) {
        if self.in_collection {
            self.collection.push(geom);
        } else {
            self.result = Some(geom);
        }
    }

    fn into_geometry(self) -> Option<Geometry<f64>> {
        self.result
    }
}

impl GeomProcessor for GeoTypesBuilder {
    fn xy(&mut self, x: f64, y: f64, _idx: usize) -> flatgeobuf::geozero::error::Result<()> {
        if self.in_multipoint {
            self.points.push(Point::new(x, y));
        } else {
            self.coords.push(Coord { x, y });
        }
        Ok(())
    }

    fn point_begin(&mut self, _idx: usize) -> flatgeobuf::geozero::error::Result<()> {
        self.coords.clear();
        Ok(())
    }

    fn point_end(&mut self, _idx: usize) -> flatgeobuf::geozero::error::Result<()> {
        if let Some(c) = self.coords.pop() {
            self.emit(Geometry::Point(Point(c)));
        }
        Ok(())
    }

    fn multipoint_begin(
        &mut self,
        size: usize,
        _idx: usize,
    ) -> flatgeobuf::geozero::error::Result<()> {
        self.in_multipoint = true;
        self.points = Vec::with_capacity(size);
        Ok(())
    }

    fn multipoint_end(&mut self, _idx: usize) -> flatgeobuf::geozero::error::Result<()> {
        self.in_multipoint = false;
        let pts = std::mem::take(&mut self.points);
        self.emit(Geometry::MultiPoint(MultiPoint::new(pts)));
        Ok(())
    }

    fn linestring_begin(
        &mut self,
        _tagged: bool,
        size: usize,
        _idx: usize,
    ) -> flatgeobuf::geozero::error::Result<()> {
        self.coords = Vec::with_capacity(size);
        Ok(())
    }

    fn linestring_end(
        &mut self,
        tagged: bool,
        _idx: usize,
    ) -> flatgeobuf::geozero::error::Result<()> {
        let ls = LineString::new(std::mem::take(&mut self.coords));
        if tagged {
            self.emit(Geometry::LineString(ls));
        } else if self.in_polygon {
            self.rings.push(ls);
        } else if self.in_multilinestring {
            self.lines.push(ls);
        }
        Ok(())
    }

    fn multilinestring_begin(
        &mut self,
        size: usize,
        _idx: usize,
    ) -> flatgeobuf::geozero::error::Result<()> {
        self.in_multilinestring = true;
        self.lines = Vec::with_capacity(size);
        Ok(())
    }

    fn multilinestring_end(&mut self, _idx: usize) -> flatgeobuf::geozero::error::Result<()> {
        self.in_multilinestring = false;
        let lines = std::mem::take(&mut self.lines);
        self.emit(Geometry::MultiLineString(MultiLineString::new(lines)));
        Ok(())
    }

    fn polygon_begin(
        &mut self,
        _tagged: bool,
        size: usize,
        _idx: usize,
    ) -> flatgeobuf::geozero::error::Result<()> {
        self.in_polygon = true;
        self.rings = Vec::with_capacity(size);
        Ok(())
    }

    fn polygon_end(&mut self, tagged: bool, _idx: usize) -> flatgeobuf::geozero::error::Result<()> {
        self.in_polygon = false;
        let mut rings = std::mem::take(&mut self.rings);
        let poly = if rings.is_empty() {
            Polygon::new(LineString::new(Vec::new()), Vec::new())
        } else {
            let ext = rings.remove(0);
            Polygon::new(ext, rings)
        };
        if tagged && !self.in_multipolygon {
            self.emit(Geometry::Polygon(poly));
        } else {
            self.polys.push(poly);
        }
        Ok(())
    }

    fn multipolygon_begin(
        &mut self,
        size: usize,
        _idx: usize,
    ) -> flatgeobuf::geozero::error::Result<()> {
        self.in_multipolygon = true;
        self.polys = Vec::with_capacity(size);
        Ok(())
    }

    fn multipolygon_end(&mut self, _idx: usize) -> flatgeobuf::geozero::error::Result<()> {
        self.in_multipolygon = false;
        let polys = std::mem::take(&mut self.polys);
        self.emit(Geometry::MultiPolygon(MultiPolygon::new(polys)));
        Ok(())
    }

    fn geometrycollection_begin(
        &mut self,
        size: usize,
        _idx: usize,
    ) -> flatgeobuf::geozero::error::Result<()> {
        self.in_collection = true;
        self.collection = Vec::with_capacity(size);
        Ok(())
    }

    fn geometrycollection_end(&mut self, _idx: usize) -> flatgeobuf::geozero::error::Result<()> {
        self.in_collection = false;
        let items = std::mem::take(&mut self.collection);
        self.result = Some(Geometry::GeometryCollection(GeometryCollection::new_from(
            items,
        )));
        Ok(())
    }
}

#[derive(Default)]
struct PropertyCollector {
    props: BTreeMap<String, PropertyValue>,
}

impl PropertyProcessor for PropertyCollector {
    fn property(
        &mut self,
        _idx: usize,
        name: &str,
        value: &ColumnValue<'_>,
    ) -> flatgeobuf::geozero::error::Result<bool> {
        let pv = match value {
            ColumnValue::Byte(v) => PropertyValue::Int(i64::from(*v)),
            ColumnValue::UByte(v) => PropertyValue::Int(i64::from(*v)),
            ColumnValue::Bool(v) => PropertyValue::Bool(*v),
            ColumnValue::Short(v) => PropertyValue::Int(i64::from(*v)),
            ColumnValue::UShort(v) => PropertyValue::Int(i64::from(*v)),
            ColumnValue::Int(v) => PropertyValue::Int(i64::from(*v)),
            ColumnValue::UInt(v) => PropertyValue::Int(i64::from(*v)),
            ColumnValue::Long(v) => PropertyValue::Int(*v),
            ColumnValue::ULong(v) => i64::try_from(*v)
                .map_or_else(|_| PropertyValue::Float(*v as f64), PropertyValue::Int),
            ColumnValue::Float(v) => PropertyValue::Float(f64::from(*v)),
            ColumnValue::Double(v) => PropertyValue::Float(*v),
            ColumnValue::String(s) => PropertyValue::String((*s).to_owned()),
            ColumnValue::Json(s) => serde_json::from_str::<Value>(s).map_or_else(
                |_| PropertyValue::String((*s).to_owned()),
                PropertyValue::Json,
            ),
            ColumnValue::DateTime(s) => DateTime::parse_from_rfc3339(s).map_or_else(
                |_| PropertyValue::String((*s).to_owned()),
                |dt| PropertyValue::DateTime(dt.with_timezone(&chrono::Utc)),
            ),
            ColumnValue::Binary(b) => PropertyValue::Bytes(b.to_vec()),
        };
        self.props.insert(name.to_owned(), pv);
        Ok(false)
    }
}

/// Seekable HTTP Range reader backed by 64 KiB cached blocks so `FgbReader::select_bbox`
/// traverses remote FlatGeobuf Hilbert R-trees with minimal round trips (`VEC-23`).
struct HttpRangeSeekReader {
    url: Url,
    client: reqwest::Client,
    cache: Arc<DashMap<u64, bytes::Bytes>>,
    handle: tokio::runtime::Handle,
    total_len: u64,
    pos: u64,
}

impl HttpRangeSeekReader {
    fn new(
        url: Url,
        client: reqwest::Client,
        cache: Arc<DashMap<u64, bytes::Bytes>>,
        handle: tokio::runtime::Handle,
    ) -> GsResult<Self> {
        let total_len =
            handle.block_on(async {
                let resp = client.head(url.clone()).send().await.map_err(|e| {
                    GsError::ExternalService {
                        message: format!("HTTP HEAD failed for '{url}': {e}"),
                    }
                })?;
                if !resp.status().is_success() {
                    return Err(GsError::ExternalService {
                        message: format!("HTTP HEAD returned {} for '{url}'", resp.status()),
                    });
                }
                let len = resp
                    .headers()
                    .get(reqwest::header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(u64::MAX / 2);
                Ok(len)
            })?;
        Ok(Self {
            url,
            client,
            cache,
            handle,
            total_len,
            pos: 0,
        })
    }

    fn fetch_block(&self, block_idx: u64) -> io::Result<bytes::Bytes> {
        if let Some(hit) = self.cache.get(&block_idx) {
            return Ok(hit.value().clone());
        }
        let start = block_idx.saturating_mul(HTTP_RANGE_BLOCK_SIZE);
        let end = start
            .saturating_add(HTTP_RANGE_BLOCK_SIZE - 1)
            .min(self.total_len.saturating_sub(1));
        let range_hdr = format!("bytes={start}-{end}");
        let url = self.url.clone();
        let client = self.client.clone();
        let bytes = self.handle.block_on(async move {
            let resp = client
                .get(url)
                .header(reqwest::header::RANGE, range_hdr)
                .send()
                .await
                .map_err(|e| io::Error::other(e.to_string()))?;
            if !resp.status().is_success() && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT
            {
                return Err(io::Error::other(format!(
                    "HTTP Range read failed with status {}",
                    resp.status()
                )));
            }
            resp.bytes()
                .await
                .map_err(|e| io::Error::other(e.to_string()))
        })?;
        if self.cache.len() >= MAX_CACHED_HTTP_BLOCKS {
            self.cache.clear();
        }
        self.cache.insert(block_idx, bytes.clone());
        Ok(bytes)
    }
}

impl Read for HttpRangeSeekReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.total_len {
            return Ok(0);
        }
        let block_idx = self.pos / HTTP_RANGE_BLOCK_SIZE;
        let offset_in_block = (self.pos % HTTP_RANGE_BLOCK_SIZE) as usize;
        let block = self.fetch_block(block_idx)?;
        if offset_in_block >= block.len() {
            return Ok(0);
        }
        let avail = &block[offset_in_block..];
        let to_copy = buf.len().min(avail.len());
        buf[..to_copy].copy_from_slice(&avail[..to_copy]);
        self.pos += to_copy as u64;
        Ok(to_copy)
    }
}

impl Seek for HttpRangeSeekReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(off) => i128::from(off),
            SeekFrom::Current(delta) => i128::from(self.pos) + i128::from(delta),
            SeekFrom::End(delta) => i128::from(self.total_len) + i128::from(delta),
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot seek before start of FlatGeobuf HTTP stream",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

/// Helper to write features into a spatial-indexed FlatGeobuf `.fgb` file (useful for exports & tests).
pub fn write_features_to_fgb(
    path: impl AsRef<Path>,
    schema: &FeatureSchema,
    features: &[Feature],
) -> GsResult<()> {
    let fgb_gtype = match schema.geometry_type.unwrap_or(GeometryType::Geometry) {
        GeometryType::Point => FgbGeomType::Point,
        GeometryType::LineString => FgbGeomType::LineString,
        GeometryType::Polygon => FgbGeomType::Polygon,
        GeometryType::MultiPoint => FgbGeomType::MultiPoint,
        GeometryType::MultiLineString => FgbGeomType::MultiLineString,
        GeometryType::MultiPolygon => FgbGeomType::MultiPolygon,
        GeometryType::GeometryCollection => FgbGeomType::GeometryCollection,
        GeometryType::Geometry => FgbGeomType::Unknown,
    };

    let srid = schema
        .native_crs
        .as_ref()
        .and_then(CrsRef::epsg_code)
        .and_then(|c| i32::try_from(c).ok())
        .unwrap_or(4326);

    let opts = FgbWriterOptions {
        write_index: true,
        crs: flatgeobuf::FgbCrs {
            org: Some("EPSG"),
            code: srid,
            name: None,
            description: None,
            wkt: None,
            code_string: None,
        },
        ..FgbWriterOptions::default()
    };

    let mut writer =
        FgbWriter::create_with_options(&schema.native_name, fgb_gtype, opts).map_err(|e| {
            GsError::Store {
                message: format!("failed to initialize FgbWriter: {e}"),
            }
        })?;

    let attr_fields: Vec<&FieldDef> = schema
        .fields
        .iter()
        .filter(|f| !f.field_type.is_geometry())
        .collect();

    for f in &attr_fields {
        let ct = match f.field_type {
            FieldType::Boolean => ColumnType::Bool,
            FieldType::Int32 => ColumnType::Int,
            FieldType::Int64 => ColumnType::Long,
            FieldType::Float32 => ColumnType::Float,
            FieldType::Float64 | FieldType::Decimal => ColumnType::Double,
            FieldType::Binary => ColumnType::Binary,
            FieldType::DateTime => ColumnType::DateTime,
            FieldType::Json => ColumnType::Json,
            _ => ColumnType::String,
        };
        writer.add_column(&f.name, ct, |_, col| {
            col.nullable = f.nullable;
        });
    }

    for (idx, feat) in features.iter().enumerate() {
        writer
            .feature_begin(idx as u64)
            .map_err(|e| GsError::Store {
                message: format!("FgbWriter feature_begin failed: {e}"),
            })?;
        writer.properties_begin().map_err(|e| GsError::Store {
            message: format!("FgbWriter properties_begin failed: {e}"),
        })?;
        for (col_idx, fdef) in attr_fields.iter().enumerate() {
            if let Some(val) = feat.properties.get(&fdef.name) {
                match val {
                    PropertyValue::Null => {}
                    PropertyValue::Bool(b) => {
                        let _ = writer.property(col_idx, &fdef.name, &ColumnValue::Bool(*b));
                    }
                    PropertyValue::Int(i) => {
                        if fdef.field_type == FieldType::Int32 {
                            let _ =
                                writer.property(col_idx, &fdef.name, &ColumnValue::Int(*i as i32));
                        } else {
                            let _ = writer.property(col_idx, &fdef.name, &ColumnValue::Long(*i));
                        }
                    }
                    PropertyValue::Float(fl) => {
                        if fdef.field_type == FieldType::Float32 {
                            let _ = writer.property(
                                col_idx,
                                &fdef.name,
                                &ColumnValue::Float(*fl as f32),
                            );
                        } else {
                            let _ = writer.property(col_idx, &fdef.name, &ColumnValue::Double(*fl));
                        }
                    }
                    PropertyValue::String(s) => {
                        let _ = writer.property(col_idx, &fdef.name, &ColumnValue::String(s));
                    }
                    PropertyValue::Bytes(b) => {
                        let _ = writer.property(col_idx, &fdef.name, &ColumnValue::Binary(b));
                    }
                    PropertyValue::Date(d) => {
                        let s = d.format("%Y-%m-%d").to_string();
                        let _ = writer.property(col_idx, &fdef.name, &ColumnValue::String(&s));
                    }
                    PropertyValue::DateTime(dt) => {
                        let s = dt.to_rfc3339();
                        let _ = writer.property(col_idx, &fdef.name, &ColumnValue::DateTime(&s));
                    }
                    PropertyValue::Uuid(u) => {
                        let s = u.to_string();
                        let _ = writer.property(col_idx, &fdef.name, &ColumnValue::String(&s));
                    }
                    PropertyValue::Json(v) => {
                        let s = v.to_string();
                        let _ = writer.property(col_idx, &fdef.name, &ColumnValue::Json(&s));
                    }
                    PropertyValue::Array(_) => {
                        let s = val.to_json_value().to_string();
                        let _ = writer.property(col_idx, &fdef.name, &ColumnValue::String(&s));
                    }
                }
            }
        }
        writer.properties_end().map_err(|e| GsError::Store {
            message: format!("FgbWriter properties_end failed: {e}"),
        })?;
        writer.geometry_begin().map_err(|e| GsError::Store {
            message: format!("FgbWriter geometry_begin failed: {e}"),
        })?;
        if let Some(geom) = &feat.geometry {
            emit_geo_to_geozero(geom, &mut writer).map_err(|e| GsError::Store {
                message: format!("FgbWriter geometry emit failed: {e}"),
            })?;
        }
        writer.geometry_end().map_err(|e| GsError::Store {
            message: format!("FgbWriter geometry_end failed: {e}"),
        })?;
        writer.feature_end(idx as u64).map_err(|e| GsError::Store {
            message: format!("FgbWriter feature_end failed: {e}"),
        })?;
    }

    let file = File::create(path.as_ref()).map_err(|e| GsError::Store {
        message: format!("failed to create '{}': {e}", path.as_ref().display()),
    })?;
    let mut out = BufWriter::new(file);
    writer.write(&mut out).map_err(|e| GsError::Store {
        message: format!("FgbWriter write failed: {e}"),
    })?;
    Ok(())
}

fn emit_geo_to_geozero<P: GeomProcessor>(
    geom: &Geometry<f64>,
    p: &mut P,
) -> flatgeobuf::geozero::error::Result<()> {
    match geom {
        Geometry::Point(pt) => {
            p.point_begin(0)?;
            p.xy(pt.x(), pt.y(), 0)?;
            p.point_end(0)?;
        }
        Geometry::LineString(ls) => {
            p.linestring_begin(true, ls.0.len(), 0)?;
            for (i, c) in ls.0.iter().enumerate() {
                p.xy(c.x, c.y, i)?;
            }
            p.linestring_end(true, 0)?;
        }
        Geometry::Polygon(poly) => {
            let ring_count = 1 + poly.interiors().len();
            p.polygon_begin(true, ring_count, 0)?;
            p.linestring_begin(false, poly.exterior().0.len(), 0)?;
            for (i, c) in poly.exterior().0.iter().enumerate() {
                p.xy(c.x, c.y, i)?;
            }
            p.linestring_end(false, 0)?;
            for (ri, ring) in poly.interiors().iter().enumerate() {
                p.linestring_begin(false, ring.0.len(), ri + 1)?;
                for (i, c) in ring.0.iter().enumerate() {
                    p.xy(c.x, c.y, i)?;
                }
                p.linestring_end(false, ri + 1)?;
            }
            p.polygon_end(true, 0)?;
        }
        Geometry::MultiPoint(mp) => {
            p.multipoint_begin(mp.0.len(), 0)?;
            for (i, pt) in mp.0.iter().enumerate() {
                p.xy(pt.x(), pt.y(), i)?;
            }
            p.multipoint_end(0)?;
        }
        Geometry::MultiLineString(mls) => {
            p.multilinestring_begin(mls.0.len(), 0)?;
            for (li, ls) in mls.0.iter().enumerate() {
                p.linestring_begin(false, ls.0.len(), li)?;
                for (i, c) in ls.0.iter().enumerate() {
                    p.xy(c.x, c.y, i)?;
                }
                p.linestring_end(false, li)?;
            }
            p.multilinestring_end(0)?;
        }
        Geometry::MultiPolygon(mp) => {
            p.multipolygon_begin(mp.0.len(), 0)?;
            for (pi, poly) in mp.0.iter().enumerate() {
                p.polygon_begin(false, 1 + poly.interiors().len(), pi)?;
                p.linestring_begin(false, poly.exterior().0.len(), 0)?;
                for (i, c) in poly.exterior().0.iter().enumerate() {
                    p.xy(c.x, c.y, i)?;
                }
                p.linestring_end(false, 0)?;
                for (ri, ring) in poly.interiors().iter().enumerate() {
                    p.linestring_begin(false, ring.0.len(), ri + 1)?;
                    for (i, c) in ring.0.iter().enumerate() {
                        p.xy(c.x, c.y, i)?;
                    }
                    p.linestring_end(false, ri + 1)?;
                }
                p.polygon_end(false, pi)?;
            }
            p.multipolygon_end(0)?;
        }
        Geometry::GeometryCollection(gc) => {
            p.geometrycollection_begin(gc.0.len(), 0)?;
            for item in &gc.0 {
                emit_geo_to_geozero(item, p)?;
            }
            p.geometrycollection_end(0)?;
        }
        Geometry::Rect(r) => emit_geo_to_geozero(&Geometry::Polygon(r.to_polygon()), p)?,
        Geometry::Triangle(t) => emit_geo_to_geozero(&Geometry::Polygon(t.to_polygon()), p)?,
        Geometry::Line(l) => emit_geo_to_geozero(
            &Geometry::LineString(LineString::new(vec![l.start, l.end])),
            p,
        )?,
    }
    Ok(())
}

#[async_trait]
impl VectorStore for FlatGeobufStore {
    fn store_type(&self) -> &'static str {
        store_types::FLATGEOBUF
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            spatial_filter_pushdown: self.has_spatial_index,
            fast_count: self.feature_count.is_some(),
            dimensions: true,
            ..StoreCapabilities::default()
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let start = Instant::now();
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some("FlatGeobuf-v3".to_owned()),
            message: format!(
                "FlatGeobuf layer '{}' ready (indexed={})",
                self.layer_name, self.has_spatial_index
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
            estimated_feature_count: self.feature_count,
            is_view: false,
        }])
    }

    async fn schema(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        ctx.check_cancelled()?;
        self.ensure_layer(native_name)?;
        Ok(Arc::clone(&self.schema))
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        ctx.check_cancelled()?;
        self.ensure_layer(&query.native_name)?;
        let candidates = self.read_candidates(query.bbox).await?;
        let (out_schema, matched) = apply_query_pipeline(ctx, &self.schema, candidates, query)?;
        Ok(features_to_stream(
            out_schema,
            matched,
            query.hints.batch_size,
        ))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        ctx.check_cancelled()?;
        self.ensure_layer(&query.native_name)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            if let Some(cnt) = self.feature_count {
                return Ok(cnt);
            }
        }
        let candidates = self.read_candidates(query.bbox).await?;
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        let (_, matched) = apply_query_pipeline(ctx, &self.schema, candidates, &q)?;
        Ok(matched.len() as u64)
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        ctx.check_cancelled()?;
        self.ensure_layer(&query.native_name)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            if let Some(bb) = self.native_bbox {
                return Ok(Some(bb));
            }
        }
        let candidates = self.read_candidates(query.bbox).await?;
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        q.include_geometry = true;
        let (_, matched) = apply_query_pipeline(ctx, &self.schema, candidates, &q)?;
        Ok(matched
            .iter()
            .filter_map(Feature::bbox)
            .reduce(|acc, b| acc.union(&b)))
    }

    async fn field_stats(
        &self,
        ctx: &RequestContext,
        native_name: &str,
        field: &str,
    ) -> GsResult<Option<FieldStats>> {
        ctx.check_cancelled()?;
        self.ensure_layer(native_name)?;
        let features = self.read_candidates(None).await?;
        Ok(Some(compute_field_stats(&features, field)))
    }
}

/// Factory for [`FlatGeobufStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct FlatGeobufStoreFactory;

#[async_trait]
impl StoreFactory for FlatGeobufStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("FlatGeobuf Vector Store")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "Local File Path".to_owned(),
                description: "Path to a local .fgb FlatGeobuf file (mutually exclusive with url)"
                    .to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "url".to_owned(),
                title: "HTTP Range URL".to_owned(),
                description:
                    "Remote HTTP/HTTPS URL to a cloud-native .fgb file supporting Range requests"
                        .to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::FLATGEOBUF.to_owned(),
            display_name: "FlatGeobuf".to_owned(),
            description: "Cloud-native FlatGeobuf reader (local & HTTP Range) using built-in packed Hilbert R-tree".to_owned(),
            kind: StoreKind::Vector,
            capabilities: StoreCapabilities {
                spatial_filter_pushdown: true,
                fast_count: true,
                dimensions: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![".fgb".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let has_local = extract_path_param(params, &["path", "url", "file"]).is_some();
        let has_http = params
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|s| s.starts_with("http://") || s.starts_with("https://"));
        if !has_local && !has_http {
            return Err(GsError::missing_param(
                "path",
                "FlatGeobuf requires either 'path' or 'url'",
            ));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        if let Some(url) = params
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        {
            let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
            let store = FlatGeobufStore::open_http(url, guard).await?;
            return Ok(StoreHandle::Vector(Arc::new(store)));
        }
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        Ok(StoreHandle::Vector(Arc::new(FlatGeobufStore::open_local(
            path,
        )?)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        match self.open(ctx, params).await? {
            StoreHandle::Vector(v) => v.test_connection(ctx).await,
            _ => Err(GsError::internal("unexpected store handle kind")),
        }
    }
}
