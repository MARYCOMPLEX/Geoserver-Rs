//! Unified [`MapRenderer`] implementation (`DefaultMapRenderer`) orchestrating
//! `DirectRasterPipeline`, `VectorRenderPipeline`, `RenderTransformSpec`, global labeling,
//! WMS decorations, metatile rendering, panic isolation (`catch_unwind`), memory budgeting,
//! and cooperative [`CancellationToken`] checks (`RND-01`..`RND-18`, `B7`).

use crate::context::{compute_style_padding_px, MetatileSpec, RenderLimits, ViewportTransform};
use crate::encode::image_enc::{encode_pixmap_for_format, is_pixmap_empty};
use crate::encode::mvt::{encode_mvt_layers, MvtLayerInput, MvtOptions};
use crate::encode::svg_pdf::{encode_pdf_from_pixmap, encode_svg_vector_layers, SvgLayerInput};
use crate::encode::utfgrid::{encode_utfgrid, UtfGridOptions};
use crate::hit_test::{hit_test_vector_layer, raster_sample_to_hit};
use crate::icons::IconCache;
use crate::label::{place_and_render_labels, FontRegistry, LabelCandidate};
use crate::legend::{
    apply_decorations, build_legend_json, render_legend_pixmap, LegendOptions, MapDecoration,
};
use crate::raster::{DirectRasterPipeline, RasterRenderConfig};
use crate::transform::{
    cluster_points, grid_thinning, heatmap_kde, raster_contours, raster_to_polygons,
    wind_barbs_from_points, wind_barbs_from_raster, RenderTransformSpec,
};
use crate::vector::{create_canvas, render_vector_layer, VectorLayerRenderParams};
use crate::{
    FeatureInfoHit, FeatureInfoRequest, LegendRequest, MapRenderer, RenderFormat, RenderLayerSpec,
    RenderRequest, RenderedOutput,
};
use async_trait::async_trait;
use bytes::Bytes;
use dashmap::DashMap;
use futures::StreamExt;
use geo_types::{Coord, Geometry};
use gs_crs::{CoordTransform, CrsRef, CrsRegistry};
use gs_kernel::{
    run_on_compute_pool, BBox2D, GsError, GsResult, LayerId, MemoryBudget, RequestContext,
};
use gs_store_api::{
    CoverageReader, Feature, NativeMvtRequest, OverviewPolicy, RasterReadPlan, RasterTileBuffer,
    ResamplingMethod, TileCoord, VectorQuery, VectorStore,
};
use gs_style::StyleIR;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;
use tiny_skia::{BlendMode, FilterQuality, Pixmap, PixmapPaint, Transform};

/// Resolved backing data source for a single [`LayerId`] during rendering.
pub enum LayerDataSource {
    VectorStore {
        layer_name: String,
        native_name: String,
        store: Arc<dyn VectorStore>,
        acl_clip_geometry: Option<Geometry<f64>>,
    },
    InMemoryVector {
        layer_name: String,
        features: Arc<Vec<Feature>>,
    },
    Coverage {
        layer_name: String,
        reader: Arc<dyn CoverageReader>,
        acl_clip_geometry: Option<Geometry<f64>>,
    },
    InMemoryRaster {
        layer_name: String,
        raster: Arc<RasterTileBuffer>,
        acl_clip_geometry: Option<Geometry<f64>>,
    },
}

impl fmt::Debug for LayerDataSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VectorStore {
                layer_name,
                native_name,
                ..
            } => f
                .debug_struct("VectorStore")
                .field("layer_name", layer_name)
                .field("native_name", native_name)
                .finish(),
            Self::InMemoryVector {
                layer_name,
                features,
            } => f
                .debug_struct("InMemoryVector")
                .field("layer_name", layer_name)
                .field("feature_count", &features.len())
                .finish(),
            Self::Coverage { layer_name, .. } => f
                .debug_struct("Coverage")
                .field("layer_name", layer_name)
                .finish(),
            Self::InMemoryRaster {
                layer_name, raster, ..
            } => f
                .debug_struct("InMemoryRaster")
                .field("layer_name", layer_name)
                .field("size", &(raster.width, raster.height))
                .finish(),
        }
    }
}

/// Pluggable data resolver allowing `DefaultMapRenderer` to fetch vector & raster sources
/// from catalog/stores or in-memory fixtures.
#[async_trait]
pub trait RenderDataProvider: Send + Sync + 'static {
    async fn resolve_layer(
        &self,
        ctx: &RequestContext,
        layer_id: LayerId,
    ) -> GsResult<LayerDataSource>;
}

/// Simple concurrent in-memory [`RenderDataProvider`] useful for standalone use and testing.
#[derive(Debug, Default)]
pub struct MemoryRenderDataProvider {
    layers: DashMap<LayerId, StoredMemoryLayer>,
}

enum StoredMemoryLayer {
    Vector {
        name: String,
        features: Arc<Vec<Feature>>,
    },
    VectorStore {
        name: String,
        native_name: String,
        store: Arc<dyn VectorStore>,
        acl_clip: Option<Geometry<f64>>,
    },
    Raster {
        name: String,
        raster: Arc<RasterTileBuffer>,
        acl_clip: Option<Geometry<f64>>,
    },
    Coverage {
        name: String,
        reader: Arc<dyn CoverageReader>,
        acl_clip: Option<Geometry<f64>>,
    },
}

impl fmt::Debug for StoredMemoryLayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vector { name, features } => f
                .debug_struct("Vector")
                .field("name", name)
                .field("count", &features.len())
                .finish(),
            Self::VectorStore {
                name, native_name, ..
            } => f
                .debug_struct("VectorStore")
                .field("name", name)
                .field("native_name", native_name)
                .finish(),
            Self::Raster { name, raster, .. } => f
                .debug_struct("Raster")
                .field("name", name)
                .field("dims", &(raster.width, raster.height))
                .finish(),
            Self::Coverage { name, .. } => f.debug_struct("Coverage").field("name", name).finish(),
        }
    }
}

impl MemoryRenderDataProvider {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_vector(&self, id: LayerId, name: impl Into<String>, features: Vec<Feature>) {
        self.layers.insert(
            id,
            StoredMemoryLayer::Vector {
                name: name.into(),
                features: Arc::new(features),
            },
        );
    }

    pub fn insert_vector_store(
        &self,
        id: LayerId,
        name: impl Into<String>,
        native_name: impl Into<String>,
        store: Arc<dyn VectorStore>,
        acl_clip: Option<Geometry<f64>>,
    ) {
        self.layers.insert(
            id,
            StoredMemoryLayer::VectorStore {
                name: name.into(),
                native_name: native_name.into(),
                store,
                acl_clip,
            },
        );
    }

    pub fn insert_raster(
        &self,
        id: LayerId,
        name: impl Into<String>,
        raster: RasterTileBuffer,
        acl_clip: Option<Geometry<f64>>,
    ) {
        self.layers.insert(
            id,
            StoredMemoryLayer::Raster {
                name: name.into(),
                raster: Arc::new(raster),
                acl_clip,
            },
        );
    }

    pub fn insert_coverage(
        &self,
        id: LayerId,
        name: impl Into<String>,
        reader: Arc<dyn CoverageReader>,
        acl_clip: Option<Geometry<f64>>,
    ) {
        self.layers.insert(
            id,
            StoredMemoryLayer::Coverage {
                name: name.into(),
                reader,
                acl_clip,
            },
        );
    }
}

#[async_trait]
impl RenderDataProvider for MemoryRenderDataProvider {
    async fn resolve_layer(
        &self,
        _ctx: &RequestContext,
        layer_id: LayerId,
    ) -> GsResult<LayerDataSource> {
        let entry = self
            .layers
            .get(&layer_id)
            .ok_or_else(|| GsError::not_found("layer", layer_id.to_string()))?;
        Ok(match entry.value() {
            StoredMemoryLayer::Vector { name, features } => LayerDataSource::InMemoryVector {
                layer_name: name.clone(),
                features: Arc::clone(features),
            },
            StoredMemoryLayer::VectorStore {
                name,
                native_name,
                store,
                acl_clip,
            } => LayerDataSource::VectorStore {
                layer_name: name.clone(),
                native_name: native_name.clone(),
                store: Arc::clone(store),
                acl_clip_geometry: acl_clip.clone(),
            },
            StoredMemoryLayer::Raster {
                name,
                raster,
                acl_clip,
            } => LayerDataSource::InMemoryRaster {
                layer_name: name.clone(),
                raster: Arc::clone(raster),
                acl_clip_geometry: acl_clip.clone(),
            },
            StoredMemoryLayer::Coverage {
                name,
                reader,
                acl_clip,
            } => LayerDataSource::Coverage {
                layer_name: name.clone(),
                reader: Arc::clone(reader),
                acl_clip_geometry: acl_clip.clone(),
            },
        })
    }
}

/// Fetched layer payload ready for CPU compute-pool rendering.
enum FetchedLayer {
    Vector {
        layer_name: String,
        features: Vec<Feature>,
        style: StyleIR,
        filter: Option<gs_cql2::Expr>,
    },
    Raster {
        raster: RasterTileBuffer,
        style: StyleIR,
        acl_clip: Option<Geometry<f64>>,
        inverse_transform: Option<Arc<dyn CoordTransform>>,
    },
}

/// Production CPU [`MapRenderer`] combining all `gs-render` pipelines (`RND-01`..`RND-18`).
pub struct DefaultMapRenderer {
    provider: Arc<dyn RenderDataProvider>,
    fonts: Arc<FontRegistry>,
    icons: Arc<IconCache>,
    limits: RenderLimits,
    memory_budget: Arc<MemoryBudget>,
    crs_registry: Option<Arc<dyn CrsRegistry>>,
    default_decorations: Vec<MapDecoration>,
}

impl fmt::Debug for DefaultMapRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DefaultMapRenderer")
            .field("fonts", &self.fonts)
            .field("icons", &self.icons)
            .field("limits", &self.limits)
            .field("memory_budget_used", &self.memory_budget.used_bytes())
            .finish()
    }
}

impl DefaultMapRenderer {
    /// Create a new renderer backed by `provider` with sensible default limits & 256 MiB budget.
    #[must_use]
    pub fn new(provider: Arc<dyn RenderDataProvider>) -> Self {
        let limits = RenderLimits::default();
        let memory_budget = MemoryBudget::new(limits.max_memory_bytes);
        Self {
            provider,
            fonts: Arc::new(FontRegistry::new()),
            icons: Arc::new(IconCache::default()),
            limits,
            memory_budget,
            crs_registry: None,
            default_decorations: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_fonts(mut self, fonts: Arc<FontRegistry>) -> Self {
        self.fonts = fonts;
        self
    }

    #[must_use]
    pub fn with_icons(mut self, icons: Arc<IconCache>) -> Self {
        self.icons = icons;
        self
    }

    #[must_use]
    pub fn with_limits(mut self, limits: RenderLimits) -> Self {
        self.memory_budget = MemoryBudget::new(limits.max_memory_bytes);
        self.limits = limits;
        self
    }

    #[must_use]
    pub fn with_memory_budget(mut self, budget: Arc<MemoryBudget>) -> Self {
        self.memory_budget = budget;
        self
    }

    #[must_use]
    pub fn with_crs_registry(mut self, registry: Arc<dyn CrsRegistry>) -> Self {
        self.crs_registry = Some(registry);
        self
    }

    #[must_use]
    pub fn with_decorations(mut self, decorations: Vec<MapDecoration>) -> Self {
        self.default_decorations = decorations;
        self
    }

    #[must_use]
    pub fn fonts(&self) -> &Arc<FontRegistry> {
        &self.fonts
    }

    #[must_use]
    pub fn icons(&self) -> &Arc<IconCache> {
        &self.icons
    }

    /// Render a 3×3 (or custom `cols × rows`) metatile with gutter and crop into individual
    /// encoded tiles (`RND-11`).
    pub async fn render_metatile(
        &self,
        ctx: &RequestContext,
        base_req: &RenderRequest,
        spec: MetatileSpec,
    ) -> GsResult<Vec<RenderedOutput>> {
        ctx.check_cancelled()?;
        let (meta_w, meta_h) = spec.canvas_size();
        let expanded_bbox = spec.expanded_bbox(base_req.bbox)?;

        let mut meta_req = base_req.clone();
        meta_req.width = meta_w;
        meta_req.height = meta_h;
        meta_req.bbox = expanded_bbox;

        let t_start = Instant::now();
        let (meta_pixmap, query_ms, render_ms) =
            self.render_map_to_pixmap(ctx, &meta_req, &[]).await?;
        ctx.check_cancelled()?;

        let t_enc = Instant::now();
        let cropped = spec.slice_pixmap(&meta_pixmap)?;
        let cell_w = base_req.bbox.width() / f64::from(spec.cols);
        let cell_h = base_req.bbox.height() / f64::from(spec.rows);
        let mut results = Vec::with_capacity(cropped.len());

        for (i, tile_pm) in cropped.into_iter().enumerate() {
            ctx.check_cancelled()?;
            let row = (i as u32) / spec.cols;
            let col = (i as u32) % spec.cols;
            let tile_bbox = BBox2D::new(
                base_req.bbox.min_x + f64::from(col) * cell_w,
                base_req.bbox.max_y - f64::from(row + 1) * cell_h,
                base_req.bbox.min_x + f64::from(col + 1) * cell_w,
                base_req.bbox.max_y - f64::from(row) * cell_h,
            )
            .unwrap_or(base_req.bbox);
            let is_empty = is_pixmap_empty(&tile_pm);
            let (bytes, content_type) = encode_pixmap_for_format(
                &tile_pm,
                base_req.format,
                tile_bbox,
                &base_req.crs,
                base_req.bg_color,
            )?;
            results.push(RenderedOutput {
                content_type,
                bytes,
                width: spec.tile_width,
                height: spec.tile_height,
                is_empty,
                query_ms,
                render_ms,
                encode_ms: t_enc.elapsed().as_millis() as u64,
            });
        }
        let _ = t_start;
        Ok(results)
    }

    /// Render a map with optional explicit WMS [`MapDecoration`] overlays (`LEG-08`).
    pub async fn render_map_with_decorations(
        &self,
        ctx: &RequestContext,
        req: &RenderRequest,
        decorations: &[MapDecoration],
    ) -> GsResult<RenderedOutput> {
        ctx.check_cancelled()?;
        let effective_dpi = req
            .format_options
            .get("dpi")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(req.dpi);
        let mut eff_req = req.clone();
        eff_req.dpi = effective_dpi;

        // Check extended format override (`application/pdf`, `application/json` UTFGrid)
        let format_override = eff_req
            .format_options
            .get("output_format")
            .map(|s| s.to_ascii_lowercase());

        if eff_req.format == RenderFormat::Mvt {
            let t0 = Instant::now();
            let bytes = self
                .render_mvt(
                    ctx,
                    &eff_req.layers,
                    TileCoord::new(0, 0, 0),
                    eff_req.bbox,
                    &eff_req.crs,
                )
                .await?;
            return Ok(RenderedOutput {
                content_type: RenderFormat::Mvt.mime_type().to_owned(),
                is_empty: bytes.is_empty(),
                bytes,
                width: eff_req.width,
                height: eff_req.height,
                query_ms: 0,
                render_ms: 0,
                encode_ms: t0.elapsed().as_millis() as u64,
            });
        }

        if format_override.as_deref() == Some("utfgrid")
            || format_override.as_deref() == Some("application/utfgrid+json")
        {
            let t_q = Instant::now();
            let vp = ViewportTransform::new(
                eff_req.bbox,
                eff_req.crs.clone(),
                eff_req.width,
                eff_req.height,
                eff_req.dpi,
                eff_req.angle_deg,
            )?;
            let fetched = self.fetch_layers(ctx, &eff_req, &vp).await?;
            let query_ms = t_q.elapsed().as_millis() as u64;
            let t_enc = Instant::now();
            let all_features: Vec<Feature> = fetched
                .into_iter()
                .flat_map(|fl| match fl {
                    FetchedLayer::Vector { features, .. } => features,
                    FetchedLayer::Raster { .. } => Vec::new(),
                })
                .collect();
            let bytes = encode_utfgrid(
                &all_features,
                &vp,
                UtfGridOptions::default(),
                &ctx.cancel_token,
            )?;
            return Ok(RenderedOutput {
                content_type: "application/json".to_owned(),
                is_empty: all_features.is_empty(),
                bytes,
                width: eff_req.width,
                height: eff_req.height,
                query_ms,
                render_ms: 0,
                encode_ms: t_enc.elapsed().as_millis() as u64,
            });
        }

        // Vector SVG fast path when all layers are vector and format == Svg
        if eff_req.format == RenderFormat::Svg && decorations.is_empty() {
            let t_q = Instant::now();
            let vp = ViewportTransform::new(
                eff_req.bbox,
                eff_req.crs.clone(),
                eff_req.width,
                eff_req.height,
                eff_req.dpi,
                eff_req.angle_deg,
            )?;
            let fetched = self.fetch_layers(ctx, &eff_req, &vp).await?;
            let query_ms = t_q.elapsed().as_millis() as u64;
            let all_vector = fetched
                .iter()
                .all(|l| matches!(l, FetchedLayer::Vector { .. }));
            if all_vector {
                let t_enc = Instant::now();
                let svg_layers: Vec<SvgLayerInput<'_>> = fetched
                    .iter()
                    .filter_map(|l| match l {
                        FetchedLayer::Vector {
                            layer_name,
                            features,
                            style,
                            ..
                        } => Some(SvgLayerInput {
                            name: layer_name.as_str(),
                            features: features.as_slice(),
                            style,
                        }),
                        FetchedLayer::Raster { .. } => None,
                    })
                    .collect();
                let bytes = encode_svg_vector_layers(
                    &svg_layers,
                    &vp,
                    eff_req.transparent,
                    eff_req.bg_color,
                    &ctx.env_vars,
                )?;
                return Ok(RenderedOutput {
                    content_type: RenderFormat::Svg.mime_type().to_owned(),
                    is_empty: svg_layers.iter().all(|l| l.features.is_empty()),
                    bytes,
                    width: eff_req.width,
                    height: eff_req.height,
                    query_ms,
                    render_ms: 0,
                    encode_ms: t_enc.elapsed().as_millis() as u64,
                });
            }
        }

        let (pixmap, query_ms, render_ms) = self
            .render_map_to_pixmap(ctx, &eff_req, decorations)
            .await?;
        ctx.check_cancelled()?;

        let t_enc = Instant::now();
        let is_empty = is_pixmap_empty(&pixmap);
        let (bytes, content_type) = if format_override.as_deref() == Some("application/pdf")
            || format_override.as_deref() == Some("pdf")
        {
            (
                encode_pdf_from_pixmap(&pixmap, eff_req.bg_color, Some("GeoServer-RS Map"))?,
                "application/pdf".to_owned(),
            )
        } else {
            encode_pixmap_for_format(
                &pixmap,
                eff_req.format,
                eff_req.bbox,
                &eff_req.crs,
                eff_req.bg_color,
            )?
        };
        let encode_ms = t_enc.elapsed().as_millis() as u64;

        metrics::histogram!("gs_render_stage_ms", "stage" => "query").record(query_ms as f64);
        metrics::histogram!("gs_render_stage_ms", "stage" => "render").record(render_ms as f64);
        metrics::histogram!("gs_render_stage_ms", "stage" => "encode").record(encode_ms as f64);

        Ok(RenderedOutput {
            content_type,
            bytes,
            width: eff_req.width,
            height: eff_req.height,
            is_empty,
            query_ms,
            render_ms,
            encode_ms,
        })
    }

    async fn render_map_to_pixmap(
        &self,
        ctx: &RequestContext,
        req: &RenderRequest,
        extra_decorations: &[MapDecoration],
    ) -> GsResult<(Pixmap, u64, u64)> {
        ctx.check_cancelled()?;
        let rgba_bytes = self.limits.validate_dimensions(req.width, req.height)?;
        let _mem_guard = self.memory_budget.try_acquire(rgba_bytes)?;

        let viewport = ViewportTransform::new(
            req.bbox,
            req.crs.clone(),
            req.width,
            req.height,
            req.dpi,
            req.angle_deg,
        )?;

        let t_query = Instant::now();
        let fetched_layers = self.fetch_layers(ctx, req, &viewport).await?;
        let query_ms = t_query.elapsed().as_millis() as u64;
        ctx.check_cancelled()?;

        // Offload CPU rasterization to Rayon pool with catch_unwind panic isolation (`RND-18`, `B7`)
        let t_render = Instant::now();
        let fonts = Arc::clone(&self.fonts);
        let icons = Arc::clone(&self.icons);
        let limits = self.limits.clone();
        let env_vars = Arc::clone(&ctx.env_vars);
        let transparent = req.transparent;
        let bg_color = req.bg_color;
        let antialias = req.antialias;
        let mut all_decos = self.default_decorations.clone();
        all_decos.extend_from_slice(extra_decorations);

        let pixmap =
            run_on_compute_pool("gs-render.map", ctx.cancel_token.clone(), move |cancel| {
                let started = Instant::now();

                // Fast path: single pure raster layer with no vector transform and no decorations (`RRND-01`)
                if fetched_layers.len() == 1 && all_decos.is_empty() {
                    if let FetchedLayer::Raster {
                        ref raster,
                        ref style,
                        ref acl_clip,
                        ref inverse_transform,
                    } = fetched_layers[0]
                    {
                        let has_transform = style
                            .feature_type_styles
                            .iter()
                            .any(|fts| fts.render_transform.is_some());
                        if !has_transform {
                            let cfg = RasterRenderConfig::from_style(style);
                            return DirectRasterPipeline::render_to_pixmap(
                                raster,
                                &viewport,
                                &cfg,
                                inverse_transform.as_ref(),
                                acl_clip.as_ref(),
                                transparent,
                                bg_color,
                                cancel,
                            );
                        }
                    }
                }

                // General multi-layer vector + raster + transform + global-label pipeline (`§6.2`)
                let mut canvas =
                    create_canvas(viewport.width, viewport.height, transparent, bg_color)?;
                let mut label_queue: Vec<LabelCandidate> = Vec::new();

                for (layer_idx, layer) in fetched_layers.into_iter().enumerate() {
                    if cancel.is_cancelled() {
                        return Err(GsError::Cancelled);
                    }
                    limits.check_deadline(started)?;

                    match layer {
                        FetchedLayer::Raster {
                            raster,
                            style,
                            acl_clip,
                            inverse_transform,
                        } => {
                            let transform_spec = style
                                .feature_type_styles
                                .iter()
                                .find_map(|fts| fts.render_transform.as_ref())
                                .map(RenderTransformSpec::from_json)
                                .transpose()?;

                            if let Some(spec) = transform_spec {
                                spec.validate()?;
                                let derived_features = match spec {
                                    RenderTransformSpec::RasterContours {
                                        band,
                                        levels,
                                        interval,
                                    } => raster_contours(
                                        &raster, band, &levels, interval, &limits, cancel,
                                    )?,
                                    RenderTransformSpec::RasterToPolygons {
                                        band,
                                        class_breaks,
                                    } => raster_to_polygons(
                                        &raster,
                                        band,
                                        &class_breaks,
                                        &limits,
                                        cancel,
                                    )?,
                                    RenderTransformSpec::WindBarbs {
                                        grid_stride_px,
                                        scale_factor,
                                        ..
                                    } => wind_barbs_from_raster(
                                        &raster,
                                        0,
                                        1,
                                        grid_stride_px,
                                        scale_factor,
                                        cancel,
                                    )?,
                                    _ => Vec::new(),
                                };
                                let params = VectorLayerRenderParams {
                                    layer_order: layer_idx,
                                    style: &style,
                                    layer_filter: None,
                                    env_vars: &env_vars,
                                    viewport: &viewport,
                                    antialias,
                                    limits: &limits,
                                    started_at: started,
                                };
                                render_vector_layer(
                                    &mut canvas,
                                    &derived_features,
                                    &params,
                                    &icons,
                                    &mut label_queue,
                                    cancel,
                                )?;
                            } else {
                                let cfg = RasterRenderConfig::from_style(&style);
                                let layer_pm = DirectRasterPipeline::render_to_pixmap(
                                    &raster,
                                    &viewport,
                                    &cfg,
                                    inverse_transform.as_ref(),
                                    acl_clip.as_ref(),
                                    true,
                                    [0, 0, 0, 0],
                                    cancel,
                                )?;
                                canvas.draw_pixmap(
                                    0,
                                    0,
                                    layer_pm.as_ref(),
                                    &PixmapPaint {
                                        opacity: 1.0,
                                        blend_mode: BlendMode::SourceOver,
                                        quality: FilterQuality::Nearest,
                                    },
                                    Transform::identity(),
                                    None,
                                );
                            }
                        }
                        FetchedLayer::Vector {
                            features,
                            style,
                            filter,
                            ..
                        } => {
                            let transform_spec = style
                                .feature_type_styles
                                .iter()
                                .find_map(|fts| fts.render_transform.as_ref())
                                .map(RenderTransformSpec::from_json)
                                .transpose()?;

                            if let Some(spec) = transform_spec {
                                spec.validate()?;
                                match spec {
                                    RenderTransformSpec::Heatmap {
                                        radius_px,
                                        weight_attr,
                                        cell_size_px,
                                        normalize,
                                    } => {
                                        let heat_raster = heatmap_kde(
                                            &features,
                                            viewport.bbox,
                                            viewport.crs.clone(),
                                            viewport.width,
                                            viewport.height,
                                            radius_px,
                                            weight_attr.as_deref(),
                                            cell_size_px,
                                            normalize,
                                            &limits,
                                            cancel,
                                        )?;
                                        let cfg = RasterRenderConfig::from_style(&style);
                                        let heat_pm = DirectRasterPipeline::render_to_pixmap(
                                            &heat_raster,
                                            &viewport,
                                            &cfg,
                                            None,
                                            None,
                                            true,
                                            [0, 0, 0, 0],
                                            cancel,
                                        )?;
                                        canvas.draw_pixmap(
                                            0,
                                            0,
                                            heat_pm.as_ref(),
                                            &PixmapPaint::default(),
                                            Transform::identity(),
                                            None,
                                        );
                                        continue;
                                    }
                                    RenderTransformSpec::PointCluster {
                                        cell_size_px,
                                        weight_attr,
                                    } => {
                                        let clustered = cluster_points(
                                            &features,
                                            viewport.bbox,
                                            viewport.width,
                                            viewport.height,
                                            cell_size_px,
                                            weight_attr.as_deref(),
                                            &limits,
                                            cancel,
                                        )?;
                                        let params = VectorLayerRenderParams {
                                            layer_order: layer_idx,
                                            style: &style,
                                            layer_filter: filter.as_ref(),
                                            env_vars: &env_vars,
                                            viewport: &viewport,
                                            antialias,
                                            limits: &limits,
                                            started_at: started,
                                        };
                                        render_vector_layer(
                                            &mut canvas,
                                            &clustered,
                                            &params,
                                            &icons,
                                            &mut label_queue,
                                            cancel,
                                        )?;
                                        continue;
                                    }
                                    RenderTransformSpec::WindBarbs {
                                        u_attr,
                                        v_attr,
                                        scale_factor,
                                        ..
                                    } => {
                                        let arrows = wind_barbs_from_points(
                                            &features,
                                            &u_attr,
                                            &v_attr,
                                            scale_factor,
                                            cancel,
                                        )?;
                                        let params = VectorLayerRenderParams {
                                            layer_order: layer_idx,
                                            style: &style,
                                            layer_filter: filter.as_ref(),
                                            env_vars: &env_vars,
                                            viewport: &viewport,
                                            antialias,
                                            limits: &limits,
                                            started_at: started,
                                        };
                                        render_vector_layer(
                                            &mut canvas,
                                            &arrows,
                                            &params,
                                            &icons,
                                            &mut label_queue,
                                            cancel,
                                        )?;
                                        continue;
                                    }
                                    RenderTransformSpec::GridThinning {
                                        cell_size_px,
                                        max_per_cell,
                                        priority_attr,
                                    } => {
                                        let thinned = grid_thinning(
                                            &features,
                                            viewport.bbox,
                                            viewport.width,
                                            viewport.height,
                                            cell_size_px,
                                            max_per_cell,
                                            priority_attr.as_deref(),
                                            cancel,
                                        )?;
                                        let params = VectorLayerRenderParams {
                                            layer_order: layer_idx,
                                            style: &style,
                                            layer_filter: filter.as_ref(),
                                            env_vars: &env_vars,
                                            viewport: &viewport,
                                            antialias,
                                            limits: &limits,
                                            started_at: started,
                                        };
                                        render_vector_layer(
                                            &mut canvas,
                                            &thinned,
                                            &params,
                                            &icons,
                                            &mut label_queue,
                                            cancel,
                                        )?;
                                        continue;
                                    }
                                    _ => {}
                                }
                            }

                            let params = VectorLayerRenderParams {
                                layer_order: layer_idx,
                                style: &style,
                                layer_filter: filter.as_ref(),
                                env_vars: &env_vars,
                                viewport: &viewport,
                                antialias,
                                limits: &limits,
                                started_at: started,
                            };
                            render_vector_layer(
                                &mut canvas,
                                &features,
                                &params,
                                &icons,
                                &mut label_queue,
                                cancel,
                            )?;
                        }
                    }
                }

                // Phase 2: Cross-layer global label placement & collision resolution (`LBL-08`)
                if !label_queue.is_empty() {
                    place_and_render_labels(&fonts, &mut canvas, label_queue, cancel)?;
                }

                // Phase 3: WMS Map Decorations (`LEG-08`)
                if !all_decos.is_empty() {
                    apply_decorations(&mut canvas, &all_decos, &viewport, &fonts, &icons)?;
                }

                Ok(canvas)
            })
            .await?;

        let render_ms = t_render.elapsed().as_millis() as u64;
        Ok((pixmap, query_ms, render_ms))
    }

    async fn fetch_layers(
        &self,
        ctx: &RequestContext,
        req: &RenderRequest,
        vp: &ViewportTransform,
    ) -> GsResult<Vec<FetchedLayer>> {
        let scale_denom = vp.scale_denominator();
        let dpi_scale = vp.dpi_scale();
        let mut out = Vec::with_capacity(req.layers.len());

        for spec in &req.layers {
            ctx.check_cancelled()?;
            let src = self.provider.resolve_layer(ctx, spec.layer_id).await?;
            let style_pad = compute_style_padding_px(&spec.style, scale_denom, dpi_scale);
            let total_pad_px = style_pad.max(f64::from(req.buffer_px));
            let query_bbox = vp.padded_query_bbox(total_pad_px);

            match src {
                LayerDataSource::InMemoryVector {
                    layer_name,
                    features,
                } => {
                    let filtered: Vec<Feature> = features
                        .iter()
                        .filter(|f| f.bbox().is_none_or(|b| b.intersects(&query_bbox)))
                        .take(self.limits.max_features_per_layer)
                        .cloned()
                        .collect();
                    out.push(FetchedLayer::Vector {
                        layer_name,
                        features: filtered,
                        style: spec.style.clone(),
                        filter: spec.filter.clone(),
                    });
                }
                LayerDataSource::VectorStore {
                    layer_name,
                    native_name,
                    store,
                    acl_clip_geometry,
                } => {
                    let features = self
                        .query_vector_features_reprojected(
                            ctx,
                            store.as_ref(),
                            &native_name,
                            query_bbox,
                            &req.crs,
                            Some(vp.simplify_tolerance()),
                            self.limits.max_features_per_layer,
                            &spec.dimensions,
                            spec.filter.as_ref(),
                            acl_clip_geometry,
                        )
                        .await?;
                    out.push(FetchedLayer::Vector {
                        layer_name,
                        features,
                        style: spec.style.clone(),
                        filter: spec.filter.clone(),
                    });
                }
                LayerDataSource::InMemoryRaster {
                    raster,
                    acl_clip_geometry,
                    ..
                } => {
                    let inv_tf = self.resolve_inverse_transform(&req.crs, &raster.crs)?;
                    out.push(FetchedLayer::Raster {
                        raster: (*raster).clone(),
                        style: spec.style.clone(),
                        acl_clip: acl_clip_geometry,
                        inverse_transform: inv_tf,
                    });
                }
                LayerDataSource::Coverage {
                    reader,
                    acl_clip_geometry,
                    ..
                } => {
                    let rcfg = RasterRenderConfig::from_style(&spec.style);
                    let meta = reader.metadata();
                    let inv_tf = self.resolve_inverse_transform(&req.crs, &meta.crs)?;
                    let read_bbox = match &inv_tf {
                        Some(tf) => tf.transform_bbox(req.bbox).unwrap_or(req.bbox),
                        None => req.bbox,
                    };
                    let plan = RasterReadPlan {
                        bbox: read_bbox,
                        target_crs: Some(meta.crs.clone()),
                        out_width: req.width,
                        out_height: req.height,
                        bands: if rcfg.band_indices.is_empty() {
                            None
                        } else {
                            Some(rcfg.band_indices.clone())
                        },
                        overview_policy: OverviewPolicy::Auto,
                        resampling: ResamplingMethod::Bilinear,
                        dimensions: spec.dimensions.clone(),
                        acl_clip_geometry: acl_clip_geometry.clone(),
                    };
                    let buf = reader.read_window(ctx, &plan).await?;
                    out.push(FetchedLayer::Raster {
                        raster: buf,
                        style: spec.style.clone(),
                        acl_clip: acl_clip_geometry,
                        inverse_transform: inv_tf,
                    });
                }
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    async fn query_vector_features_reprojected(
        &self,
        ctx: &RequestContext,
        store: &dyn VectorStore,
        native_name: &str,
        query_bbox: BBox2D,
        target_crs: &CrsRef,
        simplify_tolerance: Option<f64>,
        max_features: usize,
        dimensions: &gs_store_api::DimensionSlice,
        filter: Option<&gs_cql2::Expr>,
        acl_clip_geometry: Option<Geometry<f64>>,
    ) -> GsResult<Vec<Feature>> {
        let native_crs = store
            .schema(ctx, native_name)
            .await
            .ok()
            .and_then(|s| s.native_crs.clone());

        let needs_reproject = native_crs
            .as_ref()
            .is_some_and(|src| !crs_equivalent(src, target_crs));

        let (effective_bbox, effective_bbox_crs, forward_tf) = if needs_reproject {
            if let (Some(reg), Some(src_crs)) = (&self.crs_registry, native_crs.as_ref()) {
                let inv = reg.transform(target_crs, src_crs)?;
                let fwd = reg.transform(src_crs, target_crs)?;
                let native_bbox = inv.transform_bbox(query_bbox).unwrap_or(query_bbox);
                (native_bbox, src_crs.clone(), Some(fwd))
            } else {
                (query_bbox, target_crs.clone(), None)
            }
        } else {
            (query_bbox, target_crs.clone(), None)
        };

        let mut query = VectorQuery::new(native_name.to_owned())
            .with_bbox(effective_bbox, Some(effective_bbox_crs))
            .with_target_crs(target_crs.clone())
            .with_limit(max_features as u64);
        if forward_tf.is_none() {
            if let Some(tol) = simplify_tolerance {
                query = query.with_simplify(tol);
            }
        }
        query.dimensions = dimensions.clone();
        query.clip_geometry = acl_clip_geometry;
        if let Some(f) = filter {
            query.and_filter(f.clone());
        }

        let mut stream = store.query_features(ctx, &query).await?;
        let mut features = Vec::new();
        while let Some(batch_res) = stream.next().await {
            ctx.check_cancelled()?;
            let batch = batch_res?;
            for mut feat in batch.features {
                if let Some(ref fwd) = forward_tf {
                    if let Some(ref geom) = feat.geometry {
                        if let Ok(reprojected) = fwd.transform_geometry(geom) {
                            feat.geometry = Some(reprojected);
                        }
                    }
                }
                features.push(feat);
                if features.len() >= max_features {
                    break;
                }
            }
            if features.len() >= max_features {
                break;
            }
        }
        Ok(features)
    }

    fn resolve_inverse_transform(
        &self,
        target_crs: &CrsRef,
        source_crs: &CrsRef,
    ) -> GsResult<Option<Arc<dyn CoordTransform>>> {
        if crs_equivalent(target_crs, source_crs) {
            return Ok(None);
        }
        match &self.crs_registry {
            Some(reg) => Ok(Some(reg.transform(target_crs, source_crs)?)),
            None => Ok(None),
        }
    }
}

fn crs_equivalent(a: &CrsRef, b: &CrsRef) -> bool {
    if a == b {
        return true;
    }
    let is_wgs84 = |c: &CrsRef| {
        (c.authority.eq_ignore_ascii_case("EPSG") && c.code == "4326")
            || (c.authority.eq_ignore_ascii_case("OGC") && c.code.eq_ignore_ascii_case("CRS84"))
            || (c.authority.eq_ignore_ascii_case("CRS") && c.code == "84")
    };
    let is_web_merc = |c: &CrsRef| {
        c.authority.eq_ignore_ascii_case("EPSG") && matches!(c.code.as_str(), "3857" | "900913")
    };
    (is_wgs84(a) && is_wgs84(b)) || (is_web_merc(a) && is_web_merc(b))
}

#[async_trait]
impl MapRenderer for DefaultMapRenderer {
    async fn render_map(
        &self,
        ctx: &RequestContext,
        req: &RenderRequest,
    ) -> GsResult<RenderedOutput> {
        self.render_map_with_decorations(ctx, req, &[]).await
    }

    async fn render_mvt(
        &self,
        ctx: &RequestContext,
        layers: &[RenderLayerSpec],
        _coord: TileCoord,
        tile_bbox: BBox2D,
        crs: &CrsRef,
    ) -> GsResult<Bytes> {
        ctx.check_cancelled()?;
        let opts = MvtOptions::default();

        // Try native PostGIS ST_AsMVT fast path if single vector store supports it (`VEC-06`)
        if layers.len() == 1 {
            let spec = &layers[0];
            if let LayerDataSource::VectorStore {
                layer_name,
                native_name,
                store,
                acl_clip_geometry,
            } = self.provider.resolve_layer(ctx, spec.layer_id).await?
            {
                let native_req = NativeMvtRequest {
                    native_name,
                    layer_name,
                    tile_bbox,
                    tile_crs: crs.clone(),
                    extent: opts.extent,
                    buffer: opts.buffer.max(0) as u32,
                    filter: spec.filter.clone(),
                    properties: None,
                    clip_geometry: acl_clip_geometry,
                };
                if let Some(bytes) = store.native_mvt_tile(ctx, &native_req).await? {
                    return Ok(bytes);
                }
            }
        }

        // General CPU MVT encoding path
        let pad_world = tile_bbox.width() * (f64::from(opts.buffer) / f64::from(opts.extent));
        let query_bbox = tile_bbox.expand_by(pad_world);
        let mut owned_layers: Vec<(String, Vec<Feature>)> = Vec::with_capacity(layers.len());

        for spec in layers {
            ctx.check_cancelled()?;
            match self.provider.resolve_layer(ctx, spec.layer_id).await? {
                LayerDataSource::InMemoryVector {
                    layer_name,
                    features,
                } => {
                    let list: Vec<Feature> = features
                        .iter()
                        .filter(|f| {
                            f.bbox().is_none_or(|b| b.intersects(&query_bbox))
                                && spec.filter.as_ref().is_none_or(|expr| {
                                    crate::context::eval_filter_predicate(expr, f, &ctx.env_vars)
                                })
                        })
                        .take(self.limits.max_features_per_layer)
                        .cloned()
                        .collect();
                    owned_layers.push((layer_name, list));
                }
                LayerDataSource::VectorStore {
                    layer_name,
                    native_name,
                    store,
                    acl_clip_geometry,
                } => {
                    let list = self
                        .query_vector_features_reprojected(
                            ctx,
                            store.as_ref(),
                            &native_name,
                            query_bbox,
                            crs,
                            None,
                            self.limits.max_features_per_layer,
                            &spec.dimensions,
                            spec.filter.as_ref(),
                            acl_clip_geometry,
                        )
                        .await?;
                    owned_layers.push((layer_name, list));
                }
                LayerDataSource::Coverage { .. } | LayerDataSource::InMemoryRaster { .. } => {}
            }
        }

        let cancel = ctx.cancel_token.clone();
        run_on_compute_pool("gs-render.mvt", cancel, move |tok| {
            let inputs: Vec<MvtLayerInput<'_>> = owned_layers
                .iter()
                .map(|(name, feats)| MvtLayerInput {
                    name: name.as_str(),
                    features: feats.as_slice(),
                    allowed_properties: None,
                })
                .collect();
            encode_mvt_layers(&inputs, tile_bbox, opts, tok)
        })
        .await
    }

    async fn get_feature_info(
        &self,
        ctx: &RequestContext,
        req: &FeatureInfoRequest,
    ) -> GsResult<Vec<FeatureInfoHit>> {
        ctx.check_cancelled()?;
        if req.max_features == 0 {
            return Ok(Vec::new());
        }
        let vp = ViewportTransform::new(
            req.render.bbox,
            req.render.crs.clone(),
            req.render.width,
            req.render.height,
            req.render.dpi,
            req.render.angle_deg,
        )?;
        let (wx, wy) =
            vp.pixel_to_world(f64::from(req.pixel_x) + 0.5, f64::from(req.pixel_y) + 0.5);
        let scale_denom = vp.scale_denominator();
        let dpi_scale = vp.dpi_scale();

        let mut all_hits = Vec::new();

        // Top-most rendered layer first
        for spec in req.render.layers.iter().rev() {
            ctx.check_cancelled()?;
            if all_hits.len() >= req.max_features {
                break;
            }
            let remaining = req.max_features - all_hits.len();
            let style_pad = compute_style_padding_px(&spec.style, scale_denom, dpi_scale);
            let search_px = req.buffer_px.map_or(style_pad.max(5.0), f64::from);
            let (rx, ry) = vp.pixel_size_world();
            let hit_bbox = BBox2D::new(
                wx - search_px * rx,
                wy - search_px * ry,
                wx + search_px * rx,
                wy + search_px * ry,
            )
            .unwrap_or(req.render.bbox);

            match self.provider.resolve_layer(ctx, spec.layer_id).await? {
                LayerDataSource::InMemoryVector {
                    layer_name,
                    features,
                } => {
                    let hits = hit_test_vector_layer(
                        &layer_name,
                        &features,
                        &spec.style,
                        spec.filter.as_ref(),
                        &ctx.env_vars,
                        &vp,
                        req.pixel_x,
                        req.pixel_y,
                        req.buffer_px,
                        remaining,
                        &ctx.cancel_token,
                    )?;
                    all_hits.extend(hits);
                }
                LayerDataSource::VectorStore {
                    layer_name,
                    native_name,
                    store,
                    acl_clip_geometry,
                } => {
                    let candidates = self
                        .query_vector_features_reprojected(
                            ctx,
                            store.as_ref(),
                            &native_name,
                            hit_bbox,
                            &req.render.crs,
                            None,
                            (remaining * 16).max(64),
                            &spec.dimensions,
                            spec.filter.as_ref(),
                            acl_clip_geometry,
                        )
                        .await?;
                    let hits = hit_test_vector_layer(
                        &layer_name,
                        &candidates,
                        &spec.style,
                        spec.filter.as_ref(),
                        &ctx.env_vars,
                        &vp,
                        req.pixel_x,
                        req.pixel_y,
                        req.buffer_px,
                        remaining,
                        &ctx.cancel_token,
                    )?;
                    all_hits.extend(hits);
                }
                LayerDataSource::Coverage {
                    layer_name, reader, ..
                } => {
                    let meta = reader.metadata();
                    let sample_coord =
                        match self.resolve_inverse_transform(&req.render.crs, &meta.crs)? {
                            Some(tf) => tf
                                .transform_coord(Coord { x: wx, y: wy })
                                .unwrap_or(Coord { x: wx, y: wy }),
                            None => Coord { x: wx, y: wy },
                        };
                    if let Some(sample) = reader
                        .sample_point(ctx, sample_coord, &spec.dimensions)
                        .await?
                    {
                        all_hits.push(raster_sample_to_hit(&layer_name, sample));
                    }
                }
                LayerDataSource::InMemoryRaster {
                    layer_name, raster, ..
                } => {
                    if wx >= raster.bounds.min_x
                        && wx <= raster.bounds.max_x
                        && wy >= raster.bounds.min_y
                        && wy <= raster.bounds.max_y
                    {
                        let col = (((wx - raster.bounds.min_x) / raster.bounds.width().max(1e-12))
                            * f64::from(raster.width))
                        .floor()
                        .clamp(0.0, f64::from(raster.width.saturating_sub(1)))
                            as u32;
                        let row = (((raster.bounds.max_y - wy) / raster.bounds.height().max(1e-12))
                            * f64::from(raster.height))
                        .floor()
                        .clamp(0.0, f64::from(raster.height.saturating_sub(1)))
                            as u32;
                        let mut values = Vec::with_capacity(raster.band_count);
                        let mut names = Vec::with_capacity(raster.band_count);
                        for b in 0..raster.band_count {
                            values.push(raster.sample_as_f64(b, col, row));
                            names.push(format!("band_{b}"));
                        }
                        if values.iter().any(Option::is_some) {
                            let sample = gs_store_api::RasterPixelSample {
                                coord: Coord { x: wx, y: wy },
                                col,
                                row,
                                band_names: names,
                                values,
                                rat_attributes: None,
                            };
                            all_hits.push(raster_sample_to_hit(&layer_name, sample));
                        }
                    }
                }
            }
        }

        all_hits.truncate(req.max_features);
        Ok(all_hits)
    }

    async fn render_legend(
        &self,
        ctx: &RequestContext,
        req: &LegendRequest,
    ) -> GsResult<RenderedOutput> {
        ctx.check_cancelled()?;
        let t0 = Instant::now();
        let fonts = Arc::clone(&self.fonts);
        let icons = Arc::clone(&self.icons);
        let style = req.style.clone();
        let opts = LegendOptions {
            swatch_width: req.width.max(16),
            swatch_height: req.height.max(16),
            show_labels: req.show_labels,
            scale_denominator: req.scale_denominator,
            ..LegendOptions::default()
        };
        let format = req.format;

        let pm = run_on_compute_pool("gs-render.legend", ctx.cancel_token.clone(), move |_| {
            render_legend_pixmap(&style, &opts, &fonts, &icons)
        })
        .await?;
        let render_ms = t0.elapsed().as_millis() as u64;

        let t_enc = Instant::now();
        let is_empty = is_pixmap_empty(&pm);
        let (bytes, content_type) = encode_pixmap_for_format(
            &pm,
            format,
            BBox2D::world_wgs84(),
            &CrsRef::epsg(4326),
            [255, 255, 255, 255],
        )?;
        Ok(RenderedOutput {
            content_type,
            bytes,
            width: pm.width(),
            height: pm.height(),
            is_empty,
            query_ms: 0,
            render_ms,
            encode_ms: t_enc.elapsed().as_millis() as u64,
        })
    }
}

/// Serialize a [`StyleIR`] legend directly into GeoServer-compatible JSON bytes (`LEG-05`).
pub fn render_legend_json_bytes(
    style: &StyleIR,
    scale_denominator: Option<f64>,
) -> GsResult<Bytes> {
    let model = build_legend_json(style, scale_denominator);
    let data = serde_json::to_vec(&model).map_err(|e| GsError::Render {
        message: format!("failed to serialize legend JSON: {e}"),
    })?;
    Ok(Bytes::from(data))
}
