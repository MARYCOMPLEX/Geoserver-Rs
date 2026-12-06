//! ImageMosaic & STAC multi-dimensional raster mosaic store (`MOS-01`..`MOS-09`, `MOS-11`).
//!
//! Features:
//! - R-tree indexed granule catalog (`GranuleRecord`: footprint geometry, bbox, CRS, resolution,
//!   time range, elevation, arbitrary metadata attributes).
//! - Directory scanner auto-discovering GeoTIFF/COG & WorldFile rasters with filename timestamp extraction.
//! - STAC 1.0.0 Catalog / Collection / ItemCollection / Item JSON indexer.
//! - Temporal, elevation, and custom dimension filtering (`DimensionSlice`) + Capabilities `DimensionDomain`.
//! - Configurable compositing & sort rules (newest-first, highest-resolution, attribute ordering).
//! - Footprint polygon clipping (`MOS-07`) and dynamic granule add/remove API (`MOS-08`).

use crate::common::query_eval::bbox_to_polygon;
use crate::common::{
    bbox_to_aabb, compare_property_values, detect_crs_from_prj, extract_path_param,
    geojson_geometry_to_geo, json_to_property_value, IndexedFeatureBBox,
};
use crate::raster::{f64_vec_to_sample_data, GeoTiffCogReader, WorldFileReader};
use crate::store_types;
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use geo::Contains;
use geo_types::{Coord, Geometry, Point};
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    BandMetadata, ColorInterpretation, ConnectionTestResult, CoverageMetadata, CoverageReader,
    DimensionDomain, DimensionSlice, DimensionValue, JsonSchemaParamBuilder, ParamFieldDescriptor,
    PropertyValue, RasterDataType, RasterPixelSample, RasterReadPlan, RasterTileBuffer,
    StoreCapabilities, StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind,
};
use parking_lot::RwLock;
use regex::Regex;
use rstar::RTree;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// Granule selection & stacking priority rule (`MOS-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "rule", rename_all = "snake_case")]
pub enum CompositingRule {
    /// Draw newest timestamps on top (highest priority).
    #[default]
    NewestFirst,
    /// Draw oldest timestamps on top.
    OldestFirst,
    /// Draw finest ground resolution (smallest pixel size) on top.
    HighestResolution,
    /// Draw coarsest ground resolution on top.
    LowestResolution,
    /// Sort ascending by an attribute name (smallest value on top).
    AttributeAsc { field: String },
    /// Sort descending by an attribute name (largest value on top).
    AttributeDesc { field: String },
    /// Keep granule insertion order (later granules on top).
    InsertionOrder,
}

/// Single raster granule entry stored inside [`ImageMosaicStore`] (`MOS-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GranuleRecord {
    pub id: String,
    pub location: PathBuf,
    pub footprint: Geometry<f64>,
    pub bbox: BBox2D,
    pub crs: CrsRef,
    pub resolution_x: f64,
    pub resolution_y: f64,
    pub time_start: Option<DateTime<Utc>>,
    pub time_end: Option<DateTime<Utc>>,
    pub elevation: Option<f64>,
    #[serde(default)]
    pub attributes: BTreeMap<String, PropertyValue>,
    pub band_count: usize,
    pub data_type: RasterDataType,
}

impl GranuleRecord {
    fn matches_dimensions(&self, dims: &DimensionSlice) -> bool {
        if let Some(t_dim) = &dims.time {
            let g_start = self.time_start;
            let g_end = self.time_end.or(self.time_start);
            match t_dim {
                DimensionValue::Instant(inst) => match (g_start, g_end) {
                    (Some(s), Some(e)) => {
                        if *inst < s || *inst > e {
                            return false;
                        }
                    }
                    _ => return false,
                },
                DimensionValue::TimeRange { start, end } => match (g_start, g_end) {
                    (Some(gs), Some(ge)) => {
                        if let Some(rs) = start {
                            if ge < *rs {
                                return false;
                            }
                        }
                        if let Some(re) = end {
                            if gs > *re {
                                return false;
                            }
                        }
                    }
                    _ => return false,
                },
                _ => return false,
            }
        }

        if let Some(e_dim) = &dims.elevation {
            let Some(ge) = self.elevation else {
                return false;
            };
            match e_dim {
                DimensionValue::Number(target) => {
                    if (ge - *target).abs() > 1e-6 {
                        return false;
                    }
                }
                DimensionValue::NumberRange { min, max } => {
                    if min.is_some_and(|lo| ge < lo) || max.is_some_and(|hi| ge > hi) {
                        return false;
                    }
                }
                _ => return false,
            }
        }

        for (k, dv) in &dims.custom {
            let Some(pv) = self.attributes.get(k) else {
                return false;
            };
            match dv {
                DimensionValue::Text(s) => {
                    if pv.as_str() != Some(s.as_str()) {
                        return false;
                    }
                }
                DimensionValue::Number(v) => {
                    if pv.as_f64().is_none_or(|x| (x - *v).abs() > 1e-6) {
                        return false;
                    }
                }
                DimensionValue::NumberRange { min, max } => {
                    let Some(x) = pv.as_f64() else {
                        return false;
                    };
                    if min.is_some_and(|lo| x < lo) || max.is_some_and(|hi| x > hi) {
                        return false;
                    }
                }
                _ => return false,
            }
        }

        true
    }
}

struct MosaicState {
    granules: Vec<GranuleRecord>,
    rtree: RTree<IndexedFeatureBBox>,
    reader_cache: HashMap<PathBuf, Arc<dyn CoverageReader>>,
}

impl std::fmt::Debug for MosaicState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MosaicState")
            .field("granules_len", &self.granules.len())
            .field("cached_readers_len", &self.reader_cache.len())
            .finish()
    }
}

impl MosaicState {
    fn new(granules: Vec<GranuleRecord>) -> Self {
        let mut s = Self {
            granules,
            rtree: RTree::new(),
            reader_cache: HashMap::new(),
        };
        s.rebuild_index();
        s
    }

    fn rebuild_index(&mut self) {
        let items: Vec<IndexedFeatureBBox> = self
            .granules
            .iter()
            .enumerate()
            .map(|(idx, g)| IndexedFeatureBBox {
                index: idx,
                bbox: g.bbox,
            })
            .collect();
        self.rtree = RTree::bulk_load(items);
    }
}

/// Multi-granule raster mosaic store implementing [`CoverageReader`] (`MOS-01`..`MOS-11`).
pub struct ImageMosaicStore {
    name: String,
    compositing_rule: CompositingRule,
    state: RwLock<MosaicState>,
    metadata: CoverageMetadata,
}

impl std::fmt::Debug for ImageMosaicStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageMosaicStore")
            .field("name", &self.name)
            .field("compositing_rule", &self.compositing_rule)
            .field("granule_count", &self.state.read().granules.len())
            .finish()
    }
}

impl ImageMosaicStore {
    /// Construct an [`ImageMosaicStore`] directly from a list of [`GranuleRecord`]s.
    pub fn from_granules(
        name: impl Into<String>,
        granules: Vec<GranuleRecord>,
        compositing_rule: CompositingRule,
    ) -> Self {
        let name_str = name.into();
        let metadata = compute_mosaic_metadata(&name_str, &granules);
        Self {
            name: name_str,
            compositing_rule,
            state: RwLock::new(MosaicState::new(granules)),
            metadata,
        }
    }

    /// Scan a directory (optionally recursively) for GeoTIFF/WorldFile rasters (`MOS-02`).
    pub fn from_directory(
        name: impl Into<String>,
        dir: impl AsRef<Path>,
        recursive: bool,
        compositing_rule: CompositingRule,
    ) -> GsResult<Self> {
        let dir_path = dir.as_ref();
        if !dir_path.is_dir() {
            return Err(GsError::not_found(
                "mosaic_directory",
                dir_path.display().to_string(),
            ));
        }

        let dir_prj = find_directory_prj(dir_path);

        let mut files = Vec::new();
        collect_raster_files(dir_path, recursive, &mut files)?;
        files.sort();

        let mut granules = Vec::new();
        for file_path in files {
            if let Ok(reader) = open_granule_reader_with_fallback(&file_path, dir_prj.as_deref()) {
                let meta = reader.metadata();
                let id = file_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("granule")
                    .to_owned();
                let ts = extract_timestamp_from_filename(&id);
                let data_type = meta
                    .bands
                    .first()
                    .map_or(RasterDataType::Float32, |b| b.data_type);
                let mut attrs = BTreeMap::new();
                attrs.insert("filename".to_owned(), PropertyValue::String(id.clone()));
                granules.push(GranuleRecord {
                    id,
                    location: file_path,
                    footprint: bbox_to_polygon(meta.bounds),
                    bbox: meta.bounds,
                    crs: meta.crs.clone(),
                    resolution_x: meta.pixel_size_x,
                    resolution_y: meta.pixel_size_y,
                    time_start: ts,
                    time_end: ts,
                    elevation: None,
                    attributes: attrs,
                    band_count: meta.bands.len().max(1),
                    data_type,
                });
            }
        }

        Ok(Self::from_granules(name, granules, compositing_rule))
    }

    /// Index a STAC 1.0.0 Item, ItemCollection, Collection, or Catalog JSON file (`MOS-03`).
    pub fn from_stac_json(
        name: impl Into<String>,
        stac_path: impl AsRef<Path>,
        compositing_rule: CompositingRule,
    ) -> GsResult<Self> {
        let p = stac_path.as_ref();
        if !p.exists() {
            return Err(GsError::not_found("stac_json", p.display().to_string()));
        }
        let mut granules = Vec::new();
        let mut visited = BTreeSet::new();
        load_stac_document(p, &mut granules, &mut visited)?;
        Ok(Self::from_granules(name, granules, compositing_rule))
    }

    /// Dynamically add a granule to the mosaic index (`MOS-08`).
    pub fn add_granule(&mut self, record: GranuleRecord) {
        let mut guard = self.state.write();
        guard.granules.retain(|g| g.id != record.id);
        guard.granules.push(record);
        guard.rebuild_index();
        let meta = compute_mosaic_metadata(&self.name, &guard.granules);
        drop(guard);
        self.metadata = meta;
    }

    /// Dynamically remove a granule by ID (`MOS-08`). Returns `true` if removed.
    pub fn remove_granule(&mut self, granule_id: &str) -> bool {
        let mut guard = self.state.write();
        let before = guard.granules.len();
        guard.granules.retain(|g| g.id != granule_id);
        let removed = guard.granules.len() < before;
        if removed {
            guard.rebuild_index();
            let meta = compute_mosaic_metadata(&self.name, &guard.granules);
            drop(guard);
            self.metadata = meta;
        }
        removed
    }

    /// List all indexed granules (`MOS-01`, `MOS-08`).
    #[must_use]
    pub fn list_granules(&self) -> Vec<GranuleRecord> {
        self.state.read().granules.clone()
    }

    /// Query granules intersecting `bbox` and matching `dimensions`, ordered bottom-to-top for compositing (`MOS-04`, `MOS-05`).
    #[must_use]
    pub fn select_granules(&self, bbox: BBox2D, dims: &DimensionSlice) -> Vec<GranuleRecord> {
        let guard = self.state.read();
        let env = bbox_to_aabb(bbox);
        let mut indices: Vec<usize> = guard
            .rtree
            .locate_in_envelope_intersecting(env)
            .map(|i| i.index)
            .collect();
        indices.sort_unstable();
        indices.dedup();

        let mut matched: Vec<(usize, GranuleRecord)> = indices
            .into_iter()
            .filter_map(|i| guard.granules.get(i).cloned().map(|g| (i, g)))
            .filter(|(_, g)| g.bbox.intersects(&bbox) && g.matches_dimensions(dims))
            .collect();

        // Sort bottom-to-top so the LAST element drawn wins (highest priority on top!).
        matched.sort_by(|(ia, a), (ib, b)| {
            let cmp = match &self.compositing_rule {
                CompositingRule::NewestFirst => a.time_start.cmp(&b.time_start),
                CompositingRule::OldestFirst => b.time_start.cmp(&a.time_start),
                CompositingRule::HighestResolution => {
                    let ra = a.resolution_x.min(a.resolution_y);
                    let rb = b.resolution_x.min(b.resolution_y);
                    rb.partial_cmp(&ra).unwrap_or(Ordering::Equal)
                }
                CompositingRule::LowestResolution => {
                    let ra = a.resolution_x.min(a.resolution_y);
                    let rb = b.resolution_x.min(b.resolution_y);
                    ra.partial_cmp(&rb).unwrap_or(Ordering::Equal)
                }
                CompositingRule::AttributeAsc { field } => {
                    let va = a.attributes.get(field);
                    let vb = b.attributes.get(field);
                    match (va, vb) {
                        (Some(x), Some(y)) => compare_property_values(y, x),
                        _ => Ordering::Equal,
                    }
                }
                CompositingRule::AttributeDesc { field } => {
                    let va = a.attributes.get(field);
                    let vb = b.attributes.get(field);
                    match (va, vb) {
                        (Some(x), Some(y)) => compare_property_values(x, y),
                        _ => Ordering::Equal,
                    }
                }
                CompositingRule::InsertionOrder => ia.cmp(ib),
            };
            cmp.then_with(|| ia.cmp(ib))
        });

        matched.into_iter().map(|(_, g)| g).collect()
    }

    fn get_or_open_reader(&self, path: &Path) -> GsResult<Arc<dyn CoverageReader>> {
        if let Some(hit) = self.state.read().reader_cache.get(path) {
            return Ok(Arc::clone(hit));
        }
        let reader = open_granule_reader(path)?;
        self.state
            .write()
            .reader_cache
            .insert(path.to_path_buf(), Arc::clone(&reader));
        Ok(reader)
    }
}

fn find_directory_prj(dir: &Path) -> Option<String> {
    if let Some(stem) = dir.file_name().and_then(|s| s.to_str()) {
        for candidate in [
            format!("{stem}.prj"),
            format!("{stem}.PRJ"),
            "mosaic.prj".to_owned(),
        ] {
            let p = dir.join(candidate);
            if p.is_file() {
                if let Ok(text) = fs::read_to_string(&p) {
                    if !text.trim().is_empty() {
                        return Some(text);
                    }
                }
            }
        }
    }
    let mut prjs = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("prj"))
            {
                prjs.push(p);
            }
        }
    }
    prjs.sort();
    for p in prjs {
        if let Ok(text) = fs::read_to_string(&p) {
            if !text.trim().is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn open_granule_reader(path: &Path) -> GsResult<Arc<dyn CoverageReader>> {
    open_granule_reader_with_fallback(path, None)
}

fn open_granule_reader_with_fallback(
    path: &Path,
    dir_prj: Option<&str>,
) -> GsResult<Arc<dyn CoverageReader>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "tif" | "tiff" | "cog" => {
            match GeoTiffCogReader::open_local_with_fallback_prj(path, dir_prj) {
                Ok(reader) => Ok(Arc::new(reader)),
                Err(err) => {
                    if matches!(ext.as_str(), "tif" | "tiff") {
                        let crs_override = (!path.with_extension("prj").exists()
                            && !path.with_extension("PRJ").exists())
                        .then(|| dir_prj.and_then(detect_crs_from_prj))
                        .flatten();
                        if let Ok(wf) = WorldFileReader::open(path, crs_override) {
                            return Ok(Arc::new(wf));
                        }
                    }
                    Err(err)
                }
            }
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" => {
            let crs_override = (!path.with_extension("prj").exists()
                && !path.with_extension("PRJ").exists())
            .then(|| dir_prj.and_then(detect_crs_from_prj))
            .flatten();
            Ok(Arc::new(WorldFileReader::open(path, crs_override)?))
        }
        other => Err(GsError::UnsupportedFormat {
            format: other.to_owned(),
            message: format!("unsupported mosaic granule extension '.{other}'"),
        }),
    }
}

fn collect_raster_files(dir: &Path, recursive: bool, out: &mut Vec<PathBuf>) -> GsResult<()> {
    let entries = fs::read_dir(dir).map_err(|e| GsError::Store {
        message: format!("failed to scan mosaic directory '{}': {e}", dir.display()),
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| GsError::Store {
            message: format!("directory entry error: {e}"),
        })?;
        let p = entry.path();
        if p.is_dir() && recursive {
            collect_raster_files(&p, true, out)?;
        } else if p.is_file() {
            if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                let low = ext.to_ascii_lowercase();
                if matches!(
                    low.as_str(),
                    "tif" | "tiff" | "cog" | "png" | "jpg" | "jpeg"
                ) {
                    out.push(p);
                }
            }
        }
    }
    Ok(())
}

/// Extract ISO 8601 or `YYYYMMDD` timestamps embedded in granule filenames (`MOS-02`, `MOS-09`).
#[must_use]
pub fn extract_timestamp_from_filename(stem: &str) -> Option<DateTime<Utc>> {
    // Match YYYY-MM-DDTHH:MM:SSZ or YYYY-MM-DDTHH-MM-SSZ
    if let Ok(re) = Regex::new(r"(\d{4})-(\d{2})-(\d{2})[T_](\d{2})[:\-](\d{2})[:\-](\d{2})Z?") {
        if let Some(c) = re.captures(stem) {
            let y: i32 = c[1].parse().ok()?;
            let mo: u32 = c[2].parse().ok()?;
            let d: u32 = c[3].parse().ok()?;
            let h: u32 = c[4].parse().ok()?;
            let mi: u32 = c[5].parse().ok()?;
            let s: u32 = c[6].parse().ok()?;
            return Utc.with_ymd_and_hms(y, mo, d, h, mi, s).single();
        }
    }
    // Match YYYY-MM-DD
    if let Ok(re) = Regex::new(r"(\d{4})-(\d{2})-(\d{2})") {
        if let Some(c) = re.captures(stem) {
            let y: i32 = c[1].parse().ok()?;
            let mo: u32 = c[2].parse().ok()?;
            let d: u32 = c[3].parse().ok()?;
            let nd = NaiveDate::from_ymd_opt(y, mo, d)?;
            return nd
                .and_hms_opt(0, 0, 0)
                .map(|ndt| Utc.from_utc_datetime(&ndt));
        }
    }
    // Match compact YYYYMMDD
    if let Ok(re) =
        Regex::new(r"(?:^|[^0-9])(20\d{2}|19\d{2})(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])(?:$|[^0-9])")
    {
        if let Some(c) = re.captures(stem) {
            let y: i32 = c[1].parse().ok()?;
            let mo: u32 = c[2].parse().ok()?;
            let d: u32 = c[3].parse().ok()?;
            let nd = NaiveDate::from_ymd_opt(y, mo, d)?;
            return nd
                .and_hms_opt(0, 0, 0)
                .map(|ndt| Utc.from_utc_datetime(&ndt));
        }
    }
    None
}

fn load_stac_document(
    path: &Path,
    out: &mut Vec<GranuleRecord>,
    visited: &mut BTreeSet<PathBuf>,
) -> GsResult<()> {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return Ok(());
    }
    let text = fs::read_to_string(path).map_err(|e| GsError::Store {
        message: format!("failed to read STAC JSON '{}': {e}", path.display()),
    })?;
    let val: Value = serde_json::from_str(&text).map_err(|e| GsError::Store {
        message: format!("invalid STAC JSON '{}': {e}", path.display()),
    })?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));

    let doc_type = val.get("type").and_then(Value::as_str).unwrap_or("");
    match doc_type {
        "Feature" => {
            if let Some(rec) = parse_stac_item(&val, base_dir)? {
                out.push(rec);
            }
        }
        "FeatureCollection" => {
            if let Some(arr) = val.get("features").and_then(Value::as_array) {
                for item in arr {
                    if let Some(rec) = parse_stac_item(item, base_dir)? {
                        out.push(rec);
                    }
                }
            }
        }
        "Catalog" | "Collection" => {
            if let Some(links) = val.get("links").and_then(Value::as_array) {
                for link in links {
                    let rel = link.get("rel").and_then(Value::as_str).unwrap_or("");
                    if rel == "item" || rel == "child" {
                        if let Some(href) = link.get("href").and_then(Value::as_str) {
                            if !href.starts_with("http://") && !href.starts_with("https://") {
                                let child_path = base_dir.join(href);
                                if child_path.exists() {
                                    load_stac_document(&child_path, out, visited)?;
                                }
                            }
                        }
                    }
                }
            }
        }
        other => {
            return Err(GsError::Store {
                message: format!(
                    "unrecognized STAC document type '{other}' in '{}'",
                    path.display()
                ),
            });
        }
    }
    Ok(())
}

fn parse_stac_item(item: &Value, base_dir: &Path) -> GsResult<Option<GranuleRecord>> {
    let id = item
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("stac-item")
        .to_owned();

    // Find first GeoTIFF/raster asset
    let assets = item.get("assets").and_then(Value::as_object);
    let mut chosen_href: Option<String> = None;
    if let Some(map) = assets {
        for asset in map.values() {
            let href = asset.get("href").and_then(Value::as_str);
            let mime = asset.get("type").and_then(Value::as_str).unwrap_or("");
            let roles = asset.get("roles").and_then(Value::as_array);
            let is_data = roles.is_some_and(|r| r.iter().any(|x| x.as_str() == Some("data")));
            if let Some(h) = href {
                if mime.contains("geotiff")
                    || h.ends_with(".tif")
                    || h.ends_with(".tiff")
                    || h.ends_with(".png")
                    || h.ends_with(".jpg")
                {
                    chosen_href = Some(h.to_owned());
                    if is_data {
                        break;
                    }
                }
            }
        }
    }
    let Some(href) = chosen_href else {
        return Ok(None);
    };
    let location = if Path::new(&href).is_absolute() {
        PathBuf::from(&href)
    } else {
        base_dir.join(&href)
    };

    // Extract bbox and footprint
    let bbox_from_stac = item.get("bbox").and_then(Value::as_array).and_then(|arr| {
        if arr.len() >= 4 {
            BBox2D::new(
                arr[0].as_f64()?,
                arr[1].as_f64()?,
                arr[2].as_f64()?,
                arr[3].as_f64()?,
            )
        } else {
            None
        }
    });

    let footprint_from_stac = item
        .get("geometry")
        .and_then(|g| serde_json::from_value::<geojson::Geometry>(g.clone()).ok())
        .and_then(|g| geojson_geometry_to_geo(&g).ok());

    // Inspect backing raster if available on disk for exact resolution/bands/dtype
    let (bbox, crs, res_x, res_y, band_count, data_type) = if location.exists() {
        if let Ok(reader) = open_granule_reader(&location) {
            let m = reader.metadata();
            (
                bbox_from_stac.unwrap_or(m.bounds),
                m.crs.clone(),
                m.pixel_size_x,
                m.pixel_size_y,
                m.bands.len().max(1),
                m.bands
                    .first()
                    .map_or(RasterDataType::Float32, |b| b.data_type),
            )
        } else {
            let bb = bbox_from_stac.unwrap_or_else(BBox2D::world_wgs84);
            (bb, CrsRef::epsg(4326), 1.0, 1.0, 1, RasterDataType::Float32)
        }
    } else {
        let bb = bbox_from_stac.unwrap_or_else(BBox2D::world_wgs84);
        (bb, CrsRef::epsg(4326), 1.0, 1.0, 1, RasterDataType::Float32)
    };

    let footprint = footprint_from_stac.unwrap_or_else(|| bbox_to_polygon(bbox));

    let props = item.get("properties").and_then(Value::as_object);
    let parse_dt = |key: &str| -> Option<DateTime<Utc>> {
        props?
            .get(key)?
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
    };
    let time_start = parse_dt("start_datetime").or_else(|| parse_dt("datetime"));
    let time_end = parse_dt("end_datetime").or(time_start);
    let elevation = props
        .and_then(|p| p.get("elevation").or_else(|| p.get("alt")))
        .and_then(Value::as_f64);

    let mut attributes = BTreeMap::new();
    if let Some(map) = props {
        for (k, v) in map {
            attributes.insert(k.clone(), json_to_property_value(v));
        }
    }

    Ok(Some(GranuleRecord {
        id,
        location,
        footprint,
        bbox,
        crs,
        resolution_x: res_x,
        resolution_y: res_y,
        time_start,
        time_end,
        elevation,
        attributes,
        band_count,
        data_type,
    }))
}

fn compute_mosaic_metadata(name: &str, granules: &[GranuleRecord]) -> CoverageMetadata {
    let bounds = granules
        .iter()
        .map(|g| g.bbox)
        .reduce(|acc, b| acc.union(&b))
        .unwrap_or_else(BBox2D::world_wgs84);
    let crs = granules
        .first()
        .map_or_else(|| CrsRef::epsg(4326), |g| g.crs.clone());
    let px = granules
        .iter()
        .map(|g| g.resolution_x)
        .filter(|v| *v > 0.0 && v.is_finite())
        .fold(f64::INFINITY, f64::min);
    let py = granules
        .iter()
        .map(|g| g.resolution_y)
        .filter(|v| *v > 0.0 && v.is_finite())
        .fold(f64::INFINITY, f64::min);
    let pixel_size_x = if px.is_finite() { px } else { 1.0 };
    let pixel_size_y = if py.is_finite() { py } else { 1.0 };
    let width = ((bounds.width() / pixel_size_x).round().max(1.0)) as u32;
    let height = ((bounds.height() / pixel_size_y).round().max(1.0)) as u32;

    let band_count = granules.first().map_or(1, |g| g.band_count.max(1));
    let data_type = granules
        .first()
        .map_or(RasterDataType::Float32, |g| g.data_type);

    let bands: Vec<BandMetadata> = (0..band_count)
        .map(|i| BandMetadata {
            index: i,
            name: format!("band_{}", i + 1),
            data_type,
            nodata: None,
            scale: None,
            offset: None,
            color_interpretation: ColorInterpretation::Undefined,
            min_value: None,
            max_value: None,
            has_rat: false,
        })
        .collect();

    // Build Capabilities DimensionDomains (`MOS-11`)
    let mut dimensions = Vec::new();
    let mut times: Vec<DateTime<Utc>> = granules.iter().filter_map(|g| g.time_start).collect();
    times.sort();
    times.dedup();
    if !times.is_empty() {
        let default_val = times.last().map(DateTime::to_rfc3339);
        dimensions.push(DimensionDomain {
            name: "time".to_owned(),
            units: Some("ISO8601".to_owned()),
            unit_symbol: None,
            default_value: default_val,
            nearest_match: true,
            extent_values: times.iter().map(DateTime::to_rfc3339).collect(),
        });
    }

    let mut elevs: Vec<f64> = granules.iter().filter_map(|g| g.elevation).collect();
    elevs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    elevs.dedup_by(|a, b| (*a - *b).abs() <= 1e-6);
    if !elevs.is_empty() {
        dimensions.push(DimensionDomain {
            name: "elevation".to_owned(),
            units: Some("EPSG:5030".to_owned()),
            unit_symbol: Some("m".to_owned()),
            default_value: elevs.first().map(ToString::to_string),
            nearest_match: true,
            extent_values: elevs.iter().map(ToString::to_string).collect(),
        });
    }

    CoverageMetadata {
        native_name: name.to_owned(),
        crs,
        bounds,
        width,
        height,
        pixel_size_x,
        pixel_size_y,
        bands,
        overviews: Vec::new(),
        has_internal_mask: false,
        dimensions,
        metadata_tags: BTreeMap::new(),
    }
}

#[async_trait]
impl CoverageReader for ImageMosaicStore {
    fn metadata(&self) -> &CoverageMetadata {
        &self.metadata
    }

    async fn read_window(
        &self,
        ctx: &RequestContext,
        plan: &RasterReadPlan,
    ) -> GsResult<RasterTileBuffer> {
        ctx.check_cancelled()?;
        if plan.out_width == 0 || plan.out_height == 0 {
            return Err(GsError::invalid_param(
                "dimensions",
                "output width and height must be positive",
            ));
        }

        let granules = self.select_granules(plan.bbox, &plan.dimensions);
        let out_bands = plan
            .bands
            .as_ref()
            .map_or(self.metadata.bands.len(), Vec::len)
            .max(1);
        let out_dtype = self
            .metadata
            .bands
            .first()
            .map_or(RasterDataType::Float32, |b| b.data_type);

        let total_pixels = (plan.out_width as usize) * (plan.out_height as usize);
        let mut accum = vec![0.0f64; total_pixels * out_bands];
        let mut alpha = vec![0u8; total_pixels];
        let mut out_nodata = vec![None; out_bands];

        let dx = plan.bbox.width() / f64::from(plan.out_width);
        let dy = plan.bbox.height() / f64::from(plan.out_height);

        for granule in granules {
            ctx.check_cancelled()?;
            let reader = self.get_or_open_reader(&granule.location)?;
            let tile = reader.read_window(ctx, plan).await?;
            if out_nodata.len() == tile.nodata.len() {
                for (dst, src) in out_nodata.iter_mut().zip(tile.nodata.iter()) {
                    if dst.is_none() {
                        *dst = *src;
                    }
                }
            }

            let copy_bands = out_bands.min(tile.band_count);
            for y in 0..plan.out_height {
                let map_y = plan.bbox.max_y - (f64::from(y) + 0.5) * dy;
                for x in 0..plan.out_width {
                    let map_x = plan.bbox.min_x + (f64::from(x) + 0.5) * dx;
                    // Footprint polygon clipping (`MOS-07`)
                    if !granule.footprint.contains(&Point::new(map_x, map_y)) {
                        continue;
                    }
                    let pidx = (y as usize) * (plan.out_width as usize) + (x as usize);
                    let mut pixel_valid = false;
                    for b in 0..copy_bands {
                        if let Some(v) = tile.sample_as_f64(b, x, y) {
                            accum[pidx * out_bands + b] = v;
                            pixel_valid = true;
                        }
                    }
                    if pixel_valid {
                        alpha[pidx] = 255;
                    }
                }
            }
        }

        Ok(RasterTileBuffer {
            width: plan.out_width,
            height: plan.out_height,
            band_count: out_bands,
            bounds: plan.bbox,
            crs: self.metadata.crs.clone(),
            nodata: out_nodata,
            data: f64_vec_to_sample_data(&accum, out_dtype),
            alpha_mask: Some(alpha),
        })
    }

    async fn sample_point(
        &self,
        ctx: &RequestContext,
        coord_native: Coord<f64>,
        dimensions: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>> {
        ctx.check_cancelled()?;
        let Some(pt_bbox) = BBox2D::new(
            coord_native.x,
            coord_native.y,
            coord_native.x,
            coord_native.y,
        ) else {
            return Ok(None);
        };
        let granules = self.select_granules(pt_bbox, dimensions);
        // Iterate from highest priority (top) downward
        for granule in granules.into_iter().rev() {
            if !granule.footprint.contains(&Point(coord_native)) {
                continue;
            }
            let reader = self.get_or_open_reader(&granule.location)?;
            if let Some(sample) = reader.sample_point(ctx, coord_native, dimensions).await? {
                if sample.values.iter().any(Option::is_some) {
                    return Ok(Some(sample));
                }
            }
        }
        Ok(None)
    }
}

fn extract_mosaic_directory(params: &Value) -> Option<PathBuf> {
    let raw = extract_path_param(params, &["directory", "url", "path"])?;
    let p = PathBuf::from(raw);
    if p.is_file() {
        return p.parent().map(Path::to_path_buf);
    }
    if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
        if matches!(
            ext.to_ascii_lowercase().as_str(),
            "shp" | "properties" | "tif" | "tiff" | "xml" | "json" | "dat"
        ) {
            if let Some(parent) = p.parent().filter(|parent| !parent.as_os_str().is_empty()) {
                return Some(parent.to_path_buf());
            }
        }
    }
    Some(p)
}

/// Factory for [`ImageMosaicStore`] (`store_types::IMAGE_MOSAIC`).
#[derive(Debug, Default, Clone, Copy)]
pub struct MosaicStoreFactory;

#[async_trait]
impl StoreFactory for MosaicStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("ImageMosaic / STAC Store")
            .field(ParamFieldDescriptor {
                name: "name".to_owned(),
                title: "Mosaic Name".to_owned(),
                description: "Logical mosaic coverage name".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("mosaic".to_owned())),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "directory".to_owned(),
                title: "Granule Directory".to_owned(),
                description: "Directory containing GeoTIFF/COG or WorldFile granules to scan"
                    .to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "stac_json".to_owned(),
                title: "STAC Catalog / Item JSON".to_owned(),
                description:
                    "Path to a STAC 1.0.0 Catalog, Collection, ItemCollection, or Item JSON file"
                        .to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "recursive".to_owned(),
                title: "Recursive Directory Scan".to_owned(),
                description: "Scan nested subdirectories for raster granules".to_owned(),
                json_type: "boolean".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::Bool(false)),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "compositing".to_owned(),
                title: "Compositing Rule".to_owned(),
                description: "Priority order for overlapping granules".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("newest_first".to_owned())),
                enum_values: vec![
                    Value::String("newest_first".to_owned()),
                    Value::String("oldest_first".to_owned()),
                    Value::String("highest_resolution".to_owned()),
                    Value::String("lowest_resolution".to_owned()),
                    Value::String("insertion_order".to_owned()),
                ],
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::IMAGE_MOSAIC.to_owned(),
            display_name: "ImageMosaic / STAC".to_owned(),
            description: "Multi-granule temporal/spatial raster mosaic supporting directory scanning and STAC JSON catalogs".to_owned(),
            kind: StoreKind::Mosaic,
            capabilities: StoreCapabilities {
                raster_overviews: true,
                dimensions: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![".stac.json".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let has_dir = extract_mosaic_directory(params).is_some();
        let has_stac = params
            .get("stac_json")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !has_dir && !has_stac {
            return Err(GsError::missing_param(
                "directory",
                "ImageMosaic requires either 'directory' or 'stac_json'",
            ));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let rule = match params
            .get("compositing")
            .and_then(Value::as_str)
            .unwrap_or("newest_first")
        {
            "oldest_first" => CompositingRule::OldestFirst,
            "highest_resolution" => CompositingRule::HighestResolution,
            "lowest_resolution" => CompositingRule::LowestResolution,
            "insertion_order" => CompositingRule::InsertionOrder,
            _ => CompositingRule::NewestFirst,
        };
        if let Some(stac) = params
            .get("stac_json")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("mosaic");
            return Ok(StoreHandle::Raster(Arc::new(
                ImageMosaicStore::from_stac_json(name, stac, rule)?,
            )));
        }
        let dir = extract_mosaic_directory(params)
            .ok_or_else(|| GsError::missing_param("directory", "missing directory"))?;
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                dir.file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "mosaic".to_owned());
        let recursive = params
            .get("recursive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(StoreHandle::Raster(Arc::new(
            ImageMosaicStore::from_directory(name, dir, recursive, rule)?,
        )))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        let start = Instant::now();
        match self.open(ctx, params).await? {
            StoreHandle::Raster(r) => {
                let m = r.metadata();
                Ok(ConnectionTestResult {
                    ok: true,
                    latency_ms: start.elapsed().as_millis() as u64,
                    server_version: Some("ImageMosaic-STAC-1.0".to_owned()),
                    message: format!(
                        "ImageMosaic '{}' ready ({} dimension(s))",
                        m.native_name,
                        m.dimensions.len()
                    ),
                    native_layer_count: Some(1),
                })
            }
            _ => Err(GsError::internal("unexpected store handle kind")),
        }
    }
}
