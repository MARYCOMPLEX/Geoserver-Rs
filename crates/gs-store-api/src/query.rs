//! Vector query planning, sorting, dimensions, and native MVT requests (`SAPI-02`, `SAPI-09`).

use chrono::{DateTime, Utc};
use geo_types::Geometry;
use gs_cql2::Expr;
use gs_crs::CrsRef;
use gs_kernel::BBox2D;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Sort ordering direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    Asc,
    Desc,
}

/// Single sort key in a [`VectorQuery`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortSpec {
    pub field: String,
    pub direction: SortDirection,
}

impl SortSpec {
    #[must_use]
    pub fn asc(field: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            direction: SortDirection::Asc,
        }
    }

    #[must_use]
    pub fn desc(field: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            direction: SortDirection::Desc,
        }
    }
}

/// Execution hints forwarded to store backends (e.g. batch size, approximate counts).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryHints {
    pub batch_size: usize,
    pub exact_count: bool,
    pub screen_dpi: Option<f64>,
    pub use_spatial_index: bool,
}

impl Default for QueryHints {
    fn default() -> Self {
        Self {
            batch_size: 1024,
            exact_count: false,
            screen_dpi: None,
            use_spatial_index: true,
        }
    }
}

/// Single dimension slice value for TIME, ELEVATION, or custom `DIM_*` parameters (`SAPI-09`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DimensionValue {
    Instant(DateTime<Utc>),
    TimeRange {
        start: Option<DateTime<Utc>>,
        end: Option<DateTime<Utc>>,
    },
    Number(f64),
    NumberRange {
        min: Option<f64>,
        max: Option<f64>,
    },
    Text(String),
}

/// Declared domain metadata for a layer/coverage dimension (WMS/WCS Capabilities).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionDomain {
    pub name: String,
    pub units: Option<String>,
    pub unit_symbol: Option<String>,
    pub default_value: Option<String>,
    pub nearest_match: bool,
    pub extent_values: Vec<String>,
}

/// Multi-dimensional slice selection passed to vector and raster reads (`SAPI-09`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DimensionSlice {
    pub time: Option<DimensionValue>,
    pub elevation: Option<DimensionValue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, DimensionValue>,
}

impl DimensionSlice {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.time.is_none() && self.elevation.is_none() && self.custom.is_empty()
    }
}

/// Unified vector query plan shared by WMS, WFS, MVT, OGC API, and ACL rewriters (`SAPI-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorQuery {
    pub native_name: String,
    pub bbox: Option<BBox2D>,
    pub bbox_crs: Option<CrsRef>,
    pub filter: Option<Expr>,
    /// `None` means all fields; `Some(vec)` restricts output attributes to that whitelist.
    pub properties: Option<Vec<String>>,
    pub include_geometry: bool,
    pub sort_by: Vec<SortSpec>,
    pub offset: Option<u64>,
    pub limit: Option<u64>,
    pub target_crs: Option<CrsRef>,
    /// Simplification tolerance expressed in native/target CRS units for render pushdown.
    pub simplify_tolerance: Option<f64>,
    /// Optional spatial fence polygon injected by `gs-security` ACL rewriter.
    pub clip_geometry: Option<Geometry<f64>>,
    pub dimensions: DimensionSlice,
    /// Bound SQL view parameters (validated before reaching the store!).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub view_params: BTreeMap<String, String>,
    pub hints: QueryHints,
}

impl VectorQuery {
    /// Start a new query targeting `native_name`.
    #[must_use]
    pub fn new(native_name: impl Into<String>) -> Self {
        Self {
            native_name: native_name.into(),
            bbox: None,
            bbox_crs: None,
            filter: None,
            properties: None,
            include_geometry: true,
            sort_by: Vec::new(),
            offset: None,
            limit: None,
            target_crs: None,
            simplify_tolerance: None,
            clip_geometry: None,
            dimensions: DimensionSlice::default(),
            view_params: BTreeMap::new(),
            hints: QueryHints::default(),
        }
    }

    #[must_use]
    pub fn with_bbox(mut self, bbox: BBox2D, crs: Option<CrsRef>) -> Self {
        self.bbox = Some(bbox);
        self.bbox_crs = crs;
        self
    }

    #[must_use]
    pub fn with_filter(mut self, filter: Expr) -> Self {
        self.filter = Some(filter);
        self
    }

    /// Conjoin (`AND`) an additional filter predicate (e.g. ACL row-level CQL2 rule).
    pub fn and_filter(&mut self, extra: Expr) {
        self.filter = match self.filter.take() {
            Some(existing) => Some(existing.and(extra)),
            None => Some(extra),
        };
    }

    /// Intersect requested columns with an ACL allowed-attributes whitelist (`ACL-08`).
    pub fn restrict_properties(&mut self, allowed: &[String]) {
        let allowed_set: BTreeSet<&str> = allowed.iter().map(String::as_str).collect();
        self.properties = match self.properties.take() {
            Some(requested) => Some(
                requested
                    .into_iter()
                    .filter(|p| allowed_set.contains(p.as_str()))
                    .collect(),
            ),
            None => Some(allowed.to_vec()),
        };
    }

    /// Shrink the query BBOX to the intersection with a fence BBOX (`ACL-09`).
    /// Returns `false` if the intersection is empty (meaning zero features can match).
    pub fn intersect_bbox(&mut self, fence: BBox2D) -> bool {
        match self.bbox {
            Some(existing) => match existing.intersection(&fence) {
                Some(shrunk) => {
                    self.bbox = Some(shrunk);
                    true
                }
                None => false,
            },
            None => {
                self.bbox = Some(fence);
                true
            }
        }
    }

    #[must_use]
    pub fn with_limit(mut self, limit: u64) -> Self {
        self.limit = Some(limit);
        self
    }

    #[must_use]
    pub fn with_offset(mut self, offset: u64) -> Self {
        self.offset = Some(offset);
        self
    }

    #[must_use]
    pub fn with_target_crs(mut self, crs: CrsRef) -> Self {
        self.target_crs = Some(crs);
        self
    }

    #[must_use]
    pub fn with_simplify(mut self, tolerance: f64) -> Self {
        self.simplify_tolerance = Some(tolerance);
        self
    }
}

/// Request payload for database-native MVT generation (e.g. PostGIS `ST_AsMVT`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeMvtRequest {
    pub native_name: String,
    pub layer_name: String,
    pub tile_bbox: BBox2D,
    pub tile_crs: CrsRef,
    pub extent: u32,
    pub buffer: u32,
    pub filter: Option<Expr>,
    pub properties: Option<Vec<String>>,
    pub clip_geometry: Option<Geometry<f64>>,
}
