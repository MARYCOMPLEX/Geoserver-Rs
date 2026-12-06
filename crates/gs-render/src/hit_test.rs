//! Style-aware pixel-accurate `GetFeatureInfo` hit tester (`WMS-08`..`WMS-12`, §6.2).
//!
//! Clean-room implementation that:
//! - Respects active scale-filtered `StyleIR` rules and CQL2 filters (invisible features never hit)
//! - Expands hit radii dynamically from effective symbol dimensions (point mark/icon size, line
//!   stroke half-width) or explicit `buffer_px`
//! - Tests exact pixel-space geometry proximity/containment
//! - Supports raster pixel sampling via `CoverageReader::sample_point` + RAT attributes

use crate::context::{active_rules_for_scale, eval_filter_predicate, ViewportTransform};
use crate::FeatureInfoHit;
use geo::Contains;
use geo_types::{Geometry, LineString, Point, Polygon};
use gs_cql2::Expr;
use gs_kernel::{GsError, GsResult};
use gs_store_api::{Feature, PropertyValue, RasterPixelSample};
use gs_style::{StyleIR, Symbolizer};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use tokio_util::sync::CancellationToken;

/// Minimum hit radius in pixels when no explicit buffer or wide symbol is active (5×5 micro-window).
const DEFAULT_MIN_BUFFER_PX: f64 = 2.5;

/// Perform a style-aware pixel hit test on a vector layer (`WMS-09`, `WMS-12`).
#[allow(clippy::too_many_arguments)]
pub fn hit_test_vector_layer(
    layer_name: &str,
    features: &[Feature],
    style: &StyleIR,
    layer_filter: Option<&Expr>,
    env_vars: &HashMap<String, Value>,
    viewport: &ViewportTransform,
    pixel_x: u32,
    pixel_y: u32,
    explicit_buffer_px: Option<u32>,
    max_features: usize,
    cancel_token: &CancellationToken,
) -> GsResult<Vec<FeatureInfoHit>> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    if max_features == 0 {
        return Ok(Vec::new());
    }

    let scale_denom = viewport.scale_denominator();
    let dpi_scale = viewport.dpi_scale();
    let px = f64::from(pixel_x) + 0.5;
    let py = f64::from(pixel_y) + 0.5;
    let base_buf = explicit_buffer_px.map_or(DEFAULT_MIN_BUFFER_PX, f64::from);

    let mut hits = Vec::new();

    // Test in reverse draw order so top-most rendered feature is returned first
    for (step, feat) in features.iter().enumerate().rev() {
        if step % 128 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        if let Some(lf) = layer_filter {
            if !eval_filter_predicate(lf, feat, env_vars) {
                continue;
            }
        }
        let Some(geom) = &feat.geometry else {
            continue;
        };

        // Determine whether any active style rule renders this feature and what symbol hit radii apply
        let Some((point_rad_px, line_rad_px)) =
            effective_feature_hit_radii(feat, style, scale_denom, dpi_scale, env_vars, base_buf)
        else {
            continue;
        };

        if geometry_hits_pixel(geom, viewport, px, py, point_rad_px, line_rad_px) {
            hits.push(FeatureInfoHit {
                layer_name: layer_name.to_owned(),
                feature_id: Some(feat.id.clone()),
                properties: feat.properties.clone(),
            });
            if hits.len() >= max_features {
                break;
            }
        }
    }

    Ok(hits)
}

/// Convert a [`RasterPixelSample`] returned by `CoverageReader::sample_point` into a [`FeatureInfoHit`]
/// including band values and optional RAT attributes (`WMS-10`).
#[must_use]
pub fn raster_sample_to_hit(layer_name: &str, sample: RasterPixelSample) -> FeatureInfoHit {
    let mut props = BTreeMap::new();
    for (idx, val) in sample.values.into_iter().enumerate() {
        let key = sample
            .band_names
            .get(idx)
            .cloned()
            .unwrap_or_else(|| format!("band_{idx}"));
        let pv = match val {
            Some(v) if v.is_finite() => PropertyValue::Float(v),
            _ => PropertyValue::Null,
        };
        props.insert(key, pv);
    }
    if let Some(rat) = sample.rat_attributes {
        for (k, v) in rat {
            props.insert(k, v);
        }
    }
    FeatureInfoHit {
        layer_name: layer_name.to_owned(),
        feature_id: None,
        properties: props,
    }
}

/// Compute effective `(point_radius_px, line_half_width_px)` for a feature under `style` at
/// `scale_denominator`. Returns `None` if no scale-active rule matches the feature.
fn effective_feature_hit_radii(
    feat: &Feature,
    style: &StyleIR,
    scale_denom: f64,
    dpi_scale: f64,
    env_vars: &HashMap<String, Value>,
    base_buf: f64,
) -> Option<(f64, f64)> {
    let mut matched_any = false;
    let mut max_point_r = base_buf;
    let mut max_line_r = base_buf;

    for fts in &style.feature_type_styles {
        let active = active_rules_for_scale(fts, scale_denom);
        let mut fts_matched_regular = false;

        for rule in active.iter().filter(|r| !r.else_filter) {
            let ok = rule
                .filter
                .as_ref()
                .is_none_or(|f| eval_filter_predicate(f, feat, env_vars));
            if ok {
                fts_matched_regular = true;
                matched_any = true;
                accumulate_symbol_radii(
                    &rule.symbolizers,
                    dpi_scale,
                    &mut max_point_r,
                    &mut max_line_r,
                );
            }
        }
        if !fts_matched_regular {
            for rule in active.iter().filter(|r| r.else_filter) {
                matched_any = true;
                accumulate_symbol_radii(
                    &rule.symbolizers,
                    dpi_scale,
                    &mut max_point_r,
                    &mut max_line_r,
                );
            }
        }
    }

    if matched_any {
        Some((max_point_r, max_line_r))
    } else {
        None
    }
}

fn accumulate_symbol_radii(
    syms: &[Symbolizer],
    dpi_scale: f64,
    max_point_r: &mut f64,
    max_line_r: &mut f64,
) {
    for sym in syms {
        match sym {
            Symbolizer::Point {
                size, stroke_width, ..
            } => {
                let r = (f64::from(*size) * 0.5 + f64::from(*stroke_width)) * dpi_scale;
                *max_point_r = max_point_r.max(r);
            }
            Symbolizer::Line {
                stroke_width,
                offset,
                ..
            } => {
                let r = (f64::from(*stroke_width) * 0.5 + f64::from(offset.abs())) * dpi_scale;
                *max_line_r = max_line_r.max(r);
            }
            Symbolizer::Polygon { stroke_width, .. } => {
                let r = f64::from(*stroke_width) * 0.5 * dpi_scale;
                *max_line_r = max_line_r.max(r);
            }
            Symbolizer::Text { .. } | Symbolizer::Raster { .. } => {}
        }
    }
}

/// Test whether a geometry intersects canvas pixel `(px, py)` within symbol-aware radii.
#[must_use]
pub fn geometry_hits_pixel(
    geom: &Geometry<f64>,
    vp: &ViewportTransform,
    px: f64,
    py: f64,
    point_radius_px: f64,
    line_radius_px: f64,
) -> bool {
    match geom {
        Geometry::Point(p) => {
            let (gx, gy) = vp.world_to_pixel(p.x(), p.y());
            (f64::from(gx) - px).hypot(f64::from(gy) - py) <= point_radius_px
        }
        Geometry::MultiPoint(mp) => mp.0.iter().any(|p| {
            let (gx, gy) = vp.world_to_pixel(p.x(), p.y());
            (f64::from(gx) - px).hypot(f64::from(gy) - py) <= point_radius_px
        }),
        Geometry::Line(l) => {
            let a = vp.world_to_pixel(l.start.x, l.start.y);
            let b = vp.world_to_pixel(l.end.x, l.end.y);
            point_to_segment_dist(
                px,
                py,
                f64::from(a.0),
                f64::from(a.1),
                f64::from(b.0),
                f64::from(b.1),
            ) <= line_radius_px
        }
        Geometry::LineString(ls) => linestring_hits_pixel(ls, vp, px, py, line_radius_px),
        Geometry::MultiLineString(mls) => mls
            .0
            .iter()
            .any(|ls| linestring_hits_pixel(ls, vp, px, py, line_radius_px)),
        Geometry::Polygon(poly) => polygon_hits_pixel(poly, vp, px, py, line_radius_px),
        Geometry::MultiPolygon(mp) => {
            mp.0.iter()
                .any(|p| polygon_hits_pixel(p, vp, px, py, line_radius_px))
        }
        Geometry::Rect(r) => polygon_hits_pixel(&r.to_polygon(), vp, px, py, line_radius_px),
        Geometry::Triangle(t) => polygon_hits_pixel(&t.to_polygon(), vp, px, py, line_radius_px),
        Geometry::GeometryCollection(gc) => {
            gc.0.iter()
                .any(|g| geometry_hits_pixel(g, vp, px, py, point_radius_px, line_radius_px))
        }
    }
}

fn linestring_hits_pixel(
    ls: &LineString<f64>,
    vp: &ViewportTransform,
    px: f64,
    py: f64,
    radius_px: f64,
) -> bool {
    for seg in ls.0.windows(2) {
        let a = vp.world_to_pixel(seg[0].x, seg[0].y);
        let b = vp.world_to_pixel(seg[1].x, seg[1].y);
        if point_to_segment_dist(
            px,
            py,
            f64::from(a.0),
            f64::from(a.1),
            f64::from(b.0),
            f64::from(b.1),
        ) <= radius_px
        {
            return true;
        }
    }
    false
}

fn polygon_hits_pixel(
    poly: &Polygon<f64>,
    vp: &ViewportTransform,
    px: f64,
    py: f64,
    stroke_radius_px: f64,
) -> bool {
    let (wx, wy) = vp.pixel_to_world(px, py);
    if poly.contains(&Point::new(wx, wy)) {
        return true;
    }
    // Also check polygon stroke boundary within stroke_radius_px
    if linestring_hits_pixel(poly.exterior(), vp, px, py, stroke_radius_px) {
        return true;
    }
    poly.interiors()
        .iter()
        .any(|ring| linestring_hits_pixel(ring, vp, px, py, stroke_radius_px))
}

fn point_to_segment_dist(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
    let proj_x = ax + t * dx;
    let proj_y = ay + t * dy;
    (px - proj_x).hypot(py - proj_y)
}
