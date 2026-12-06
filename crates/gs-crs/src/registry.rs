//! Offline embedded EPSG registry, user custom CRS overlay (`user_projections`),
//! 3/7-parameter Helmert `+towgs84` override registry, NTv2 grid hook,
//! CRS search API, and `DashMap`-cached transformer factory
//! (`CRS-01`, `CRS-02`, `CRS-09`, `CRS-11`, `CRS-12`, `CRS-13`, `CRS-14`, `CRS-19`).

use crate::axis::AxisOrder;
use crate::id::CrsRef;
use crate::transform::{CoordTransform, ProjTransform};
use crate::types::{CrsDefinition, CrsUnit};
use crate::vertical::{validate_2d_crs_ref, validate_2d_proj4};
use crate::wkt::parse_wkt_to_definition;
use dashmap::DashMap;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use gs_kernel::{BBox2D, GsError, GsResult};
use proj4rs::Proj;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Embedded offline EPSG registry JSON compiled into the binary (357 verified entries).
const EMBEDDED_EPSG_REGISTRY_JSON: &str = include_str!("../../../assets/crs/epsg_registry.json");

/// Registry contract for resolving CRS definitions and building cached transforms (`CRS-01`..`CRS-19`).
pub trait CrsRegistry: Send + Sync {
    fn lookup(&self, crs: &CrsRef) -> GsResult<CrsDefinition>;
    fn search(&self, query: &str, limit: usize) -> Vec<CrsDefinition>;
    fn transform(&self, source: &CrsRef, target: &CrsRef) -> GsResult<Arc<dyn CoordTransform>>;
}

/// 3-parameter or 7-parameter Helmert datum transformation parameters (`+towgs84`, `CRS-12`).
///
/// Uses the PROJ / EPSG Position Vector convention (EPSG method 9606):
/// translations `(dx, dy, dz)` in metres, rotations `(rx, ry, rz)` in arc-seconds,
/// and scale difference `ds_ppm` in parts per million.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HelmertParams {
    /// 3-parameter geocentric translation (`+towgs84=dx,dy,dz`).
    ThreeParam { dx: f64, dy: f64, dz: f64 },
    /// 7-parameter Bursa-Wolf Helmert transform (`+towgs84=dx,dy,dz,rx,ry,rz,ds_ppm`).
    SevenParam {
        dx: f64,
        dy: f64,
        dz: f64,
        rx: f64,
        ry: f64,
        rz: f64,
        ds_ppm: f64,
    },
}

impl HelmertParams {
    /// Construct a validated 3-parameter translation.
    pub fn three_param(dx: f64, dy: f64, dz: f64) -> GsResult<Self> {
        if !dx.is_finite() || !dy.is_finite() || !dz.is_finite() {
            return Err(GsError::InvalidParameter {
                locator: "towgs84".to_owned(),
                message: "Helmert 3-parameter values must all be finite".to_owned(),
            });
        }
        Ok(Self::ThreeParam { dx, dy, dz })
    }

    /// Construct a validated 7-parameter Position Vector transform (EPSG method 9606 / PROJ `+towgs84`).
    pub fn seven_param(
        dx: f64,
        dy: f64,
        dz: f64,
        rx: f64,
        ry: f64,
        rz: f64,
        ds_ppm: f64,
    ) -> GsResult<Self> {
        if ![dx, dy, dz, rx, ry, rz, ds_ppm]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(GsError::InvalidParameter {
                locator: "towgs84".to_owned(),
                message: "Helmert 7-parameter values must all be finite".to_owned(),
            });
        }
        Ok(Self::SevenParam {
            dx,
            dy,
            dz,
            rx,
            ry,
            rz,
            ds_ppm,
        })
    }

    /// Construct a 7-parameter transform from Coordinate Frame Rotation convention (EPSG method 9607)
    /// by negating rotation angles `(rx, ry, rz)` into PROJ's Position Vector convention.
    pub fn from_coordinate_frame(
        dx: f64,
        dy: f64,
        dz: f64,
        rx: f64,
        ry: f64,
        rz: f64,
        ds_ppm: f64,
    ) -> GsResult<Self> {
        Self::seven_param(dx, dy, dz, -rx, -ry, -rz, ds_ppm)
    }

    /// Format as a PROJ `+towgs84=...` parameter token.
    #[must_use]
    pub fn to_proj4_token(&self) -> String {
        match *self {
            Self::ThreeParam { dx, dy, dz } => format!("+towgs84={dx},{dy},{dz}"),
            Self::SevenParam {
                dx,
                dy,
                dz,
                rx,
                ry,
                rz,
                ds_ppm,
            } => format!("+towgs84={dx},{dy},{dz},{rx},{ry},{rz},{ds_ppm}"),
        }
    }
}

/// Datum family selector for applying a single user 3/7-parameter override across
/// an entire national datum family (e.g. all Beijing 1954 or Xian 1980 zones, `CRS-11`, `CRS-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatumFamily {
    /// Beijing 1954 (`EPSG:4214` and all Beijing 1954 Gauss-Kruger zones).
    Beijing54,
    /// Xian 1980 (`EPSG:4610` and all Xian 1980 Gauss-Kruger zones).
    Xian80,
    /// China Geodetic Coordinate System 2000 (`EPSG:4490` and all CGCS2000 Gauss-Kruger zones `4491`..=`4554`).
    Cgcs2000,
}

impl DatumFamily {
    /// Determine which China datum family a [`CrsDefinition`] belongs to, if any.
    #[must_use]
    pub fn of_definition(def: &CrsDefinition) -> Option<Self> {
        let upper = def.name.to_ascii_uppercase();
        if upper.contains("BEIJING 1954") || upper.contains("BEIJING_1954") {
            Some(Self::Beijing54)
        } else if upper.contains("XIAN 1980") || upper.contains("XIAN_1980") {
            Some(Self::Xian80)
        } else if upper.contains("CGCS2000")
            || upper.contains("CHINA GEODETIC COORDINATE SYSTEM 2000")
        {
            Some(Self::Cgcs2000)
        } else {
            None
        }
    }
}

/// Metadata tracking an NTv2 shift grid loaded into the `proj4rs` grid catalog (`CRS-14`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ntv2GridInfo {
    /// Logical grid key referenced by `+nadgrids=<name>`.
    pub name: String,
    /// Optional source filesystem path if loaded from disk.
    pub source_path: Option<PathBuf>,
    /// Size in bytes of the loaded grid payload.
    pub size_bytes: usize,
}

/// Structured filter for [`OfflineCrsRegistry::search_filtered`] (`CRS-19`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CrsSearchFilter {
    /// Free-text code or name query (case-insensitive).
    pub query: Option<String>,
    /// Optional authority filter (e.g. `"EPSG"`, `"OGC"`, `"USER"`).
    pub authority: Option<String>,
    /// Optional WGS 84 bounding box that candidate `area_bbox` must intersect.
    pub intersects_bbox: Option<BBox2D>,
    /// Optional filter restricting to geographic (`Some(true)`) or projected (`Some(false)`) CRSs.
    pub is_geographic: Option<bool>,
    /// Maximum number of results to return (`0` defaults to `50`).
    pub limit: usize,
}

// ============================================================================
// Embedded Registry JSON Deserialization & Gzip Helpers (`CRS-01`, `CRS-02`)
// ============================================================================

#[derive(Debug, Deserialize)]
struct EmbeddedRegistryPayload {
    entries: Vec<EmbeddedRegistryEntry>,
}

#[derive(Debug, Deserialize, Serialize)]
struct EmbeddedRegistryEntry {
    code: String,
    name: String,
    proj4: String,
    axis_order: String,
    unit: String,
    area_bbox: Option<[f64; 4]>,
    is_geographic: bool,
}

impl EmbeddedRegistryEntry {
    fn into_definition(self) -> GsResult<CrsDefinition> {
        let crs = CrsRef::parse(&self.code)?;
        // Preserve distinct CRS:84 entry alongside OGC:CRS84 if explicitly listed as CRS:84
        let raw_crs = if self.code.eq_ignore_ascii_case("CRS:84") {
            CrsRef::new("CRS", "84")
        } else {
            crs
        };
        let axis_order = AxisOrder::parse(&self.axis_order)?;
        let unit = CrsUnit::parse(&self.unit)?;
        let area_bbox = self
            .area_bbox
            .and_then(|[min_x, min_y, max_x, max_y]| BBox2D::new(min_x, min_y, max_x, max_y));
        Ok(CrsDefinition {
            crs: raw_crs,
            name: self.name,
            proj4: self.proj4,
            axis_order,
            unit,
            area_bbox,
            is_geographic: self.is_geographic,
        })
    }
}

struct EmbeddedIndex {
    ordered: Vec<CrsDefinition>,
    by_crs: HashMap<CrsRef, usize>,
}

static EMBEDDED_INDEX: OnceLock<EmbeddedIndex> = OnceLock::new();

fn embedded_index() -> &'static EmbeddedIndex {
    EMBEDDED_INDEX.get_or_init(|| {
        let payload: EmbeddedRegistryPayload = serde_json::from_str(EMBEDDED_EPSG_REGISTRY_JSON)
            .expect("embedded assets/crs/epsg_registry.json must be valid JSON");

        let mut ordered = Vec::with_capacity(payload.entries.len());
        let mut by_crs = HashMap::with_capacity(payload.entries.len() + 2);

        for entry in payload.entries {
            let def = entry
                .into_definition()
                .expect("embedded EPSG registry entry must be well-formed");
            let idx = ordered.len();
            by_crs.insert(def.crs.clone(), idx);
            ordered.push(def);
        }

        EmbeddedIndex { ordered, by_crs }
    })
}

/// Compress a list of [`CrsDefinition`] entries into gzipped JSON bytes (`CRS-02`).
pub fn compress_registry_definitions(defs: &[CrsDefinition]) -> GsResult<Vec<u8>> {
    let json = serde_json::to_vec(defs).map_err(|e| GsError::Crs {
        message: format!("failed to serialize CRS registry definitions: {e}"),
        code: None,
    })?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&json).map_err(|e| GsError::Crs {
        message: format!("failed to gzip-compress CRS registry: {e}"),
        code: None,
    })?;
    encoder.finish().map_err(|e| GsError::Crs {
        message: format!("failed to finalize gzip CRS registry: {e}"),
        code: None,
    })
}

/// Decompress gzipped JSON bytes back into [`CrsDefinition`] entries (`CRS-02`).
pub fn decompress_registry_definitions(gzip_bytes: &[u8]) -> GsResult<Vec<CrsDefinition>> {
    let mut decoder = GzDecoder::new(gzip_bytes);
    let mut json = Vec::new();
    decoder.read_to_end(&mut json).map_err(|e| GsError::Crs {
        message: format!("failed to decompress gzip CRS registry: {e}"),
        code: None,
    })?;
    serde_json::from_slice(&json).map_err(|e| GsError::Crs {
        message: format!("failed to deserialize decompressed CRS registry: {e}"),
        code: None,
    })
}

// ============================================================================
// OfflineCrsRegistry Implementation
// ============================================================================

/// Default maximum cached `(source, target)` transform pairs in the `DashMap` cache.
const DEFAULT_TRANSFORM_CACHE_MAX: usize = 4096;

/// Production offline CRS registry combining:
/// 1. Embedded EPSG registry (357 verified CRSs, zero network access),
/// 2. User-custom CRS overlay (`user_projections`),
/// 3. 3/7-parameter Helmert `+towgs84` overrides (per-CRS and per-China datum family),
/// 4. NTv2 shift grid hooks wired into `proj4rs::nadgrids::catalog`, and
/// 5. Concurrent `DashMap`-cached [`ProjTransform`]s.
pub struct OfflineCrsRegistry {
    custom_crs: DashMap<CrsRef, CrsDefinition>,
    towgs84_overrides: DashMap<CrsRef, HelmertParams>,
    datum_family_towgs84: DashMap<DatumFamily, HelmertParams>,
    nadgrid_overrides: DashMap<CrsRef, String>,
    loaded_ntv2_grids: DashMap<String, Ntv2GridInfo>,
    transform_cache: DashMap<(CrsRef, CrsRef), Arc<ProjTransform>>,
    max_cache_entries: usize,
}

impl fmt::Debug for OfflineCrsRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OfflineCrsRegistry")
            .field("embedded_count", &embedded_index().ordered.len())
            .field("custom_count", &self.custom_crs.len())
            .field("towgs84_override_count", &self.towgs84_overrides.len())
            .field(
                "datum_family_override_count",
                &self.datum_family_towgs84.len(),
            )
            .field("nadgrid_override_count", &self.nadgrid_overrides.len())
            .field("loaded_ntv2_grids", &self.loaded_ntv2_grids.len())
            .field("cached_transforms", &self.transform_cache.len())
            .finish()
    }
}

impl Default for OfflineCrsRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl OfflineCrsRegistry {
    /// Create a new offline CRS registry backed by the embedded 357-entry EPSG dataset.
    #[must_use]
    pub fn new() -> Self {
        // Touch embedded index lazily on first use; cheap O(1) once initialized.
        let _ = embedded_index();
        Self {
            custom_crs: DashMap::new(),
            towgs84_overrides: DashMap::new(),
            datum_family_towgs84: DashMap::new(),
            nadgrid_overrides: DashMap::new(),
            loaded_ntv2_grids: DashMap::new(),
            transform_cache: DashMap::new(),
            max_cache_entries: DEFAULT_TRANSFORM_CACHE_MAX,
        }
    }

    /// Create a registry with a custom maximum transform cache size.
    #[must_use]
    pub fn with_cache_capacity(max_cache_entries: usize) -> Self {
        let mut reg = Self::new();
        reg.max_cache_entries = max_cache_entries.max(16);
        reg
    }

    /// Number of built-in embedded CRS entries (357).
    #[must_use]
    pub fn embedded_count(&self) -> usize {
        embedded_index().ordered.len()
    }

    /// List all effective CRS definitions (embedded + user custom overlay, with overrides applied).
    #[must_use]
    pub fn all_definitions(&self) -> Vec<CrsDefinition> {
        let idx = embedded_index();
        let mut map: HashMap<CrsRef, CrsDefinition> =
            HashMap::with_capacity(idx.ordered.len() + self.custom_crs.len());
        for def in &idx.ordered {
            map.insert(def.crs.clone(), self.apply_datum_overrides(def.clone()));
        }
        for entry in &self.custom_crs {
            map.insert(
                entry.key().clone(),
                self.apply_datum_overrides(entry.value().clone()),
            );
        }
        let mut defs: Vec<CrsDefinition> = map.into_values().collect();
        defs.sort_by(|a, b| a.crs.cmp(&b.crs));
        defs
    }

    /// Export all effective CRS definitions as a gzip-compressed JSON blob (`CRS-02`).
    pub fn export_compressed_snapshot(&self) -> GsResult<Vec<u8>> {
        compress_registry_definitions(&self.all_definitions())
    }

    /// Current number of cached `(source, target)` transformers in the `DashMap` (`CRS-09`).
    #[must_use]
    pub fn transform_cache_len(&self) -> usize {
        self.transform_cache.len()
    }

    /// Clear all cached coordinate transformers.
    pub fn clear_transform_cache(&self) {
        self.transform_cache.clear();
    }

    fn invalidate_cache_for_crs(&self, crs: &CrsRef) {
        self.transform_cache
            .retain(|(src, dst), _| src != crs && dst != crs);
    }

    // ------------------------------------------------------------------------
    // User Custom CRS Overlay (`user_projections`, `CRS-13`)
    // ------------------------------------------------------------------------

    /// Register or override a custom CRS definition in the `user_projections` overlay (`CRS-13`).
    ///
    /// Validates that the CRS is 2D (rejects vertical/3D) and compiles cleanly in `proj4rs`.
    pub fn register_custom_crs(&self, def: CrsDefinition) -> GsResult<()> {
        validate_2d_crs_ref(&def.crs)?;
        validate_2d_proj4(&def.proj4)?;
        Proj::from_proj_string(&def.proj4).map_err(|e| GsError::Crs {
            message: format!(
                "invalid PROJ string '{}' for custom CRS '{}': {e}",
                def.proj4, def.crs
            ),
            code: Some(def.crs.as_auth_code()),
        })?;
        let key = def.crs.clone();
        self.custom_crs.insert(key.clone(), def);
        self.invalidate_cache_for_crs(&key);
        Ok(())
    }

    /// Parse a WKT1 (including ESRI `.prj`) or WKT2 definition and register it under `crs`.
    pub fn register_custom_wkt(&self, crs: CrsRef, wkt: &str) -> GsResult<CrsDefinition> {
        let mut def = parse_wkt_to_definition(wkt, Some(crs.clone()))?;
        def.crs = crs;
        self.register_custom_crs(def.clone())?;
        Ok(def)
    }

    /// Remove a custom CRS from the overlay (falling back to embedded registry if present).
    pub fn remove_custom_crs(&self, crs: &CrsRef) -> bool {
        let removed = self.custom_crs.remove(crs).is_some();
        if removed {
            self.invalidate_cache_for_crs(crs);
        }
        removed
    }

    /// Parse and load GeoServer-style `user_projections/epsg.properties` or `epsg.wkt` text (`CRS-13`).
    ///
    /// Format: one entry per non-empty, non-`#` comment line:
    /// - `100001=PROJCS[...]` (numeric code defaults to `EPSG:100001`)
    /// - `USER:100001=PROJCRS[...]`
    /// - `EPSG:900914=+proj=merc +a=6378137 +b=6378137 +units=m +no_defs`
    pub fn load_user_projections_str(&self, content: &str) -> GsResult<usize> {
        let mut loaded = 0usize;
        for (line_idx, raw_line) in content.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let (raw_key, raw_val) = line.split_once('=').ok_or_else(|| GsError::Crs {
                message: format!(
                    "malformed user_projections entry at line {}: expected CODE=WKT_OR_PROJ4",
                    line_idx + 1
                ),
                code: None,
            })?;
            let key_trim = raw_key.trim();
            let val_trim = raw_val.trim();
            if key_trim.is_empty() || val_trim.is_empty() {
                return Err(GsError::Crs {
                    message: format!(
                        "empty code or definition in user_projections at line {}",
                        line_idx + 1
                    ),
                    code: None,
                });
            }

            let crs = if key_trim.chars().all(|c| c.is_ascii_digit()) {
                CrsRef::new("EPSG", key_trim)
            } else {
                CrsRef::parse(key_trim)?
            };

            if val_trim.starts_with('+') {
                let is_geo =
                    val_trim.contains("+proj=longlat") || val_trim.contains("+proj=latlong");
                let def = CrsDefinition {
                    crs: crs.clone(),
                    name: format!("User CRS {crs}"),
                    proj4: val_trim.to_owned(),
                    axis_order: AxisOrder::En,
                    unit: if is_geo {
                        CrsUnit::Degree
                    } else if val_trim.contains("+units=us-ft") {
                        CrsUnit::UsSurveyFoot
                    } else if val_trim.contains("+units=ft") {
                        CrsUnit::Foot
                    } else {
                        CrsUnit::Metre
                    },
                    area_bbox: None,
                    is_geographic: is_geo,
                };
                self.register_custom_crs(def)?;
            } else {
                self.register_custom_wkt(crs, val_trim)?;
            }
            loaded += 1;
        }
        Ok(loaded)
    }

    /// Load a `user_projections` file (`.properties`, `.wkt`, or single `.prj`).
    pub fn load_user_projections_file(&self, path: &Path) -> GsResult<usize> {
        let content = std::fs::read_to_string(path).map_err(|e| GsError::Crs {
            message: format!(
                "failed to read user_projections file '{}': {e}",
                path.display()
            ),
            code: None,
        })?;

        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if ext == "prj" {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("CUSTOM");
            let fallback = CrsRef::new("USER", stem);
            let def = parse_wkt_to_definition(&content, Some(fallback))?;
            self.register_custom_crs(def)?;
            return Ok(1);
        }

        self.load_user_projections_str(&content)
    }

    /// Scan a `user_projections/` directory and load all `.properties`, `.wkt`, and `.prj` files.
    pub fn load_user_projections_dir(&self, dir: &Path) -> GsResult<usize> {
        if !dir.exists() {
            return Ok(0);
        }
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| GsError::Crs {
                message: format!(
                    "failed to read user_projections directory '{}': {e}",
                    dir.display()
                ),
                code: None,
            })?
            .filter_map(|res| res.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_file()
                    && matches!(
                        p.extension()
                            .and_then(|s| s.to_str())
                            .map(str::to_ascii_lowercase)
                            .as_deref(),
                        Some("properties" | "wkt" | "prj")
                    )
            })
            .collect();
        entries.sort();

        let mut total = 0usize;
        for path in entries {
            total += self.load_user_projections_file(&path)?;
        }
        Ok(total)
    }

    // ------------------------------------------------------------------------
    // 3/7-Parameter Helmert `+towgs84` Override Registry (`CRS-12`)
    // ------------------------------------------------------------------------

    /// Set a 3-parameter or 7-parameter Helmert `+towgs84` override for a specific CRS (`CRS-12`).
    pub fn set_towgs84_override(&self, crs: CrsRef, params: HelmertParams) -> GsResult<()> {
        validate_2d_crs_ref(&crs)?;
        // Ensure CRS exists and patched PROJ4 compiles cleanly
        let base = self.lookup_base(&crs)?;
        let patched = inject_towgs84(&base.proj4, &params);
        Proj::from_proj_string(&patched).map_err(|e| GsError::Crs {
            message: format!("failed to apply towgs84 override for '{crs}': {e}"),
            code: Some(crs.as_auth_code()),
        })?;
        self.towgs84_overrides.insert(crs.clone(), params);
        self.invalidate_cache_for_crs(&crs);
        Ok(())
    }

    /// Remove a per-CRS `+towgs84` override.
    pub fn clear_towgs84_override(&self, crs: &CrsRef) -> bool {
        let removed = self.towgs84_overrides.remove(crs).is_some();
        if removed {
            self.invalidate_cache_for_crs(crs);
        }
        removed
    }

    /// Set a 3/7-parameter Helmert `+towgs84` override for an entire China datum family
    /// (e.g. `DatumFamily::Beijing54` or `DatumFamily::Xian80`, `CRS-11`, `CRS-12`).
    pub fn set_datum_family_towgs84_override(&self, family: DatumFamily, params: HelmertParams) {
        self.datum_family_towgs84.insert(family, params);
        self.clear_transform_cache();
    }

    /// Remove a datum-family `+towgs84` override.
    pub fn clear_datum_family_towgs84_override(&self, family: DatumFamily) -> bool {
        let removed = self.datum_family_towgs84.remove(&family).is_some();
        if removed {
            self.clear_transform_cache();
        }
        removed
    }

    // ------------------------------------------------------------------------
    // NTv2 Grid Loading Hook (`CRS-14`)
    // ------------------------------------------------------------------------

    /// Load an NTv2 `.gsb` shift grid from raw bytes into the `proj4rs` grid catalog (`CRS-14`).
    pub fn register_ntv2_grid_bytes(
        &self,
        grid_name: &str,
        bytes: &[u8],
    ) -> GsResult<Ntv2GridInfo> {
        let key = grid_name.trim();
        if key.is_empty() {
            return Err(GsError::InvalidParameter {
                locator: "grid_name".to_owned(),
                message: "NTv2 grid name cannot be empty".to_owned(),
            });
        }

        let load_res = proj4rs::nadgrids::catalog::with_catalog(|cat| {
            let mut cursor = Cursor::new(bytes);
            proj4rs::nadgrids::formats::read(cat, key, &mut cursor)
        });
        load_res.map_err(|e| GsError::Crs {
            message: format!("failed to parse NTv2 grid '{key}': {e}"),
            code: Some(key.to_owned()),
        })?;

        let info = Ntv2GridInfo {
            name: key.to_owned(),
            source_path: None,
            size_bytes: bytes.len(),
        };
        self.loaded_ntv2_grids.insert(key.to_owned(), info.clone());
        Ok(info)
    }

    /// Load an NTv2 `.gsb` shift grid file from disk into the `proj4rs` grid catalog (`CRS-14`).
    pub fn register_ntv2_grid_file(&self, grid_name: &str, path: &Path) -> GsResult<Ntv2GridInfo> {
        let key = grid_name.trim();
        if key.is_empty() {
            return Err(GsError::InvalidParameter {
                locator: "grid_name".to_owned(),
                message: "NTv2 grid name cannot be empty".to_owned(),
            });
        }
        let meta = std::fs::metadata(path).map_err(|e| GsError::Crs {
            message: format!("failed to stat NTv2 grid file '{}': {e}", path.display()),
            code: Some(key.to_owned()),
        })?;
        let file = File::open(path).map_err(|e| GsError::Crs {
            message: format!("failed to open NTv2 grid file '{}': {e}", path.display()),
            code: Some(key.to_owned()),
        })?;
        let mut reader = BufReader::new(file);

        let load_res = proj4rs::nadgrids::catalog::with_catalog(|cat| {
            proj4rs::nadgrids::formats::read(cat, key, &mut reader)
        });
        load_res.map_err(|e| GsError::Crs {
            message: format!(
                "failed to load NTv2 grid '{key}' from '{}': {e}",
                path.display()
            ),
            code: Some(key.to_owned()),
        })?;

        let info = Ntv2GridInfo {
            name: key.to_owned(),
            source_path: Some(path.to_path_buf()),
            size_bytes: meta.len() as usize,
        };
        self.loaded_ntv2_grids.insert(key.to_owned(), info.clone());
        Ok(info)
    }

    /// Bind a `+nadgrids=<grid_spec>` override (e.g. `"custom.gsb,@null"`) to a CRS (`CRS-14`).
    ///
    /// Takes precedence over `+towgs84` per PROJ rules and validates compilation immediately.
    pub fn set_nadgrid_override(&self, crs: CrsRef, grid_spec: impl Into<String>) -> GsResult<()> {
        validate_2d_crs_ref(&crs)?;
        let spec = grid_spec.into();
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return Err(GsError::InvalidParameter {
                locator: "nadgrids".to_owned(),
                message: "nadgrids specification cannot be empty".to_owned(),
            });
        }
        let base = self.lookup_base(&crs)?;
        let patched = inject_nadgrids(&base.proj4, trimmed);
        Proj::from_proj_string(&patched).map_err(|e| GsError::Crs {
            message: format!(
                "failed to bind nadgrids '{trimmed}' to CRS '{crs}' (ensure grid is registered first): {e}"
            ),
            code: Some(crs.as_auth_code()),
        })?;
        self.nadgrid_overrides
            .insert(crs.clone(), trimmed.to_owned());
        self.invalidate_cache_for_crs(&crs);
        Ok(())
    }

    /// Remove a `+nadgrids` override from a CRS.
    pub fn clear_nadgrid_override(&self, crs: &CrsRef) -> bool {
        let removed = self.nadgrid_overrides.remove(crs).is_some();
        if removed {
            self.invalidate_cache_for_crs(crs);
        }
        removed
    }

    /// List all NTv2 grids registered through this registry.
    #[must_use]
    pub fn list_ntv2_grids(&self) -> Vec<Ntv2GridInfo> {
        let mut list: Vec<Ntv2GridInfo> = self
            .loaded_ntv2_grids
            .iter()
            .map(|e| e.value().clone())
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    // ------------------------------------------------------------------------
    // Concrete Transformer Construction & Structured Search (`CRS-09`, `CRS-19`)
    // ------------------------------------------------------------------------

    /// Obtain a cached concrete [`Arc<ProjTransform>`] between `source` and `target`.
    pub fn get_proj_transform(
        &self,
        source: &CrsRef,
        target: &CrsRef,
    ) -> GsResult<Arc<ProjTransform>> {
        // Explicit 3D/vertical check before cache or registry lookup (`CRS-18`)
        validate_2d_crs_ref(source)?;
        validate_2d_crs_ref(target)?;

        let key = (canonical_lookup_key(source), canonical_lookup_key(target));
        if let Some(existing) = self.transform_cache.get(&key) {
            return Ok(Arc::clone(existing.value()));
        }

        let src_def = self.lookup(source)?;
        let dst_def = self.lookup(target)?;
        let tf = Arc::new(ProjTransform::try_new(src_def, dst_def)?);

        // Simple bounded-size hygiene to prevent unbounded cache growth
        if self.transform_cache.len() >= self.max_cache_entries {
            self.transform_cache.clear();
        }
        self.transform_cache.insert(key, Arc::clone(&tf));
        Ok(tf)
    }

    /// Structured CRS search filtering by text query, authority, WGS 84 bbox overlap, and CRS type (`CRS-19`).
    #[must_use]
    pub fn search_filtered(&self, filter: &CrsSearchFilter) -> Vec<CrsDefinition> {
        let limit = if filter.limit == 0 { 50 } else { filter.limit };
        let q_norm = filter
            .query
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let auth_norm = filter
            .authority
            .as_deref()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty());

        let mut scored: Vec<(u8, CrsDefinition)> = Vec::new();
        for def in self.all_definitions() {
            if let Some(ref auth) = auth_norm {
                if &def.crs.authority != auth {
                    continue;
                }
            }
            if let Some(want_geo) = filter.is_geographic {
                if def.is_geographic != want_geo {
                    continue;
                }
            }
            if let Some(req_bbox) = filter.intersects_bbox {
                let intersects = def.area_bbox.is_some_and(|area| area.intersects(&req_bbox));
                if !intersects {
                    continue;
                }
            }

            let score = match q_norm.as_deref() {
                None => 3,
                Some(q) => match score_crs_match(&def, q) {
                    Some(s) => s,
                    None => continue,
                },
            };
            scored.push((score, def));
        }

        scored.sort_by(|(sa, da), (sb, db)| sa.cmp(sb).then_with(|| da.crs.cmp(&db.crs)));
        scored.into_iter().take(limit).map(|(_, d)| d).collect()
    }

    // ------------------------------------------------------------------------
    // Internal Lookup & Override Injection
    // ------------------------------------------------------------------------

    fn lookup_base(&self, crs: &CrsRef) -> GsResult<CrsDefinition> {
        validate_2d_crs_ref(crs)?;

        // 1. User custom CRS overlay takes top priority
        if let Some(custom) = self.custom_crs.get(crs) {
            return Ok(custom.value().clone());
        }
        let canon = canonical_lookup_key(crs);
        if canon != *crs {
            if let Some(custom) = self.custom_crs.get(&canon) {
                return Ok(custom.value().clone());
            }
        }

        // 2. Embedded EPSG registry
        let idx = embedded_index();
        if let Some(&pos) = idx.by_crs.get(crs).or_else(|| idx.by_crs.get(&canon)) {
            return Ok(idx.ordered[pos].clone());
        }

        Err(GsError::Crs {
            message: format!("unknown CRS '{}'", crs.as_auth_code()),
            code: Some(crs.as_auth_code()),
        })
    }

    fn apply_datum_overrides(&self, mut def: CrsDefinition) -> CrsDefinition {
        // Priority: per-CRS nadgrids > per-CRS towgs84 > datum-family towgs84
        if let Some(grid_spec) = self.nadgrid_overrides.get(&def.crs) {
            def.proj4 = inject_nadgrids(&def.proj4, grid_spec.value());
            return def;
        }
        if let Some(params) = self.towgs84_overrides.get(&def.crs) {
            def.proj4 = inject_towgs84(&def.proj4, params.value());
            return def;
        }
        if let Some(family) = DatumFamily::of_definition(&def) {
            if let Some(params) = self.datum_family_towgs84.get(&family) {
                def.proj4 = inject_towgs84(&def.proj4, params.value());
            }
        }
        def
    }
}

impl CrsRegistry for OfflineCrsRegistry {
    fn lookup(&self, crs: &CrsRef) -> GsResult<CrsDefinition> {
        let base = self.lookup_base(crs)?;
        Ok(self.apply_datum_overrides(base))
    }

    fn search(&self, query: &str, limit: usize) -> Vec<CrsDefinition> {
        self.search_filtered(&CrsSearchFilter {
            query: Some(query.to_owned()),
            limit,
            ..CrsSearchFilter::default()
        })
    }

    fn transform(&self, source: &CrsRef, target: &CrsRef) -> GsResult<Arc<dyn CoordTransform>> {
        self.get_proj_transform(source, target)
            .map(|tf| tf as Arc<dyn CoordTransform>)
    }
}

fn canonical_lookup_key(crs: &CrsRef) -> CrsRef {
    if crs.is_crs84() {
        CrsRef::crs84()
    } else {
        CrsRef::new(&crs.authority, &crs.code)
    }
}

fn score_crs_match(def: &CrsDefinition, q_lower: &str) -> Option<u8> {
    let auth_code = def.crs.as_auth_code().to_ascii_lowercase();
    let code_lower = def.crs.code.to_ascii_lowercase();
    let name_lower = def.name.to_ascii_lowercase();

    if auth_code == q_lower || code_lower == q_lower {
        Some(0)
    } else if auth_code.starts_with(q_lower) || code_lower.starts_with(q_lower) {
        Some(1)
    } else if name_lower.starts_with(q_lower) {
        Some(2)
    } else if name_lower.contains(q_lower) || auth_code.contains(q_lower) {
        Some(3)
    } else {
        // Multi-token AND match across name + auth_code
        let tokens: Vec<&str> = q_lower.split_whitespace().collect();
        if tokens.len() > 1
            && tokens
                .iter()
                .all(|t| name_lower.contains(t) || auth_code.contains(t))
        {
            Some(4)
        } else {
            None
        }
    }
}

/// Strip existing datum/shift parameters and inject `+towgs84=...` while preserving the ellipsoid.
fn inject_towgs84(proj4: &str, params: &HelmertParams) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let mut had_ellps_or_a = false;
    let mut fallback_ellps: Option<&'static str> = None;

    for tok in proj4.split_whitespace() {
        let low = tok.to_ascii_lowercase();
        if low.starts_with("+ellps=") || low.starts_with("+a=") || low.starts_with("+r=") {
            had_ellps_or_a = true;
            tokens.push(tok.to_owned());
        } else if low.starts_with("+towgs84=") || low.starts_with("+nadgrids=") {
            // Strip previous datum shift
        } else if let Some(d) = low.strip_prefix("+datum=") {
            // Preserve the ellipsoid implied by +datum when replacing datum shift
            fallback_ellps = match d {
                "wgs84" => Some("+ellps=WGS84"),
                "nad83" => Some("+ellps=GRS80"),
                "osgb36" => Some("+ellps=airy"),
                _ => None,
            };
        } else if low == "+no_defs" {
            // Re-append at end
        } else {
            tokens.push(tok.to_owned());
        }
    }

    if !had_ellps_or_a {
        if let Some(ellps) = fallback_ellps {
            tokens.push(ellps.to_owned());
        }
    }
    tokens.push(params.to_proj4_token());
    tokens.push("+no_defs".to_owned());
    tokens.join(" ")
}

/// Strip existing datum/shift parameters and inject `+nadgrids=<spec>` while preserving the ellipsoid.
fn inject_nadgrids(proj4: &str, grid_spec: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let mut had_ellps_or_a = false;
    let mut fallback_ellps: Option<&'static str> = None;

    for tok in proj4.split_whitespace() {
        let low = tok.to_ascii_lowercase();
        if low.starts_with("+ellps=") || low.starts_with("+a=") || low.starts_with("+r=") {
            had_ellps_or_a = true;
            tokens.push(tok.to_owned());
        } else if low.starts_with("+towgs84=") || low.starts_with("+nadgrids=") {
            // Strip previous datum shift
        } else if let Some(d) = low.strip_prefix("+datum=") {
            fallback_ellps = match d {
                "wgs84" => Some("+ellps=WGS84"),
                "nad83" => Some("+ellps=GRS80"),
                "osgb36" => Some("+ellps=airy"),
                _ => None,
            };
        } else if low == "+no_defs" {
            // Re-append at end
        } else {
            tokens.push(tok.to_owned());
        }
    }

    if !had_ellps_or_a {
        if let Some(ellps) = fallback_ellps {
            tokens.push(ellps.to_owned());
        }
    }
    tokens.push(format!("+nadgrids={grid_spec}"));
    tokens.push("+no_defs".to_owned());
    tokens.join(" ")
}
