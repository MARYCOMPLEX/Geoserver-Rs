//! GeoServer-RS Unified Styling Engine (`gs-style`).
//!
//! Clean-room implementation based on OGC SLD 1.0 (02-070), OGC Symbology Encoding 1.1
//! (05-077r4), OGC Filter Encoding 1.1 (04-095), and MapLibre Style Specification v8.
//!
//! `StyleIR` is the single source of truth; SLD and MapLibre conversions are
//! explicitly lossy and ALWAYS emit a structured [`ConversionReport`] (`STY-09`, `B5`).

pub mod assets;
pub mod color;
pub mod diagnostics;
pub mod generator;
pub mod ir;
pub mod maplibre;
pub mod scale;
pub mod sld;

pub use assets::{
    collect_style_resources, pack_sprites, pack_sprites_from_dir, GlyphRange, GlyphRangeResponse,
    OfflineGlyphResponder, PbfFontstack, PbfGlyph, PbfGlyphs, SpriteBundle, SpriteEntry,
    SpriteIconInput, SpriteSheet, StyleResourceRefs,
};
pub use diagnostics::{
    byte_offset_to_line_col, codes, validate_style_ir, ConversionSummary, DiagnosticSeverity,
    StyleDiagnostic,
};
pub use generator::{
    classify_numeric, default_style_for_geometry, generate_classified_style,
    generate_unique_values_style, goodness_of_variance_fit, sample_palette, ClassBreak,
    ClassificationMethod, ColorPalette, GeometryKind,
};
pub use ir::{
    BandRef, BackgroundSpec, CategorizeMode, ChannelSelection, ColorMapEntry, ColorMapSpec,
    ColorMapType, CompiledStyleCache, ContrastEnhancement, ContrastMethod, FillExtrusionSpec,
    FillSpec, FontStyle, FontWeight, GraphicFillSpec, GraphicSpec, HeatmapSpec,
    InterpolationMethod, LineCap, LineJoin, LinePlacement, LineSpec, MarkKind, PointPlacement,
    PolygonSpec, RasterSpec, RenderingTransform, RichPassData, RichRuleData, RichSymbolizer,
    ShadedReliefSpec, ShieldResizeMode, SourceKind, SourceSpec, StrokeSpec, StyleBinaryOp,
    StyleEvalContext, StyleExpr, StyleExtensions, StyleUnaryOp, StyleValue, StyleVersionEntry,
    StyleVersionHistory, TextHalo, TextPlacement, TextShield, TextSpec, WellKnownMark,
    DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY, LOCAL_IDEOGRAPH_FONT_META_KEY, STYLE_EXTENSIONS_META_KEY,
};
pub use maplibre::{
    emit_maplibre, emit_maplibre_with_options, parse_maplibre, parse_maplibre_with_scale_config,
    rewrite_maplibre_urls, MapLibreEmitOptions, MapLibreRewriteConfig, TileUrlProtocol,
};
pub use scale::{
    dpi_to_pixel_size_m, latitude_cosine_factor, pixel_size_m_to_dpi, resolution_m_per_px,
    scale_range_to_zoom_range, scale_to_zoom, scale_to_zoom_with_config, zoom_range_to_scale_range,
    zoom_to_scale, zoom_to_scale_with_config, ScaleConversionConfig,
    EARTH_EQUATORIAL_CIRCUMFERENCE_M, MAX_WEB_MERCATOR_LAT_DEG, TILE_SIZE_256, TILE_SIZE_512,
    WEB_MERCATOR_RADIUS_M,
};
pub use sld::{
    emit_sld, pack_sld_zip, parse_sld, parse_sld_as, parse_sld_with_limits, unpack_sld_zip,
    SldPackage, SldSecurityLimits, SldZipLimits,
};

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

impl StyleFormat {
    /// Canonical MIME type for HTTP content negotiation (`OAS`, `WMS`, `REST`).
    #[must_use]
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::MaplibreJson => "application/vnd.mapbox.style+json",
            Self::Sld10 => "application/vnd.ogc.sld+xml",
            Self::Sld11 => "application/vnd.ogc.se+xml",
        }
    }

    /// Standard file extension without leading dot.
    #[must_use]
    pub const fn file_extension(self) -> &'static str {
        match self {
            Self::MaplibreJson => "json",
            Self::Sld10 | Self::Sld11 => "sld",
        }
    }

    /// Auto-detect [`StyleFormat`] from raw XML or JSON text.
    #[must_use]
    pub fn detect(raw: &str) -> Option<Self> {
        let trimmed = raw.trim_start();
        if trimmed.starts_with('{') {
            return Some(Self::MaplibreJson);
        }
        if trimmed.starts_with('<') {
            if trimmed.contains("version=\"1.1")
                || trimmed.contains("version='1.1")
                || trimmed.contains("http://www.opengis.net/se")
            {
                return Some(Self::Sld11);
            }
            return Some(Self::Sld10);
        }
        None
    }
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
    scale::zoom_to_scale(zoom, tile_size_px, 0.0)
}

/// Compiler trait for parsing and emitting styles to/from [`StyleIR`].
pub trait StyleCompiler: Send + Sync {
    fn parse(&self, format: StyleFormat, raw: &str) -> GsResult<(StyleIR, ConversionReport)>;
    fn emit(&self, style: &StyleIR, target: StyleFormat) -> GsResult<(String, ConversionReport)>;
}

/// Default production implementation of [`StyleCompiler`] supporting SLD 1.0, SE 1.1,
/// and MapLibre Style Spec v8 with configurable security limits and scale conversion.
#[derive(Debug, Clone)]
pub struct UnifiedStyleCompiler {
    pub sld_limits: SldSecurityLimits,
    pub maplibre_options: MapLibreEmitOptions,
}

impl Default for UnifiedStyleCompiler {
    fn default() -> Self {
        Self::new()
    }
}

impl UnifiedStyleCompiler {
    /// Create a compiler with default security limits and 512 px equator MapLibre scale config.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sld_limits: SldSecurityLimits::default(),
            maplibre_options: MapLibreEmitOptions::default(),
        }
    }

    /// Override SLD XML security limits (`SLD-11`).
    #[must_use]
    pub const fn with_sld_limits(mut self, limits: SldSecurityLimits) -> Self {
        self.sld_limits = limits;
        self
    }

    /// Override MapLibre emission options (`MBS-04`, `MBS-05`, `B5`).
    #[must_use]
    pub fn with_maplibre_options(mut self, options: MapLibreEmitOptions) -> Self {
        self.maplibre_options = options;
        self
    }

    /// Convert directly from `source_format` to `target_format` via [`StyleIR`], merging
    /// both parse and emit diagnostics into a single [`ConversionReport`] (`B5`).
    pub fn convert(
        &self,
        source_format: StyleFormat,
        raw: &str,
        target_format: StyleFormat,
    ) -> GsResult<(String, StyleIR, ConversionReport)> {
        let (ir, parse_report) = self.parse(source_format, raw)?;
        let (output, emit_report) = self.emit(&ir, target_format)?;
        let mut combined = ConversionReport::new(Some(source_format), Some(target_format));
        combined.extend_from(parse_report);
        combined.extend_from(emit_report);
        Ok((output, ir, combined))
    }
}

impl StyleCompiler for UnifiedStyleCompiler {
    fn parse(&self, format: StyleFormat, raw: &str) -> GsResult<(StyleIR, ConversionReport)> {
        match format {
            StyleFormat::Sld10 | StyleFormat::Sld11 => {
                parse_sld_with_limits(raw, Some(format), &self.sld_limits)
            }
            StyleFormat::MaplibreJson => {
                parse_maplibre_with_scale_config(raw, &self.maplibre_options.scale_config)
            }
        }
    }

    fn emit(&self, style: &StyleIR, target: StyleFormat) -> GsResult<(String, ConversionReport)> {
        match target {
            StyleFormat::Sld10 | StyleFormat::Sld11 => emit_sld(style, target),
            StyleFormat::MaplibreJson => emit_maplibre_with_options(style, &self.maplibre_options),
        }
    }
}
