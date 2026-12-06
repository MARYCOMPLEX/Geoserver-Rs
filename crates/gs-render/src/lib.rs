//! GeoServer-RS Cartographic Rendering & Encoding Pipeline (`gs-render`).
//!
//! Clean-room CPU rendering stack combining `tiny-skia`, `cosmic-text`, `resvg`,
//! `rstar` global label collision avoidance, `DirectRasterPipeline`, MVT v2.1 Protobuf
//! encoding (`prost`), legend graphic generation, WMS decorations, rendering transforms,
//! and multi-format raster/vector output encoders.

pub mod context;
pub mod encode;
pub mod engine;
pub mod hit_test;
pub mod icons;
pub mod label;
pub mod legend;
pub mod raster;
pub mod transform;
pub mod vector;

use async_trait::async_trait;
use bytes::Bytes;
use gs_cql2::Expr;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsResult, LayerId, RequestContext};
use gs_store_api::{DimensionSlice, PropertyValue, TileCoord};
use gs_style::StyleIR;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use context::{
    active_rules_for_scale, compute_style_padding_px, eval_expr, eval_filter_predicate,
    eval_label_text, MetatileSpec, RenderErrorPolicy, RenderLimits, ViewportTransform,
    OGC_STANDARD_DPI,
};
pub use engine::{
    render_legend_json_bytes, DefaultMapRenderer, LayerDataSource, MemoryRenderDataProvider,
    RenderDataProvider,
};
pub use icons::{rasterize_image_bytes, rasterize_svg_bytes, IconCache};
pub use label::{
    place_and_render_labels, FontRegistry, LabelCandidate, LabelCollisionIndex, LabelPlacement,
    LabelRenderReport, PlacedCurvedGlyph, PlacedLabel, ShieldStyle,
};
pub use legend::{
    apply_decorations, build_legend_json, composite_group_legends, render_legend_pixmap,
    DecorationAnchor, LegendJson, LegendOptions, MapDecoration,
};
pub use raster::{
    ColorMapMode, ContrastStretch, DirectRasterPipeline, HillshadeConfig, RasterRenderConfig,
};
pub use transform::{RenderTransformSpec, TransformOutput};
pub use vector::{create_canvas, render_vector_layer, FillPatternKind, VectorLayerRenderParams};

/// Supported raster & vector map output formats (`ENC-01`..`ENC-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderFormat {
    Png,
    Png8,
    Jpeg {
        quality: u8,
    },
    /// Adaptive JPEG/PNG selection based on pixel alpha channel (`ENC-03`).
    JpegPng {
        quality: u8,
    },
    WebpLossless,
    Gif,
    GeoTiff,
    Svg,
    Mvt,
}

impl RenderFormat {
    #[must_use]
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Png8 => "image/png; mode=8bit",
            Self::Jpeg { .. } => "image/jpeg",
            Self::JpegPng { .. } => "image/vnd.jpeg-png",
            Self::WebpLossless => "image/webp",
            Self::Gif => "image/gif",
            Self::GeoTiff => "image/tiff",
            Self::Svg => "image/svg+xml",
            Self::Mvt => "application/vnd.mapbox-vector-tile",
        }
    }

    /// Parse a WMS / WMTS / OGC API MIME string into a [`RenderFormat`].
    #[must_use]
    pub fn from_mime(mime: &str) -> Option<Self> {
        let norm = mime.trim().to_ascii_lowercase();
        match norm.as_str() {
            "image/png" | "png" => Some(Self::Png),
            "image/png; mode=8bit" | "image/png8" | "png8" => Some(Self::Png8),
            "image/jpeg" | "image/jpg" | "jpeg" | "jpg" => Some(Self::Jpeg { quality: 85 }),
            "image/vnd.jpeg-png" | "image/vnd.jpeg-png8" | "jpeg-png" => {
                Some(Self::JpegPng { quality: 85 })
            }
            "image/webp" | "webp" => Some(Self::WebpLossless),
            "image/gif" | "gif" => Some(Self::Gif),
            "image/tiff" | "image/geotiff" | "geotiff" | "tiff" => Some(Self::GeoTiff),
            "image/svg+xml" | "svg" => Some(Self::Svg),
            "application/vnd.mapbox-vector-tile" | "application/x-protobuf" | "mvt" | "pbf" => {
                Some(Self::Mvt)
            }
            _ => None,
        }
    }

    /// Canonical file extension without leading dot.
    #[must_use]
    pub const fn file_extension(self) -> &'static str {
        match self {
            Self::Png | Self::Png8 => "png",
            Self::Jpeg { .. } => "jpg",
            Self::JpegPng { .. } => "png",
            Self::WebpLossless => "webp",
            Self::Gif => "gif",
            Self::GeoTiff => "tif",
            Self::Svg => "svg",
            Self::Mvt => "mvt",
        }
    }
}

/// One layer entry inside a multi-layer [`RenderRequest`].
#[derive(Debug, Clone)]
pub struct RenderLayerSpec {
    pub layer_id: LayerId,
    pub style: StyleIR,
    pub filter: Option<Expr>,
    pub dimensions: DimensionSlice,
}

/// Complete map rendering request model (`RND-01`).
#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub layers: Vec<RenderLayerSpec>,
    pub bbox: BBox2D,
    pub crs: CrsRef,
    pub width: u32,
    pub height: u32,
    pub dpi: f64,
    pub transparent: bool,
    pub bg_color: [u8; 4],
    pub antialias: bool,
    pub format: RenderFormat,
    pub buffer_px: u32,
    pub angle_deg: f64,
    pub format_options: BTreeMap<String, String>,
}

/// Encoded rendering output with resolved MIME type and stage timings (`RND-17`).
#[derive(Debug, Clone)]
pub struct RenderedOutput {
    pub content_type: String,
    pub bytes: Bytes,
    pub width: u32,
    pub height: u32,
    pub is_empty: bool,
    pub query_ms: u64,
    pub render_ms: u64,
    pub encode_ms: u64,
}

/// Pixel-accurate `GetFeatureInfo` request (`WMS-08`..`WMS-12`).
#[derive(Debug, Clone)]
pub struct FeatureInfoRequest {
    pub render: RenderRequest,
    pub pixel_x: u32,
    pub pixel_y: u32,
    pub max_features: usize,
    pub buffer_px: Option<u32>,
}

/// Single feature or raster pixel hit returned by `GetFeatureInfo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeatureInfoHit {
    pub layer_name: String,
    pub feature_id: Option<String>,
    pub properties: BTreeMap<String, PropertyValue>,
}

/// Legend generation request (`LEG-01`..`LEG-05`).
#[derive(Debug, Clone)]
pub struct LegendRequest {
    pub style: StyleIR,
    pub width: u32,
    pub height: u32,
    pub scale_denominator: Option<f64>,
    pub format: RenderFormat,
    pub show_labels: bool,
}

/// Core map & tile rendering contract.
#[async_trait]
pub trait MapRenderer: Send + Sync + 'static {
    async fn render_map(
        &self,
        ctx: &RequestContext,
        req: &RenderRequest,
    ) -> GsResult<RenderedOutput>;

    async fn render_mvt(
        &self,
        ctx: &RequestContext,
        layers: &[RenderLayerSpec],
        coord: TileCoord,
        tile_bbox: BBox2D,
        crs: &CrsRef,
    ) -> GsResult<Bytes>;

    async fn get_feature_info(
        &self,
        ctx: &RequestContext,
        req: &FeatureInfoRequest,
    ) -> GsResult<Vec<FeatureInfoHit>>;

    async fn render_legend(
        &self,
        ctx: &RequestContext,
        req: &LegendRequest,
    ) -> GsResult<RenderedOutput>;
}
