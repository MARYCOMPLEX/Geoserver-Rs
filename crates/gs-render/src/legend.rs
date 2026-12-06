//! Legend graphic renderer (`GetLegendGraphic`) and WMS map decoration overlays
//! (`LEG-01`..`LEG-08`).
//!
//! Clean-room implementation supporting:
//! - Per-rule vector legend swatches (polygon, line with dashes, point mark / SVG icon)
//! - Raster ColorMap legend (continuous gradient bar & discrete intervals/values swatches)
//! - Scale-aware dynamic rule filtering (`LEG-04`), horizontal/vertical layout, titles, labels
//! - Structured JSON legend output (`LEG-05`)
//! - LayerGroup multi-style legend compositing (`LEG-06`)
//! - WMS map decorations (`LEG-08`): dynamic metric ScaleBar, rotated NorthArrow, TextWatermark,
//!   ImageWatermark, and InsetLegend.

use crate::context::{
    active_indexed_rules_for_scale, active_rules_for_scale, rgba_to_skia_color, rgba_to_u8,
    ViewportTransform,
};
use crate::icons::IconCache;
use crate::label::FontRegistry;
use crate::raster::{eval_colormap, ColorMapMode};
use crate::vector::{draw_vector_mark, extract_graphic_fills, rasterize_graphic_fill_tile};
use gs_kernel::GsResult;
use gs_style::{GraphicFillSpec, RgbaColor, StyleIR, StyleRule, Symbolizer};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pattern,
    Pixmap, PixmapPaint, Rect, SpreadMode, Stroke, StrokeDash, Transform,
};

/// Layout and formatting options for `GetLegendGraphic` (`LEG-03`).
#[derive(Debug, Clone)]
pub struct LegendOptions {
    pub swatch_width: u32,
    pub swatch_height: u32,
    pub font_size: f32,
    pub font_family: Vec<String>,
    pub horizontal: bool,
    pub show_labels: bool,
    pub force_labels: bool,
    pub show_title: bool,
    pub scale_denominator: Option<f64>,
    pub rule_filter: Option<String>,
    pub transparent: bool,
    pub bg_color: [u8; 4],
    pub padding: u32,
    pub row_gap: u32,
}

impl Default for LegendOptions {
    fn default() -> Self {
        Self {
            swatch_width: 24,
            swatch_height: 20,
            font_size: 12.0,
            font_family: vec!["Noto Sans".to_owned()],
            horizontal: false,
            show_labels: true,
            force_labels: false,
            show_title: false,
            scale_denominator: None,
            rule_filter: None,
            transparent: false,
            bg_color: [255, 255, 255, 255],
            padding: 8,
            row_gap: 6,
        }
    }
}

/// JSON legend model (`LEG-05`, `application/json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegendJson {
    #[serde(rename = "Legend")]
    pub legend: Vec<LegendLayerJson>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegendLayerJson {
    #[serde(rename = "layerName")]
    pub layer_name: String,
    pub title: String,
    pub rules: Vec<LegendRuleJson>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegendRuleJson {
    pub name: String,
    pub title: String,
    pub symbolizers: Vec<serde_json::Value>,
}

/// Build a structured JSON legend for a [`StyleIR`] (`LEG-05`).
#[must_use]
pub fn build_legend_json(style: &StyleIR, scale_denominator: Option<f64>) -> LegendJson {
    let mut rules_json = Vec::new();
    for fts in &style.feature_type_styles {
        let rules: Vec<&StyleRule> = match scale_denominator {
            Some(sd) => active_rules_for_scale(fts, sd),
            None => fts.rules.iter().collect(),
        };
        for rule in rules {
            let syms: Vec<serde_json::Value> = rule
                .symbolizers
                .iter()
                .filter_map(|s| serde_json::to_value(s).ok())
                .collect();
            rules_json.push(LegendRuleJson {
                name: rule.name.clone(),
                title: rule.title.clone().unwrap_or_else(|| rule.name.clone()),
                symbolizers: syms,
            });
        }
    }
    LegendJson {
        legend: vec![LegendLayerJson {
            layer_name: style.name.clone(),
            title: style.title.clone().unwrap_or_else(|| style.name.clone()),
            rules: rules_json,
        }],
    }
}

/// Render a `GetLegendGraphic` [`Pixmap`] for a single [`StyleIR`] (`LEG-01`..`LEG-04`).
pub fn render_legend_pixmap(
    style: &StyleIR,
    opts: &LegendOptions,
    fonts: &FontRegistry,
    icons: &IconCache,
) -> GsResult<Pixmap> {
    let graphic_fills = extract_graphic_fills(style);
    let mut visible_rules: Vec<(usize, usize, &StyleRule)> = Vec::new();
    for (fts_idx, fts) in style.feature_type_styles.iter().enumerate() {
        let active: Vec<(usize, &StyleRule)> = match opts.scale_denominator {
            Some(sd) => active_indexed_rules_for_scale(fts, sd),
            None => fts.rules.iter().enumerate().collect(),
        };
        for (rule_idx, r) in active {
            if let Some(ref rf) = opts.rule_filter {
                if !r.name.eq_ignore_ascii_case(rf) {
                    continue;
                }
            }
            visible_rules.push((fts_idx, rule_idx, r));
        }
    }

    // Check if the style is primarily a Raster ColorMap style (`LEG-02`)
    let raster_cm = visible_rules.iter().find_map(|(_, _, r)| {
        r.symbolizers.iter().find_map(|s| match s {
            Symbolizer::Raster {
                colormap,
                colormap_mode,
                ..
            } if !colormap.is_empty() => {
                Some((colormap.as_slice(), ColorMapMode::parse(colormap_mode)))
            }
            _ => None,
        })
    });

    if let Some((colormap, mode)) = raster_cm {
        return render_raster_colormap_legend(style, colormap, mode, opts, fonts);
    }

    let show_labels =
        opts.force_labels || (opts.show_labels && (visible_rules.len() > 1 || opts.show_title));
    let sw = opts.swatch_width.max(8);
    let sh = opts.swatch_height.max(8);
    let pad = opts.padding;
    let gap = opts.row_gap;

    let mut entries: Vec<(usize, usize, &StyleRule, String, f32)> =
        Vec::with_capacity(visible_rules.len());
    for &(fts_idx, rule_idx, r) in &visible_rules {
        let label = r.title.clone().unwrap_or_else(|| r.name.clone());
        let label_w = if show_labels && !label.is_empty() {
            fonts
                .measure_text(&label, &opts.font_family, opts.font_size, None)
                .0
                + 8.0
        } else {
            0.0
        };
        entries.push((fts_idx, rule_idx, r, label, label_w));
    }

    let title_h = if opts.show_title {
        (opts.font_size * 1.6).ceil() as u32 + gap
    } else {
        0
    };

    let (canvas_w, canvas_h) = if entries.is_empty() {
        (sw + pad * 2, sh + pad * 2)
    } else if opts.horizontal {
        let total_w: u32 = entries
            .iter()
            .map(|(_, _, _, _, lw)| sw + (lw.ceil() as u32) + gap * 2)
            .sum::<u32>()
            + pad * 2;
        let row_h = sh.max((opts.font_size * 1.4).ceil() as u32);
        (total_w.max(sw + pad * 2), title_h + row_h + pad * 2)
    } else {
        let max_lw = entries
            .iter()
            .map(|(_, _, _, _, lw)| lw.ceil() as u32)
            .max()
            .unwrap_or(0);
        let row_h = sh.max((opts.font_size * 1.4).ceil() as u32);
        let total_h = title_h + (entries.len() as u32) * (row_h + gap) + pad * 2;
        ((sw + max_lw + pad * 2 + 8).max(sw + pad * 2), total_h)
    };

    let mut pm = crate::vector::create_canvas(canvas_w, canvas_h, opts.transparent, opts.bg_color)?;
    let text_color = RgbaColor {
        r: 0.1,
        g: 0.1,
        b: 0.1,
        a: 1.0,
    };

    if opts.show_title {
        let title = style.title.as_deref().unwrap_or(&style.name);
        fonts.draw_simple_text(
            &mut pm,
            title,
            pad as f32,
            pad as f32,
            &opts.font_family,
            opts.font_size + 1.0,
            text_color,
            None,
            0.0,
            None,
        );
    }

    let mut cur_x = pad;
    let mut cur_y = pad + title_h;
    let row_h = sh.max((opts.font_size * 1.4).ceil() as u32);

    for (fts_idx, rule_idx, rule, label, lw) in entries {
        draw_rule_swatch(
            &mut pm,
            fts_idx,
            rule_idx,
            rule,
            &graphic_fills,
            cur_x as f32,
            cur_y as f32,
            sw as f32,
            sh as f32,
            icons,
        );
        if show_labels && !label.is_empty() {
            let text_y = cur_y as f32 + (row_h as f32 - opts.font_size * 1.25).max(0.0) * 0.5;
            fonts.draw_simple_text(
                &mut pm,
                &label,
                (cur_x + sw + 6) as f32,
                text_y,
                &opts.font_family,
                opts.font_size,
                text_color,
                None,
                0.0,
                None,
            );
        }
        if opts.horizontal {
            cur_x += sw + (lw.ceil() as u32) + gap * 2;
        } else {
            cur_y += row_h + gap;
        }
    }

    Ok(pm)
}

/// Composite multiple layer legends into a single LayerGroup legend graphic (`LEG-06`).
pub fn composite_group_legends(
    legends: &[Pixmap],
    horizontal: bool,
    gap: u32,
    transparent: bool,
    bg_color: [u8; 4],
) -> GsResult<Pixmap> {
    if legends.is_empty() {
        return crate::vector::create_canvas(16, 16, transparent, bg_color);
    }
    let (w, h) = if horizontal {
        let total_w: u32 = legends.iter().map(Pixmap::width).sum::<u32>()
            + gap * (legends.len().saturating_sub(1) as u32);
        let max_h = legends.iter().map(Pixmap::height).max().unwrap_or(1);
        (total_w.max(1), max_h.max(1))
    } else {
        let max_w = legends.iter().map(Pixmap::width).max().unwrap_or(1);
        let total_h: u32 = legends.iter().map(Pixmap::height).sum::<u32>()
            + gap * (legends.len().saturating_sub(1) as u32);
        (max_w.max(1), total_h.max(1))
    };

    let mut out = crate::vector::create_canvas(w, h, transparent, bg_color)?;
    let mut ox = 0i32;
    let mut oy = 0i32;
    let paint = PixmapPaint::default();
    for pm in legends {
        out.draw_pixmap(ox, oy, pm.as_ref(), &paint, Transform::identity(), None);
        if horizontal {
            ox += (pm.width() + gap) as i32;
        } else {
            oy += (pm.height() + gap) as i32;
        }
    }
    Ok(out)
}

fn render_raster_colormap_legend(
    style: &StyleIR,
    colormap: &[(f64, RgbaColor)],
    mode: ColorMapMode,
    opts: &LegendOptions,
    fonts: &FontRegistry,
) -> GsResult<Pixmap> {
    let mut sorted = colormap.to_vec();
    sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let pad = opts.padding;
    let bar_w = opts.swatch_width.max(20);
    let text_color = RgbaColor {
        r: 0.1,
        g: 0.1,
        b: 0.1,
        a: 1.0,
    };

    if mode == ColorMapMode::Ramp && sorted.len() >= 2 {
        let bar_h = (opts.swatch_height * 6).clamp(80, 240);
        let min_v = sorted.first().map_or(0.0, |e| e.0);
        let max_v = sorted.last().map_or(1.0, |e| e.0);
        let max_lbl = format!("{max_v:.2}");
        let mid_lbl = format!("{:.2}", 0.5 * (min_v + max_v));
        let min_lbl = format!("{min_v:.2}");
        let lw = fonts
            .measure_text(&max_lbl, &opts.font_family, opts.font_size, None)
            .0
            .max(
                fonts
                    .measure_text(&min_lbl, &opts.font_family, opts.font_size, None)
                    .0,
            )
            .ceil() as u32;
        let title_h = if opts.show_title { 22 } else { 0 };
        let w = pad * 2 + bar_w + 10 + lw;
        let h = pad * 2 + title_h + bar_h;
        let mut pm = crate::vector::create_canvas(w, h, opts.transparent, opts.bg_color)?;

        if opts.show_title {
            let title = style.title.as_deref().unwrap_or(&style.name);
            fonts.draw_simple_text(
                &mut pm,
                title,
                pad as f32,
                pad as f32,
                &opts.font_family,
                opts.font_size + 1.0,
                text_color,
                None,
                0.0,
                None,
            );
        }

        let y0 = pad + title_h;
        for row in 0..bar_h {
            let frac = 1.0 - (f64::from(row) / f64::from(bar_h.saturating_sub(1).max(1)));
            let val = min_v + frac * (max_v - min_v);
            if let Some(rgba) = eval_colormap(val, &sorted, ColorMapMode::Ramp) {
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
                if let Some(rect) =
                    Rect::from_xywh(pad as f32, (y0 + row) as f32, bar_w as f32, 1.0)
                {
                    pm.fill_rect(rect, &paint, Transform::identity(), None);
                }
            }
        }
        // Border around ramp bar
        if let Some(border_rect) =
            Rect::from_xywh(pad as f32, y0 as f32, bar_w as f32, bar_h as f32)
        {
            let path = PathBuilder::from_rect(border_rect);
            let mut bp = Paint::default();
            bp.set_color(Color::from_rgba8(60, 60, 60, 255));
            pm.stroke_path(&path, &bp, &Stroke::default(), Transform::identity(), None);
        }

        if opts.show_labels || opts.force_labels {
            let tx = (pad + bar_w + 6) as f32;
            fonts.draw_simple_text(
                &mut pm,
                &max_lbl,
                tx,
                y0 as f32,
                &opts.font_family,
                opts.font_size,
                text_color,
                None,
                0.0,
                None,
            );
            fonts.draw_simple_text(
                &mut pm,
                &mid_lbl,
                tx,
                (y0 + bar_h / 2) as f32 - opts.font_size * 0.6,
                &opts.font_family,
                opts.font_size,
                text_color,
                None,
                0.0,
                None,
            );
            fonts.draw_simple_text(
                &mut pm,
                &min_lbl,
                tx,
                (y0 + bar_h) as f32 - opts.font_size * 1.2,
                &opts.font_family,
                opts.font_size,
                text_color,
                None,
                0.0,
                None,
            );
        }
        Ok(pm)
    } else {
        // Discrete intervals / values swatches
        let sh = opts.swatch_height.max(14);
        let gap = opts.row_gap;
        let labels: Vec<String> = sorted.iter().map(|(q, _)| format!("{q:.2}")).collect();
        let max_lw = labels
            .iter()
            .map(|l| {
                fonts
                    .measure_text(l, &opts.font_family, opts.font_size, None)
                    .0
                    .ceil() as u32
            })
            .max()
            .unwrap_or(24);
        let w = pad * 2 + bar_w + 8 + max_lw;
        let h = pad * 2 + (sorted.len() as u32) * (sh + gap);
        let mut pm =
            crate::vector::create_canvas(w.max(32), h.max(24), opts.transparent, opts.bg_color)?;
        for (i, ((_, col), lbl)) in sorted.iter().zip(labels.iter()).enumerate() {
            let y = pad + (i as u32) * (sh + gap);
            let rgba = rgba_to_u8(*col, 1.0);
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
            if let Some(r) = Rect::from_xywh(pad as f32, y as f32, bar_w as f32, sh as f32) {
                pm.fill_rect(r, &paint, Transform::identity(), None);
            }
            if opts.show_labels || opts.force_labels {
                fonts.draw_simple_text(
                    &mut pm,
                    lbl,
                    (pad + bar_w + 6) as f32,
                    y as f32 + 2.0,
                    &opts.font_family,
                    opts.font_size,
                    text_color,
                    None,
                    0.0,
                    None,
                );
            }
        }
        Ok(pm)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rule_swatch(
    pm: &mut Pixmap,
    fts_idx: usize,
    rule_idx: usize,
    rule: &StyleRule,
    graphic_fills: &HashMap<(usize, usize, usize), GraphicFillSpec>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    icons: &IconCache,
) {
    for (sym_idx, sym) in rule.symbolizers.iter().enumerate() {
        match sym {
            Symbolizer::Polygon {
                fill_color,
                fill_opacity,
                stroke_color,
                stroke_width,
                dash_array,
            } => {
                if let Some(rect) =
                    Rect::from_xywh(x + 2.0, y + 2.0, (w - 4.0).max(2.0), (h - 4.0).max(2.0))
                {
                    let path = PathBuilder::from_rect(rect);
                    if let Some(fc) = fill_color {
                        let mut p = Paint::default();
                        p.set_color(rgba_to_skia_color(*fc, *fill_opacity));
                        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
                    }
                    if let Some((gf, tile)) = graphic_fills
                        .get(&(fts_idx, rule_idx, sym_idx))
                        .and_then(|gf| rasterize_graphic_fill_tile(gf, 1.0, icons).map(|t| (gf, t)))
                    {
                        let eff_opacity = (*fill_opacity * gf.graphic.opacity).clamp(0.0, 1.0);
                        let p = Paint {
                            shader: Pattern::new(
                                Pixmap::as_ref(&tile),
                                SpreadMode::Repeat,
                                FilterQuality::Bilinear,
                                eff_opacity,
                                Transform::from_translate(x + 2.0, y + 2.0),
                            ),
                            anti_alias: true,
                            ..Paint::default()
                        };
                        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
                    }
                    if let Some(sc) = stroke_color {
                        let mut p = Paint::default();
                        p.set_color(rgba_to_skia_color(*sc, 1.0));
                        let stroke = Stroke {
                            width: stroke_width.clamp(0.5, 4.0),
                            dash: if dash_array.is_empty() {
                                None
                            } else {
                                StrokeDash::new(dash_array.clone(), 0.0)
                            },
                            ..Stroke::default()
                        };
                        pm.stroke_path(&path, &p, &stroke, Transform::identity(), None);
                    }
                }
            }
            Symbolizer::Line {
                stroke_color,
                stroke_width,
                stroke_opacity,
                dash_array,
                ..
            } => {
                let mut pb = PathBuilder::new();
                pb.move_to(x + 2.0, y + h - 3.0);
                pb.line_to(x + w * 0.4, y + 4.0);
                pb.line_to(x + w * 0.65, y + h - 4.0);
                pb.line_to(x + w - 2.0, y + 3.0);
                if let Some(path) = pb.finish() {
                    let mut p = Paint::default();
                    p.set_color(rgba_to_skia_color(*stroke_color, *stroke_opacity));
                    p.anti_alias = true;
                    let stroke = Stroke {
                        width: stroke_width.clamp(1.0, h * 0.4),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        dash: if dash_array.is_empty() {
                            None
                        } else {
                            StrokeDash::new(dash_array.clone(), 0.0)
                        },
                        ..Stroke::default()
                    };
                    pm.stroke_path(&path, &p, &stroke, Transform::identity(), None);
                }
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
                let cx = x + w * 0.5;
                let cy = y + h * 0.5;
                let draw_size = size.clamp(6.0, w.min(h) - 2.0);
                if let Some(href) = icon_href {
                    let dim = draw_size.round() as u32;
                    if let Ok(sprite) = icons.get_or_rasterize(href, dim, dim) {
                        let tf =
                            Transform::from_translate(cx - dim as f32 * 0.5, cy - dim as f32 * 0.5);
                        pm.draw_pixmap(
                            0,
                            0,
                            Pixmap::as_ref(&sprite),
                            &PixmapPaint::default(),
                            tf,
                            None,
                        );
                        continue;
                    }
                }
                draw_vector_mark(
                    pm,
                    mark_shape,
                    cx,
                    cy,
                    draw_size,
                    *fill_color,
                    *stroke_color,
                    stroke_width.clamp(0.5, 3.0),
                    *rotation_deg,
                    true,
                );
            }
            Symbolizer::Text { .. } | Symbolizer::Raster { .. } => {}
        }
    }
}

/// 9-anchor alignment for WMS map decorations (`LEG-08`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DecorationAnchor {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    #[default]
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl DecorationAnchor {
    fn compute_origin(
        self,
        canvas_w: f32,
        canvas_h: f32,
        item_w: f32,
        item_h: f32,
        margin: f32,
    ) -> (f32, f32) {
        let x = match self {
            Self::TopLeft | Self::MiddleLeft | Self::BottomLeft => margin,
            Self::TopCenter | Self::Center | Self::BottomCenter => (canvas_w - item_w) * 0.5,
            Self::TopRight | Self::MiddleRight | Self::BottomRight => canvas_w - item_w - margin,
        };
        let y = match self {
            Self::TopLeft | Self::TopCenter | Self::TopRight => margin,
            Self::MiddleLeft | Self::Center | Self::MiddleRight => (canvas_h - item_h) * 0.5,
            Self::BottomLeft | Self::BottomCenter | Self::BottomRight => canvas_h - item_h - margin,
        };
        (x.max(0.0), y.max(0.0))
    }
}

/// WMS map decoration overlay items (`LEG-08`).
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum MapDecoration {
    /// Dynamic metric scalebar computed from viewport ground resolution.
    ScaleBar {
        anchor: DecorationAnchor,
        margin_px: f32,
        max_width_px: f32,
        bar_height_px: f32,
    },
    /// Vector compass / north arrow respecting map rotation angle.
    NorthArrow {
        anchor: DecorationAnchor,
        margin_px: f32,
        size_px: f32,
    },
    /// Text watermark or title box.
    TextWatermark {
        text: String,
        anchor: DecorationAnchor,
        margin_px: f32,
        font_size: f32,
        color: RgbaColor,
        bg_color: Option<RgbaColor>,
    },
    /// Image or SVG logo watermark.
    ImageWatermark {
        icon_href: String,
        anchor: DecorationAnchor,
        margin_px: f32,
        width_px: u32,
        height_px: u32,
        opacity: f32,
    },
    /// Embedded inset legend box.
    InsetLegend {
        style: StyleIR,
        anchor: DecorationAnchor,
        margin_px: f32,
        options: LegendOptions,
    },
}

/// Composite a list of WMS [`MapDecoration`] overlays onto `canvas` (`LEG-08`).
pub fn apply_decorations(
    canvas: &mut Pixmap,
    decorations: &[MapDecoration],
    viewport: &ViewportTransform,
    fonts: &FontRegistry,
    icons: &IconCache,
) -> GsResult<()> {
    let cw = canvas.width() as f32;
    let ch = canvas.height() as f32;
    let default_family = vec!["Noto Sans".to_owned()];

    for deco in decorations {
        match deco {
            MapDecoration::ScaleBar {
                anchor,
                margin_px,
                max_width_px,
                bar_height_px,
            } => {
                draw_scalebar(
                    canvas,
                    viewport,
                    fonts,
                    *anchor,
                    *margin_px,
                    *max_width_px,
                    *bar_height_px,
                    &default_family,
                );
            }
            MapDecoration::NorthArrow {
                anchor,
                margin_px,
                size_px,
            } => {
                draw_north_arrow(
                    canvas,
                    viewport.angle_deg as f32,
                    fonts,
                    *anchor,
                    *margin_px,
                    *size_px,
                    &default_family,
                );
            }
            MapDecoration::TextWatermark {
                text,
                anchor,
                margin_px,
                font_size,
                color,
                bg_color,
            } => {
                let (tw, th) = fonts.measure_text(text, &default_family, *font_size, None);
                let pad = 6.0;
                let bw = tw + pad * 2.0;
                let bh = th + pad * 2.0;
                let (ox, oy) = anchor.compute_origin(cw, ch, bw, bh, *margin_px);
                if let Some(bg) = bg_color {
                    if let Some(r) = Rect::from_xywh(ox, oy, bw, bh) {
                        let mut paint = Paint::default();
                        paint.set_color(rgba_to_skia_color(*bg, 1.0));
                        canvas.fill_rect(r, &paint, Transform::identity(), None);
                    }
                }
                fonts.draw_simple_text(
                    canvas,
                    text,
                    ox + pad,
                    oy + pad,
                    &default_family,
                    *font_size,
                    *color,
                    None,
                    0.0,
                    None,
                );
            }
            MapDecoration::ImageWatermark {
                icon_href,
                anchor,
                margin_px,
                width_px,
                height_px,
                opacity,
            } => {
                let sprite = icons.get_or_rasterize(icon_href, *width_px, *height_px)?;
                let (ox, oy) = anchor.compute_origin(
                    cw,
                    ch,
                    sprite.width() as f32,
                    sprite.height() as f32,
                    *margin_px,
                );
                let pp = PixmapPaint {
                    opacity: opacity.clamp(0.0, 1.0),
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Bilinear,
                };
                canvas.draw_pixmap(
                    ox.round() as i32,
                    oy.round() as i32,
                    Pixmap::as_ref(&sprite),
                    &pp,
                    Transform::identity(),
                    None,
                );
            }
            MapDecoration::InsetLegend {
                style,
                anchor,
                margin_px,
                options,
            } => {
                let legend_pm = render_legend_pixmap(style, options, fonts, icons)?;
                let (ox, oy) = anchor.compute_origin(
                    cw,
                    ch,
                    legend_pm.width() as f32,
                    legend_pm.height() as f32,
                    *margin_px,
                );
                canvas.draw_pixmap(
                    ox.round() as i32,
                    oy.round() as i32,
                    legend_pm.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
                // Crisp border around inset legend
                if let Some(rect) =
                    Rect::from_xywh(ox, oy, legend_pm.width() as f32, legend_pm.height() as f32)
                {
                    let path = PathBuilder::from_rect(rect);
                    let mut bp = Paint::default();
                    bp.set_color(Color::from_rgba8(80, 80, 80, 220));
                    canvas.stroke_path(&path, &bp, &Stroke::default(), Transform::identity(), None);
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_scalebar(
    canvas: &mut Pixmap,
    vp: &ViewportTransform,
    fonts: &FontRegistry,
    anchor: DecorationAnchor,
    margin: f32,
    max_width_px: f32,
    bar_height_px: f32,
    font_family: &[String],
) {
    let metres_per_px = vp.scale_denominator()
        * gs_style::OGC_STANDARD_PIXEL_METRES
        * (crate::context::OGC_STANDARD_DPI / vp.dpi);
    let max_m = (f64::from(max_width_px.max(40.0)) * metres_per_px).max(1.0);
    let nice_m = nice_round_distance(max_m);
    let bar_w = ((nice_m / metres_per_px) as f32).clamp(24.0, max_width_px.max(40.0));
    let bar_h = bar_height_px.clamp(4.0, 20.0);
    let label = if nice_m >= 1000.0 {
        format!("{:.0} km", nice_m / 1000.0)
    } else {
        format!("{nice_m:.0} m")
    };

    let pad = 6.0;
    let total_w = bar_w + pad * 2.0;
    let total_h = bar_h + 18.0 + pad * 2.0;
    let (ox, oy) = anchor.compute_origin(
        canvas.width() as f32,
        canvas.height() as f32,
        total_w,
        total_h,
        margin,
    );

    // Translucent backing pill
    if let Some(bg) = Rect::from_xywh(ox, oy, total_w, total_h) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(255, 255, 255, 210));
        canvas.fill_rect(bg, &p, Transform::identity(), None);
    }

    // 4 alternating dark/light segments
    let seg_w = bar_w * 0.25;
    let bar_y = oy + pad + 16.0;
    for i in 0..4 {
        let sx = ox + pad + (i as f32) * seg_w;
        if let Some(r) = Rect::from_xywh(sx, bar_y, seg_w, bar_h) {
            let mut p = Paint::default();
            p.set_color(if i % 2 == 0 {
                Color::from_rgba8(25, 25, 25, 255)
            } else {
                Color::from_rgba8(250, 250, 250, 255)
            });
            canvas.fill_rect(r, &p, Transform::identity(), None);
        }
    }
    if let Some(outline) = Rect::from_xywh(ox + pad, bar_y, bar_w, bar_h) {
        let path = PathBuilder::from_rect(outline);
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(20, 20, 20, 255));
        canvas.stroke_path(&path, &p, &Stroke::default(), Transform::identity(), None);
    }

    let dark = RgbaColor {
        r: 0.1,
        g: 0.1,
        b: 0.1,
        a: 1.0,
    };
    fonts.draw_simple_text(
        canvas,
        "0",
        ox + pad,
        oy + pad,
        font_family,
        10.0,
        dark,
        None,
        0.0,
        None,
    );
    let lw = fonts.measure_text(&label, font_family, 10.0, None).0;
    fonts.draw_simple_text(
        canvas,
        &label,
        (ox + pad + bar_w - lw).max(ox + pad + 14.0),
        oy + pad,
        font_family,
        10.0,
        dark,
        None,
        0.0,
        None,
    );
}

fn draw_north_arrow(
    canvas: &mut Pixmap,
    map_angle_deg: f32,
    fonts: &FontRegistry,
    anchor: DecorationAnchor,
    margin: f32,
    size_px: f32,
    font_family: &[String],
) {
    let sz = size_px.clamp(20.0, 128.0);
    let (ox, oy) = anchor.compute_origin(
        canvas.width() as f32,
        canvas.height() as f32,
        sz,
        sz + 14.0,
        margin,
    );
    let cx = ox + sz * 0.5;
    let cy = oy + 14.0 + sz * 0.5;
    let r = sz * 0.45;

    let tf = Transform::from_rotate(-map_angle_deg).post_translate(cx, cy);

    // Left dark half of north needle
    let mut pb_l = PathBuilder::new();
    pb_l.move_to(0.0, -r);
    pb_l.line_to(-r * 0.45, r * 0.7);
    pb_l.line_to(0.0, r * 0.3);
    pb_l.close();
    if let Some(p) = pb_l.finish().and_then(|p| p.transform(tf)) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(25, 25, 25, 240));
        paint.anti_alias = true;
        canvas.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }

    // Right light half with dark outline
    let mut pb_r = PathBuilder::new();
    pb_r.move_to(0.0, -r);
    pb_r.line_to(r * 0.45, r * 0.7);
    pb_r.line_to(0.0, r * 0.3);
    pb_r.close();
    if let Some(p) = pb_r.finish().and_then(|p| p.transform(tf)) {
        let mut fill = Paint::default();
        fill.set_color(Color::from_rgba8(245, 245, 245, 240));
        fill.anti_alias = true;
        canvas.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);

        let mut stroke_p = Paint::default();
        stroke_p.set_color(Color::from_rgba8(25, 25, 25, 240));
        stroke_p.anti_alias = true;
        canvas.stroke_path(
            &p,
            &stroke_p,
            &Stroke {
                width: 1.2,
                ..Stroke::default()
            },
            Transform::identity(),
            None,
        );
    }

    // "N" label above compass
    let nw = fonts.measure_text("N", font_family, 11.0, None).0;
    fonts.draw_simple_text(
        canvas,
        "N",
        cx - nw * 0.5,
        oy,
        font_family,
        11.0,
        RgbaColor {
            r: 0.1,
            g: 0.1,
            b: 0.1,
            a: 1.0,
        },
        Some(RgbaColor {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.9,
        }),
        1.5,
        None,
    );
}

fn nice_round_distance(max_m: f64) -> f64 {
    let exp = 10.0_f64.powf(max_m.log10().floor());
    let frac = max_m / exp;
    let nice = if frac >= 5.0 {
        5.0
    } else if frac >= 2.0 {
        2.0
    } else {
        1.0
    };
    (nice * exp).max(1.0)
}
