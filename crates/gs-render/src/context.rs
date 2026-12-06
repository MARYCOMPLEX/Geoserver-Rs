//! Rendering context, viewport coordinate transforms, scale denominator math,
//! rule selection, CQL2 expression evaluation, resource limits, and metatile geometry
//! (`RND-01`..`RND-04`, `RND-11`, `RND-12`, `RND-16`).
//!
//! Clean-room implementation referencing OGC WMS 1.3.0 §7.2.4.6.9 (0.28 mm standard pixel),
//! OGC Symbology Encoding 1.1, and OGC CQL2 evaluation semantics.

use geo::{BoundingRect, Contains, Euclidean, Intersects, Relate, Within};
use geo_types::{Coord, Geometry, Rect};
use gs_cql2::{BinaryOp, Expr, Literal, SpatialOp};
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_store_api::{Feature, PropertyValue};
use gs_style::{
    FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleIR, StyleRule, Symbolizer,
    OGC_STANDARD_PIXEL_METRES,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tiny_skia::{BlendMode, Color, Pixmap};

/// Standard OGC rendering DPI derived from the 0.28 mm pixel size (`25.4 / 0.28`).
pub const OGC_STANDARD_DPI: f64 = 25.4 / 0.28;

/// Mean WGS84 equatorial Earth radius in metres for geographic scale denominator calculation.
const EARTH_RADIUS_METRES: f64 = 6_378_137.0;

/// Policy applied when a non-fatal feature or layer error occurs during rendering (`RND-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RenderErrorPolicy {
    /// Log and skip malformed individual features/icons where possible.
    #[default]
    Skip,
    /// Abort the entire render request immediately on error.
    Fail,
}

/// Hard resource governance limits enforced on every render request (`RND-12`, `RTX-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderLimits {
    pub max_width: u32,
    pub max_height: u32,
    pub max_features_per_layer: usize,
    pub max_memory_bytes: usize,
    pub timeout_ms: u64,
    pub on_error: RenderErrorPolicy,
    pub max_transform_cells: usize,
    pub max_transform_points: usize,
}

impl Default for RenderLimits {
    fn default() -> Self {
        Self {
            max_width: 8192,
            max_height: 8192,
            max_features_per_layer: 250_000,
            max_memory_bytes: 256 * 1024 * 1024,
            timeout_ms: 30_000,
            on_error: RenderErrorPolicy::Skip,
            max_transform_cells: 2_000_000,
            max_transform_points: 500_000,
        }
    }
}

impl RenderLimits {
    /// Validate requested output image dimensions and required RGBA canvas memory.
    pub fn validate_dimensions(&self, width: u32, height: u32) -> GsResult<usize> {
        if width == 0 || height == 0 {
            return Err(GsError::invalid_param(
                "WIDTH/HEIGHT",
                format!("render dimensions must be positive, got {width}x{height}"),
            ));
        }
        if width > self.max_width || height > self.max_height {
            return Err(GsError::invalid_param(
                "WIDTH/HEIGHT",
                format!(
                    "requested {width}x{height} exceeds max allowed {}x{}",
                    self.max_width, self.max_height
                ),
            ));
        }
        let rgba_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or(GsError::MemoryBudgetExceeded {
                requested_bytes: usize::MAX,
                available_bytes: self.max_memory_bytes,
            })?;
        if rgba_bytes > self.max_memory_bytes {
            return Err(GsError::MemoryBudgetExceeded {
                requested_bytes: rgba_bytes,
                available_bytes: self.max_memory_bytes,
            });
        }
        Ok(rgba_bytes)
    }

    /// Return the configured timeout duration.
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms)
    }

    /// Check whether a render deadline has expired.
    pub fn check_deadline(&self, started: Instant) -> GsResult<()> {
        if self.timeout_ms > 0 && started.elapsed() > self.timeout() {
            return Err(GsError::Timeout {
                message: format!("render exceeded timeout of {} ms", self.timeout_ms),
            });
        }
        Ok(())
    }
}

/// Affine world-to-pixel and pixel-to-world viewport transformation (`RND-02`, `RND-05`, `RND-16`).
#[derive(Debug, Clone)]
pub struct ViewportTransform {
    pub bbox: BBox2D,
    pub crs: CrsRef,
    pub width: u32,
    pub height: u32,
    pub dpi: f64,
    pub angle_deg: f64,
    cos_a: f64,
    sin_a: f64,
    center_px: (f64, f64),
    scale_x: f64,
    scale_y: f64,
}

impl ViewportTransform {
    /// Build a viewport transform for the requested geographic bounding box and pixel dimensions.
    pub fn new(
        bbox: BBox2D,
        crs: CrsRef,
        width: u32,
        height: u32,
        dpi: f64,
        angle_deg: f64,
    ) -> GsResult<Self> {
        if width == 0 || height == 0 {
            return Err(GsError::invalid_param(
                "WIDTH/HEIGHT",
                "viewport dimensions must be non-zero",
            ));
        }
        let bw = bbox.width();
        let bh = bbox.height();
        if !bw.is_finite() || !bh.is_finite() || bw <= 0.0 || bh <= 0.0 {
            return Err(GsError::invalid_param(
                "BBOX",
                "bounding box width and height must be positive finite numbers",
            ));
        }
        let eff_dpi = if dpi.is_finite() && dpi > 0.0 {
            dpi
        } else {
            OGC_STANDARD_DPI
        };
        let rad = angle_deg.to_radians();
        Ok(Self {
            bbox,
            crs,
            width,
            height,
            dpi: eff_dpi,
            angle_deg,
            cos_a: rad.cos(),
            sin_a: rad.sin(),
            center_px: (f64::from(width) * 0.5, f64::from(height) * 0.5),
            scale_x: f64::from(width) / bw,
            scale_y: f64::from(height) / bh,
        })
    }

    /// DPI scaling factor relative to OGC 0.28 mm standard pixel (~90.714 DPI) (`RND-16`).
    #[must_use]
    pub fn dpi_scale(&self) -> f64 {
        self.dpi / OGC_STANDARD_DPI
    }

    /// World units per output pixel along X and Y.
    #[must_use]
    pub fn pixel_size_world(&self) -> (f64, f64) {
        (1.0 / self.scale_x, 1.0 / self.scale_y)
    }

    /// Convert a world coordinate `(x, y)` into canvas pixel space `(px, py)` (Y-down).
    #[must_use]
    pub fn world_to_pixel(&self, x: f64, y: f64) -> (f32, f32) {
        let px0 = (x - self.bbox.min_x) * self.scale_x;
        let py0 = (self.bbox.max_y - y) * self.scale_y;
        if self.angle_deg.abs() <= 1e-9 {
            return (px0 as f32, py0 as f32);
        }
        let dx = px0 - self.center_px.0;
        let dy = py0 - self.center_px.1;
        let rx = self.center_px.0 + dx * self.cos_a - dy * self.sin_a;
        let ry = self.center_px.1 + dx * self.sin_a + dy * self.cos_a;
        (rx as f32, ry as f32)
    }

    /// Convert a canvas pixel coordinate `(px, py)` back into world CRS coordinates `(x, y)`.
    #[must_use]
    pub fn pixel_to_world(&self, px: f64, py: f64) -> (f64, f64) {
        let (ux, uy) = if self.angle_deg.abs() <= 1e-9 {
            (px, py)
        } else {
            let dx = px - self.center_px.0;
            let dy = py - self.center_px.1;
            (
                self.center_px.0 + dx * self.cos_a + dy * self.sin_a,
                self.center_px.1 - dx * self.sin_a + dy * self.cos_a,
            )
        };
        let wx = self.bbox.min_x + ux / self.scale_x;
        let wy = self.bbox.max_y - uy / self.scale_y;
        (wx, wy)
    }

    /// Compute OGC scale denominator adjusted for geographic vs projected CRS and DPI (`RND-02`).
    #[must_use]
    pub fn scale_denominator(&self) -> f64 {
        let pixel_size_m = OGC_STANDARD_PIXEL_METRES * (OGC_STANDARD_DPI / self.dpi);
        let is_geographic = is_geographic_crs(&self.crs);
        let ground_width_m = if is_geographic {
            let mid_lat_rad = ((self.bbox.min_y + self.bbox.max_y) * 0.5)
                .clamp(-89.9, 89.9)
                .to_radians();
            let deg_to_m = (std::f64::consts::PI / 180.0) * EARTH_RADIUS_METRES * mid_lat_rad.cos();
            self.bbox.width() * deg_to_m.max(1.0)
        } else {
            self.bbox.width()
        };
        let metres_per_px = ground_width_m / f64::from(self.width);
        metres_per_px / pixel_size_m
    }

    /// Expand the world query bounding box to accommodate symbol widths, halos, and rotation (`RND-04`).
    #[must_use]
    pub fn padded_query_bbox(&self, padding_px: f64) -> BBox2D {
        let pad = padding_px.max(0.0);
        if self.angle_deg.abs() <= 1e-9 {
            let dx = pad / self.scale_x;
            let dy = pad / self.scale_y;
            return BBox2D::new(
                self.bbox.min_x - dx,
                self.bbox.min_y - dy,
                self.bbox.max_x + dx,
                self.bbox.max_y + dy,
            )
            .unwrap_or(self.bbox);
        }
        // When rotated, project the 4 padded screen corners back into world space.
        let corners = [
            self.pixel_to_world(-pad, -pad),
            self.pixel_to_world(f64::from(self.width) + pad, -pad),
            self.pixel_to_world(-pad, f64::from(self.height) + pad),
            self.pixel_to_world(f64::from(self.width) + pad, f64::from(self.height) + pad),
        ];
        let min_x = corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
        let max_x = corners
            .iter()
            .map(|c| c.0)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_y = corners.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
        let max_y = corners
            .iter()
            .map(|c| c.1)
            .fold(f64::NEG_INFINITY, f64::max);
        BBox2D::new(min_x, min_y, max_x, max_y).unwrap_or(self.bbox)
    }

    /// Recommended world-space simplification tolerance (~0.4 px) for rendering pushdown (`RND-05`).
    #[must_use]
    pub fn simplify_tolerance(&self) -> f64 {
        let (rx, ry) = self.pixel_size_world();
        rx.min(ry) * 0.4
    }
}

/// Detect whether a [`CrsRef`] is a geographic (degree-based) coordinate system.
#[must_use]
pub fn is_geographic_crs(crs: &CrsRef) -> bool {
    if crs.authority.eq_ignore_ascii_case("OGC") && crs.code.eq_ignore_ascii_case("CRS84") {
        return true;
    }
    matches!(
        crs.epsg_code(),
        Some(4326 | 4490 | 4269 | 4258 | 4610 | 4214)
    )
}

/// Metatile specification and cropping helpers (`RND-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetatileSpec {
    pub cols: u32,
    pub rows: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub gutter_px: u32,
}

impl MetatileSpec {
    /// Standard 3×3 metatile (768×768 core + optional gutter).
    #[must_use]
    pub const fn standard_3x3(tile_size: u32, gutter_px: u32) -> Self {
        Self {
            cols: 3,
            rows: 3,
            tile_width: tile_size,
            tile_height: tile_size,
            gutter_px,
        }
    }

    /// Full rendered canvas dimensions including gutter padding on all four sides.
    #[must_use]
    pub const fn canvas_size(&self) -> (u32, u32) {
        (
            self.cols * self.tile_width + 2 * self.gutter_px,
            self.rows * self.tile_height + 2 * self.gutter_px,
        )
    }

    /// Compute the expanded metatile world bounding box given the core metatile grid extent.
    pub fn expanded_bbox(&self, core_bbox: BBox2D) -> GsResult<BBox2D> {
        let core_w = f64::from(self.cols * self.tile_width);
        let core_h = f64::from(self.rows * self.tile_height);
        if core_w <= 0.0 || core_h <= 0.0 {
            return Err(GsError::invalid_param(
                "metatile",
                "metatile dimensions must be non-zero",
            ));
        }
        let gx = core_bbox.width() * f64::from(self.gutter_px) / core_w;
        let gy = core_bbox.height() * f64::from(self.gutter_px) / core_h;
        BBox2D::new(
            core_bbox.min_x - gx,
            core_bbox.min_y - gy,
            core_bbox.max_x + gx,
            core_bbox.max_y + gy,
        )
        .ok_or_else(|| GsError::invalid_param("metatile", "non-finite metatile bbox"))
    }

    /// Crop a rendered metatile [`Pixmap`] into `rows * cols` individual tiles (row-major, top-to-bottom).
    pub fn slice_pixmap(&self, meta: &Pixmap) -> GsResult<Vec<Pixmap>> {
        let (expected_w, expected_h) = self.canvas_size();
        if meta.width() != expected_w || meta.height() != expected_h {
            return Err(GsError::Render {
                message: format!(
                    "metatile pixmap size {}x{} does not match expected {}x{}",
                    meta.width(),
                    meta.height(),
                    expected_w,
                    expected_h
                ),
            });
        }
        let mut tiles = Vec::with_capacity((self.cols * self.rows) as usize);
        let src = meta.data();
        let meta_stride = (expected_w as usize) * 4;
        let tile_stride = (self.tile_width as usize) * 4;

        for r in 0..self.rows {
            for c in 0..self.cols {
                let mut tile = Pixmap::new(self.tile_width, self.tile_height).ok_or_else(|| {
                    GsError::Render {
                        message: "failed to allocate cropped tile pixmap".to_owned(),
                    }
                })?;
                let dst = tile.data_mut();
                let x0 = (self.gutter_px + c * self.tile_width) as usize;
                let y0 = (self.gutter_px + r * self.tile_height) as usize;
                for y in 0..(self.tile_height as usize) {
                    let src_off = (y0 + y) * meta_stride + x0 * 4;
                    let dst_off = y * tile_stride;
                    dst[dst_off..dst_off + tile_stride]
                        .copy_from_slice(&src[src_off..src_off + tile_stride]);
                }
                tiles.push(tile);
            }
        }
        Ok(tiles)
    }
}

/// Test whether a [`ScaleRange`] is active for `scale_denominator`.
#[must_use]
pub fn scale_range_matches(range: ScaleRange, scale_denominator: f64) -> bool {
    if let Some(min_s) = range.min_denominator {
        if scale_denominator < min_s {
            return false;
        }
    }
    if let Some(max_s) = range.max_denominator {
        if scale_denominator >= max_s {
            return false;
        }
    }
    true
}

/// Filter rules inside a [`FeatureTypeStyleIr`] by scale denominator (`RND-03`).
#[must_use]
pub fn active_rules_for_scale(fts: &FeatureTypeStyleIr, scale_denominator: f64) -> Vec<&StyleRule> {
    fts.rules
        .iter()
        .filter(|rule| scale_range_matches(rule.scale_range, scale_denominator))
        .collect()
}

/// Filter rules inside a [`FeatureTypeStyleIr`] by scale denominator, preserving original rule indices.
#[must_use]
pub fn active_indexed_rules_for_scale(
    fts: &FeatureTypeStyleIr,
    scale_denominator: f64,
) -> Vec<(usize, &StyleRule)> {
    fts.rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| scale_range_matches(rule.scale_range, scale_denominator))
        .collect()
}

/// Compute the maximum symbol padding (in pixels) needed to expand the spatial query bbox (`RND-04`).
#[must_use]
pub fn compute_style_padding_px(style: &StyleIR, scale_denominator: f64, dpi_scale: f64) -> f64 {
    let mut max_pad: f64 = 0.0;
    let ds = dpi_scale.max(0.1);
    for fts in &style.feature_type_styles {
        for rule in active_rules_for_scale(fts, scale_denominator) {
            for sym in &rule.symbolizers {
                let pad = match sym {
                    Symbolizer::Polygon { stroke_width, .. } => f64::from(*stroke_width) * ds * 0.5,
                    Symbolizer::Line {
                        stroke_width,
                        offset,
                        ..
                    } => (f64::from(*stroke_width) * 0.5 + f64::from(offset.abs())) * ds,
                    Symbolizer::Point {
                        size, stroke_width, ..
                    } => (f64::from(*size) * 0.5 + f64::from(*stroke_width)) * ds,
                    Symbolizer::Text {
                        font_size,
                        halo_radius,
                        ..
                    } => (f64::from(*font_size) + f64::from(*halo_radius)) * ds,
                    Symbolizer::Raster { .. } => 0.0,
                };
                max_pad = max_pad.max(pad);
            }
        }
    }
    max_pad.ceil()
}

/// Convert [`RgbaColor`] (normalized `[0, 1]`) plus extra opacity multiplier to `tiny_skia::Color`.
#[must_use]
pub fn rgba_to_skia_color(c: RgbaColor, opacity_mul: f32) -> Color {
    Color::from_rgba(
        c.r.clamp(0.0, 1.0),
        c.g.clamp(0.0, 1.0),
        c.b.clamp(0.0, 1.0),
        (c.a * opacity_mul).clamp(0.0, 1.0),
    )
    .unwrap_or(Color::TRANSPARENT)
}

/// Convert [`RgbaColor`] to straight `[u8; 4]`.
#[must_use]
pub fn rgba_to_u8(c: RgbaColor, opacity_mul: f32) -> [u8; 4] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        ((c.a * opacity_mul).clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

/// Parse a CSS/SLD blend mode name into `tiny_skia::BlendMode` (`RND-07`).
#[must_use]
pub fn parse_blend_mode(name: &str) -> BlendMode {
    match name.trim().to_ascii_lowercase().as_str() {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" | "colordodge" => BlendMode::ColorDodge,
        "color-burn" | "colorburn" => BlendMode::ColorBurn,
        "hard-light" | "hardlight" => BlendMode::HardLight,
        "soft-light" | "softlight" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "plus" | "add" => BlendMode::Plus,
        "xor" => BlendMode::Xor,
        "destination-over" => BlendMode::DestinationOver,
        "source-in" => BlendMode::SourceIn,
        "destination-in" => BlendMode::DestinationIn,
        "source-out" => BlendMode::SourceOut,
        "destination-out" => BlendMode::DestinationOut,
        _ => BlendMode::SourceOver,
    }
}

/// Parse a `#RRGGBB` or `#RRGGBBAA` hex color string.
#[must_use]
pub fn parse_hex_color(raw: &str) -> Option<RgbaColor> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(RgbaColor {
                r: f32::from(r) / 255.0,
                g: f32::from(g) / 255.0,
                b: f32::from(b) / 255.0,
                a: 1.0,
            })
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(RgbaColor {
                r: f32::from(r) / 255.0,
                g: f32::from(g) / 255.0,
                b: f32::from(b) / 255.0,
                a: f32::from(a) / 255.0,
            })
        }
        _ => None,
    }
}

/// Evaluate a boolean [`Expr`] filter predicate against a [`Feature`] and request `env_vars`.
#[must_use]
pub fn eval_filter_predicate(
    expr: &Expr,
    feature: &Feature,
    env_vars: &HashMap<String, Value>,
) -> bool {
    match eval_expr(expr, feature, env_vars) {
        Literal::Bool(b) => b,
        Literal::Int(i) => i != 0,
        Literal::Float(f) => f != 0.0 && !f.is_nan(),
        _ => false,
    }
}

/// Evaluate a label expression (either a literal property name, `${prop}` template, or plain text).
#[must_use]
pub fn eval_label_text(
    label_expr: &str,
    feature: &Feature,
    env_vars: &HashMap<String, Value>,
) -> Option<String> {
    let trimmed = label_expr.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Template syntax: "City: ${name} (${pop})"
    if trimmed.contains("${") {
        let mut out = String::with_capacity(trimmed.len() + 16);
        let mut rest = trimmed;
        while let Some(start) = rest.find("${") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            if let Some(end) = after.find('}') {
                let key = after[..end].trim();
                if let Some(val) = feature.get(key) {
                    out.push_str(&property_to_display_string(val));
                } else if let Some(ev) = env_vars.get(key) {
                    out.push_str(&json_value_to_string(ev));
                }
                rest = &after[end + 1..];
            } else {
                out.push_str(&rest[start..]);
                rest = "";
                break;
            }
        }
        out.push_str(rest);
        let final_str = out.trim();
        return if final_str.is_empty() {
            None
        } else {
            Some(final_str.to_owned())
        };
    }

    // Quoted literal text
    if (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
        || (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
    {
        let inner = &trimmed[1..trimmed.len() - 1];
        return if inner.is_empty() {
            None
        } else {
            Some(inner.to_owned())
        };
    }

    // Direct property lookup first; fall back to literal string if property absent and looks literal
    if let Some(prop) = feature.get(trimmed) {
        let s = property_to_display_string(prop);
        return if s.is_empty() { None } else { Some(s) };
    }
    if let Some(ev) = env_vars.get(trimmed) {
        let s = json_value_to_string(ev);
        return if s.is_empty() { None } else { Some(s) };
    }
    // If the feature has properties and none match an identifier-like expression, suppress missing labels
    let looks_like_identifier = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if looks_like_identifier && !feature.properties.is_empty() {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Format a [`PropertyValue`] cleanly for cartographic labels or text output.
#[must_use]
pub fn property_to_display_string(val: &PropertyValue) -> String {
    match val {
        PropertyValue::Null => String::new(),
        PropertyValue::Bool(b) => b.to_string(),
        PropertyValue::Int(i) => i.to_string(),
        PropertyValue::Float(f) => {
            if (f - f.round()).abs() < 1e-9 && f.abs() < 1e15 {
                format!("{f:.0}")
            } else {
                format!("{f}")
            }
        }
        PropertyValue::String(s) => s.clone(),
        PropertyValue::Bytes(b) => b.iter().map(|x| format!("{x:02x}")).collect(),
        PropertyValue::Date(d) => d.format("%Y-%m-%d").to_string(),
        PropertyValue::DateTime(dt) => dt.to_rfc3339(),
        PropertyValue::Uuid(u) => u.to_string(),
        PropertyValue::Json(v) => json_value_to_string(v),
        PropertyValue::Array(items) => items
            .iter()
            .map(property_to_display_string)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn json_value_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Evaluate a [`gs_cql2::Expr`] against a [`Feature`] and request `env_vars`.
#[must_use]
pub fn eval_expr(expr: &Expr, feature: &Feature, env_vars: &HashMap<String, Value>) -> Literal {
    match expr {
        Expr::Literal(lit) => lit.clone(),
        Expr::Property(name) => {
            if name.eq_ignore_ascii_case("geom")
                || name.eq_ignore_ascii_case("the_geom")
                || name.eq_ignore_ascii_case("geometry")
            {
                if let Some(val) = feature.get(name) {
                    return val.to_cql_literal();
                }
                return feature
                    .geometry
                    .clone()
                    .map_or(Literal::Null, Literal::Geometry);
            }
            if name.eq_ignore_ascii_case("id") || name.eq_ignore_ascii_case("fid") {
                if let Some(val) = feature.get(name) {
                    return val.to_cql_literal();
                }
                return Literal::String(feature.id.clone());
            }
            feature
                .get(name)
                .map_or(Literal::Null, PropertyValue::to_cql_literal)
        }
        Expr::Not(inner) => match eval_expr(inner, feature, env_vars) {
            Literal::Bool(b) => Literal::Bool(!b),
            _ => Literal::Bool(false),
        },
        Expr::Neg(inner) => match eval_expr(inner, feature, env_vars) {
            Literal::Int(i) => Literal::Int(i.saturating_neg()),
            Literal::Float(f) => Literal::Float(-f),
            _ => Literal::Null,
        },
        Expr::ResourceId(ids) => Literal::Bool(ids.iter().any(|id| id == &feature.id)),
        Expr::IsNull {
            expr: inner,
            negated,
        } => {
            let is_null = matches!(eval_expr(inner, feature, env_vars), Literal::Null);
            Literal::Bool(if *negated { !is_null } else { is_null })
        }
        Expr::Binary { op, left, right } => eval_binary(*op, left, right, feature, env_vars),
        Expr::Like {
            expr: inner,
            pattern,
            case_insensitive,
            escape,
        } => {
            let val = eval_expr(inner, feature, env_vars);
            let s = literal_to_string(&val);
            Literal::Bool(sql_like_match(&s, pattern, *case_insensitive, *escape))
        }
        Expr::Between {
            expr: inner,
            low,
            high,
            negated,
        } => {
            let v = eval_expr(inner, feature, env_vars);
            let lo = eval_expr(low, feature, env_vars);
            let hi = eval_expr(high, feature, env_vars);
            let ge = compare_literals(&v, &lo).is_some_and(|o| o.is_ge());
            let le = compare_literals(&v, &hi).is_some_and(|o| o.is_le());
            let matched = ge && le;
            Literal::Bool(if *negated { !matched } else { matched })
        }
        Expr::InList {
            expr: inner,
            items,
            negated,
        } => {
            let v = eval_expr(inner, feature, env_vars);
            let found = items.iter().any(|item| {
                compare_literals(&v, &eval_expr(item, feature, env_vars))
                    == Some(std::cmp::Ordering::Equal)
            });
            Literal::Bool(if *negated { !found } else { found })
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            ..
        } => {
            let lhs = eval_expr(left, feature, env_vars);
            let rhs = eval_expr(right, feature, env_vars);
            Literal::Bool(eval_spatial(*op, &lhs, &rhs, *distance))
        }
        Expr::Function { name, args } => eval_function(name, args, feature, env_vars),
        Expr::Temporal { .. } | Expr::Array { .. } => Literal::Bool(true),
    }
}

fn eval_binary(
    op: BinaryOp,
    left: &Expr,
    right: &Expr,
    feature: &Feature,
    env_vars: &HashMap<String, Value>,
) -> Literal {
    match op {
        BinaryOp::And => {
            if !eval_filter_predicate(left, feature, env_vars) {
                return Literal::Bool(false);
            }
            Literal::Bool(eval_filter_predicate(right, feature, env_vars))
        }
        BinaryOp::Or => {
            if eval_filter_predicate(left, feature, env_vars) {
                return Literal::Bool(true);
            }
            Literal::Bool(eval_filter_predicate(right, feature, env_vars))
        }
        BinaryOp::Eq => {
            let l = eval_expr(left, feature, env_vars);
            let r = eval_expr(right, feature, env_vars);
            Literal::Bool(compare_literals(&l, &r) == Some(std::cmp::Ordering::Equal))
        }
        BinaryOp::Neq => {
            let l = eval_expr(left, feature, env_vars);
            let r = eval_expr(right, feature, env_vars);
            Literal::Bool(compare_literals(&l, &r).is_some_and(|o| o != std::cmp::Ordering::Equal))
        }
        BinaryOp::Lt => {
            let l = eval_expr(left, feature, env_vars);
            let r = eval_expr(right, feature, env_vars);
            Literal::Bool(compare_literals(&l, &r) == Some(std::cmp::Ordering::Less))
        }
        BinaryOp::Lte => {
            let l = eval_expr(left, feature, env_vars);
            let r = eval_expr(right, feature, env_vars);
            Literal::Bool(compare_literals(&l, &r).is_some_and(|o| o.is_le()))
        }
        BinaryOp::Gt => {
            let l = eval_expr(left, feature, env_vars);
            let r = eval_expr(right, feature, env_vars);
            Literal::Bool(compare_literals(&l, &r) == Some(std::cmp::Ordering::Greater))
        }
        BinaryOp::Gte => {
            let l = eval_expr(left, feature, env_vars);
            let r = eval_expr(right, feature, env_vars);
            Literal::Bool(compare_literals(&l, &r).is_some_and(|o| o.is_ge()))
        }
        BinaryOp::Add
        | BinaryOp::Sub
        | BinaryOp::Mul
        | BinaryOp::Div
        | BinaryOp::IntDiv
        | BinaryOp::Mod
        | BinaryOp::Pow => {
            let l = literal_as_f64(&eval_expr(left, feature, env_vars));
            let r = literal_as_f64(&eval_expr(right, feature, env_vars));
            match (l, r) {
                (Some(a), Some(b)) => {
                    let res = match op {
                        BinaryOp::Add => a + b,
                        BinaryOp::Sub => a - b,
                        BinaryOp::Mul => a * b,
                        BinaryOp::Div => {
                            if b.abs() < f64::EPSILON {
                                return Literal::Null;
                            }
                            a / b
                        }
                        BinaryOp::IntDiv => {
                            if b.abs() < f64::EPSILON {
                                return Literal::Null;
                            }
                            (a / b).trunc()
                        }
                        BinaryOp::Mod => {
                            if b.abs() < f64::EPSILON {
                                return Literal::Null;
                            }
                            a % b
                        }
                        BinaryOp::Pow => a.powf(b),
                        _ => unreachable!(),
                    };
                    Literal::Float(res)
                }
                _ => Literal::Null,
            }
        }
    }
}

fn eval_function(
    name: &str,
    args: &[Expr],
    feature: &Feature,
    env_vars: &HashMap<String, Value>,
) -> Literal {
    match name.to_ascii_lowercase().as_str() {
        "env" => {
            if let Some(first) = args.first() {
                let key = literal_to_string(&eval_expr(first, feature, env_vars));
                if let Some(v) = env_vars.get(&key) {
                    return json_to_literal(v);
                }
            }
            args.get(1)
                .map_or(Literal::Null, |def| eval_expr(def, feature, env_vars))
        }
        "lower" | "strtolowercase" => args.first().map_or(Literal::Null, |a| {
            Literal::String(literal_to_string(&eval_expr(a, feature, env_vars)).to_lowercase())
        }),
        "upper" | "strtouppercase" => args.first().map_or(Literal::Null, |a| {
            Literal::String(literal_to_string(&eval_expr(a, feature, env_vars)).to_uppercase())
        }),
        "concat" | "concatenate" => {
            let mut s = String::new();
            for a in args {
                s.push_str(&literal_to_string(&eval_expr(a, feature, env_vars)));
            }
            Literal::String(s)
        }
        "strlength" | "length" => args.first().map_or(Literal::Int(0), |a| {
            Literal::Int(
                literal_to_string(&eval_expr(a, feature, env_vars))
                    .chars()
                    .count() as i64,
            )
        }),
        "abs" => args
            .first()
            .and_then(|a| literal_as_f64(&eval_expr(a, feature, env_vars)))
            .map_or(Literal::Null, |v| Literal::Float(v.abs())),
        "round" => args
            .first()
            .and_then(|a| literal_as_f64(&eval_expr(a, feature, env_vars)))
            .map_or(Literal::Null, |v| Literal::Float(v.round())),
        "coalesce" => {
            for a in args {
                let v = eval_expr(a, feature, env_vars);
                if !matches!(v, Literal::Null) {
                    return v;
                }
            }
            Literal::Null
        }
        _ => Literal::Null,
    }
}

fn eval_spatial(op: SpatialOp, lhs: &Literal, rhs: &Literal, distance: Option<f64>) -> bool {
    let g1 = literal_to_geometry(lhs);
    let g2 = literal_to_geometry(rhs);
    let (Some(a), Some(b)) = (g1, g2) else {
        return false;
    };
    match op {
        SpatialOp::BBox => match (a.bounding_rect(), b.bounding_rect()) {
            (Some(ra), Some(rb)) => ra.intersects(&rb),
            _ => false,
        },
        SpatialOp::Intersects => a.intersects(&b),
        SpatialOp::Disjoint => !a.intersects(&b),
        SpatialOp::Contains => a.contains(&b),
        SpatialOp::Within => a.is_within(&b),
        SpatialOp::Touches => a.relate(&b).is_touches(),
        SpatialOp::Overlaps => a.relate(&b).is_overlaps(),
        SpatialOp::Crosses => a.relate(&b).is_crosses(),
        SpatialOp::Equals => a.relate(&b).is_equal_topo(),
        SpatialOp::DWithin => {
            let max_d = distance.unwrap_or(0.0);
            geometry_min_distance(&a, &b) <= max_d
        }
        SpatialOp::Beyond => {
            let min_d = distance.unwrap_or(0.0);
            geometry_min_distance(&a, &b) > min_d
        }
    }
}

fn geometry_min_distance(a: &Geometry<f64>, b: &Geometry<f64>) -> f64 {
    use geo::Distance;
    if a.intersects(b) {
        return 0.0;
    }
    match (a, b) {
        (Geometry::Point(pa), Geometry::Point(pb)) => Euclidean.distance(*pa, *pb),
        _ => {
            // Fallback bounding-rect distance lower bound + centroid distance for complex types
            match (a.bounding_rect(), b.bounding_rect()) {
                (Some(ra), Some(rb)) => {
                    let dx = (ra.min().x - rb.max().x)
                        .max(rb.min().x - ra.max().x)
                        .max(0.0);
                    let dy = (ra.min().y - rb.max().y)
                        .max(rb.min().y - ra.max().y)
                        .max(0.0);
                    dx.hypot(dy)
                }
                _ => f64::INFINITY,
            }
        }
    }
}

fn literal_to_geometry(lit: &Literal) -> Option<Geometry<f64>> {
    match lit {
        Literal::Geometry(g) => Some(g.clone()),
        Literal::BBox(b) => Some(Geometry::Rect(Rect::new(
            Coord {
                x: b.min_x,
                y: b.min_y,
            },
            Coord {
                x: b.max_x,
                y: b.max_y,
            },
        ))),
        _ => None,
    }
}

fn json_to_literal(v: &Value) -> Literal {
    match v {
        Value::Null => Literal::Null,
        Value::Bool(b) => Literal::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Literal::Int(i)
            } else {
                Literal::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => Literal::String(s.clone()),
        Value::Array(arr) => Literal::Array(arr.iter().map(json_to_literal).collect()),
        Value::Object(_) => Literal::String(v.to_string()),
    }
}

fn literal_as_f64(lit: &Literal) -> Option<f64> {
    match lit {
        Literal::Int(i) => Some(*i as f64),
        Literal::Float(f) if f.is_finite() => Some(*f),
        Literal::String(s) => s.trim().parse::<f64>().ok().filter(|f| f.is_finite()),
        _ => None,
    }
}

fn literal_to_string(lit: &Literal) -> String {
    match lit {
        Literal::Null => String::new(),
        Literal::Bool(b) => b.to_string(),
        Literal::Int(i) => i.to_string(),
        Literal::Float(f) => f.to_string(),
        Literal::String(s) => s.clone(),
        Literal::Date(d) => d.format("%Y-%m-%d").to_string(),
        Literal::Timestamp(dt) => dt.to_rfc3339(),
        Literal::Interval { start, end } => {
            let s = start.map_or_else(|| "..".to_owned(), |dt| dt.to_rfc3339());
            let e = end.map_or_else(|| "..".to_owned(), |dt| dt.to_rfc3339());
            format!("{s}/{e}")
        }
        Literal::BBox(b) => format!("{},{},{},{}", b.min_x, b.min_y, b.max_x, b.max_y),
        Literal::Geometry(g) => gs_geo::to_wkt(g),
        Literal::Array(arr) => arr
            .iter()
            .map(literal_to_string)
            .collect::<Vec<_>>()
            .join(","),
    }
}

fn compare_literals(a: &Literal, b: &Literal) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Literal::Null, _) | (_, Literal::Null) => None,
        (Literal::Bool(x), Literal::Bool(y)) => Some(x.cmp(y)),
        (Literal::Int(x), Literal::Int(y)) => Some(x.cmp(y)),
        (Literal::Int(x), Literal::Float(y)) => (*x as f64).partial_cmp(y),
        (Literal::Float(x), Literal::Int(y)) => x.partial_cmp(&(*y as f64)),
        (Literal::Float(x), Literal::Float(y)) => x.partial_cmp(y),
        (Literal::String(x), Literal::String(y)) => Some(x.cmp(y)),
        (Literal::Date(x), Literal::Date(y)) => Some(x.cmp(y)),
        (Literal::Timestamp(x), Literal::Timestamp(y)) => Some(x.cmp(y)),
        _ => None,
    }
}

/// Match SQL `LIKE` pattern with `%`, `_`, and optional escape character.
fn sql_like_match(text: &str, pattern: &str, case_insensitive: bool, escape: Option<char>) -> bool {
    let t: Vec<char> = if case_insensitive {
        text.to_lowercase().chars().collect()
    } else {
        text.chars().collect()
    };
    let p_raw: Vec<char> = if case_insensitive {
        pattern.to_lowercase().chars().collect()
    } else {
        pattern.chars().collect()
    };

    #[derive(Clone, Copy)]
    enum Tok {
        AnySeq,
        AnyOne,
        Char(char),
    }
    let mut toks = Vec::with_capacity(p_raw.len());
    let mut i = 0;
    while i < p_raw.len() {
        let ch = p_raw[i];
        if Some(ch) == escape && i + 1 < p_raw.len() {
            toks.push(Tok::Char(p_raw[i + 1]));
            i += 2;
        } else if ch == '%' {
            toks.push(Tok::AnySeq);
            i += 1;
        } else if ch == '_' {
            toks.push(Tok::AnyOne);
            i += 1;
        } else {
            toks.push(Tok::Char(ch));
            i += 1;
        }
    }

    let n = t.len();
    let m = toks.len();
    let mut prev = vec![false; n + 1];
    let mut curr = vec![false; n + 1];
    prev[0] = true;

    for tok in toks.iter().take(m) {
        curr.fill(false);
        match *tok {
            Tok::AnySeq => {
                let mut seen = false;
                for j in 0..=n {
                    if prev[j] {
                        seen = true;
                    }
                    curr[j] = seen;
                }
            }
            Tok::AnyOne => {
                curr[1..=n].copy_from_slice(&prev[..n]);
            }
            Tok::Char(c) => {
                for j in 1..=n {
                    curr[j] = prev[j - 1] && t[j - 1] == c;
                }
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}
