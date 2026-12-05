//! GeoServer-RS Unified Styling Engine (`gs-style`).
//!
//! Clean-room implementation based on OGC SLD 1.0, OGC Symbology Encoding 1.1,
//! and the MapLibre Style Specification v8.
//!
//! `StyleIR` is the single source of truth; SLD and MapLibre conversions are
//! explicitly lossy and emit a structured [`ConversionReport`] (`STY-09`, `B5`).

use gs_cql2::Expr;
use gs_kernel::GsResult;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// OGC standard rendering pixel size in metres (0.28 mm, OGC 05-077r4 §7.2.4.6.9).
pub const OGC_STANDARD_PIXEL_METRES: f64 = 0.00028;

/// Source style encoding format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StyleFormat {
    MaplibreJson,
    Sld10,
    Sld11,
}

/// Severity of an entry in a style conversion report (`STY-09`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversionSeverity {
    Info,
    Approximated,
    Unsupported,
}

/// One diagnostic line produced during SLD <-> StyleIR <-> MapLibre conversion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversionIssue {
    pub severity: ConversionSeverity,
    pub path: String,
    pub message: String,
}

/// Structured lossiness report accompanying every style import/export (`STY-09`, `SLD-09`, `MBS-08`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversionReport {
    pub source_format: Option<StyleFormat>,
    pub target_format: Option<StyleFormat>,
    pub issues: Vec<ConversionIssue>,
}

/// RGBA color with normalized `[0.0, 1.0]` components.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// Scale denominator visibility range (`[min, max)`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ScaleRange {
    pub min_denominator: Option<f64>,
    pub max_denominator: Option<f64>,
}

/// Symbolizer specification inside a [`StyleRule`] (`STY-02`..`STY-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Symbolizer {
    Polygon {
        fill_color: Option<RgbaColor>,
        fill_opacity: f32,
        stroke_color: Option<RgbaColor>,
        stroke_width: f32,
        dash_array: Vec<f32>,
    },
    Line {
        stroke_color: RgbaColor,
        stroke_width: f32,
        stroke_opacity: f32,
        dash_array: Vec<f32>,
        line_cap: String,
        line_join: String,
        offset: f32,
    },
    Point {
        mark_shape: String,
        size: f32,
        fill_color: Option<RgbaColor>,
        stroke_color: Option<RgbaColor>,
        stroke_width: f32,
        rotation_deg: f32,
        icon_href: Option<String>,
    },
    Text {
        label_expr: String,
        font_family: Vec<String>,
        font_size: f32,
        fill_color: RgbaColor,
        halo_color: Option<RgbaColor>,
        halo_radius: f32,
        follow_line: bool,
        priority: f32,
        vendor_options: BTreeMap<String, String>,
    },
    Raster {
        opacity: f32,
        band_indices: Vec<usize>,
        colormap: Vec<(f64, RgbaColor)>,
        colormap_mode: String,
        hillshade_azimuth: Option<f64>,
        hillshade_altitude: Option<f64>,
    },
}

/// Single rendering rule inside a [`FeatureTypeStyleIr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleRule {
    pub name: String,
    pub title: Option<String>,
    pub filter: Option<Expr>,
    pub else_filter: bool,
    pub scale_range: ScaleRange,
    pub symbolizers: Vec<Symbolizer>,
}

/// Ordered rendering pass grouping rules (maps to SLD `FeatureTypeStyle`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeatureTypeStyleIr {
    pub name: Option<String>,
    pub rules: Vec<StyleRule>,
    pub render_transform: Option<Value>,
}

/// Canonical unified Style Intermediate Representation (`STY-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleIR {
    pub name: String,
    pub title: Option<String>,
    pub abstract_text: Option<String>,
    pub feature_type_styles: Vec<FeatureTypeStyleIr>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, Value>,
}

/// Convert Web Mercator zoom level to approximate OGC scale denominator at the equator (`STY-07`).
#[must_use]
pub fn zoom_to_scale_denominator(zoom: f64, tile_size_px: u32) -> f64 {
    let earth_circumference_m = 40_075_016.685_578_49;
    let meters_per_px = earth_circumference_m / (f64::from(tile_size_px) * 2.0_f64.powf(zoom));
    meters_per_px / OGC_STANDARD_PIXEL_METRES
}

/// Compiler trait for parsing and emitting styles to/from [`StyleIR`].
pub trait StyleCompiler: Send + Sync {
    fn parse(&self, format: StyleFormat, raw: &str) -> GsResult<(StyleIR, ConversionReport)>;
    fn emit(&self, style: &StyleIR, target: StyleFormat) -> GsResult<(String, ConversionReport)>;
}
