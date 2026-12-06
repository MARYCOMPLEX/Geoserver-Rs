//! Vector rendering pipeline built on `tiny-skia` (`RND-03`..`RND-18`).
//!
//! Clean-room two-phase CPU vector renderer:
//! - Phase 1: Scale-filtered rule matching, optional z-order sorting, geometry-to-pixel
//!   transform, polygon fills/patterns, multi-stroke/dashed/offset lines, vector marks &
//!   cached SVG icons, layer opacity & blend modes, and cancellation checkpoints (`B7`).
//! - Phase 2: Global cross-layer text labeling via [`crate::label::place_and_render_labels`].

use crate::context::{
    active_indexed_rules_for_scale, eval_filter_predicate, eval_label_text, parse_blend_mode,
    rgba_to_skia_color, RenderErrorPolicy, RenderLimits, ViewportTransform,
};
use crate::icons::IconCache;
use crate::label::{LabelCandidate, LabelPlacement};
use geo::{Area, Centroid, InteriorPoint, Simplify};
use geo_types::{Coord, Geometry, LineString, MultiPolygon, Polygon};
use gs_cql2::Expr;
use gs_kernel::{GsError, GsResult};
use gs_store_api::{Feature, PropertyValue};
use gs_style::{GraphicFillSpec, MarkKind, RgbaColor, RichSymbolizer, StyleIR, StyleRule, Symbolizer};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder,
    Pattern, Pixmap, PixmapPaint, Rect, SpreadMode, Stroke, StrokeDash, Transform,
};
use tokio_util::sync::CancellationToken;

/// Interval (in features) between cooperative [`CancellationToken`] checks (`B7`, `RND-13`).
const CANCEL_CHECK_INTERVAL: usize = 64;

/// Supported procedural polygon pattern fills (`RND-06`, `STY-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillPatternKind {
    HatchForward,
    HatchBackward,
    CrossHatch,
    Dots,
    Horizontal,
    Vertical,
}

impl FillPatternKind {
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "slash" | "hatch" | "diagonal" | "hatch_forward" => Some(Self::HatchForward),
            "backslash" | "hatch_backward" => Some(Self::HatchBackward),
            "times" | "crosshatch" | "cross_hatch" | "grid" => Some(Self::CrossHatch),
            "dots" | "dot" | "stipple" => Some(Self::Dots),
            "horline" | "horizontal" => Some(Self::Horizontal),
            "vertline" | "vertical" => Some(Self::Vertical),
            _ => None,
        }
    }
}

/// Statistics collected during a vector layer render pass.
#[derive(Debug, Clone, Default)]
pub struct VectorRenderStats {
    pub features_processed: usize,
    pub features_drawn: usize,
    pub labels_collected: usize,
    pub features_skipped_error: usize,
}

/// Parameters controlling a single vector layer rendering pass.
#[derive(Debug, Clone)]
pub struct VectorLayerRenderParams<'a> {
    pub layer_order: usize,
    pub style: &'a StyleIR,
    pub layer_filter: Option<&'a Expr>,
    pub env_vars: &'a HashMap<String, Value>,
    pub viewport: &'a ViewportTransform,
    pub antialias: bool,
    pub limits: &'a RenderLimits,
    pub started_at: Instant,
}

/// Initialize a new `tiny_skia::Pixmap` with transparent or solid background (`RND-14`).
pub fn create_canvas(
    width: u32,
    height: u32,
    transparent: bool,
    bg_color: [u8; 4],
) -> GsResult<Pixmap> {
    let mut pixmap = Pixmap::new(width, height).ok_or_else(|| GsError::Render {
        message: format!("failed to allocate {width}x{height} render canvas"),
    })?;
    if !transparent {
        let color = Color::from_rgba8(bg_color[0], bg_color[1], bg_color[2], bg_color[3]);
        pixmap.fill(color);
    }
    Ok(pixmap)
}

/// Render a vector layer's features onto `canvas`, appending text labels to `label_queue`
/// for Phase-2 cross-layer collision resolution (`RND-03`..`RND-16`, `B7`).
pub fn render_vector_layer(
    canvas: &mut Pixmap,
    features: &[Feature],
    params: &VectorLayerRenderParams<'_>,
    icon_cache: &IconCache,
    label_queue: &mut Vec<LabelCandidate>,
    cancel_token: &CancellationToken,
) -> GsResult<VectorRenderStats> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    params.limits.check_deadline(params.started_at)?;

    let scale_denom = params.viewport.scale_denominator();
    let dpi_scale = params.viewport.dpi_scale() as f32;
    let simplify_tol = params.viewport.simplify_tolerance();

    // Optional layer-level opacity and blend mode (`RND-07`)
    let layer_opacity = params
        .style
        .metadata
        .get("opacity")
        .and_then(Value::as_f64)
        .map_or(1.0_f32, |v| (v as f32).clamp(0.0, 1.0));
    let blend_mode = params
        .style
        .metadata
        .get("blend_mode")
        .or_else(|| params.style.metadata.get("composite"))
        .and_then(Value::as_str)
        .map_or(BlendMode::SourceOver, parse_blend_mode);
    let fill_pattern = params
        .style
        .metadata
        .get("fill_pattern")
        .and_then(Value::as_str)
        .and_then(FillPatternKind::parse);
    let graphic_fills = extract_graphic_fills(params.style);

    // Optional z-order sorting (`RND-08`)
    let sort_spec = extract_z_order_spec(params.style);
    let capped_len = features.len().min(params.limits.max_features_per_layer);
    let mut feature_indices: Vec<usize> = (0..capped_len).collect();
    if let Some((ref field, descending)) = sort_spec {
        feature_indices.sort_by(|&a, &b| {
            let ord = compare_property_values(features[a].get(field), features[b].get(field));
            if descending {
                ord.reverse()
            } else {
                ord
            }
        });
    }

    // Use offscreen layer pixmap when layer opacity < 1 or non-SourceOver blend mode is active
    let needs_layer_composite = layer_opacity < 0.999 || blend_mode != BlendMode::SourceOver;
    let mut offscreen = if needs_layer_composite {
        Some(
            Pixmap::new(canvas.width(), canvas.height()).ok_or_else(|| GsError::Render {
                message: "failed to allocate offscreen compositing pixmap".to_owned(),
            })?,
        )
    } else {
        None
    };
    let target: &mut Pixmap = offscreen.as_mut().unwrap_or(canvas);

    let mut stats = VectorRenderStats::default();

    // Render FeatureTypeStyles strictly in declared order (`RND-08`)
    for (fts_idx, fts) in params.style.feature_type_styles.iter().enumerate() {
        if cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        params.limits.check_deadline(params.started_at)?;

        let active_rules = active_indexed_rules_for_scale(fts, scale_denom);
        if active_rules.is_empty() {
            continue;
        }
        let regular_rules: Vec<(usize, &StyleRule)> = active_rules
            .iter()
            .copied()
            .filter(|(_, r)| !r.else_filter)
            .collect();
        let else_rules: Vec<(usize, &StyleRule)> = active_rules
            .iter()
            .copied()
            .filter(|(_, r)| r.else_filter)
            .collect();

        for (step_idx, &feat_idx) in feature_indices.iter().enumerate() {
            if step_idx % CANCEL_CHECK_INTERVAL == 0 {
                if cancel_token.is_cancelled() {
                    return Err(GsError::Cancelled);
                }
                params.limits.check_deadline(params.started_at)?;
            }

            let feature = &features[feat_idx];
            stats.features_processed += 1;

            if let Some(layer_f) = params.layer_filter {
                if !eval_filter_predicate(layer_f, feature, params.env_vars) {
                    continue;
                }
            }
            let Some(geom) = &feature.geometry else {
                continue;
            };

            let mut matched_rules: Vec<(usize, &StyleRule)> = Vec::new();
            for &(rule_idx, rule) in &regular_rules {
                let matches = rule
                    .filter
                    .as_ref()
                    .is_none_or(|f| eval_filter_predicate(f, feature, params.env_vars));
                if matches {
                    matched_rules.push((rule_idx, rule));
                }
            }
            if matched_rules.is_empty() && !else_rules.is_empty() {
                matched_rules.extend(else_rules.iter().copied());
            }
            if matched_rules.is_empty() {
                continue;
            }

            let draw_geom = simplify_if_large(geom, simplify_tol);
            let mut drew_any = false;

            for (rule_idx, rule) in matched_rules {
                for (sym_idx, sym) in rule.symbolizers.iter().enumerate() {
                    let graphic_fill = graphic_fills.get(&(fts_idx, rule_idx, sym_idx));
                    match draw_symbolizer(
                        target,
                        &draw_geom,
                        feature,
                        sym,
                        params,
                        dpi_scale,
                        fill_pattern,
                        graphic_fill,
                        icon_cache,
                        label_queue,
                    ) {
                        Ok(did_draw) => {
                            if did_draw {
                                drew_any = true;
                            }
                        }
                        Err(err) => {
                            stats.features_skipped_error += 1;
                            if params.limits.on_error == RenderErrorPolicy::Fail {
                                return Err(err);
                            }
                            tracing::debug!(
                                feature_id = %feature.id,
                                error = %err,
                                "skipping symbolizer error per RenderErrorPolicy::Skip"
                            );
                        }
                    }
                }
            }
            if drew_any {
                stats.features_drawn += 1;
            }
        }
    }

    stats.labels_collected = label_queue.len();

    if let Some(layer_pm) = offscreen {
        let paint = PixmapPaint {
            opacity: layer_opacity,
            blend_mode,
            quality: FilterQuality::Bilinear,
        };
        canvas.draw_pixmap(0, 0, layer_pm.as_ref(), &paint, Transform::identity(), None);
    }

    Ok(stats)
}

#[allow(clippy::too_many_arguments)]
fn draw_symbolizer(
    pixmap: &mut Pixmap,
    geom: &Geometry<f64>,
    feature: &Feature,
    sym: &Symbolizer,
    params: &VectorLayerRenderParams<'_>,
    dpi_scale: f32,
    fill_pattern: Option<FillPatternKind>,
    graphic_fill: Option<&GraphicFillSpec>,
    icon_cache: &IconCache,
    label_queue: &mut Vec<LabelCandidate>,
) -> GsResult<bool> {
    match sym {
        Symbolizer::Polygon {
            fill_color,
            fill_opacity,
            stroke_color,
            stroke_width,
            dash_array,
        } => {
            let graphic_fill_tile = graphic_fill.and_then(|gf| {
                let tile = rasterize_graphic_fill_tile(gf, dpi_scale, icon_cache)?;
                let eff_opacity = (*fill_opacity * gf.graphic.opacity).clamp(0.0, 1.0);
                let mut tf = Transform::identity();
                if gf.explicit_size.is_none()
                    && matches!(
                        gf.graphic.mark,
                        MarkKind::ExternalImage { .. } | MarkKind::SvgInline(_)
                    )
                    && (dpi_scale - 1.0).abs() > 1e-3
                {
                    tf = tf.post_scale(dpi_scale, dpi_scale);
                }
                if gf.graphic.rotation_deg.abs() > 1e-3 {
                    tf = tf.post_rotate(gf.graphic.rotation_deg);
                }
                Some((tile, eff_opacity, tf))
            });

            let mut drew = false;
            for_each_polygon(geom, &mut |poly: &Polygon<f64>| {
                if let Some(path) = polygon_to_skia_path(poly, params.viewport) {
                    if let Some(fc) = fill_color {
                        if let Some(pat_kind) = fill_pattern {
                            if let Some(tile) = build_pattern_tile(pat_kind, *fc, *fill_opacity) {
                                let paint = Paint {
                                    shader: Pattern::new(
                                        tile.as_ref(),
                                        SpreadMode::Repeat,
                                        FilterQuality::Nearest,
                                        1.0,
                                        Transform::identity(),
                                    ),
                                    anti_alias: params.antialias,
                                    ..Paint::default()
                                };
                                pixmap.fill_path(
                                    &path,
                                    &paint,
                                    FillRule::EvenOdd,
                                    Transform::identity(),
                                    None,
                                );
                                drew = true;
                            }
                        } else {
                            let mut paint = Paint::default();
                            paint.set_color(rgba_to_skia_color(*fc, *fill_opacity));
                            paint.anti_alias = params.antialias;
                            pixmap.fill_path(
                                &path,
                                &paint,
                                FillRule::EvenOdd,
                                Transform::identity(),
                                None,
                            );
                            drew = true;
                        }
                    }

                    if let Some((ref tile_pm, gf_opacity, pattern_tf)) = graphic_fill_tile {
                        let paint = Paint {
                            shader: Pattern::new(
                                Pixmap::as_ref(tile_pm),
                                SpreadMode::Repeat,
                                FilterQuality::Bilinear,
                                gf_opacity,
                                pattern_tf,
                            ),
                            anti_alias: params.antialias,
                            ..Paint::default()
                        };
                        pixmap.fill_path(
                            &path,
                            &paint,
                            FillRule::EvenOdd,
                            Transform::identity(),
                            None,
                        );
                        drew = true;
                    }

                    if let Some(sc) = stroke_color {
                        if *stroke_width > 0.0 {
                            let mut paint = Paint::default();
                            paint.set_color(rgba_to_skia_color(*sc, 1.0));
                            paint.anti_alias = params.antialias;
                            let stroke = build_stroke(
                                *stroke_width * dpi_scale,
                                "round",
                                "round",
                                dash_array,
                                dpi_scale,
                            );
                            pixmap.stroke_path(
                                &path,
                                &paint,
                                &stroke,
                                Transform::identity(),
                                None,
                            );
                            drew = true;
                        }
                    }
                }
            });
            Ok(drew)
        }
        Symbolizer::Line {
            stroke_color,
            stroke_width,
            stroke_opacity,
            dash_array,
            line_cap,
            line_join,
            offset,
        } => {
            if *stroke_width <= 0.0 {
                return Ok(false);
            }
            let mut drew = false;
            let mut paint = Paint::default();
            paint.set_color(rgba_to_skia_color(*stroke_color, *stroke_opacity));
            paint.anti_alias = params.antialias;
            let stroke = build_stroke(
                *stroke_width * dpi_scale,
                line_cap,
                line_join,
                dash_array,
                dpi_scale,
            );
            let px_offset = *offset * dpi_scale;

            for_each_linestring_coords(geom, &mut |coords: &[Coord<f64>]| {
                let mut pts: Vec<(f32, f32)> = coords
                    .iter()
                    .map(|c| params.viewport.world_to_pixel(c.x, c.y))
                    .collect();
                if px_offset.abs() > 1e-3 {
                    pts = offset_polyline(&pts, px_offset);
                }
                if let Some(path) = polyline_to_skia_path(&pts, false) {
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    drew = true;
                }
            });
            Ok(drew)
        }
        Symbolizer::Point {
            mark_shape,
            size,
            fill_color,
            stroke_color,
            stroke_width,
            rotation_deg,
            icon_href,
        } => {
            let scaled_size = (*size * dpi_scale).max(1.0);
            let mut drew = false;
            let anchors = extract_point_anchors(geom);
            for coord in anchors {
                let (px, py) = params.viewport.world_to_pixel(coord.x, coord.y);
                if let Some(href) = icon_href {
                    let dim = scaled_size.round().clamp(1.0, 512.0) as u32;
                    match icon_cache.get_or_rasterize(href, dim, dim) {
                        Ok(sprite) => {
                            let tf =
                                Transform::from_translate(-(dim as f32) * 0.5, -(dim as f32) * 0.5)
                                    .post_rotate(*rotation_deg)
                                    .post_translate(px, py);
                            let pp = PixmapPaint {
                                opacity: 1.0,
                                blend_mode: BlendMode::SourceOver,
                                quality: FilterQuality::Bilinear,
                            };
                            pixmap.draw_pixmap(0, 0, Pixmap::as_ref(&sprite), &pp, tf, None);
                        }
                        Err(err) => {
                            tracing::warn!(
                                icon_href = %href,
                                error = %err,
                                "external graphic icon unavailable, falling back to vector mark"
                            );
                            draw_vector_mark(
                                pixmap,
                                mark_shape,
                                px,
                                py,
                                scaled_size,
                                *fill_color,
                                *stroke_color,
                                *stroke_width * dpi_scale,
                                *rotation_deg,
                                params.antialias,
                            );
                        }
                    }
                    drew = true;
                } else {
                    draw_vector_mark(
                        pixmap,
                        mark_shape,
                        px,
                        py,
                        scaled_size,
                        *fill_color,
                        *stroke_color,
                        *stroke_width * dpi_scale,
                        *rotation_deg,
                        params.antialias,
                    );
                    drew = true;
                }
            }
            Ok(drew)
        }
        Symbolizer::Text {
            label_expr,
            font_family,
            font_size,
            fill_color,
            halo_color,
            halo_radius,
            follow_line,
            priority,
            vendor_options,
        } => {
            let Some(text) = eval_label_text(label_expr, feature, params.env_vars) else {
                return Ok(false);
            };
            let scaled_font_size = (*font_size * dpi_scale).max(4.0);
            let scaled_halo = (*halo_radius * dpi_scale).max(0.0);

            let placements = build_label_placements(geom, params.viewport, *follow_line, vendor_options);
            let mut added = false;
            for placement in placements {
                let cand = LabelCandidate::from_symbolizer(
                    text.clone(),
                    font_family.clone(),
                    scaled_font_size,
                    *fill_color,
                    *halo_color,
                    scaled_halo,
                    placement,
                    *priority,
                    params.layer_order,
                    vendor_options,
                );
                label_queue.push(cand);
                added = true;
            }
            Ok(added)
        }
        Symbolizer::Raster { .. } => Ok(false),
    }
}

/// Draw a standard cartographic point mark (`circle`, `square`, `triangle`, `star`, `cross`, `x`,
/// `diamond`, `pentagon`, `hexagon`, or `wkt://...`) centered at `(cx, cy)` (`RND-06`, `STY-05`).
#[allow(clippy::too_many_arguments)]
pub fn draw_vector_mark(
    pixmap: &mut Pixmap,
    mark_shape: &str,
    cx: f32,
    cy: f32,
    size: f32,
    fill_color: Option<RgbaColor>,
    stroke_color: Option<RgbaColor>,
    stroke_width: f32,
    rotation_deg: f32,
    antialias: bool,
) {
    let half = (size * 0.5).max(0.5);
    let shape_norm = mark_shape.trim().to_ascii_lowercase();

    let path = if let Some(wkt_str) = mark_shape.trim().strip_prefix("wkt://") {
        build_wkt_mark_path(wkt_str, half)
    } else {
        match shape_norm.as_str() {
            "square" | "rect" | "rectangle" => {
                Rect::from_xywh(-half, -half, size, size).map(PathBuilder::from_rect)
            }
            "triangle" => {
                let mut pb = PathBuilder::new();
                pb.move_to(0.0, -half);
                pb.line_to(half * 0.866, half * 0.5);
                pb.line_to(-half * 0.866, half * 0.5);
                pb.close();
                pb.finish()
            }
            "diamond" => {
                let mut pb = PathBuilder::new();
                pb.move_to(0.0, -half);
                pb.line_to(half, 0.0);
                pb.line_to(0.0, half);
                pb.line_to(-half, 0.0);
                pb.close();
                pb.finish()
            }
            "star" => build_star_path(5, half, half * 0.42),
            "pentagon" => build_regular_polygon_path(5, half),
            "hexagon" => build_regular_polygon_path(6, half),
            "cross" | "plus" => {
                let arm = (half * 0.3).max(1.0);
                let mut pb = PathBuilder::new();
                pb.move_to(-arm, -half);
                pb.line_to(arm, -half);
                pb.line_to(arm, -arm);
                pb.line_to(half, -arm);
                pb.line_to(half, arm);
                pb.line_to(arm, arm);
                pb.line_to(arm, half);
                pb.line_to(-arm, half);
                pb.line_to(-arm, arm);
                pb.line_to(-half, arm);
                pb.line_to(-half, -arm);
                pb.line_to(-arm, -arm);
                pb.close();
                pb.finish()
            }
            "x" => {
                let mut pb = PathBuilder::new();
                pb.move_to(-half, -half);
                pb.line_to(half, half);
                pb.move_to(half, -half);
                pb.line_to(-half, half);
                pb.finish()
            }
            _ => PathBuilder::from_circle(0.0, 0.0, half),
        }
    };

    let Some(base_path) = path else {
        return;
    };
    let tf = Transform::from_rotate(rotation_deg).post_translate(cx, cy);
    let Some(transformed) = base_path.transform(tf) else {
        return;
    };

    let is_stroke_only = shape_norm == "x";
    if !is_stroke_only {
        if let Some(fc) = fill_color {
            let mut paint = Paint::default();
            paint.set_color(rgba_to_skia_color(fc, 1.0));
            paint.anti_alias = antialias;
            pixmap.fill_path(
                &transformed,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
    if let Some(sc) = stroke_color.or(if is_stroke_only { fill_color } else { None }) {
        let sw = if is_stroke_only {
            stroke_width.max(1.5)
        } else {
            stroke_width
        };
        if sw > 0.0 {
            let mut paint = Paint::default();
            paint.set_color(rgba_to_skia_color(sc, 1.0));
            paint.anti_alias = antialias;
            let stroke = Stroke {
                width: sw,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&transformed, &paint, &stroke, Transform::identity(), None);
        }
    }
}

fn build_star_path(points: usize, outer_r: f32, inner_r: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let total = points * 2;
    for i in 0..total {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / (points as f32);
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        let x = r * angle.cos();
        let y = r * angle.sin();
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    pb.finish()
}

fn build_regular_polygon_path(sides: usize, radius: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for i in 0..sides {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::TAU / (sides as f32);
        let x = radius * angle.cos();
        let y = radius * angle.sin();
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    pb.finish()
}

fn build_wkt_mark_path(wkt_str: &str, half_size: f32) -> Option<Path> {
    let geom = gs_geo::from_wkt(wkt_str).ok()?;
    let mut pb = PathBuilder::new();
    let scale = half_size * 2.0;
    let mut has_any = false;
    for_each_linestring_coords(&geom, &mut |coords: &[Coord<f64>]| {
        for (i, c) in coords.iter().enumerate() {
            let x = (c.x as f32) * scale;
            let y = -(c.y as f32) * scale;
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
            has_any = true;
        }
    });
    if !has_any {
        return None;
    }
    pb.finish()
}

/// Extract all polygon [`GraphicFillSpec`] definitions from `style`'s `StyleExtensions`,
/// indexed by `(fts_idx, rule_idx, sym_idx)`.
pub(crate) fn extract_graphic_fills(
    style: &StyleIR,
) -> HashMap<(usize, usize, usize), GraphicFillSpec> {
    let mut map = HashMap::new();
    let Some(ext) = style.extensions() else {
        return map;
    };
    for (fts_idx, pass) in ext.passes.into_iter().enumerate() {
        for (rule_idx, rule) in pass.rules.into_iter().enumerate() {
            let mut core_sym_idx = 0usize;
            for rsym in rule.rich_symbolizers {
                if matches!(
                    rsym,
                    RichSymbolizer::Background(_) | RichSymbolizer::Heatmap(_)
                ) {
                    continue;
                }
                match rsym {
                    RichSymbolizer::Polygon(poly) => {
                        if let Some(gf) = poly.fill.and_then(|f| f.graphic_fill) {
                            map.insert((fts_idx, rule_idx, core_sym_idx), gf);
                        }
                    }
                    RichSymbolizer::FillExtrusion(fe) => {
                        if let Some(gf) = fe.fill.graphic_fill {
                            map.insert((fts_idx, rule_idx, core_sym_idx), gf);
                        }
                    }
                    _ => {}
                }
                core_sym_idx += 1;
            }
        }
    }
    map
}

/// Resolve and rasterize a [`GraphicFillSpec`] into a repeatable tile [`Pixmap`] (`RND-06`, `STY-03`).
pub(crate) fn rasterize_graphic_fill_tile(
    gf: &GraphicFillSpec,
    dpi_scale: f32,
    icon_cache: &IconCache,
) -> Option<Arc<Pixmap>> {
    match &gf.graphic.mark {
        MarkKind::ExternalImage { href, .. } | MarkKind::SvgInline(href) => {
            if href.trim().is_empty() {
                return None;
            }
            let explicit_sz = gf
                .explicit_size
                .filter(|&s| s.is_finite() && s > 0.0)
                .map(|s| (s * dpi_scale).round().clamp(1.0, 512.0) as u32);
            match icon_cache.get_or_rasterize_natural(href, explicit_sz) {
                Ok(pm) => Some(pm),
                Err(err) => {
                    tracing::warn!(
                        icon_href = %href,
                        error = %err,
                        "polygon GraphicFill texture unavailable"
                    );
                    None
                }
            }
        }
        MarkKind::WellKnown(wk) => {
            let name = wk.as_str();
            let norm = name.strip_prefix("shape://").unwrap_or(name);
            let pattern_kind = match norm.to_ascii_lowercase().as_str() {
                "slash" | "hatch" | "hatch_forward" => Some(FillPatternKind::HatchForward),
                "backslash" | "hatch_backward" => Some(FillPatternKind::HatchBackward),
                "times" | "crosshatch" | "cross_hatch" => Some(FillPatternKind::CrossHatch),
                "horline" | "horizontal" => Some(FillPatternKind::Horizontal),
                "vertline" | "vertical" => Some(FillPatternKind::Vertical),
                "dot" | "dots" => Some(FillPatternKind::Dots),
                _ => None,
            };
            if let Some(kind) = pattern_kind {
                let color = gf
                    .graphic
                    .stroke
                    .as_ref()
                    .map(|s| s.color)
                    .or_else(|| gf.graphic.fill.as_ref().and_then(|f| f.color))
                    .unwrap_or(RgbaColor {
                        r: 0.25,
                        g: 0.25,
                        b: 0.25,
                        a: 1.0,
                    });
                let opacity = gf
                    .graphic
                    .stroke
                    .as_ref()
                    .map(|s| s.opacity)
                    .or_else(|| gf.graphic.fill.as_ref().map(|f| f.opacity))
                    .unwrap_or(1.0);
                return build_pattern_tile(kind, color, opacity).map(Arc::new);
            }
            let dim = (gf.explicit_size.unwrap_or(gf.graphic.size).max(4.0) * dpi_scale)
                .round()
                .clamp(4.0, 256.0) as u32;
            let mut tile = Pixmap::new(dim, dim)?;
            let cx = dim as f32 * 0.5;
            let cy = dim as f32 * 0.5;
            draw_vector_mark(
                &mut tile,
                name,
                cx,
                cy,
                (dim as f32) * 0.75,
                gf.graphic.fill.as_ref().and_then(|f| f.color),
                gf.graphic.stroke.as_ref().map(|s| s.color),
                gf.graphic.stroke.as_ref().map_or(0.0, |s| s.width) * dpi_scale,
                0.0,
                true,
            );
            Some(Arc::new(tile))
        }
        MarkKind::Wkt(wkt) => {
            let dim = (gf.explicit_size.unwrap_or(gf.graphic.size).max(4.0) * dpi_scale)
                .round()
                .clamp(4.0, 256.0) as u32;
            let mut tile = Pixmap::new(dim, dim)?;
            let cx = dim as f32 * 0.5;
            let cy = dim as f32 * 0.5;
            draw_vector_mark(
                &mut tile,
                &format!("wkt://{wkt}"),
                cx,
                cy,
                (dim as f32) * 0.75,
                gf.graphic.fill.as_ref().and_then(|f| f.color),
                gf.graphic.stroke.as_ref().map(|s| s.color),
                gf.graphic.stroke.as_ref().map_or(0.0, |s| s.width) * dpi_scale,
                0.0,
                true,
            );
            Some(Arc::new(tile))
        }
    }
}

/// Build a repeating procedural tile pixmap for polygon pattern fills (`RND-06`).
fn build_pattern_tile(kind: FillPatternKind, color: RgbaColor, opacity: f32) -> Option<Pixmap> {
    let tile_size = 12u32;
    let mut tile = Pixmap::new(tile_size, tile_size)?;
    let mut paint = Paint::default();
    paint.set_color(rgba_to_skia_color(color, opacity));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: 1.5,
        ..Stroke::default()
    };
    let s = tile_size as f32;

    match kind {
        FillPatternKind::HatchForward => {
            let mut pb = PathBuilder::new();
            pb.move_to(0.0, s);
            pb.line_to(s, 0.0);
            pb.move_to(-s * 0.5, s * 0.5);
            pb.line_to(s * 0.5, -s * 0.5);
            pb.move_to(s * 0.5, s * 1.5);
            pb.line_to(s * 1.5, s * 0.5);
            if let Some(p) = pb.finish() {
                tile.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        FillPatternKind::HatchBackward => {
            let mut pb = PathBuilder::new();
            pb.move_to(0.0, 0.0);
            pb.line_to(s, s);
            if let Some(p) = pb.finish() {
                tile.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        FillPatternKind::CrossHatch => {
            let mut pb = PathBuilder::new();
            pb.move_to(0.0, s);
            pb.line_to(s, 0.0);
            pb.move_to(0.0, 0.0);
            pb.line_to(s, s);
            if let Some(p) = pb.finish() {
                tile.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        FillPatternKind::Horizontal => {
            let mut pb = PathBuilder::new();
            pb.move_to(0.0, s * 0.5);
            pb.line_to(s, s * 0.5);
            if let Some(p) = pb.finish() {
                tile.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        FillPatternKind::Vertical => {
            let mut pb = PathBuilder::new();
            pb.move_to(s * 0.5, 0.0);
            pb.line_to(s * 0.5, s);
            if let Some(p) = pb.finish() {
                tile.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        FillPatternKind::Dots => {
            if let Some(c) = PathBuilder::from_circle(s * 0.5, s * 0.5, 2.0) {
                tile.fill_path(&c, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
    Some(tile)
}

fn build_stroke(
    width: f32,
    cap_name: &str,
    join_name: &str,
    dash_array: &[f32],
    dpi_scale: f32,
) -> Stroke {
    let line_cap = match cap_name.trim().to_ascii_lowercase().as_str() {
        "round" => LineCap::Round,
        "square" => LineCap::Square,
        _ => LineCap::Butt,
    };
    let line_join = match join_name.trim().to_ascii_lowercase().as_str() {
        "round" => LineJoin::Round,
        "bevel" => LineJoin::Bevel,
        _ => LineJoin::Miter,
    };
    let dash = if !dash_array.is_empty() {
        let mut scaled: Vec<f32> = dash_array
            .iter()
            .map(|&d| (d * dpi_scale).max(0.5))
            .collect();
        if scaled.len() % 2 == 1 {
            let first = scaled[0];
            scaled.push(first);
        }
        StrokeDash::new(scaled, 0.0)
    } else {
        None
    };
    Stroke {
        width: width.max(0.25),
        line_cap,
        line_join,
        dash,
        ..Stroke::default()
    }
}

/// Perpendicular polyline offset in pixel space (miter-clamped clean-room algorithm, `RND-06`).
#[must_use]
pub fn offset_polyline(pts: &[(f32, f32)], offset: f32) -> Vec<(f32, f32)> {
    let n = pts.len();
    if n < 2 || offset.abs() <= 1e-4 {
        return pts.to_vec();
    }

    let seg_normals: Vec<(f32, f32)> = pts
        .windows(2)
        .map(|w| {
            let dx = w[1].0 - w[0].0;
            let dy = w[1].1 - w[0].1;
            let len = dx.hypot(dy);
            if len <= 1e-6 {
                (0.0, 0.0)
            } else {
                (-dy / len, dx / len)
            }
        })
        .collect();

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (nx, ny) = if i == 0 {
            seg_normals[0]
        } else if i == n - 1 {
            seg_normals[n - 2]
        } else {
            let n0 = seg_normals[i - 1];
            let n1 = seg_normals[i];
            let bx = n0.0 + n1.0;
            let by = n0.1 + n1.1;
            let blen = bx.hypot(by);
            if blen <= 1e-4 {
                n1
            } else {
                let ux = bx / blen;
                let uy = by / blen;
                let dot = (ux * n1.0 + uy * n1.1).clamp(0.35, 1.0);
                (ux / dot, uy / dot)
            }
        };
        out.push((pts[i].0 + nx * offset, pts[i].1 + ny * offset));
    }
    out
}

fn polygon_to_skia_path(poly: &Polygon<f64>, vp: &ViewportTransform) -> Option<Path> {
    let mut pb = PathBuilder::new();
    append_ring(&mut pb, poly.exterior(), vp);
    for hole in poly.interiors() {
        append_ring(&mut pb, hole, vp);
    }
    pb.finish()
}

fn append_ring(pb: &mut PathBuilder, ring: &LineString<f64>, vp: &ViewportTransform) {
    let coords = &ring.0;
    if coords.len() < 3 {
        return;
    }
    for (i, c) in coords.iter().enumerate() {
        let (x, y) = vp.world_to_pixel(c.x, c.y);
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
}

fn polyline_to_skia_path(pts: &[(f32, f32)], close: bool) -> Option<Path> {
    if pts.len() < 2 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for &(x, y) in &pts[1..] {
        pb.line_to(x, y);
    }
    if close {
        pb.close();
    }
    pb.finish()
}

fn build_label_placements(
    geom: &Geometry<f64>,
    vp: &ViewportTransform,
    follow_line: bool,
    vendor_options: &std::collections::BTreeMap<String, String>,
) -> Vec<LabelPlacement> {
    let parse_f32 = |key: &str, default: f32| -> f32 {
        vendor_options
            .get(key)
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    };
    let anchor_x = parse_f32("anchorX", 0.5).clamp(0.0, 1.0);
    let anchor_y = parse_f32("anchorY", 0.5).clamp(0.0, 1.0);
    let offset_x = parse_f32("displacementX", 0.0);
    let offset_y = parse_f32("displacementY", 0.0);
    let rotation_deg = parse_f32("rotation", 0.0);

    match geom {
        Geometry::Point(p) => {
            let (x, y) = vp.world_to_pixel(p.x(), p.y());
            vec![LabelPlacement::Point {
                x,
                y,
                anchor_x,
                anchor_y,
                offset_x,
                offset_y,
                rotation_deg,
            }]
        }
        Geometry::MultiPoint(mp) => mp
            .0
            .iter()
            .map(|p| {
                let (x, y) = vp.world_to_pixel(p.x(), p.y());
                LabelPlacement::Point {
                    x,
                    y,
                    anchor_x,
                    anchor_y,
                    offset_x,
                    offset_y,
                    rotation_deg,
                }
            })
            .collect(),
        Geometry::LineString(ls) => {
            let pts: Vec<(f32, f32)> = ls
                .0
                .iter()
                .map(|c| vp.world_to_pixel(c.x, c.y))
                .collect();
            if pts.len() < 2 {
                return Vec::new();
            }
            if follow_line {
                vec![LabelPlacement::CurvedLine { polyline: pts }]
            } else {
                vec![LabelPlacement::StraightLine { polyline: pts }]
            }
        }
        Geometry::MultiLineString(mls) => mls
            .0
            .iter()
            .filter_map(|ls| {
                let pts: Vec<(f32, f32)> = ls
                    .0
                    .iter()
                    .map(|c| vp.world_to_pixel(c.x, c.y))
                    .collect();
                if pts.len() < 2 {
                    return None;
                }
                Some(if follow_line {
                    LabelPlacement::CurvedLine { polyline: pts }
                } else {
                    LabelPlacement::StraightLine { polyline: pts }
                })
            })
            .collect(),
        Geometry::Polygon(poly) => polygon_interior_anchor(poly)
            .map(|c| {
                let (x, y) = vp.world_to_pixel(c.x, c.y);
                vec![LabelPlacement::Point {
                    x,
                    y,
                    anchor_x,
                    anchor_y,
                    offset_x,
                    offset_y,
                    rotation_deg,
                }]
            })
            .unwrap_or_default(),
        Geometry::MultiPolygon(mp) => {
            let label_all = vendor_options
                .get("labelAllGroup")
                .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1"));
            if label_all {
                mp.0.iter()
                    .filter_map(polygon_interior_anchor)
                    .map(|c| {
                        let (x, y) = vp.world_to_pixel(c.x, c.y);
                        LabelPlacement::Point {
                            x,
                            y,
                            anchor_x,
                            anchor_y,
                            offset_x,
                            offset_y,
                            rotation_deg,
                        }
                    })
                    .collect()
            } else {
                select_best_multipolygon_anchor(mp, vp)
                    .map(|(x, y)| {
                        vec![LabelPlacement::Point {
                            x,
                            y,
                            anchor_x,
                            anchor_y,
                            offset_x,
                            offset_y,
                            rotation_deg,
                        }]
                    })
                    .unwrap_or_default()
            }
        }
        Geometry::Rect(r) => {
            let c = r.center();
            let (x, y) = vp.world_to_pixel(c.x, c.y);
            vec![LabelPlacement::Point {
                x,
                y,
                anchor_x,
                anchor_y,
                offset_x,
                offset_y,
                rotation_deg,
            }]
        }
        Geometry::Triangle(t) => {
            let c = t.centroid();
            let (x, y) = vp.world_to_pixel(c.x(), c.y());
            vec![LabelPlacement::Point {
                x,
                y,
                anchor_x,
                anchor_y,
                offset_x,
                offset_y,
                rotation_deg,
            }]
        }
        Geometry::Line(l) => {
            let pts = vec![
                vp.world_to_pixel(l.start.x, l.start.y),
                vp.world_to_pixel(l.end.x, l.end.y),
            ];
            vec![if follow_line {
                LabelPlacement::CurvedLine { polyline: pts }
            } else {
                LabelPlacement::StraightLine { polyline: pts }
            }]
        }
        Geometry::GeometryCollection(gc) => gc
            .0
            .iter()
            .flat_map(|g| build_label_placements(g, vp, follow_line, vendor_options))
            .collect(),
    }
}

/// Select a single representative label anchor for a [`MultiPolygon`] (`LBL-05`):
/// chooses the largest constituent polygon (by `unsigned_area`), preferring polygons whose
/// interior anchor falls inside the current viewport so zoomed-in island/exclaves remain labeled.
fn select_best_multipolygon_anchor(
    mp: &MultiPolygon<f64>,
    vp: &ViewportTransform,
) -> Option<(f32, f32)> {
    let vp_w = vp.width as f32;
    let vp_h = vp.height as f32;
    let mut best_in_view: Option<(f64, (f32, f32))> = None;
    let mut best_overall: Option<(f64, (f32, f32))> = None;

    for poly in &mp.0 {
        let Some(anchor) = polygon_interior_anchor(poly) else {
            continue;
        };
        let (px, py) = vp.world_to_pixel(anchor.x, anchor.y);
        let raw_area = poly.unsigned_area();
        let area = if raw_area.is_finite() { raw_area } else { 0.0 };

        if best_overall.is_none_or(|(best_a, _)| area > best_a) {
            best_overall = Some((area, (px, py)));
        }
        if (0.0..=vp_w).contains(&px)
            && (0.0..=vp_h).contains(&py)
            && best_in_view.is_none_or(|(best_a, _)| area > best_a)
        {
            best_in_view = Some((area, (px, py)));
        }
    }

    best_in_view.or(best_overall).map(|(_, pt)| pt)
}

/// Compute a guaranteed interior label anchor for a polygon (`LBL-05`, `GEO-11`).
#[must_use]
pub fn polygon_interior_anchor(poly: &Polygon<f64>) -> Option<Coord<f64>> {
    poly.interior_point()
        .or_else(|| poly.centroid())
        .map(|p| p.0)
}

fn extract_point_anchors(geom: &Geometry<f64>) -> Vec<Coord<f64>> {
    match geom {
        Geometry::Point(p) => vec![p.0],
        Geometry::MultiPoint(mp) => mp.0.iter().map(|p| p.0).collect(),
        Geometry::Polygon(poly) => polygon_interior_anchor(poly).into_iter().collect(),
        Geometry::MultiPolygon(mp) => mp.0.iter().filter_map(polygon_interior_anchor).collect(),
        Geometry::LineString(ls) => ls.0.get(ls.0.len() / 2).copied().into_iter().collect(),
        Geometry::MultiLineString(mls) => mls
            .0
            .iter()
            .filter_map(|ls| ls.0.get(ls.0.len() / 2).copied())
            .collect(),
        Geometry::Rect(r) => vec![r.center()],
        Geometry::Triangle(t) => vec![t.centroid().0],
        Geometry::Line(l) => vec![Coord {
            x: (l.start.x + l.end.x) * 0.5,
            y: (l.start.y + l.end.y) * 0.5,
        }],
        Geometry::GeometryCollection(gc) => {
            gc.0.iter().flat_map(extract_point_anchors).collect()
        }
    }
}

fn for_each_polygon<F: FnMut(&Polygon<f64>)>(geom: &Geometry<f64>, f: &mut F) {
    match geom {
        Geometry::Polygon(p) => f(p),
        Geometry::MultiPolygon(mp) => {
            for p in &mp.0 {
                f(p);
            }
        }
        Geometry::Rect(r) => f(&r.to_polygon()),
        Geometry::Triangle(t) => f(&t.to_polygon()),
        Geometry::GeometryCollection(gc) => {
            for g in &gc.0 {
                for_each_polygon(g, f);
            }
        }
        _ => {}
    }
}

fn for_each_linestring_coords<F: FnMut(&[Coord<f64>])>(geom: &Geometry<f64>, f: &mut F) {
    match geom {
        Geometry::Line(l) => f(&[l.start, l.end]),
        Geometry::LineString(ls) => f(&ls.0),
        Geometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                f(&ls.0);
            }
        }
        Geometry::Polygon(p) => {
            f(&p.exterior().0);
            for hole in p.interiors() {
                f(&hole.0);
            }
        }
        Geometry::MultiPolygon(mp) => {
            for p in &mp.0 {
                f(&p.exterior().0);
                for hole in p.interiors() {
                    f(&hole.0);
                }
            }
        }
        Geometry::GeometryCollection(gc) => {
            for g in &gc.0 {
                for_each_linestring_coords(g, f);
            }
        }
        _ => {}
    }
}

fn simplify_if_large(geom: &Geometry<f64>, tol: f64) -> Geometry<f64> {
    if tol <= 0.0 || !tol.is_finite() {
        return geom.clone();
    }
    match geom {
        Geometry::LineString(ls) if ls.0.len() > 64 => {
            Geometry::LineString(ls.simplify(tol))
        }
        Geometry::Polygon(p) if p.exterior().0.len() > 64 => {
            Geometry::Polygon(p.simplify(tol))
        }
        _ => geom.clone(),
    }
}

fn extract_z_order_spec(style: &StyleIR) -> Option<(String, bool)> {
    let raw = style
        .metadata
        .get("sortBy")
        .or_else(|| style.metadata.get("z_order"))
        .and_then(Value::as_str)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let field = parts.next()?.to_owned();
    let desc = parts
        .next()
        .is_some_and(|dir| dir.eq_ignore_ascii_case("D") || dir.eq_ignore_ascii_case("DESC"));
    Some((field, desc))
}

fn compare_property_values(a: Option<&PropertyValue>, b: Option<&PropertyValue>) -> Ordering {
    match (a, b) {
        (None, None) | (Some(PropertyValue::Null), Some(PropertyValue::Null)) => Ordering::Equal,
        (None, _) | (Some(PropertyValue::Null), _) => Ordering::Less,
        (_, None) | (_, Some(PropertyValue::Null)) => Ordering::Greater,
        (Some(va), Some(vb)) => match (va.as_f64(), vb.as_f64()) {
            (Some(fa), Some(fb)) => fa.partial_cmp(&fb).unwrap_or(Ordering::Equal),
            _ => match (va.as_str(), vb.as_str()) {
                (Some(sa), Some(sb)) => sa.cmp(sb),
                _ => Ordering::Equal,
            },
        },
    }
}
