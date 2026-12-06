//! Multilingual cartographic labeling engine with `cosmic-text` text shaping,
//! custom curved text-on-path placement (`R3`), halo/shield drawing, and cross-layer
//! `rstar` R-tree collision avoidance (`LBL-01`..`LBL-13`).
//!
//! Clean-room implementation based on OGC Symbology Encoding 1.1 TextSymbolizer
//! and standard cartographic label placement algorithms.

use crate::context::{parse_hex_color, rgba_to_skia_color};
use cosmic_text::{
    Align, Attrs, Buffer, Command, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent,
    Weight, Wrap,
};
use gs_kernel::{GsError, GsResult};
use gs_style::RgbaColor;
use parking_lot::Mutex;
use rstar::{RTree, RTreeObject, AABB};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path as SkiaPath, PathBuilder, Pixmap, PixmapPaint,
    PremultipliedColorU8, Rect, Stroke, Transform,
};
use tokio_util::sync::CancellationToken;

/// Default fallback font families prioritized for mixed Latin + CJK rendering (`LBL-01`).
pub const DEFAULT_FALLBACK_FAMILIES: &[&str] = &[
    "Noto Sans",
    "Noto Sans CJK SC",
    "Microsoft YaHei",
    "Source Han Sans SC",
    "Segoe UI",
    "DejaVu Sans",
    "Liberation Sans",
    "Arial",
    "SimHei",
];

/// Thread-safe font registry managing system fonts, `data_dir/fonts`, custom memory fonts,
/// and glyph shaping/outline caches (`LBL-01`, `LBL-02`, `LBL-13`).
pub struct FontRegistry {
    inner: Mutex<FontRegistryInner>,
}

struct FontRegistryInner {
    font_system: FontSystem,
    swash_cache: SwashCache,
    fallback_families: Vec<String>,
    loaded_dirs: Vec<String>,
}

impl fmt::Debug for FontRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let guard = self.inner.lock();
        f.debug_struct("FontRegistry")
            .field("faces", &guard.font_system.db().len())
            .field("loaded_dirs", &guard.loaded_dirs)
            .field("fallback_families", &guard.fallback_families)
            .finish()
    }
}

impl Default for FontRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FontRegistry {
    /// Initialize a font registry auto-loading host system fonts (`LBL-01`).
    #[must_use]
    pub fn new() -> Self {
        let font_system = FontSystem::new();
        Self {
            inner: Mutex::new(FontRegistryInner {
                font_system,
                swash_cache: SwashCache::new(),
                fallback_families: DEFAULT_FALLBACK_FAMILIES
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect(),
                loaded_dirs: Vec::new(),
            }),
        }
    }

    /// Load all `.ttf` / `.otf` / `.ttc` fonts found in a directory (e.g. `data_dir/fonts`).
    pub fn load_font_dir(&self, dir: &Path) -> usize {
        if !dir.is_dir() {
            return 0;
        }
        let mut guard = self.inner.lock();
        let before = guard.font_system.db().len();
        guard.font_system.db_mut().load_fonts_dir(dir);
        let after = guard.font_system.db().len();
        guard.loaded_dirs.push(dir.display().to_string());
        after.saturating_sub(before)
    }

    /// Register raw font file bytes (`.ttf`, `.otf`, `.ttc`) directly in memory.
    pub fn load_font_bytes(&self, bytes: Vec<u8>) -> usize {
        let mut guard = self.inner.lock();
        let before = guard.font_system.db().len();
        guard.font_system.db_mut().load_font_data(bytes);
        let after = guard.font_system.db().len();
        after.saturating_sub(before)
    }

    /// Override or extend the default fallback family chain.
    pub fn set_fallback_families(&self, families: Vec<String>) {
        self.inner.lock().fallback_families = families;
    }

    /// Total number of loaded font faces available for shaping.
    #[must_use]
    pub fn face_count(&self) -> usize {
        self.inner.lock().font_system.db().len()
    }

    /// Measure a text block's pixel bounding box `(width, height)` for legend/decoration sizing.
    #[must_use]
    pub fn measure_text(
        &self,
        text: &str,
        font_family: &[String],
        font_size: f32,
        max_width: Option<f32>,
    ) -> (f32, f32) {
        let mut guard = self.inner.lock();
        let line_height = (font_size * 1.25).max(font_size + 2.0);
        let metrics = Metrics::new(font_size.max(4.0), line_height);
        let mut buffer = Buffer::new(&mut guard.font_system, metrics);
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(max_width, None);
        let attrs = build_attrs(font_family, &guard.fallback_families, Weight::NORMAL);
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(&mut guard.font_system, false);

        let mut max_w = 0.0_f32;
        let mut max_h = 0.0_f32;
        for run in buffer.layout_runs() {
            max_w = max_w.max(run.line_w);
            max_h = max_h.max(run.line_top + run.line_height);
        }
        if max_w <= 0.0 && !text.is_empty() {
            // Fallback estimate if running in an environment with zero fonts installed
            max_w = text.chars().count() as f32 * font_size * 0.6;
            max_h = line_height;
        }
        (max_w, max_h.max(line_height))
    }

    /// Draw a simple horizontal text label directly onto `pixmap` (used by legends & decorations).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_simple_text(
        &self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        font_family: &[String],
        font_size: f32,
        fill_color: RgbaColor,
        halo_color: Option<RgbaColor>,
        halo_radius: f32,
        max_width: Option<f32>,
    ) -> usize {
        let mut guard = self.inner.lock();
        let line_height = (font_size * 1.25).max(font_size + 2.0);
        let metrics = Metrics::new(font_size.max(4.0), line_height);
        let mut buffer = Buffer::new(&mut guard.font_system, metrics);
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(max_width, None);
        let attrs = build_attrs(font_family, &guard.fallback_families, Weight::NORMAL);
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(&mut guard.font_system, false);

        let FontRegistryInner {
            font_system,
            swash_cache,
            ..
        } = &mut *guard;

        render_buffer_to_pixmap(
            pixmap,
            &buffer,
            font_system,
            swash_cache,
            x,
            y,
            0.0,
            fill_color,
            halo_color,
            halo_radius,
        )
    }
}

/// Optional shield / badge background rendered behind a label (`LBL-12`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShieldStyle {
    pub fill_color: RgbaColor,
    pub stroke_color: Option<RgbaColor>,
    pub stroke_width: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub corner_radius: f32,
}

/// Target geometric placement strategy for a [`LabelCandidate`].
#[derive(Debug, Clone)]
pub enum LabelPlacement {
    /// Point or polygon interior anchor in canvas pixels with anchor `[0..1, 0..1]` and offset.
    Point {
        x: f32,
        y: f32,
        anchor_x: f32,
        anchor_y: f32,
        offset_x: f32,
        offset_y: f32,
        rotation_deg: f32,
    },
    /// Curved text-on-path placement along a pixel-space polyline (`R3`, `LBL-04`).
    CurvedLine { polyline: Vec<(f32, f32)> },
    /// Straight horizontal/tangent placement centered along a pixel-space polyline.
    StraightLine { polyline: Vec<(f32, f32)> },
}

/// Complete label candidate collected during geometry drawing for global collision resolution.
#[derive(Debug, Clone)]
pub struct LabelCandidate {
    pub text: String,
    pub font_family: Vec<String>,
    pub font_size: f32,
    pub fill_color: RgbaColor,
    pub halo_color: Option<RgbaColor>,
    pub halo_radius: f32,
    pub placement: LabelPlacement,
    pub priority: f32,
    pub layer_order: usize,
    pub group: Option<String>,
    pub label_all_group: bool,
    pub repeat_px: Option<f32>,
    pub max_displacement_px: f32,
    pub space_around_px: f32,
    pub auto_wrap_px: Option<f32>,
    pub max_angle_delta_deg: f32,
    pub allow_partials: bool,
    pub conflict_resolution: bool,
    pub shield: Option<ShieldStyle>,
}

impl LabelCandidate {
    /// Construct a [`LabelCandidate`] from a `Symbolizer::Text` vendor options map (`SLD-06`, `LBL-*`).
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn from_symbolizer(
        text: String,
        font_family: Vec<String>,
        font_size: f32,
        fill_color: RgbaColor,
        halo_color: Option<RgbaColor>,
        halo_radius: f32,
        placement: LabelPlacement,
        priority: f32,
        layer_order: usize,
        vendor_options: &BTreeMap<String, String>,
    ) -> Self {
        let parse_f32 = |key: &str, default: f32| -> f32 {
            vendor_options
                .get(key)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(default)
        };
        let parse_bool = |key: &str, default: bool| -> bool {
            vendor_options
                .get(key)
                .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1"))
                .unwrap_or(default)
        };

        let group = if parse_bool("group", false) {
            Some(text.clone())
        } else {
            vendor_options
                .get("groupKey")
                .filter(|s| !s.is_empty())
                .cloned()
        };
        let repeat_px = vendor_options
            .get("repeat")
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 10.0);
        let auto_wrap_px = vendor_options
            .get("autoWrap")
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 10.0);

        let shield = vendor_options.get("shieldFill").and_then(|hex| {
            let fill = parse_hex_color(hex)?;
            let stroke = vendor_options
                .get("shieldStroke")
                .and_then(|h| parse_hex_color(h));
            Some(ShieldStyle {
                fill_color: fill,
                stroke_color: stroke,
                stroke_width: parse_f32("shieldStrokeWidth", 1.0),
                padding_x: parse_f32("shieldPaddingX", 4.0),
                padding_y: parse_f32("shieldPaddingY", 2.0),
                corner_radius: parse_f32("shieldCornerRadius", 3.0),
            })
        });

        Self {
            text,
            font_family,
            font_size: font_size.max(4.0),
            fill_color,
            halo_color,
            halo_radius: halo_radius.max(0.0),
            placement,
            priority,
            layer_order,
            group,
            label_all_group: parse_bool("labelAllGroup", false),
            repeat_px,
            max_displacement_px: parse_f32("maxDisplacement", 0.0).max(0.0),
            space_around_px: parse_f32("spaceAround", 2.0),
            auto_wrap_px,
            max_angle_delta_deg: parse_f32("maxAngleDelta", 25.0).clamp(1.0, 90.0),
            allow_partials: parse_bool("partials", false),
            conflict_resolution: parse_bool("conflictResolution", true),
            shield,
        }
    }
}

/// One placed glyph along a curved path (exposed for geometric verification & testing).
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedCurvedGlyph {
    pub x: f32,
    pub y: f32,
    pub angle_rad: f32,
    pub advance: f32,
    pub glyph_id: u16,
}

/// Metadata recorded for each accepted and rendered label.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLabel {
    pub text: String,
    pub bounds: [f32; 4],
    pub curved: bool,
    pub flipped_for_readability: bool,
    pub curved_glyphs: Vec<PlacedCurvedGlyph>,
    pub missing_glyphs: usize,
}

/// Summary report returned after placing and rendering all map labels.
#[derive(Debug, Clone, Default)]
pub struct LabelRenderReport {
    pub placed: Vec<PlacedLabel>,
    pub rejected_collision: usize,
    pub rejected_bend_or_length: usize,
    pub rejected_group_dup: usize,
    pub missing_glyph_warnings: usize,
}

/// Axis-aligned bounding box stored inside the cross-layer `rstar` R-tree (`LBL-08`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollisionBox {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl CollisionBox {
    #[must_use]
    pub fn new(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> Self {
        Self {
            min_x: min_x.min(max_x),
            min_y: min_y.min(max_y),
            max_x: min_x.max(max_x),
            max_y: min_y.max(max_y),
        }
    }

    #[must_use]
    pub fn expand(self, pad: f32) -> Self {
        Self::new(
            self.min_x - pad,
            self.min_y - pad,
            self.max_x + pad,
            self.max_y + pad,
        )
    }

    fn to_aabb(self) -> AABB<[f32; 2]> {
        AABB::from_corners([self.min_x, self.min_y], [self.max_x, self.max_y])
    }
}

impl RTreeObject for CollisionBox {
    type Envelope = AABB<[f32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.to_aabb()
    }
}

/// Cross-layer global label collision index backed by `rstar::RTree` (`LBL-08`, `LBL-09`).
#[derive(Debug, Default)]
pub struct LabelCollisionIndex {
    tree: RTree<CollisionBox>,
    placed_groups: HashMap<String, Vec<(f32, f32)>>,
}

impl LabelCollisionIndex {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if any box in `boxes` overlaps an existing entry in the R-tree.
    #[must_use]
    pub fn has_collision(&self, boxes: &[CollisionBox]) -> bool {
        boxes.iter().any(|b| {
            self.tree
                .locate_in_envelope_intersecting(b.to_aabb())
                .next()
                .is_some()
        })
    }

    /// Insert all accepted label boxes into the R-tree.
    pub fn insert_boxes(&mut self, boxes: &[CollisionBox]) {
        for &b in boxes {
            self.tree.insert(b);
        }
    }

    /// Check whether a grouped label has already been placed too close to `(x, y)`.
    #[must_use]
    pub fn group_blocked(&self, group: &str, x: f32, y: f32, min_dist_px: Option<f32>) -> bool {
        let Some(prev) = self.placed_groups.get(group) else {
            return false;
        };
        match min_dist_px {
            None => !prev.is_empty(),
            Some(min_d) => {
                let d2 = min_d * min_d;
                prev.iter().any(|&(px, py)| {
                    let dx = x - px;
                    let dy = y - py;
                    dx * dx + dy * dy < d2
                })
            }
        }
    }

    /// Record a placed grouped label's anchor coordinate.
    pub fn record_group(&mut self, group: String, x: f32, y: f32) {
        self.placed_groups.entry(group).or_default().push((x, y));
    }

    /// Total number of bounding boxes currently indexed.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tree.size()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }
}

/// Place and render all collected cross-layer [`LabelCandidate`]s onto `pixmap`, sorted by
/// descending priority (`LBL-03`..`LBL-13`, `B7`).
pub fn place_and_render_labels(
    registry: &FontRegistry,
    pixmap: &mut Pixmap,
    mut candidates: Vec<LabelCandidate>,
    cancel_token: &CancellationToken,
) -> GsResult<LabelRenderReport> {
    if candidates.is_empty() {
        return Ok(LabelRenderReport::default());
    }

    // Sort descending by priority, then top-most layer first, then deterministic text tie-break
    // (guarantees deterministic cross-metatile ordering, LBL-11).
    candidates.sort_by(|a, b| {
        b.priority
            .partial_cmp(&a.priority)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.layer_order.cmp(&a.layer_order))
            .then_with(|| a.text.cmp(&b.text))
    });

    let mut index = LabelCollisionIndex::new();
    let mut report = LabelRenderReport::default();
    let canvas_w = pixmap.width() as f32;
    let canvas_h = pixmap.height() as f32;

    let mut guard = registry.inner.lock();
    let fallback_families = guard.fallback_families.clone();

    for (cand_idx, cand) in candidates.iter().enumerate() {
        if cand_idx % 32 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        if cand.text.trim().is_empty() {
            continue;
        }

        let FontRegistryInner {
            font_system,
            swash_cache,
            ..
        } = &mut *guard;

        match &cand.placement {
            LabelPlacement::Point {
                x,
                y,
                anchor_x,
                anchor_y,
                offset_x,
                offset_y,
                rotation_deg,
            } => {
                place_point_label(
                    pixmap,
                    font_system,
                    swash_cache,
                    &fallback_families,
                    &mut index,
                    &mut report,
                    cand,
                    *x + *offset_x,
                    *y + *offset_y,
                    *anchor_x,
                    *anchor_y,
                    *rotation_deg,
                    canvas_w,
                    canvas_h,
                );
            }
            LabelPlacement::StraightLine { polyline } => {
                if let Some((mx, my, angle_rad)) = sample_polyline_midpoint(polyline) {
                    let mut deg = angle_rad.to_degrees();
                    if deg > 90.0 {
                        deg -= 180.0;
                    } else if deg < -90.0 {
                        deg += 180.0;
                    }
                    place_point_label(
                        pixmap,
                        font_system,
                        swash_cache,
                        &fallback_families,
                        &mut index,
                        &mut report,
                        cand,
                        mx,
                        my,
                        0.5,
                        0.5,
                        deg,
                        canvas_w,
                        canvas_h,
                    );
                } else {
                    report.rejected_bend_or_length += 1;
                }
            }
            LabelPlacement::CurvedLine { polyline } => {
                place_curved_line_label(
                    pixmap,
                    font_system,
                    swash_cache,
                    &fallback_families,
                    &mut index,
                    &mut report,
                    cand,
                    polyline,
                    canvas_w,
                    canvas_h,
                );
            }
        }
    }

    if report.missing_glyph_warnings > 0 {
        tracing::warn!(
            missing_glyphs = report.missing_glyph_warnings,
            "missing glyphs encountered during label shaping"
        );
    }

    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn place_point_label(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    fallback_families: &[String],
    index: &mut LabelCollisionIndex,
    report: &mut LabelRenderReport,
    cand: &LabelCandidate,
    base_x: f32,
    base_y: f32,
    anchor_x: f32,
    anchor_y: f32,
    rotation_deg: f32,
    canvas_w: f32,
    canvas_h: f32,
) {
    if let Some(group) = &cand.group {
        if !cand.label_all_group && index.group_blocked(group, base_x, base_y, cand.repeat_px) {
            report.rejected_group_dup += 1;
            return;
        }
    }

    let line_height = (cand.font_size * 1.25).max(cand.font_size + 2.0);
    let metrics = Metrics::new(cand.font_size, line_height);
    let mut buffer = Buffer::new(font_system, metrics);
    buffer.set_wrap(Wrap::WordOrGlyph);
    buffer.set_size(cand.auto_wrap_px, None);
    let attrs = build_attrs(&cand.font_family, fallback_families, Weight::NORMAL);
    buffer.set_text(&cand.text, &attrs, Shaping::Advanced, Some(Align::Center));
    buffer.shape_until_scroll(font_system, false);

    let (text_w, text_h) = measure_buffer(&buffer, &cand.text, cand.font_size, line_height);
    let shield_px = cand.shield.as_ref().map_or(0.0, |s| s.padding_x);
    let shield_py = cand.shield.as_ref().map_or(0.0, |s| s.padding_y);
    let box_w = text_w + 2.0 * (cand.halo_radius + shield_px);
    let box_h = text_h + 2.0 * (cand.halo_radius + shield_py);

    // Candidate displacement spiral offsets (`LBL-10`)
    let offsets = build_displacement_offsets(cand.max_displacement_px);
    let mut chosen: Option<(f32, f32, CollisionBox)> = None;

    for (dx, dy) in offsets {
        let cx = base_x + dx;
        let cy = base_y + dy;
        let left = cx - anchor_x * text_w;
        let top = cy - anchor_y * text_h;

        let raw_box = CollisionBox::new(
            left - cand.halo_radius - shield_px,
            top - cand.halo_radius - shield_py,
            left + text_w + cand.halo_radius + shield_px,
            top + text_h + cand.halo_radius + shield_py,
        );
        let padded_box = raw_box.expand(cand.space_around_px.max(0.0));

        if !cand.allow_partials
            && (raw_box.min_x < 0.0
                || raw_box.min_y < 0.0
                || raw_box.max_x > canvas_w
                || raw_box.max_y > canvas_h)
        {
            continue;
        }
        if cand.conflict_resolution && index.has_collision(&[padded_box]) {
            continue;
        }
        chosen = Some((left, top, padded_box));
        break;
    }

    let Some((draw_x, draw_y, accepted_box)) = chosen else {
        report.rejected_collision += 1;
        return;
    };

    if cand.conflict_resolution {
        index.insert_boxes(&[accepted_box]);
    }
    if let Some(group) = &cand.group {
        index.record_group(group.clone(), draw_x + text_w * 0.5, draw_y + text_h * 0.5);
    }

    // Optional shield / background box (`LBL-12`)
    if let Some(shield) = &cand.shield {
        draw_rounded_rect_shield(
            pixmap,
            draw_x - shield.padding_x - cand.halo_radius,
            draw_y - shield.padding_y - cand.halo_radius,
            box_w,
            box_h,
            shield,
        );
    }

    let missing = render_buffer_to_pixmap(
        pixmap,
        &buffer,
        font_system,
        swash_cache,
        draw_x,
        draw_y,
        rotation_deg,
        cand.fill_color,
        cand.halo_color,
        cand.halo_radius,
    );
    report.missing_glyph_warnings += missing;
    report.placed.push(PlacedLabel {
        text: cand.text.clone(),
        bounds: [
            accepted_box.min_x,
            accepted_box.min_y,
            accepted_box.max_x,
            accepted_box.max_y,
        ],
        curved: false,
        flipped_for_readability: false,
        curved_glyphs: Vec::new(),
        missing_glyphs: missing,
    });
}

/// Custom curved text-on-path layout & rendering (`LBL-04`, `R3`).
///
/// Shapes text into a glyph run with `cosmic-text`, places each glyph along the polyline
/// arc-length with per-glyph tangent rotation, flips upside-down paths so text always reads
/// left-to-right, rejects segments exceeding `max_angle_delta_deg`, performs per-glyph R-tree
/// collision detection, and renders vector glyph outlines with halos onto `tiny_skia::Pixmap`.
#[allow(clippy::too_many_arguments)]
fn place_curved_line_label(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    fallback_families: &[String],
    index: &mut LabelCollisionIndex,
    report: &mut LabelRenderReport,
    cand: &LabelCandidate,
    polyline: &[(f32, f32)],
    canvas_w: f32,
    canvas_h: f32,
) {
    if polyline.len() < 2 {
        report.rejected_bend_or_length += 1;
        return;
    }

    let line_height = (cand.font_size * 1.25).max(cand.font_size + 2.0);
    let metrics = Metrics::new(cand.font_size, line_height);
    let mut buffer = Buffer::new(font_system, metrics);
    buffer.set_wrap(Wrap::None);
    buffer.set_size(None, None);
    let attrs = build_attrs(&cand.font_family, fallback_families, Weight::NORMAL);
    buffer.set_text(&cand.text, &attrs, Shaping::Advanced, Some(Align::Left));
    buffer.shape_until_scroll(font_system, false);

    // Collect shaped glyphs from the first run
    let mut shaped_glyphs = Vec::new();
    let mut total_width = 0.0_f32;
    if let Some(run) = buffer.layout_runs().next() {
        for g in run.glyphs {
            shaped_glyphs.push(g.clone());
            total_width = total_width.max(g.x + g.w);
        }
    }
    if shaped_glyphs.is_empty() || total_width <= 0.1 {
        report.rejected_bend_or_length += 1;
        return;
    }

    let cum_lengths = compute_cumulative_lengths(polyline);
    let total_len = *cum_lengths.last().unwrap_or(&0.0);
    if total_len < total_width * 0.95 {
        report.rejected_bend_or_length += 1;
        return;
    }

    // Build start arc-length candidates: center first, plus repeat intervals or displacement slides
    let mut start_positions = Vec::new();
    if let Some(repeat) = cand.repeat_px {
        let step = (total_width + repeat).max(total_width + 24.0);
        let mut s = ((total_len - total_width) * 0.5).rem_euclid(step);
        if s + total_width > total_len {
            s = (total_len - total_width) * 0.5;
        }
        while s + total_width <= total_len + 0.5 {
            start_positions.push(s.max(0.0));
            s += step;
        }
    } else {
        let center_start = (total_len - total_width) * 0.5;
        start_positions.push(center_start);
        if cand.max_displacement_px > 0.0 {
            let step = (cand.font_size * 1.5).max(12.0);
            let mut delta = step;
            while delta <= cand.max_displacement_px {
                if center_start + delta + total_width <= total_len {
                    start_positions.push(center_start + delta);
                }
                if center_start - delta >= 0.0 {
                    start_positions.push(center_start - delta);
                }
                delta += step;
            }
        }
    }

    let max_bend_rad = cand.max_angle_delta_deg.to_radians();
    let max_placements = if cand.repeat_px.is_some() { 16 } else { 1 };
    let mut placed_any = false;
    let mut saw_bend_reject = false;
    let mut saw_collision_reject = false;

    for start_s in start_positions {
        if placed_any && cand.repeat_px.is_none() {
            break;
        }
        if report.placed.len() >= max_placements && cand.repeat_px.is_some() {
            break;
        }

        // Determine orientation across the label span; flip if upside-down (`R3`)!
        let (p_start, _) = sample_polyline_at(polyline, &cum_lengths, start_s);
        let (p_end, _) = sample_polyline_at(polyline, &cum_lengths, start_s + total_width);
        let flipped = (p_end.0 - p_start.0) < -1e-3
            || ((p_end.0 - p_start.0).abs() <= 1e-3 && (p_end.1 - p_start.1) < 0.0);

        let mut glyph_placements = Vec::with_capacity(shaped_glyphs.len());
        let mut glyph_boxes = Vec::with_capacity(shaped_glyphs.len());
        let mut prev_angle: Option<f32> = None;
        let mut bend_ok = true;
        let mut in_bounds = true;
        let half_h = cand.font_size * 0.65 + cand.halo_radius;

        for g in &shaped_glyphs {
            let local_mid = g.x + g.w * 0.5;
            let sample_s = if flipped {
                (start_s + total_width - local_mid).clamp(0.0, total_len)
            } else {
                (start_s + local_mid).clamp(0.0, total_len)
            };
            let (pt, raw_angle) = sample_polyline_at(polyline, &cum_lengths, sample_s);
            let angle = if flipped {
                normalize_angle(raw_angle + std::f32::consts::PI)
            } else {
                normalize_angle(raw_angle)
            };

            // Also verify curvature across the glyph's own footprint to prevent kinks inside wide glyphs
            let half_w = (g.w * 0.5).max(1.0);
            let (_, ang_a) = sample_polyline_at(
                polyline,
                &cum_lengths,
                (sample_s - half_w).clamp(0.0, total_len),
            );
            let (_, ang_b) = sample_polyline_at(
                polyline,
                &cum_lengths,
                (sample_s + half_w).clamp(0.0, total_len),
            );
            if angle_diff_abs(ang_a, ang_b) > max_bend_rad {
                bend_ok = false;
                break;
            }
            if let Some(pa) = prev_angle {
                if angle_diff_abs(pa, angle) > max_bend_rad {
                    bend_ok = false;
                    break;
                }
            }
            prev_angle = Some(angle);

            // Compute rotated bounding box for this glyph
            let gw = g.w.max(cand.font_size * 0.3) * 0.5 + cand.halo_radius;
            let cos_a = angle.cos().abs();
            let sin_a = angle.sin().abs();
            let ext_x = gw * cos_a + half_h * sin_a;
            let ext_y = gw * sin_a + half_h * cos_a;
            let raw_box = CollisionBox::new(pt.0 - ext_x, pt.1 - ext_y, pt.0 + ext_x, pt.1 + ext_y);

            if !cand.allow_partials
                && (raw_box.min_x < 0.0
                    || raw_box.min_y < 0.0
                    || raw_box.max_x > canvas_w
                    || raw_box.max_y > canvas_h)
            {
                in_bounds = false;
                break;
            }

            glyph_boxes.push(raw_box.expand(cand.space_around_px.max(0.0)));
            glyph_placements.push((g, pt.0, pt.1, angle));
        }

        if !bend_ok || !in_bounds {
            saw_bend_reject = true;
            continue;
        }

        let mid_pt = glyph_placements[glyph_placements.len() / 2];
        if let Some(group) = &cand.group {
            if !cand.label_all_group
                && index.group_blocked(group, mid_pt.1, mid_pt.2, cand.repeat_px)
            {
                report.rejected_group_dup += 1;
                continue;
            }
        }

        if cand.conflict_resolution && index.has_collision(&glyph_boxes) {
            saw_collision_reject = true;
            continue;
        }

        // Accepted! Reserve collision boxes in R-tree and record group
        if cand.conflict_resolution {
            index.insert_boxes(&glyph_boxes);
        }
        if let Some(group) = &cand.group {
            index.record_group(group.clone(), mid_pt.1, mid_pt.2);
        }

        // Two-pass rendering: halo pass for all glyphs first, then fill pass on top (`LBL-06`)
        let mut missing_glyphs = 0usize;
        let baseline_offset_y = cand.font_size * 0.35;

        // Pre-build transformed paths for outline glyphs
        let mut glyph_paths: Vec<Option<SkiaPath>> = Vec::with_capacity(glyph_placements.len());
        let mut fallback_bitmaps = Vec::new();

        for (g, gx, gy, angle) in &glyph_placements {
            if g.glyph_id == 0 {
                missing_glyphs += 1;
            }
            let physical = g.physical((0.0, 0.0), 1.0);
            let transform = Transform::from_translate(-g.w * 0.5, baseline_offset_y)
                .post_rotate(angle.to_degrees())
                .post_translate(*gx, *gy);

            if let Some(cmds) = swash_cache.get_outline_commands(font_system, physical.cache_key) {
                glyph_paths.push(build_glyph_skia_path(cmds, transform));
            } else {
                glyph_paths.push(None);
                fallback_bitmaps.push((physical.cache_key, *gx, *gy, *angle, g.w));
            }
        }

        // Pass 1: Vector Halos
        if let Some(halo_col) = cand.halo_color {
            if cand.halo_radius > 0.0 {
                let mut halo_paint = Paint::default();
                halo_paint.set_color(rgba_to_skia_color(halo_col, 1.0));
                halo_paint.anti_alias = true;
                let stroke = Stroke {
                    width: cand.halo_radius * 2.0,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                for path in glyph_paths.iter().flatten() {
                    pixmap.stroke_path(path, &halo_paint, &stroke, Transform::identity(), None);
                }
            }
        }

        // Pass 2: Vector Glyph Fills
        let mut fill_paint = Paint::default();
        fill_paint.set_color(rgba_to_skia_color(cand.fill_color, 1.0));
        fill_paint.anti_alias = true;
        for path in glyph_paths.iter().flatten() {
            pixmap.fill_path(
                path,
                &fill_paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }

        // Fallback for bitmap-only glyphs
        for (cache_key, gx, gy, angle, gw) in fallback_bitmaps {
            draw_rotated_bitmap_glyph(
                pixmap,
                font_system,
                swash_cache,
                cache_key,
                gx,
                gy,
                angle,
                gw,
                baseline_offset_y,
                cand.fill_color,
            );
        }

        let union_box = glyph_boxes.iter().fold(glyph_boxes[0], |acc, b| {
            CollisionBox::new(
                acc.min_x.min(b.min_x),
                acc.min_y.min(b.min_y),
                acc.max_x.max(b.max_x),
                acc.max_y.max(b.max_y),
            )
        });
        let meta_glyphs = glyph_placements
            .iter()
            .map(|(g, gx, gy, angle)| PlacedCurvedGlyph {
                x: *gx,
                y: *gy,
                angle_rad: *angle,
                advance: g.w,
                glyph_id: g.glyph_id,
            })
            .collect();

        report.missing_glyph_warnings += missing_glyphs;
        report.placed.push(PlacedLabel {
            text: cand.text.clone(),
            bounds: [
                union_box.min_x,
                union_box.min_y,
                union_box.max_x,
                union_box.max_y,
            ],
            curved: true,
            flipped_for_readability: flipped,
            curved_glyphs: meta_glyphs,
            missing_glyphs,
        });
        placed_any = true;
    }

    if !placed_any {
        if saw_collision_reject {
            report.rejected_collision += 1;
        } else if saw_bend_reject {
            report.rejected_bend_or_length += 1;
        }
    }
}

/// Convert `swash::zeno::Command` outline instructions (Y-up font space) into a `tiny_skia::Path`
/// transformed into Y-down screen pixel space.
fn build_glyph_skia_path(commands: &[Command], transform: Transform) -> Option<SkiaPath> {
    let mut pb = PathBuilder::new();
    for cmd in commands {
        match *cmd {
            Command::MoveTo(p) => pb.move_to(p.x, -p.y),
            Command::LineTo(p) => pb.line_to(p.x, -p.y),
            Command::QuadTo(c, p) => pb.quad_to(c.x, -c.y, p.x, -p.y),
            Command::CurveTo(c1, c2, p) => pb.cubic_to(c1.x, -c1.y, c2.x, -c2.y, p.x, -p.y),
            Command::Close => pb.close(),
        }
    }
    pb.finish()?.transform(transform)
}

#[allow(clippy::too_many_arguments)]
fn render_buffer_to_pixmap(
    pixmap: &mut Pixmap,
    buffer: &Buffer,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    origin_x: f32,
    origin_y: f32,
    rotation_deg: f32,
    fill_color: RgbaColor,
    halo_color: Option<RgbaColor>,
    halo_radius: f32,
) -> usize {
    let mut missing = 0usize;
    let mut paths = Vec::new();
    let mut bitmaps = Vec::new();

    let rot = if rotation_deg.abs() > 1e-4 {
        Transform::from_rotate_at(rotation_deg, origin_x, origin_y)
    } else {
        Transform::identity()
    };

    for run in buffer.layout_runs() {
        for g in run.glyphs {
            if g.glyph_id == 0 {
                missing += 1;
            }
            let physical = g.physical((origin_x, origin_y + run.line_y), 1.0);
            let gx = origin_x + g.x;
            let gy = origin_y + run.line_y + g.y;
            let glyph_tf = Transform::from_translate(gx, gy).post_concat(rot);

            if let Some(cmds) = swash_cache.get_outline_commands(font_system, physical.cache_key) {
                if let Some(p) = build_glyph_skia_path(cmds, glyph_tf) {
                    paths.push(p);
                }
            } else {
                bitmaps.push((physical.cache_key, gx, gy, g.w));
            }
        }
    }

    if let Some(halo_col) = halo_color {
        if halo_radius > 0.0 {
            let mut halo_paint = Paint::default();
            halo_paint.set_color(rgba_to_skia_color(halo_col, 1.0));
            halo_paint.anti_alias = true;
            let stroke = Stroke {
                width: halo_radius * 2.0,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            for path in &paths {
                pixmap.stroke_path(path, &halo_paint, &stroke, Transform::identity(), None);
            }
        }
    }

    let mut fill_paint = Paint::default();
    fill_paint.set_color(rgba_to_skia_color(fill_color, 1.0));
    fill_paint.anti_alias = true;
    for path in &paths {
        pixmap.fill_path(
            path,
            &fill_paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    for (cache_key, gx, gy, gw) in bitmaps {
        draw_rotated_bitmap_glyph(
            pixmap,
            font_system,
            swash_cache,
            cache_key,
            gx,
            gy,
            rotation_deg.to_radians(),
            gw,
            0.0,
            fill_color,
        );
    }

    missing
}

#[allow(clippy::too_many_arguments)]
fn draw_rotated_bitmap_glyph(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    cache_key: cosmic_text::CacheKey,
    gx: f32,
    gy: f32,
    angle_rad: f32,
    glyph_w: f32,
    baseline_offset_y: f32,
    fill_color: RgbaColor,
) {
    let Some(image) = swash_cache.get_image(font_system, cache_key) else {
        return;
    };
    let w = image.placement.width;
    let h = image.placement.height;
    if w == 0 || h == 0 {
        return;
    }
    let Some(mut glyph_pm) = Pixmap::new(w, h) else {
        return;
    };
    let fr = fill_color.r.clamp(0.0, 1.0);
    let fg = fill_color.g.clamp(0.0, 1.0);
    let fb = fill_color.b.clamp(0.0, 1.0);
    let fa = fill_color.a.clamp(0.0, 1.0);

    match image.content {
        SwashContent::Mask => {
            for (dst, &cov) in glyph_pm.pixels_mut().iter_mut().zip(image.data.iter()) {
                let a = (f32::from(cov) / 255.0) * fa;
                let a8 = (a * 255.0).round() as u8;
                let r8 = (fr * a * 255.0).round() as u8;
                let g8 = (fg * a * 255.0).round() as u8;
                let b8 = (fb * a * 255.0).round() as u8;
                *dst = PremultipliedColorU8::from_rgba(r8, g8, b8, a8)
                    .unwrap_or(PremultipliedColorU8::TRANSPARENT);
            }
        }
        SwashContent::Color => {
            for (dst, chunk) in glyph_pm
                .pixels_mut()
                .iter_mut()
                .zip(image.data.chunks_exact(4))
            {
                let a = (f32::from(chunk[3]) / 255.0) * fa;
                let a8 = (a * 255.0).round() as u8;
                let r8 = (f32::from(chunk[0]) * a).round() as u8;
                let g8 = (f32::from(chunk[1]) * a).round() as u8;
                let b8 = (f32::from(chunk[2]) * a).round() as u8;
                *dst = PremultipliedColorU8::from_rgba(r8, g8, b8, a8)
                    .unwrap_or(PremultipliedColorU8::TRANSPARENT);
            }
        }
        SwashContent::SubpixelMask => return,
    }

    let left = image.placement.left as f32;
    let top = -image.placement.top as f32;
    let tf = Transform::from_translate(left - glyph_w * 0.5, top + baseline_offset_y)
        .post_rotate(angle_rad.to_degrees())
        .post_translate(gx, gy);
    pixmap.draw_pixmap(0, 0, glyph_pm.as_ref(), &PixmapPaint::default(), tf, None);
}

fn draw_rounded_rect_shield(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    shield: &ShieldStyle,
) {
    let r = shield.corner_radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let path = if r <= 0.5 {
        Rect::from_xywh(x, y, w.max(1.0), h.max(1.0)).map(PathBuilder::from_rect)
    } else {
        let mut pb = PathBuilder::new();
        pb.move_to(x + r, y);
        pb.line_to(x + w - r, y);
        pb.quad_to(x + w, y, x + w, y + r);
        pb.line_to(x + w, y + h - r);
        pb.quad_to(x + w, y + h, x + w - r, y + h);
        pb.line_to(x + r, y + h);
        pb.quad_to(x, y + h, x, y + h - r);
        pb.line_to(x, y + r);
        pb.quad_to(x, y, x + r, y);
        pb.close();
        pb.finish()
    };

    if let Some(p) = path {
        let mut fill_paint = Paint::default();
        fill_paint.set_color(rgba_to_skia_color(shield.fill_color, 1.0));
        fill_paint.anti_alias = true;
        pixmap.fill_path(
            &p,
            &fill_paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );

        if let Some(sc) = shield.stroke_color {
            if shield.stroke_width > 0.0 {
                let mut stroke_paint = Paint::default();
                stroke_paint.set_color(rgba_to_skia_color(sc, 1.0));
                stroke_paint.anti_alias = true;
                let stroke = Stroke {
                    width: shield.stroke_width,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&p, &stroke_paint, &stroke, Transform::identity(), None);
            }
        }
    }
}

fn build_attrs<'a>(requested: &'a [String], fallbacks: &'a [String], weight: Weight) -> Attrs<'a> {
    let family = requested.first().or_else(|| fallbacks.first()).map_or(
        Family::SansSerif,
        |name| match name.to_ascii_lowercase().as_str() {
            "sans-serif" | "sans" => Family::SansSerif,
            "serif" => Family::Serif,
            "monospace" | "mono" => Family::Monospace,
            "cursive" => Family::Cursive,
            "fantasy" => Family::Fantasy,
            _ => Family::Name(name.as_str()),
        },
    );
    Attrs::new().family(family).weight(weight)
}

fn measure_buffer(buffer: &Buffer, text: &str, font_size: f32, line_height: f32) -> (f32, f32) {
    let mut w = 0.0_f32;
    let mut h = 0.0_f32;
    for run in buffer.layout_runs() {
        w = w.max(run.line_w);
        h = h.max(run.line_top + run.line_height);
    }
    if w <= 0.0 && !text.is_empty() {
        w = text.chars().count() as f32 * font_size * 0.6;
        h = line_height;
    }
    (w, h.max(line_height))
}

fn build_displacement_offsets(max_disp: f32) -> Vec<(f32, f32)> {
    let mut out = vec![(0.0, 0.0)];
    if max_disp <= 1.0 {
        return out;
    }
    let rings = 3usize;
    let dirs: [(f32, f32); 8] = [
        (0.0, -1.0),
        (1.0, 0.0),
        (0.0, 1.0),
        (-1.0, 0.0),
        (0.707, -0.707),
        (0.707, 0.707),
        (-0.707, 0.707),
        (-0.707, -0.707),
    ];
    for r in 1..=rings {
        let dist = max_disp * (r as f32 / rings as f32);
        for (dx, dy) in dirs {
            out.push((dx * dist, dy * dist));
        }
    }
    out
}

fn compute_cumulative_lengths(polyline: &[(f32, f32)]) -> Vec<f32> {
    let mut out = Vec::with_capacity(polyline.len());
    let mut acc = 0.0_f32;
    out.push(0.0);
    for pair in polyline.windows(2) {
        let dx = pair[1].0 - pair[0].0;
        let dy = pair[1].1 - pair[0].1;
        acc += dx.hypot(dy);
        out.push(acc);
    }
    out
}

/// Sample position `(x, y)` and tangent angle (radians) at arc-length `dist` along `polyline`.
fn sample_polyline_at(
    polyline: &[(f32, f32)],
    cum_lengths: &[f32],
    dist: f32,
) -> ((f32, f32), f32) {
    let n = polyline.len();
    if n < 2 {
        return (polyline.first().copied().unwrap_or((0.0, 0.0)), 0.0);
    }
    let total = *cum_lengths.last().unwrap_or(&0.0);
    let target = dist.clamp(0.0, total);
    let idx = match cum_lengths
        .binary_search_by(|v| v.partial_cmp(&target).unwrap_or(std::cmp::Ordering::Equal))
    {
        Ok(i) => i.min(n - 2),
        Err(i) => i.saturating_sub(1).min(n - 2),
    };
    let s0 = cum_lengths[idx];
    let s1 = cum_lengths[idx + 1];
    let seg_len = (s1 - s0).max(1e-6);
    let t = ((target - s0) / seg_len).clamp(0.0, 1.0);
    let p0 = polyline[idx];
    let p1 = polyline[idx + 1];
    let x = p0.0 + (p1.0 - p0.0) * t;
    let y = p0.1 + (p1.1 - p0.1) * t;
    let angle = (p1.1 - p0.1).atan2(p1.0 - p0.0);
    ((x, y), angle)
}

fn sample_polyline_midpoint(polyline: &[(f32, f32)]) -> Option<(f32, f32, f32)> {
    if polyline.len() < 2 {
        return None;
    }
    let cum = compute_cumulative_lengths(polyline);
    let total = *cum.last()?;
    if total <= 1e-3 {
        return None;
    }
    let ((x, y), angle) = sample_polyline_at(polyline, &cum, total * 0.5);
    Some((x, y, angle))
}

fn normalize_angle(mut rad: f32) -> f32 {
    while rad > std::f32::consts::PI {
        rad -= std::f32::consts::TAU;
    }
    while rad <= -std::f32::consts::PI {
        rad += std::f32::consts::TAU;
    }
    rad
}

fn angle_diff_abs(a: f32, b: f32) -> f32 {
    normalize_angle(a - b).abs()
}
