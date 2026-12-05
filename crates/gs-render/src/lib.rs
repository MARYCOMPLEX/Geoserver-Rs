//! GeoServer-RS Cartographic Rendering & Encoding Pipeline (`gs-render`).
//!
//! Clean-room CPU rendering stack combining `tiny-skia`, `cosmic-text`, `resvg`,
//! `rstar` global label collision avoidance, `DirectRasterPipeline`, MVT encoding,
//! legend graphic generation, WMS decorations, and rendering transforms.

use async_trait::async_trait;
use bytes::Bytes;
use gs_cql2::Expr;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsResult, LayerId, RequestContext};
use gs_store_api::{DimensionSlice, PropertyValue, TileCoord};
use gs_style::StyleIR;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Supported raster & vector map output formats (`ENC-01`..`ENC-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderFormat {
    Png,
    Png8,
    Jpeg { quality: u8 },
    /// Adaptive JPEG/PNG selection based on pixel alpha channel (`ENC-03`).
    JpegPng { quality: u8 },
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
