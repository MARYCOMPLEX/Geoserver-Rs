//! ESRI Shapefile vector store (`.shp`/`.shx`/`.dbf`/`.prj`/`.cpg`) (`VEC-16`..`VEC-20`).
//!
//! Features:
//! - Single `.shp` file OR directory-of-shapefiles multi-layer store (`VEC-20`).
//! - `.prj` CRS sniffing (`VEC-17`).
//! - `.cpg` codepage handling + automatic UTF-8 vs Chinese GBK/GB18030 detection (`VEC-18`).
//! - Lazily built and cached R-tree spatial index per shapefile (`VEC-19`).

use crate::common::query_eval::{apply_query_pipeline, features_to_stream};
use crate::common::{
    bbox_to_aabb, compute_field_stats, detect_crs_from_prj, extract_path_param, IndexedFeatureBBox,
};
use crate::store_types;
use async_trait::async_trait;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use geo_types::{
    Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon,
};
use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureSchema, FeatureStream, FieldDef, FieldStats, FieldType,
    JsonSchemaParamBuilder, NativeLayerMeta, ParamFieldDescriptor, PropertyValue,
    StoreCapabilities, StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind, VectorQuery,
    VectorStore,
};
use parking_lot::RwLock;
use rstar::RTree;
use serde_json::Value;
use shapefile::dbase::{self, FieldValue};
use shapefile::{PolygonRing, Shape, ShapeType};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone)]
struct LoadedShapefile {
    schema: Arc<FeatureSchema>,
    features: Vec<Feature>,
    rtree: RTree<IndexedFeatureBBox>,
    bbox: Option<BBox2D>,
    encoding_used: String,
}

#[derive(Debug)]
struct ShapefileEntry {
    shp_path: PathBuf,
    loaded: RwLock<Option<Arc<LoadedShapefile>>>,
}

/// Pure-Rust ESRI Shapefile store supporting single files and directories of shapefiles.
#[derive(Debug)]
pub struct ShapefileStore {
    root_path: PathBuf,
    encoding_override: Option<String>,
    layers: BTreeMap<String, ShapefileEntry>,
}

impl ShapefileStore {
    /// Open a single `.shp` file or a directory containing one or more `.shp` files.
    pub fn open(path: impl AsRef<Path>) -> GsResult<Self> {
        Self::open_with_encoding(path, None)
    }

    /// Open a shapefile (or directory) with an optional explicit charset override (e.g. `"GBK"`, `"UTF-8"`).
    pub fn open_with_encoding(
        path: impl AsRef<Path>,
        encoding_override: Option<String>,
    ) -> GsResult<Self> {
        let root_path = path.as_ref().to_path_buf();
        if !root_path.exists() {
            return Err(GsError::not_found(
                "shapefile_path",
                root_path.display().to_string(),
            ));
        }

        let mut layers = BTreeMap::new();
        if root_path.is_dir() {
            let entries = fs::read_dir(&root_path).map_err(|e| GsError::Store {
                message: format!(
                    "failed to scan shapefile directory '{}': {e}",
                    root_path.display()
                ),
            })?;
            for entry in entries {
                let entry = entry.map_err(|e| GsError::Store {
                    message: format!("directory read error: {e}"),
                })?;
                let p = entry.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("shp"))
                {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        layers.insert(
                            stem.to_owned(),
                            ShapefileEntry {
                                shp_path: p,
                                loaded: RwLock::new(None),
                            },
                        );
                    }
                }
            }
        } else {
            let stem = root_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("shapefile")
                .to_owned();
            layers.insert(
                stem,
                ShapefileEntry {
                    shp_path: root_path.clone(),
                    loaded: RwLock::new(None),
                },
            );
        }

        Ok(Self {
            root_path,
            encoding_override,
            layers,
        })
    }

    fn load_layer(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<LoadedShapefile>> {
        let entry = self
            .layers
            .get(native_name)
            .or_else(|| {
                self.layers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(native_name))
                    .map(|(_, v)| v)
            })
            .or_else(|| {
                (!self.root_path.is_dir() && self.layers.len() == 1)
                    .then(|| self.layers.values().next())
                    .flatten()
            })
            .ok_or_else(|| GsError::not_found("layer", native_name))?;
        if let Some(cached) = entry.loaded.read().as_ref() {
            return Ok(Arc::clone(cached));
        }

        let loaded = Arc::new(read_shapefile_layer(
            ctx,
            &entry.shp_path,
            native_name,
            self.encoding_override.as_deref(),
        )?);
        *entry.loaded.write() = Some(Arc::clone(&loaded));
        Ok(loaded)
    }

    /// Return the resolved character encoding name used to decode the DBF of `native_name`.
    pub fn detected_encoding(&self, ctx: &RequestContext, native_name: &str) -> GsResult<String> {
        Ok(self.load_layer(ctx, native_name)?.encoding_used.clone())
    }
}

fn resolve_encoding_label(label: &str) -> Option<&'static encoding_rs::Encoding> {
    let norm = label
        .trim()
        .trim_start_matches('\u{feff}')
        .to_ascii_uppercase();
    match norm.as_str() {
        "UTF-8" | "UTF8" | "65001" | "CP65001" => Some(encoding_rs::UTF_8),
        "GBK" | "CP936" | "936" | "MS936" | "WINDOWS-936" | "GB2312" | "GB_2312" => {
            Some(encoding_rs::GBK)
        }
        "GB18030" | "54936" => Some(encoding_rs::GB18030),
        "BIG5" | "CP950" | "950" => Some(encoding_rs::BIG5),
        "SHIFT_JIS" | "SHIFT-JIS" | "SJIS" | "CP932" | "932" => Some(encoding_rs::SHIFT_JIS),
        "EUC-KR" | "CP949" | "949" => Some(encoding_rs::EUC_KR),
        "LATIN1" | "ISO-8859-1" | "ISO88591" | "WINDOWS-1252" | "CP1252" | "1252" => {
            Some(encoding_rs::WINDOWS_1252)
        }
        _ => encoding_rs::Encoding::for_label(norm.as_bytes()),
    }
}

/// Heuristic detector distinguishing UTF-8 vs GBK when `.cpg` is absent (`VEC-18`).
///
/// Inspects the DBF record data bytes (past the header):
/// - If all bytes are valid UTF-8, uses UTF-8.
/// - Otherwise, checks whether non-ASCII byte runs conform to GBK two-byte ranges
///   (`lead: 0x81..=0xFE`, `trail: 0x40..=0x7E | 0x80..=0xFE`) and selects `encoding_rs::GBK`.
fn detect_dbf_encoding(
    shp_path: &Path,
    dbf_path: &Path,
    override_label: Option<&str>,
) -> (&'static encoding_rs::Encoding, String) {
    if let Some(ov) = override_label {
        if let Some(enc) = resolve_encoding_label(ov) {
            return (enc, enc.name().to_owned());
        }
    }

    // 1. Check .cpg sidecar (case-insensitive extension fallback)
    for ext in ["cpg", "CPG"] {
        let cpg_path = shp_path.with_extension(ext);
        if let Ok(raw) = fs::read_to_string(&cpg_path) {
            if let Some(enc) = resolve_encoding_label(&raw) {
                return (enc, enc.name().to_owned());
            }
        }
    }

    // 2. Inspect DBF header Language Driver ID (byte 29) & sample record bytes
    if let Ok(bytes) = fs::read(dbf_path) {
        if bytes.len() >= 32 {
            let ldid = bytes[29];
            // Standard dBase LDID codes: 0x4D / 0x7A = Chinese GBK (CP936), 0x78 = Big5, 0x00 = unspecified
            if ldid == 0x4D || ldid == 0x7A {
                return (encoding_rs::GBK, "GBK".to_owned());
            }
            if ldid == 0x78 {
                return (encoding_rs::BIG5, "Big5".to_owned());
            }
            let header_len = u16::from_le_bytes([bytes[8], bytes[9]]) as usize;
            let body = bytes.get(header_len..).unwrap_or(&[]);
            // Strip trailing 0x1A EOF marker
            let body = body.strip_suffix(&[0x1A]).unwrap_or(body);
            if std::str::from_utf8(body).is_ok() {
                return (encoding_rs::UTF_8, "UTF-8".to_owned());
            }
            if looks_like_gbk(body) {
                return (encoding_rs::GBK, "GBK".to_owned());
            }
        }
    }

    (encoding_rs::UTF_8, "UTF-8".to_owned())
}

fn looks_like_gbk(bytes: &[u8]) -> bool {
    let mut i = 0usize;
    let mut gbk_pairs = 0usize;
    let mut invalid_bytes = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            i += 1;
        } else if (0x81..=0xFE).contains(&b) && i + 1 < bytes.len() {
            let b2 = bytes[i + 1];
            if (0x40..=0x7E).contains(&b2) || (0x80..=0xFE).contains(&b2) {
                gbk_pairs += 1;
                i += 2;
            } else {
                invalid_bytes += 1;
                i += 1;
            }
        } else {
            invalid_bytes += 1;
            i += 1;
        }
    }
    gbk_pairs > 0 && invalid_bytes == 0
}

fn read_shapefile_layer(
    ctx: &RequestContext,
    shp_path: &Path,
    native_name: &str,
    encoding_override: Option<&str>,
) -> GsResult<LoadedShapefile> {
    ctx.check_cancelled()?;
    let dbf_path = find_sidecar(shp_path, &["dbf", "DBF"]).ok_or_else(|| GsError::Store {
        message: format!("missing .dbf attribute table for '{}'", shp_path.display()),
    })?;

    let (enc, enc_name) = detect_dbf_encoding(shp_path, &dbf_path, encoding_override);

    let shape_reader = shapefile::ShapeReader::from_path(shp_path).map_err(|e| GsError::Store {
        message: format!("failed to open shapefile '{}': {e}", shp_path.display()),
    })?;
    let shp_header = *shape_reader.header();

    let dbf_file = File::open(&dbf_path).map_err(|e| GsError::Store {
        message: format!("failed to open DBF '{}': {e}", dbf_path.display()),
    })?;
    let dbase_reader = dbase::ReaderBuilder::new()
        .with_encoding(dbase::encoding::EncodingRs::from(enc))
        .build(BufReader::new(dbf_file))
        .map_err(|e| GsError::Store {
            message: format!("failed to parse DBF '{}': {e}", dbf_path.display()),
        })?;

    // Extract DBF field definitions before reading records
    let mut fields: Vec<FieldDef> = dbase_reader
        .fields()
        .iter()
        .filter(|fi| fi.name() != "DeletionFlag")
        .map(|fi| {
            let ft = match fi.field_type() {
                dbase::FieldType::Character | dbase::FieldType::Memo => FieldType::String,
                dbase::FieldType::Logical => FieldType::Boolean,
                dbase::FieldType::Integer => FieldType::Int64,
                dbase::FieldType::Numeric => {
                    if fi.length() > 0 && dbf_field_is_float(fi) {
                        FieldType::Float64
                    } else {
                        FieldType::Int64
                    }
                }
                dbase::FieldType::Float | dbase::FieldType::Double | dbase::FieldType::Currency => {
                    FieldType::Float64
                }
                dbase::FieldType::Date => FieldType::Date,
                dbase::FieldType::DateTime => FieldType::DateTime,
            };
            let mut fd = FieldDef::new(fi.name().to_owned(), ft);
            fd.max_length = Some(usize::from(fi.length()));
            fd
        })
        .collect();

    // Detect CRS from .prj sidecar (`VEC-17`)
    let crs = find_sidecar(shp_path, &["prj", "PRJ"])
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|wkt| detect_crs_from_prj(&wkt));
    let srid = crs
        .as_ref()
        .and_then(CrsRef::epsg_code)
        .and_then(|c| i32::try_from(c).ok());

    let geom_type = shape_type_to_geom_type(shp_header.shape_type);
    fields.push(FieldDef::geometry("the_geom", geom_type, srid));

    let mut reader = shapefile::Reader::new(shape_reader, dbase_reader);
    let mut features = Vec::new();
    for (idx, item) in reader.iter_shapes_and_records().enumerate() {
        if idx % 128 == 0 {
            ctx.check_cancelled()?;
        }
        let (shape, record) = item.map_err(|e| GsError::Store {
            message: format!(
                "failed to read shapefile record {} in '{}': {e}",
                idx + 1,
                shp_path.display()
            ),
        })?;
        let geom = shape_to_geo_geometry(shape);
        let mut properties = BTreeMap::new();
        for (name, val) in record.into_iter() {
            properties.insert(name, dbase_value_to_property(val));
        }
        features.push(Feature {
            id: format!("{}.{}", native_name, idx + 1),
            geometry: geom,
            properties,
        });
    }

    // Refine Numeric field types if fractional values appeared in actual data
    for fdef in &mut fields {
        if fdef.field_type == FieldType::Int64 {
            let has_float = features
                .iter()
                .any(|f| matches!(f.properties.get(&fdef.name), Some(PropertyValue::Float(_))));
            if has_float {
                fdef.field_type = FieldType::Float64;
            }
        }
    }

    let mut schema = FeatureSchema::new(native_name, fields);
    schema.native_crs = crs;

    let bbox = features
        .iter()
        .filter_map(Feature::bbox)
        .reduce(|acc, b| acc.union(&b))
        .or_else(|| {
            BBox2D::new(
                shp_header.bbox.min.x,
                shp_header.bbox.min.y,
                shp_header.bbox.max.x,
                shp_header.bbox.max.y,
            )
        });

    let items: Vec<IndexedFeatureBBox> = features
        .iter()
        .enumerate()
        .filter_map(|(idx, f)| {
            f.bbox().map(|bb| IndexedFeatureBBox {
                index: idx,
                bbox: bb,
            })
        })
        .collect();
    let rtree = RTree::bulk_load(items);

    Ok(LoadedShapefile {
        schema: Arc::new(schema),
        features,
        rtree,
        bbox,
        encoding_used: enc_name,
    })
}

fn dbf_field_is_float(fi: &dbase::FieldInfo) -> bool {
    // dbase::FieldInfo formats decimal count in Debug or via field type; numeric decimals are refined from values too.
    matches!(
        fi.field_type(),
        dbase::FieldType::Float | dbase::FieldType::Double | dbase::FieldType::Currency
    )
}

fn find_sidecar(shp_path: &Path, exts: &[&str]) -> Option<PathBuf> {
    for ext in exts {
        let cand = shp_path.with_extension(ext);
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}

fn shape_type_to_geom_type(st: ShapeType) -> GeometryType {
    match st {
        ShapeType::Point | ShapeType::PointM | ShapeType::PointZ => GeometryType::Point,
        ShapeType::Polyline | ShapeType::PolylineM | ShapeType::PolylineZ => {
            GeometryType::MultiLineString
        }
        ShapeType::Polygon | ShapeType::PolygonM | ShapeType::PolygonZ => {
            GeometryType::MultiPolygon
        }
        ShapeType::Multipoint | ShapeType::MultipointM | ShapeType::MultipointZ => {
            GeometryType::MultiPoint
        }
        ShapeType::NullShape | ShapeType::Multipatch => GeometryType::Geometry,
    }
}

fn dbase_value_to_property(val: FieldValue) -> PropertyValue {
    match val {
        FieldValue::Character(Some(s)) => PropertyValue::String(s),
        FieldValue::Character(None) => PropertyValue::Null,
        FieldValue::Numeric(Some(f)) => {
            if f.is_finite() && f.fract() == 0.0 && f >= (i64::MIN as f64) && f <= (i64::MAX as f64)
            {
                PropertyValue::Int(f as i64)
            } else {
                PropertyValue::Float(f)
            }
        }
        FieldValue::Numeric(None) => PropertyValue::Null,
        FieldValue::Logical(Some(b)) => PropertyValue::Bool(b),
        FieldValue::Logical(None) => PropertyValue::Null,
        FieldValue::Date(Some(d)) => NaiveDate::from_ymd_opt(d.year() as i32, d.month(), d.day())
            .map_or(PropertyValue::Null, PropertyValue::Date),
        FieldValue::Date(None) => PropertyValue::Null,
        FieldValue::Float(Some(f)) => PropertyValue::Float(f64::from(f)),
        FieldValue::Float(None) => PropertyValue::Null,
        FieldValue::Integer(i) => PropertyValue::Int(i64::from(i)),
        FieldValue::Currency(c) | FieldValue::Double(c) => PropertyValue::Float(c),
        FieldValue::DateTime(dt) => {
            let d = dt.date();
            let t = dt.time();
            if let (Some(nd), Some(nt)) = (
                NaiveDate::from_ymd_opt(d.year() as i32, d.month(), d.day()),
                NaiveTime::from_hms_opt(t.hours(), t.minutes(), t.seconds()),
            ) {
                let ndt = NaiveDateTime::new(nd, nt);
                PropertyValue::DateTime(Utc.from_utc_datetime(&ndt))
            } else {
                PropertyValue::Null
            }
        }
        FieldValue::Memo(s) => PropertyValue::String(s),
    }
}

fn shape_to_geo_geometry(shape: Shape) -> Option<Geometry<f64>> {
    match shape {
        Shape::NullShape => None,
        Shape::Point(p) => Some(Geometry::Point(Point::new(p.x, p.y))),
        Shape::PointM(p) => Some(Geometry::Point(Point::new(p.x, p.y))),
        Shape::PointZ(p) => Some(Geometry::Point(Point::new(p.x, p.y))),
        Shape::Multipoint(mp) => Some(Geometry::MultiPoint(MultiPoint::new(
            mp.points().iter().map(|p| Point::new(p.x, p.y)).collect(),
        ))),
        Shape::MultipointM(mp) => Some(Geometry::MultiPoint(MultiPoint::new(
            mp.points().iter().map(|p| Point::new(p.x, p.y)).collect(),
        ))),
        Shape::MultipointZ(mp) => Some(Geometry::MultiPoint(MultiPoint::new(
            mp.points().iter().map(|p| Point::new(p.x, p.y)).collect(),
        ))),
        Shape::Polyline(pl) => polyline_parts_to_geo(
            pl.parts()
                .iter()
                .map(|part| part.iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                .collect(),
        ),
        Shape::PolylineM(pl) => polyline_parts_to_geo(
            pl.parts()
                .iter()
                .map(|part| part.iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                .collect(),
        ),
        Shape::PolylineZ(pl) => polyline_parts_to_geo(
            pl.parts()
                .iter()
                .map(|part| part.iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                .collect(),
        ),
        Shape::Polygon(poly) => polygon_rings_to_geo(
            poly.rings()
                .iter()
                .map(|r| match r {
                    PolygonRing::Outer(pts) => {
                        (true, pts.iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                    }
                    PolygonRing::Inner(pts) => (
                        false,
                        pts.iter().map(|p| Coord { x: p.x, y: p.y }).collect(),
                    ),
                })
                .collect(),
        ),
        Shape::PolygonM(poly) => polygon_rings_to_geo(
            poly.rings()
                .iter()
                .map(|r| match r {
                    PolygonRing::Outer(pts) => {
                        (true, pts.iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                    }
                    PolygonRing::Inner(pts) => (
                        false,
                        pts.iter().map(|p| Coord { x: p.x, y: p.y }).collect(),
                    ),
                })
                .collect(),
        ),
        Shape::PolygonZ(poly) => polygon_rings_to_geo(
            poly.rings()
                .iter()
                .map(|r| match r {
                    PolygonRing::Outer(pts) => {
                        (true, pts.iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                    }
                    PolygonRing::Inner(pts) => (
                        false,
                        pts.iter().map(|p| Coord { x: p.x, y: p.y }).collect(),
                    ),
                })
                .collect(),
        ),
        Shape::Multipatch(mp) => {
            let mut polys = Vec::new();
            for patch in mp.patches() {
                let coords: Vec<Coord<f64>> = patch
                    .points()
                    .iter()
                    .map(|p| Coord { x: p.x, y: p.y })
                    .collect();
                if coords.len() >= 3 {
                    polys.push(Polygon::new(LineString::new(coords), Vec::new()));
                }
            }
            if polys.is_empty() {
                None
            } else {
                Some(Geometry::MultiPolygon(MultiPolygon::new(polys)))
            }
        }
    }
}

fn polyline_parts_to_geo(parts: Vec<Vec<Coord<f64>>>) -> Option<Geometry<f64>> {
    if parts.is_empty() {
        return None;
    }
    if parts.len() == 1 {
        let mut iter = parts.into_iter();
        return iter
            .next()
            .map(|c| Geometry::LineString(LineString::new(c)));
    }
    Some(Geometry::MultiLineString(MultiLineString::new(
        parts.into_iter().map(LineString::new).collect(),
    )))
}

fn polygon_rings_to_geo(rings: Vec<(bool, Vec<Coord<f64>>)>) -> Option<Geometry<f64>> {
    if rings.is_empty() {
        return None;
    }
    let mut polys: Vec<(LineString<f64>, Vec<LineString<f64>>)> = Vec::new();
    for (is_outer, coords) in rings {
        let ls = LineString::new(coords);
        if is_outer || polys.is_empty() {
            polys.push((ls, Vec::new()));
        } else if let Some(last) = polys.last_mut() {
            last.1.push(ls);
        }
    }
    if polys.len() == 1 {
        let mut iter = polys.into_iter();
        return iter
            .next()
            .map(|(ext, ints)| Geometry::Polygon(Polygon::new(ext, ints)));
    }
    Some(Geometry::MultiPolygon(MultiPolygon::new(
        polys
            .into_iter()
            .map(|(ext, ints)| Polygon::new(ext, ints))
            .collect(),
    )))
}

#[async_trait]
impl VectorStore for ShapefileStore {
    fn store_type(&self) -> &'static str {
        store_types::SHAPEFILE
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            spatial_filter_pushdown: true,
            fast_count: true,
            dimensions: true,
            ..StoreCapabilities::default()
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let start = Instant::now();
        let count = self.layers.len();
        Ok(ConnectionTestResult {
            ok: count > 0,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some("ESRI-Shapefile-1.0".to_owned()),
            message: format!(
                "Shapefile store '{}' discovered {count} layer(s)",
                self.root_path.display()
            ),
            native_layer_count: Some(count),
        })
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        let mut out = Vec::with_capacity(self.layers.len());
        for name in self.layers.keys() {
            let layer = self.load_layer(ctx, name)?;
            out.push(NativeLayerMeta {
                native_name: name.clone(),
                title: Some(name.clone()),
                geometry_type: layer.schema.geometry_type,
                native_crs: layer.schema.native_crs.clone(),
                native_bbox: layer.bbox,
                estimated_feature_count: Some(layer.features.len() as u64),
                is_view: false,
            });
        }
        Ok(out)
    }

    async fn schema(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        let layer = self.load_layer(ctx, native_name)?;
        Ok(Arc::clone(&layer.schema))
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        let layer = self.load_layer(ctx, &query.native_name)?;
        let candidates = match (query.bbox, query.hints.use_spatial_index) {
            (Some(bb), true) => {
                let env = bbox_to_aabb(bb);
                let mut idxs: Vec<usize> = layer
                    .rtree
                    .locate_in_envelope_intersecting(env)
                    .map(|item| item.index)
                    .collect();
                idxs.sort_unstable();
                idxs.dedup();
                idxs.into_iter()
                    .filter_map(|i| layer.features.get(i).cloned())
                    .collect()
            }
            _ => layer.features.clone(),
        };
        let (out_schema, matched) = apply_query_pipeline(ctx, &layer.schema, candidates, query)?;
        Ok(features_to_stream(
            out_schema,
            matched,
            query.hints.batch_size,
        ))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        let layer = self.load_layer(ctx, &query.native_name)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            return Ok(layer.features.len() as u64);
        }
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        let (_, matched) = apply_query_pipeline(ctx, &layer.schema, layer.features.clone(), &q)?;
        Ok(matched.len() as u64)
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        let layer = self.load_layer(ctx, &query.native_name)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            return Ok(layer.bbox);
        }
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        q.include_geometry = true;
        let (_, matched) = apply_query_pipeline(ctx, &layer.schema, layer.features.clone(), &q)?;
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
        let layer = self.load_layer(ctx, native_name)?;
        Ok(Some(compute_field_stats(&layer.features, field)))
    }
}

/// Factory for [`ShapefileStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct ShapefileStoreFactory;

#[async_trait]
impl StoreFactory for ShapefileStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("ESRI Shapefile Store")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "Shapefile or Directory Path".to_owned(),
                description: "Path to a .shp file or a directory containing multiple shapefiles".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "charset".to_owned(),
                title: "Character Encoding".to_owned(),
                description: "Optional DBF encoding override (e.g. UTF-8, GBK, GB18030). Auto-detected from .cpg/bytes when omitted.".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: vec![
                    Value::String("UTF-8".to_owned()),
                    Value::String("GBK".to_owned()),
                    Value::String("GB18030".to_owned()),
                    Value::String("Big5".to_owned()),
                    Value::String("windows-1252".to_owned()),
                ],
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::SHAPEFILE.to_owned(),
            display_name: "ESRI Shapefile".to_owned(),
            description: "Single or directory ESRI Shapefile reader with .prj CRS, UTF-8/GBK encoding, and cached R-tree index".to_owned(),
            kind: StoreKind::Vector,
            capabilities: StoreCapabilities {
                spatial_filter_pushdown: true,
                fast_count: true,
                dimensions: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![".shp".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "Shapefile 'path' is required"))?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let charset = params
            .get("charset")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned);
        Ok(StoreHandle::Vector(Arc::new(
            ShapefileStore::open_with_encoding(&path, charset)?,
        )))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let store = ShapefileStore::open(&path)?;
        store.test_connection(ctx).await
    }
}
