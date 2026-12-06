//! Rendering transformations declared in `StyleIR` (`RTX-01`..`RTX-08`).
//!
//! Clean-room implementations of cartographic rendering transforms with parameter validation,
//! cooperative cancellation checkpoints (`B7`), and hard memory/cell resource caps (`RTX-08`):
//! - Heatmap (2D Gaussian Kernel Density Estimation -> `RasterTileBuffer`)
//! - Point Clustering (grid/radius spatial aggregation -> `Vec<Feature>`)
//! - Raster Contours (Marching Squares isolines -> `Vec<Feature>`)
//! - Raster-to-Polygons (classified grid polygonization -> `Vec<Feature>`)
//! - Wind Barbs / Arrows (`u/v` vector field arrows -> `Vec<Feature>`)
//! - Grid Thinning (spatial cell decimation -> `Vec<Feature>`)

use crate::context::RenderLimits;
use geo::Centroid;
use geo_types::{Coord, Geometry, LineString, Point, Polygon};
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_store_api::{Feature, PropertyValue, RasterSampleData, RasterTileBuffer};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use tokio_util::sync::CancellationToken;

/// Declarative rendering transformation specification parsed from `FeatureTypeStyleIr::render_transform` (`RTX-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RenderTransformSpec {
    /// Gaussian Kernel Density Estimation heatmap (`RTX-02`).
    Heatmap {
        radius_px: f64,
        #[serde(default)]
        weight_attr: Option<String>,
        #[serde(default = "default_cell_size")]
        cell_size_px: u32,
        #[serde(default = "default_true")]
        normalize: bool,
    },
    /// Spatial point clustering (`RTX-03`).
    PointCluster {
        cell_size_px: f64,
        #[serde(default)]
        weight_attr: Option<String>,
    },
    /// Marching Squares raster isoline extraction (`RTX-04`).
    RasterContours {
        #[serde(default)]
        band: usize,
        #[serde(default)]
        levels: Vec<f64>,
        #[serde(default)]
        interval: Option<f64>,
    },
    /// Raster classification to polygon features (`RTX-05`).
    RasterToPolygons {
        #[serde(default)]
        band: usize,
        #[serde(default)]
        class_breaks: Vec<f64>,
    },
    /// Wind barb / vector-field arrow generator from `(u, v)` components (`RTX-06`).
    WindBarbs {
        #[serde(default = "default_u_attr")]
        u_attr: String,
        #[serde(default = "default_v_attr")]
        v_attr: String,
        #[serde(default = "default_stride")]
        grid_stride_px: u32,
        #[serde(default = "default_arrow_scale")]
        scale_factor: f64,
    },
    /// Spatial grid thinning retaining up to `max_per_cell` features per cell (`RTX-07`).
    GridThinning {
        cell_size_px: f64,
        #[serde(default = "default_one")]
        max_per_cell: usize,
        #[serde(default)]
        priority_attr: Option<String>,
    },
}

const fn default_cell_size() -> u32 {
    2
}
const fn default_true() -> bool {
    true
}
const fn default_stride() -> u32 {
    24
}
const fn default_arrow_scale() -> f64 {
    1.0
}
const fn default_one() -> usize {
    1
}
fn default_u_attr() -> String {
    "u".to_owned()
}
fn default_v_attr() -> String {
    "v".to_owned()
}

impl RenderTransformSpec {
    /// Parse a transform definition from JSON (`FeatureTypeStyleIr.render_transform`).
    pub fn from_json(value: &Value) -> GsResult<Self> {
        serde_json::from_value(value.clone()).map_err(|e| {
            GsError::invalid_param(
                "render_transform",
                format!("invalid rendering transform specification: {e}"),
            )
        })
    }

    /// Validate parameters against [`RenderLimits`] (`RTX-08`).
    pub fn validate(&self) -> GsResult<()> {
        match self {
            Self::Heatmap {
                radius_px,
                cell_size_px,
                ..
            } => {
                if !radius_px.is_finite() || *radius_px <= 0.0 || *radius_px > 512.0 {
                    return Err(GsError::invalid_param(
                        "radius_px",
                        "heatmap radius_px must be in (0, 512]",
                    ));
                }
                if *cell_size_px == 0 || *cell_size_px > 64 {
                    return Err(GsError::invalid_param(
                        "cell_size_px",
                        "heatmap cell_size_px must be in 1..=64",
                    ));
                }
            }
            Self::PointCluster { cell_size_px, .. } => {
                if !cell_size_px.is_finite() || *cell_size_px <= 0.0 {
                    return Err(GsError::invalid_param(
                        "cell_size_px",
                        "point cluster cell_size_px must be positive",
                    ));
                }
            }
            Self::RasterContours {
                levels, interval, ..
            } => {
                if levels.is_empty() && interval.is_none_or(|i| !i.is_finite() || i <= 0.0) {
                    return Err(GsError::invalid_param(
                        "contours",
                        "raster contours require either non-empty levels or positive interval",
                    ));
                }
            }
            Self::RasterToPolygons { .. } => {}
            Self::WindBarbs {
                grid_stride_px,
                scale_factor,
                ..
            } => {
                if *grid_stride_px == 0 {
                    return Err(GsError::invalid_param(
                        "grid_stride_px",
                        "wind barb grid_stride_px must be >= 1",
                    ));
                }
                if !scale_factor.is_finite() || *scale_factor <= 0.0 {
                    return Err(GsError::invalid_param(
                        "scale_factor",
                        "wind barb scale_factor must be positive",
                    ));
                }
            }
            Self::GridThinning {
                cell_size_px,
                max_per_cell,
                ..
            } => {
                if !cell_size_px.is_finite() || *cell_size_px <= 0.0 {
                    return Err(GsError::invalid_param(
                        "cell_size_px",
                        "grid thinning cell_size_px must be positive",
                    ));
                }
                if *max_per_cell == 0 {
                    return Err(GsError::invalid_param(
                        "max_per_cell",
                        "grid thinning max_per_cell must be >= 1",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Output produced by executing a rendering transformation.
#[derive(Debug, Clone)]
pub enum TransformOutput {
    Features(Vec<Feature>),
    Raster(RasterTileBuffer),
}

/// Compute a 2D Gaussian Kernel Density Estimation (KDE) heatmap raster from vector features (`RTX-02`).
#[allow(clippy::too_many_arguments)]
pub fn heatmap_kde(
    features: &[Feature],
    bbox: BBox2D,
    crs: CrsRef,
    out_width: u32,
    out_height: u32,
    radius_px: f64,
    weight_attr: Option<&str>,
    cell_size_px: u32,
    normalize: bool,
    limits: &RenderLimits,
    cancel_token: &CancellationToken,
) -> GsResult<RasterTileBuffer> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    if features.len() > limits.max_transform_points {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: limits.max_transform_points as u64,
        });
    }
    let cs = cell_size_px.max(1);
    let gw = out_width.div_ceil(cs).max(1);
    let gh = out_height.div_ceil(cs).max(1);
    let cells = (gw as usize).saturating_mul(gh as usize);
    if cells > limits.max_transform_cells {
        return Err(GsError::MemoryBudgetExceeded {
            requested_bytes: cells * 4,
            available_bytes: limits.max_transform_cells * 4,
        });
    }

    let mut grid = vec![0.0_f32; cells];
    let bw = bbox.width().max(1e-12);
    let bh = bbox.height().max(1e-12);
    let r_cells = (radius_px / f64::from(cs)).max(1.0);
    let sigma = (r_cells / 2.5).max(0.5);
    let inv_2sigma2 = 1.0 / (2.0 * sigma * sigma);
    let k_rad = r_cells.ceil() as i32;

    for (i, feat) in features.iter().enumerate() {
        if i % 256 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let Some(coord) = feature_representative_coord(feat) else {
            continue;
        };
        let weight = weight_attr
            .and_then(|attr| feat.get(attr).and_then(PropertyValue::as_f64))
            .unwrap_or(1.0)
            .max(0.0);
        if weight <= 0.0 || !weight.is_finite() {
            continue;
        }

        let gx = ((coord.x - bbox.min_x) / bw) * f64::from(gw);
        let gy = ((bbox.max_y - coord.y) / bh) * f64::from(gh);
        let cx = gx.floor() as i32;
        let cy = gy.floor() as i32;

        let y0 = (cy - k_rad).max(0);
        let y1 = (cy + k_rad).min(gh as i32 - 1);
        let x0 = (cx - k_rad).max(0);
        let x1 = (cx + k_rad).min(gw as i32 - 1);

        for y in y0..=y1 {
            let dy = (f64::from(y) + 0.5) - gy;
            let dy2 = dy * dy;
            let row_off = (y as usize) * (gw as usize);
            for x in x0..=x1 {
                let dx = (f64::from(x) + 0.5) - gx;
                let d2 = dx * dx + dy2;
                if d2 <= r_cells * r_cells {
                    let kernel = (-d2 * inv_2sigma2).exp();
                    grid[row_off + (x as usize)] += (weight * kernel) as f32;
                }
            }
        }
    }

    if normalize {
        let max_v = grid.iter().copied().fold(0.0_f32, f32::max);
        if max_v > 1e-12 {
            for v in &mut grid {
                *v /= max_v;
            }
        }
    }

    // Mark zero-density pixels as transparent in alpha_mask so empty areas don't hide basemap
    let alpha_mask: Vec<u8> = grid
        .iter()
        .map(|&v| if v > 1e-4 { 255 } else { 0 })
        .collect();

    Ok(RasterTileBuffer {
        width: gw,
        height: gh,
        band_count: 1,
        bounds: bbox,
        crs,
        nodata: vec![Some(0.0)],
        data: RasterSampleData::F32(grid),
        alpha_mask: Some(alpha_mask),
    })
}

/// Grid-based spatial point clustering producing weighted cluster centroid features (`RTX-03`).
#[allow(clippy::too_many_arguments)]
pub fn cluster_points(
    features: &[Feature],
    bbox: BBox2D,
    out_width: u32,
    out_height: u32,
    cell_size_px: f64,
    weight_attr: Option<&str>,
    limits: &RenderLimits,
    cancel_token: &CancellationToken,
) -> GsResult<Vec<Feature>> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    if features.len() > limits.max_transform_points {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: limits.max_transform_points as u64,
        });
    }
    let bw = bbox.width().max(1e-12);
    let bh = bbox.height().max(1e-12);
    let px_w = f64::from(out_width.max(1));
    let px_h = f64::from(out_height.max(1));
    let cell = cell_size_px.max(1.0);

    #[derive(Default)]
    struct Bucket {
        sum_x: f64,
        sum_y: f64,
        sum_w: f64,
        count: i64,
        sample_id: String,
    }

    let mut buckets: HashMap<(i64, i64), Bucket> = HashMap::new();
    for (idx, feat) in features.iter().enumerate() {
        if idx % 512 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let Some(c) = feature_representative_coord(feat) else {
            continue;
        };
        let px = ((c.x - bbox.min_x) / bw) * px_w;
        let py = ((bbox.max_y - c.y) / bh) * px_h;
        let key = ((px / cell).floor() as i64, (py / cell).floor() as i64);
        let w = weight_attr
            .and_then(|a| feat.get(a).and_then(PropertyValue::as_f64))
            .unwrap_or(1.0)
            .max(1e-6);
        let entry = buckets.entry(key).or_default();
        if entry.count == 0 {
            entry.sample_id = feat.id.clone();
        }
        entry.sum_x += c.x * w;
        entry.sum_y += c.y * w;
        entry.sum_w += w;
        entry.count += 1;
    }

    let mut keys: Vec<(i64, i64)> = buckets.keys().copied().collect();
    keys.sort_unstable();

    let mut out = Vec::with_capacity(keys.len());
    for (cluster_idx, k) in keys.into_iter().enumerate() {
        let b = &buckets[&k];
        let cx = b.sum_x / b.sum_w;
        let cy = b.sum_y / b.sum_w;
        let f = Feature::new(
            format!("cluster_{cluster_idx}"),
            Some(Geometry::Point(Point::new(cx, cy))),
        )
        .with_property("count", b.count)
        .with_property("weight_sum", b.sum_w)
        .with_property("sample_id", b.sample_id.clone());
        out.push(f);
    }
    Ok(out)
}

/// Extract isoline contour [`Feature`]s from a raster band using Marching Squares (`RTX-04`).
pub fn raster_contours(
    raster: &RasterTileBuffer,
    band: usize,
    explicit_levels: &[f64],
    interval: Option<f64>,
    limits: &RenderLimits,
    cancel_token: &CancellationToken,
) -> GsResult<Vec<Feature>> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    if raster.width < 2 || raster.height < 2 || band >= raster.band_count {
        return Ok(Vec::new());
    }
    let cells = (raster.width as usize).saturating_mul(raster.height as usize);
    if cells > limits.max_transform_cells {
        return Err(GsError::MemoryBudgetExceeded {
            requested_bytes: cells * 8,
            available_bytes: limits.max_transform_cells * 8,
        });
    }

    let levels = if !explicit_levels.is_empty() {
        explicit_levels.to_vec()
    } else if let Some(step) = interval {
        if !step.is_finite() || step <= 0.0 {
            return Err(GsError::invalid_param(
                "interval",
                "contour interval must be positive",
            ));
        }
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for y in 0..raster.height {
            for x in 0..raster.width {
                if let Some(v) = raster.sample_as_f64(band, x, y) {
                    if v.is_finite() {
                        min_v = min_v.min(v);
                        max_v = max_v.max(v);
                    }
                }
            }
        }
        if !min_v.is_finite() || !max_v.is_finite() || max_v <= min_v {
            return Ok(Vec::new());
        }
        let first = (min_v / step).ceil() * step;
        let mut lvls = Vec::new();
        let mut cur = first;
        while cur <= max_v && lvls.len() < 256 {
            lvls.push(cur);
            cur += step;
        }
        lvls
    } else {
        return Ok(Vec::new());
    };

    let cell_w = raster.bounds.width() / f64::from(raster.width);
    let cell_h = raster.bounds.height() / f64::from(raster.height);
    let pixel_world = |px: f64, py: f64| -> Coord<f64> {
        Coord {
            x: raster.bounds.min_x + (px + 0.5) * cell_w,
            y: raster.bounds.max_y - (py + 0.5) * cell_h,
        }
    };

    let mut features = Vec::new();
    let mut fid_seq = 0usize;

    for &level in &levels {
        if cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let mut segments: Vec<(Coord<f64>, Coord<f64>)> = Vec::new();

        for y in 0..(raster.height - 1) {
            if y % 32 == 0 && cancel_token.is_cancelled() {
                return Err(GsError::Cancelled);
            }
            for x in 0..(raster.width - 1) {
                let (Some(v0), Some(v1), Some(v2), Some(v3)) = (
                    raster.sample_as_f64(band, x, y),         // top-left
                    raster.sample_as_f64(band, x + 1, y),     // top-right
                    raster.sample_as_f64(band, x + 1, y + 1), // bottom-right
                    raster.sample_as_f64(band, x, y + 1),     // bottom-left
                ) else {
                    continue;
                };

                let mut case_idx = 0u8;
                if v0 >= level {
                    case_idx |= 8;
                }
                if v1 >= level {
                    case_idx |= 4;
                }
                if v2 >= level {
                    case_idx |= 2;
                }
                if v3 >= level {
                    case_idx |= 1;
                }
                if case_idx == 0 || case_idx == 15 {
                    continue;
                }

                let xf = f64::from(x);
                let yf = f64::from(y);
                let top = pixel_world(xf + interp_t(v0, v1, level), yf);
                let right = pixel_world(xf + 1.0, yf + interp_t(v1, v2, level));
                let bottom = pixel_world(xf + interp_t(v3, v2, level), yf + 1.0);
                let left = pixel_world(xf, yf + interp_t(v0, v3, level));

                // Standard Marching Squares lookup table (16 cases)
                match case_idx {
                    1 | 14 => segments.push((left, bottom)),
                    2 | 13 => segments.push((bottom, right)),
                    3 | 12 => segments.push((left, right)),
                    4 | 11 => segments.push((top, right)),
                    5 => {
                        let center = 0.25 * (v0 + v1 + v2 + v3);
                        if center >= level {
                            segments.push((left, top));
                            segments.push((bottom, right));
                        } else {
                            segments.push((left, bottom));
                            segments.push((top, right));
                        }
                    }
                    6 | 9 => segments.push((top, bottom)),
                    7 | 8 => segments.push((left, top)),
                    10 => {
                        let center = 0.25 * (v0 + v1 + v2 + v3);
                        if center >= level {
                            segments.push((left, bottom));
                            segments.push((top, right));
                        } else {
                            segments.push((left, top));
                            segments.push((bottom, right));
                        }
                    }
                    _ => {}
                }
            }
        }

        // Stitch adjacent segments into polylines
        let polylines = stitch_segments(&segments);
        for line in polylines {
            if line.len() >= 2 {
                features.push(
                    Feature::new(
                        format!("contour_{fid_seq}"),
                        Some(Geometry::LineString(LineString(line))),
                    )
                    .with_property("value", level),
                );
                fid_seq += 1;
            }
        }
    }

    Ok(features)
}

/// Polygonize classified raster cells into contiguous row-merged polygons (`RTX-05`).
pub fn raster_to_polygons(
    raster: &RasterTileBuffer,
    band: usize,
    class_breaks: &[f64],
    limits: &RenderLimits,
    cancel_token: &CancellationToken,
) -> GsResult<Vec<Feature>> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let cells = (raster.width as usize).saturating_mul(raster.height as usize);
    if cells > limits.max_transform_cells {
        return Err(GsError::MemoryBudgetExceeded {
            requested_bytes: cells * 8,
            available_bytes: limits.max_transform_cells * 8,
        });
    }
    let cell_w = raster.bounds.width() / f64::from(raster.width.max(1));
    let cell_h = raster.bounds.height() / f64::from(raster.height.max(1));

    let classify = |v: f64| -> i64 {
        if class_breaks.is_empty() {
            v.round() as i64
        } else {
            class_breaks
                .iter()
                .position(|&brk| v < brk)
                .unwrap_or(class_breaks.len()) as i64
        }
    };

    let mut out = Vec::new();
    let mut seq = 0usize;
    for y in 0..raster.height {
        if y % 32 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let mut x = 0u32;
        while x < raster.width {
            let Some(v) = raster.sample_as_f64(band, x, y) else {
                x += 1;
                continue;
            };
            let cls = classify(v);
            let start_x = x;
            x += 1;
            while x < raster.width {
                if let Some(nv) = raster.sample_as_f64(band, x, y) {
                    if classify(nv) == cls {
                        x += 1;
                        continue;
                    }
                }
                break;
            }
            let min_x = raster.bounds.min_x + f64::from(start_x) * cell_w;
            let max_x = raster.bounds.min_x + f64::from(x) * cell_w;
            let max_y = raster.bounds.max_y - f64::from(y) * cell_h;
            let min_y = max_y - cell_h;
            let ring = LineString::from(vec![
                (min_x, min_y),
                (max_x, min_y),
                (max_x, max_y),
                (min_x, max_y),
                (min_x, min_y),
            ]);
            out.push(
                Feature::new(
                    format!("rpoly_{seq}"),
                    Some(Geometry::Polygon(Polygon::new(ring, Vec::new()))),
                )
                .with_property("class", cls),
            );
            seq += 1;
            if out.len() >= limits.max_features_per_layer {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// Generate oriented wind arrow / barb geometries from point `(u, v)` features (`RTX-06`).
pub fn wind_barbs_from_points(
    features: &[Feature],
    u_attr: &str,
    v_attr: &str,
    scale_factor: f64,
    cancel_token: &CancellationToken,
) -> GsResult<Vec<Feature>> {
    let mut out = Vec::with_capacity(features.len());
    for (idx, feat) in features.iter().enumerate() {
        if idx % 256 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let Some(origin) = feature_representative_coord(feat) else {
            continue;
        };
        let (Some(u), Some(v)) = (
            feat.get(u_attr).and_then(PropertyValue::as_f64),
            feat.get(v_attr).and_then(PropertyValue::as_f64),
        ) else {
            continue;
        };
        let speed = u.hypot(v);
        if speed <= 1e-9 || !speed.is_finite() {
            continue;
        }
        let dir_rad = v.atan2(u);
        let dir_deg = (90.0 - dir_rad.to_degrees()).rem_euclid(360.0);
        let len = speed * scale_factor;
        let tip = Coord {
            x: origin.x + dir_rad.cos() * len,
            y: origin.y + dir_rad.sin() * len,
        };
        // Arrow shaft + arrowhead wings
        let head_len = len * 0.25;
        let wing_l = Coord {
            x: tip.x - (dir_rad + 0.5).cos() * head_len,
            y: tip.y - (dir_rad + 0.5).sin() * head_len,
        };
        let wing_r = Coord {
            x: tip.x - (dir_rad - 0.5).cos() * head_len,
            y: tip.y - (dir_rad - 0.5).sin() * head_len,
        };
        let arrow = LineString(vec![origin, tip, wing_l, tip, wing_r]);
        let knots = speed * 1.943_844_5;
        out.push(
            Feature::new(format!("wind_{idx}"), Some(Geometry::LineString(arrow)))
                .with_property("u", u)
                .with_property("v", v)
                .with_property("speed", speed)
                .with_property("knots", knots)
                .with_property("direction_deg", dir_deg),
        );
    }
    Ok(out)
}

/// Generate wind arrow features sampled on a regular stride from a 2-band `(u, v)` raster (`RTX-06`).
pub fn wind_barbs_from_raster(
    raster: &RasterTileBuffer,
    u_band: usize,
    v_band: usize,
    stride_px: u32,
    scale_factor: f64,
    cancel_token: &CancellationToken,
) -> GsResult<Vec<Feature>> {
    if raster.band_count <= u_band.max(v_band) {
        return Err(GsError::invalid_param(
            "bands",
            "wind barb raster transform requires both u and v bands",
        ));
    }
    let step = stride_px.max(1);
    let cell_w = raster.bounds.width() / f64::from(raster.width.max(1));
    let cell_h = raster.bounds.height() / f64::from(raster.height.max(1));
    let mut pts = Vec::new();
    let mut idx = 0usize;
    let mut y = step / 2;
    while y < raster.height {
        if cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let mut x = step / 2;
        while x < raster.width {
            if let (Some(u), Some(v)) = (
                raster.sample_as_f64(u_band, x, y),
                raster.sample_as_f64(v_band, x, y),
            ) {
                let wx = raster.bounds.min_x + (f64::from(x) + 0.5) * cell_w;
                let wy = raster.bounds.max_y - (f64::from(y) + 0.5) * cell_h;
                pts.push(
                    Feature::new(
                        format!("w_{idx}"),
                        Some(Geometry::Point(Point::new(wx, wy))),
                    )
                    .with_property("u", u)
                    .with_property("v", v),
                );
                idx += 1;
            }
            x += step;
        }
        y += step;
    }
    wind_barbs_from_points(&pts, "u", "v", scale_factor, cancel_token)
}

/// Grid-based spatial feature thinning retaining at most `max_per_cell` highest-priority features per cell (`RTX-07`).
#[allow(clippy::too_many_arguments)]
pub fn grid_thinning(
    features: &[Feature],
    bbox: BBox2D,
    out_width: u32,
    out_height: u32,
    cell_size_px: f64,
    max_per_cell: usize,
    priority_attr: Option<&str>,
    cancel_token: &CancellationToken,
) -> GsResult<Vec<Feature>> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let bw = bbox.width().max(1e-12);
    let bh = bbox.height().max(1e-12);
    let px_w = f64::from(out_width.max(1));
    let px_h = f64::from(out_height.max(1));
    let cell = cell_size_px.max(1.0);
    let cap = max_per_cell.max(1);

    let mut cells: BTreeMap<(i64, i64), Vec<(f64, usize)>> = BTreeMap::new();
    for (idx, feat) in features.iter().enumerate() {
        if idx % 512 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let Some(c) = feature_representative_coord(feat) else {
            continue;
        };
        let px = ((c.x - bbox.min_x) / bw) * px_w;
        let py = ((bbox.max_y - c.y) / bh) * px_h;
        let key = ((px / cell).floor() as i64, (py / cell).floor() as i64);
        let prio = priority_attr
            .and_then(|a| feat.get(a).and_then(PropertyValue::as_f64))
            .unwrap_or(0.0);
        cells.entry(key).or_default().push((prio, idx));
    }

    let mut out = Vec::new();
    for (_, mut list) in cells {
        list.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        for (_, idx) in list.into_iter().take(cap) {
            out.push(features[idx].clone());
        }
    }
    Ok(out)
}

fn feature_representative_coord(feat: &Feature) -> Option<Coord<f64>> {
    match feat.geometry.as_ref()? {
        Geometry::Point(p) => Some(p.0),
        Geometry::MultiPoint(mp) => mp.0.first().map(|p| p.0),
        other => other.centroid().map(|p| p.0),
    }
}

fn interp_t(v0: f64, v1: f64, level: f64) -> f64 {
    let denom = v1 - v0;
    if denom.abs() < 1e-12 {
        0.5
    } else {
        ((level - v0) / denom).clamp(0.0, 1.0)
    }
}

fn quantize_coord(c: Coord<f64>) -> (i64, i64) {
    ((c.x * 1e6).round() as i64, (c.y * 1e6).round() as i64)
}

/// Stitch unordered marching-squares line segments into connected polylines.
fn stitch_segments(segments: &[(Coord<f64>, Coord<f64>)]) -> Vec<Vec<Coord<f64>>> {
    if segments.is_empty() {
        return Vec::new();
    }
    let mut adj: HashMap<(i64, i64), Vec<(usize, bool)>> = HashMap::new();
    for (idx, &(a, b)) in segments.iter().enumerate() {
        adj.entry(quantize_coord(a)).or_default().push((idx, true));
        adj.entry(quantize_coord(b)).or_default().push((idx, false));
    }

    let mut used = vec![false; segments.len()];
    let mut polylines = Vec::new();

    for start_idx in 0..segments.len() {
        if used[start_idx] {
            continue;
        }
        used[start_idx] = true;
        let (a, b) = segments[start_idx];
        let mut chain = vec![a, b];

        // Extend forward from tail
        while let Some(&tail) = chain.last() {
            let tail_key = quantize_coord(tail);
            let next = adj
                .get(&tail_key)
                .and_then(|list| list.iter().find(|&&(i, _)| !used[i]).copied());
            let Some((next_idx, starts_at_a)) = next else {
                break;
            };
            used[next_idx] = true;
            let (na, nb) = segments[next_idx];
            chain.push(if starts_at_a { nb } else { na });
        }

        // Extend backward from head
        let mut prefix = Vec::new();
        loop {
            let head = prefix.last().copied().unwrap_or(chain[0]);
            let head_key = quantize_coord(head);
            let prev = adj
                .get(&head_key)
                .and_then(|list| list.iter().find(|&&(i, _)| !used[i]).copied());
            let Some((prev_idx, starts_at_a)) = prev else {
                break;
            };
            used[prev_idx] = true;
            let (pa, pb) = segments[prev_idx];
            prefix.push(if starts_at_a { pb } else { pa });
        }

        if !prefix.is_empty() {
            prefix.reverse();
            prefix.extend(chain);
            polylines.push(prefix);
        } else {
            polylines.push(chain);
        }
    }

    polylines
}
