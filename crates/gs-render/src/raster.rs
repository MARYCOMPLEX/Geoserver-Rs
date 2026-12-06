//! High-throughput direct raster rendering pipeline (`DirectRasterPipeline`)
//! (`RRND-01`..`RRND-12`, `B7`).
//!
//! Clean-room CPU raster renderer featuring:
//! - Automatic pyramid overview selection (`RasterReadPlan::select_overview`)
//! - Nearest-neighbor, bilinear, and Catmull-Rom bicubic inverse-projection resampling
//! - Horizontal strip parallelism via `rayon` with explicit [`CancellationToken`] checks per strip
//! - Band selection & RGB/RGBA compositing + palette lookup
//! - Contrast stretch (MinMax, Percentile, StdDev, Gamma, Histogram Equalization)
//! - ColorMap rendering (`ramp`, `intervals`, `values`)
//! - Horn 3×3 gradient hillshade relief
//! - NoData & internal alpha transparency
//! - Raster ACL polygon alpha masking (`RRND-11`)
//! - Multi-granule mosaic compositing (`RRND-12`)

use crate::context::{rgba_to_u8, ViewportTransform};
use geo_types::{Geometry, Polygon};
use gs_crs::CoordTransform;
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_store_api::{
    CoverageMetadata, OverviewPolicy, RasterReadPlan, RasterSampleData, RasterTileBuffer,
    ResamplingMethod,
};
use gs_style::{RgbaColor, StyleIR, Symbolizer};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tiny_skia::{
    Color, FillRule, Mask, Paint, PathBuilder, Pixmap, PremultipliedColorU8, Transform,
};
use tokio_util::sync::CancellationToken;

/// Number of pixel rows per parallel Rayon processing strip (`RRND-04`).
const DEFAULT_STRIP_ROWS: usize = 32;

/// Contrast enhancement stretch mode (`RRND-06`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ContrastStretch {
    #[default]
    None,
    MinMax {
        min: Option<f64>,
        max: Option<f64>,
    },
    Percentile {
        low_pct: f64,
        high_pct: f64,
    },
    StdDev {
        factor: f64,
    },
    Gamma {
        gamma: f64,
    },
    HistogramEqualize,
}

/// ColorMap mapping mode (`RRND-07`, `SLD-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColorMapMode {
    #[default]
    Ramp,
    Intervals,
    Values,
}

impl ColorMapMode {
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "intervals" | "interval" => Self::Intervals,
            "values" | "value" | "exact" => Self::Values,
            _ => Self::Ramp,
        }
    }
}

/// Hillshade relief parameters (`RRND-08`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HillshadeConfig {
    pub azimuth_deg: f64,
    pub altitude_deg: f64,
    pub z_factor: f64,
    /// When combined with a ColorMap, controls shading intensity `[0.0, 1.0]`.
    pub blend_strength: f64,
}

/// Full styling configuration consumed by [`DirectRasterPipeline`].
#[derive(Debug, Clone, PartialEq)]
pub struct RasterRenderConfig {
    pub opacity: f32,
    pub band_indices: Vec<usize>,
    pub resampling: ResamplingMethod,
    pub overview_policy: OverviewPolicy,
    pub contrast: ContrastStretch,
    pub colormap: Vec<(f64, RgbaColor)>,
    pub colormap_mode: ColorMapMode,
    pub hillshade: Option<HillshadeConfig>,
    pub palette: Option<Vec<[u8; 4]>>,
    pub strip_rows: usize,
}

impl Default for RasterRenderConfig {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            band_indices: Vec::new(),
            resampling: ResamplingMethod::Bilinear,
            overview_policy: OverviewPolicy::Auto,
            contrast: ContrastStretch::None,
            colormap: Vec::new(),
            colormap_mode: ColorMapMode::Ramp,
            hillshade: None,
            palette: None,
            strip_rows: DEFAULT_STRIP_ROWS,
        }
    }
}

impl RasterRenderConfig {
    /// Extract raster styling parameters from a [`StyleIR`] (`Symbolizer::Raster` + `metadata`).
    #[must_use]
    pub fn from_style(style: &StyleIR) -> Self {
        let mut cfg = Self::default();
        for fts in &style.feature_type_styles {
            for rule in &fts.rules {
                for sym in &rule.symbolizers {
                    if let Symbolizer::Raster {
                        opacity,
                        band_indices,
                        colormap,
                        colormap_mode,
                        hillshade_azimuth,
                        hillshade_altitude,
                    } = sym
                    {
                        cfg.opacity = opacity.clamp(0.0, 1.0);
                        cfg.band_indices = band_indices.clone();
                        cfg.colormap = colormap.clone();
                        cfg.colormap.sort_by(|a, b| {
                            a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)
                        });
                        cfg.colormap_mode = ColorMapMode::parse(colormap_mode);
                        if hillshade_azimuth.is_some() || hillshade_altitude.is_some() {
                            cfg.hillshade = Some(HillshadeConfig {
                                azimuth_deg: hillshade_azimuth.unwrap_or(315.0),
                                altitude_deg: hillshade_altitude.unwrap_or(45.0),
                                z_factor: style
                                    .metadata
                                    .get("hillshade_z_factor")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(1.0),
                                blend_strength: style
                                    .metadata
                                    .get("hillshade_blend")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.5),
                            });
                        }
                        break;
                    }
                }
            }
        }

        if let Some(resamp) = style.metadata.get("resampling").and_then(Value::as_str) {
            cfg.resampling = match resamp.to_ascii_lowercase().as_str() {
                "nearest" => ResamplingMethod::Nearest,
                "bicubic" | "cubic" => ResamplingMethod::Bicubic,
                _ => ResamplingMethod::Bilinear,
            };
        }
        if let Some(stretch) = style.metadata.get("contrast_stretch") {
            if let Ok(parsed) = serde_json::from_value::<ContrastStretch>(stretch.clone()) {
                cfg.contrast = parsed;
            }
        } else if let Some(gamma) = style.metadata.get("gamma").and_then(Value::as_f64) {
            cfg.contrast = ContrastStretch::Gamma { gamma };
        }
        cfg
    }
}

/// High-performance CPU raster rendering pipeline (`RRND-01`..`RRND-12`).
#[derive(Debug, Default, Clone)]
pub struct DirectRasterPipeline;

impl DirectRasterPipeline {
    /// Construct a [`RasterReadPlan`] selecting the optimal overview for `viewport` (`RRND-02`).
    #[must_use]
    pub fn build_read_plan(
        meta: &CoverageMetadata,
        viewport: &ViewportTransform,
        config: &RasterRenderConfig,
        acl_clip_geometry: Option<Geometry<f64>>,
    ) -> (RasterReadPlan, Option<usize>) {
        let plan = RasterReadPlan {
            bbox: viewport.bbox,
            target_crs: Some(viewport.crs.clone()),
            out_width: viewport.width,
            out_height: viewport.height,
            bands: if config.band_indices.is_empty() {
                None
            } else {
                Some(config.band_indices.clone())
            },
            overview_policy: config.overview_policy,
            resampling: config.resampling,
            dimensions: Default::default(),
            acl_clip_geometry,
        };
        let chosen_ov = plan.select_overview(meta);
        (plan, chosen_ov)
    }

    /// Render `src` into a premultiplied [`tiny_skia::Pixmap`] using parallel Rayon strips,
    /// inverse coordinate reprojection (if `inverse_transform` is provided), resampling,
    /// contrast stretching, ColorMap, hillshade, NoData transparency, and optional ACL masking.
    #[allow(clippy::too_many_arguments)]
    pub fn render_to_pixmap(
        src: &RasterTileBuffer,
        viewport: &ViewportTransform,
        config: &RasterRenderConfig,
        inverse_transform: Option<&Arc<dyn CoordTransform>>,
        acl_clip_geometry: Option<&Geometry<f64>>,
        transparent: bool,
        bg_color: [u8; 4],
        cancel_token: &CancellationToken,
    ) -> GsResult<Pixmap> {
        if cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let width = viewport.width;
        let height = viewport.height;
        if width == 0 || height == 0 {
            return Err(GsError::invalid_param(
                "WIDTH/HEIGHT",
                "raster render dimensions must be positive",
            ));
        }
        if src.width == 0 || src.height == 0 || src.band_count == 0 {
            return crate::vector::create_canvas(width, height, transparent, bg_color);
        }

        // Precompute per-band stretch statistics (min/max/CDF) once before strip parallelism.
        let band_indices = resolve_band_indices(src, config);
        let stretch_lut = compute_stretch_params(src, &band_indices, config.contrast);

        // Pre-rasterize optional ACL polygon mask in target pixel space (`RRND-11`)
        let acl_mask: Option<Vec<u8>> = acl_clip_geometry
            .and_then(|g| rasterize_acl_polygon_mask(g, viewport))
            .map(|m| m.data().to_vec());

        // Allocate output RGBA premultiplied pixel buffer
        let total_bytes = (width as usize) * (height as usize) * 4;
        let mut out_rgba = vec![0u8; total_bytes];
        if !transparent {
            let pm_bg = premultiply_rgba8(bg_color[0], bg_color[1], bg_color[2], bg_color[3]);
            for px in out_rgba.chunks_exact_mut(4) {
                px.copy_from_slice(&pm_bg);
            }
        }

        let strip_rows = config.strip_rows.max(1);
        let strip_bytes = strip_rows * (width as usize) * 4;
        let cancelled_flag = AtomicBool::new(false);

        let src_w = f64::from(src.width);
        let src_h = f64::from(src.height);
        let src_bw = src.bounds.width().max(1e-12);
        let src_bh = src.bounds.height().max(1e-12);
        let cell_dx = src_bw / src_w;
        let cell_dy = src_bh / src_h;

        // Parallel horizontal strip processing with cooperative cancellation check per strip (`B7`, `RRND-04`)
        out_rgba
            .par_chunks_mut(strip_bytes)
            .enumerate()
            .for_each(|(strip_idx, strip_buf)| {
                if cancelled_flag.load(Ordering::Relaxed) || cancel_token.is_cancelled() {
                    cancelled_flag.store(true, Ordering::Relaxed);
                    return;
                }

                let y_start = strip_idx * strip_rows;
                let rows_in_strip = strip_buf.len() / ((width as usize) * 4);
                let bg_pm = if transparent {
                    [0, 0, 0, 0]
                } else {
                    premultiply_rgba8(bg_color[0], bg_color[1], bg_color[2], bg_color[3])
                };

                for local_y in 0..rows_in_strip {
                    let py = y_start + local_y;
                    let row_off = local_y * (width as usize) * 4;
                    for px in 0..(width as usize) {
                        let global_idx = py * (width as usize) + px;
                        // Enforce ACL polygon alpha mask (`RRND-11`)
                        if let Some(ref mask) = acl_mask {
                            if mask.get(global_idx).copied().unwrap_or(0) == 0 {
                                strip_buf[row_off + px * 4..row_off + px * 4 + 4]
                                    .copy_from_slice(&bg_pm);
                                continue;
                            }
                        }

                        // Map output pixel center -> world -> source CRS -> continuous source pixel coords
                        let (wx, wy) = viewport.pixel_to_world(px as f64 + 0.5, py as f64 + 0.5);
                        let (sx_world, sy_world) = match inverse_transform {
                            Some(tf) => match tf.transform_coord(geo_types::Coord { x: wx, y: wy })
                            {
                                Ok(c) => (c.x, c.y),
                                Err(_) => continue,
                            },
                            None => (wx, wy),
                        };

                        if sx_world < src.bounds.min_x
                            || sx_world > src.bounds.max_x
                            || sy_world < src.bounds.min_y
                            || sy_world > src.bounds.max_y
                        {
                            continue;
                        }

                        let fx = ((sx_world - src.bounds.min_x) / src_bw) * src_w - 0.5;
                        let fy = ((src.bounds.max_y - sy_world) / src_bh) * src_h - 0.5;

                        let rgba = shade_pixel(
                            src,
                            fx,
                            fy,
                            &band_indices,
                            &stretch_lut,
                            config,
                            cell_dx,
                            cell_dy,
                        );
                        if let Some([r, g, b, a]) = rgba {
                            let eff_a = ((f32::from(a) / 255.0) * config.opacity).clamp(0.0, 1.0);
                            let eff_a8 = (eff_a * 255.0).round() as u8;
                            if eff_a8 == 0 {
                                continue;
                            }
                            let src_pm = premultiply_rgba8(r, g, b, eff_a8);
                            let dst_slice = &mut strip_buf[row_off + px * 4..row_off + px * 4 + 4];
                            let blended = blend_src_over(
                                src_pm,
                                [dst_slice[0], dst_slice[1], dst_slice[2], dst_slice[3]],
                            );
                            dst_slice.copy_from_slice(&blended);
                        }
                    }
                }
            });

        if cancelled_flag.load(Ordering::Relaxed) || cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }

        let mut pixmap = Pixmap::new(width, height).ok_or_else(|| GsError::Render {
            message: format!("failed to allocate {width}x{height} raster pixmap"),
        })?;
        pixmap.data_mut().copy_from_slice(&out_rgba);
        Ok(pixmap)
    }

    /// Composite multiple raster granules into a single [`RasterTileBuffer`] in priority order
    /// (earlier granules take precedence where valid/non-NoData; `RRND-12`).
    pub fn composite_mosaic(
        granules: &[&RasterTileBuffer],
        target_bounds: BBox2D,
        width: u32,
        height: u32,
        resampling: ResamplingMethod,
        cancel_token: &CancellationToken,
    ) -> GsResult<RasterTileBuffer> {
        if cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let first = granules.first().ok_or_else(|| {
            GsError::invalid_param("granules", "mosaic requires at least one raster granule")
        })?;
        let band_count = first.band_count.max(1);
        let pixel_count = (width as usize) * (height as usize);
        let mut out_data = vec![f64::NAN; pixel_count * band_count];
        let mut out_mask = vec![0u8; pixel_count];

        let bw = target_bounds.width().max(1e-12);
        let bh = target_bounds.height().max(1e-12);

        for granule in granules {
            if cancel_token.is_cancelled() {
                return Err(GsError::Cancelled);
            }
            if !granule.bounds.intersects(&target_bounds) {
                continue;
            }
            let gw = f64::from(granule.width);
            let gh = f64::from(granule.height);
            let gbw = granule.bounds.width().max(1e-12);
            let gbh = granule.bounds.height().max(1e-12);

            for y in 0..height {
                if y % 32 == 0 && cancel_token.is_cancelled() {
                    return Err(GsError::Cancelled);
                }
                let wy = target_bounds.max_y - ((f64::from(y) + 0.5) / f64::from(height)) * bh;
                if wy < granule.bounds.min_y || wy > granule.bounds.max_y {
                    continue;
                }
                let fy = ((granule.bounds.max_y - wy) / gbh) * gh - 0.5;
                for x in 0..width {
                    let idx = (y as usize) * (width as usize) + (x as usize);
                    if out_mask[idx] == 255 {
                        continue; // already filled by higher-priority granule
                    }
                    let wx = target_bounds.min_x + ((f64::from(x) + 0.5) / f64::from(width)) * bw;
                    if wx < granule.bounds.min_x || wx > granule.bounds.max_x {
                        continue;
                    }
                    let fx = ((wx - granule.bounds.min_x) / gbw) * gw - 0.5;
                    let mut valid_any = false;
                    for b in 0..band_count.min(granule.band_count) {
                        if let Some(v) = sample_band(granule, b, fx, fy, resampling) {
                            out_data[idx * band_count + b] = v;
                            valid_any = true;
                        }
                    }
                    if valid_any {
                        out_mask[idx] = 255;
                    }
                }
            }
        }

        Ok(RasterTileBuffer {
            width,
            height,
            band_count,
            bounds: target_bounds,
            crs: first.crs.clone(),
            nodata: vec![Some(f64::NAN); band_count],
            data: RasterSampleData::F64(out_data),
            alpha_mask: Some(out_mask),
        })
    }
}

/// Resample a single raster band at continuous pixel coordinates `(fx, fy)` (`RRND-03`).
#[must_use]
pub fn sample_band(
    src: &RasterTileBuffer,
    band: usize,
    fx: f64,
    fy: f64,
    method: ResamplingMethod,
) -> Option<f64> {
    if band >= src.band_count || src.width == 0 || src.height == 0 {
        return None;
    }
    let max_x = (src.width - 1) as i64;
    let max_y = (src.height - 1) as i64;

    match method {
        ResamplingMethod::Nearest => {
            let ix = fx.round() as i64;
            let iy = fy.round() as i64;
            if ix < 0 || iy < 0 || ix > max_x || iy > max_y {
                return None;
            }
            src.sample_as_f64(band, ix as u32, iy as u32)
        }
        ResamplingMethod::Bilinear => {
            let x0 = fx.floor() as i64;
            let y0 = fy.floor() as i64;
            let tx = fx - (x0 as f64);
            let ty = fy - (y0 as f64);
            let x1 = (x0 + 1).clamp(0, max_x);
            let y1 = (y0 + 1).clamp(0, max_y);
            let x0c = x0.clamp(0, max_x);
            let y0c = y0.clamp(0, max_y);

            let samples = [
                (
                    src.sample_as_f64(band, x0c as u32, y0c as u32),
                    (1.0 - tx) * (1.0 - ty),
                ),
                (
                    src.sample_as_f64(band, x1 as u32, y0c as u32),
                    tx * (1.0 - ty),
                ),
                (
                    src.sample_as_f64(band, x0c as u32, y1 as u32),
                    (1.0 - tx) * ty,
                ),
                (src.sample_as_f64(band, x1 as u32, y1 as u32), tx * ty),
            ];
            let mut sum = 0.0;
            let mut wsum = 0.0;
            for (val, w) in samples {
                if let Some(v) = val {
                    if v.is_finite() {
                        sum += v * w;
                        wsum += w;
                    }
                }
            }
            if wsum > 1e-6 {
                Some(sum / wsum)
            } else {
                None
            }
        }
        ResamplingMethod::Bicubic => {
            let ix = fx.floor() as i64;
            let iy = fy.floor() as i64;
            let tx = fx - (ix as f64);
            let ty = fy - (iy as f64);

            let mut sum = 0.0;
            let mut wsum = 0.0;
            for j in -1..=2 {
                let wy = catmull_rom_weight(ty - (j as f64));
                let sy = (iy + j).clamp(0, max_y) as u32;
                for i in -1..=2 {
                    let wx = catmull_rom_weight(tx - (i as f64));
                    let sx = (ix + i).clamp(0, max_x) as u32;
                    if let Some(v) = src.sample_as_f64(band, sx, sy) {
                        if v.is_finite() {
                            let w = wx * wy;
                            sum += v * w;
                            wsum += w;
                        }
                    }
                }
            }
            if wsum.abs() > 1e-6 {
                Some(sum / wsum)
            } else {
                None
            }
        }
    }
}

fn catmull_rom_weight(t: f64) -> f64 {
    let x = t.abs();
    if x < 1.0 {
        1.5 * x * x * x - 2.5 * x * x + 1.0
    } else if x < 2.0 {
        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
    } else {
        0.0
    }
}

#[derive(Debug, Clone)]
struct BandStretchInfo {
    min_val: f64,
    max_val: f64,
    gamma: f64,
    cdf: Option<Vec<f64>>,
}

impl BandStretchInfo {
    fn normalize_to_u8(&self, value: f64) -> u8 {
        let range = (self.max_val - self.min_val).max(1e-12);
        let mut t = ((value - self.min_val) / range).clamp(0.0, 1.0);
        if let Some(ref cdf) = self.cdf {
            let bin = ((t * (cdf.len() - 1) as f64).round() as usize).min(cdf.len() - 1);
            t = cdf[bin];
        }
        if (self.gamma - 1.0).abs() > 1e-4 && self.gamma > 0.0 {
            t = t.powf(1.0 / self.gamma);
        }
        (t.clamp(0.0, 1.0) * 255.0).round() as u8
    }
}

fn resolve_band_indices(src: &RasterTileBuffer, config: &RasterRenderConfig) -> Vec<usize> {
    if !config.band_indices.is_empty() {
        return config
            .band_indices
            .iter()
            .copied()
            .filter(|&b| b < src.band_count)
            .collect();
    }
    if !config.colormap.is_empty() || config.hillshade.is_some() || config.palette.is_some() {
        return vec![0];
    }
    match src.band_count {
        1 => vec![0],
        2 => vec![0, 1],
        3 => vec![0, 1, 2],
        _ => vec![0, 1, 2, 3],
    }
}

fn compute_stretch_params(
    src: &RasterTileBuffer,
    bands: &[usize],
    stretch: ContrastStretch,
) -> Vec<BandStretchInfo> {
    bands
        .iter()
        .map(|&band| {
            // Collect finite samples (strided if very large for fast O(1) percentile/stddev)
            let total_px = (src.width as usize) * (src.height as usize);
            let step = (total_px / 65_536).max(1);
            let mut vals = Vec::new();
            let mut idx = 0usize;
            for y in 0..src.height {
                for x in 0..src.width {
                    if idx % step == 0 {
                        if let Some(v) = src.sample_as_f64(band, x, y) {
                            if v.is_finite() {
                                vals.push(v);
                            }
                        }
                    }
                    idx += 1;
                }
            }

            if vals.is_empty() {
                return BandStretchInfo {
                    min_val: 0.0,
                    max_val: 255.0,
                    gamma: 1.0,
                    cdf: None,
                };
            }

            let raw_min = vals.iter().copied().fold(f64::INFINITY, f64::min);
            let raw_max = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);

            match stretch {
                ContrastStretch::None => {
                    let is_u8_like = matches!(src.data, RasterSampleData::U8(_));
                    BandStretchInfo {
                        min_val: if is_u8_like { 0.0 } else { raw_min },
                        max_val: if is_u8_like {
                            255.0
                        } else if (raw_max - raw_min).abs() < 1e-12 {
                            raw_min + 1.0
                        } else {
                            raw_max
                        },
                        gamma: 1.0,
                        cdf: None,
                    }
                }
                ContrastStretch::MinMax { min, max } => BandStretchInfo {
                    min_val: min.unwrap_or(raw_min),
                    max_val: max.unwrap_or(raw_max),
                    gamma: 1.0,
                    cdf: None,
                },
                ContrastStretch::Percentile { low_pct, high_pct } => {
                    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    let lo_i = (((low_pct.clamp(0.0, 100.0) / 100.0) * (vals.len() - 1) as f64)
                        .round() as usize)
                        .min(vals.len() - 1);
                    let hi_i = (((high_pct.clamp(0.0, 100.0) / 100.0) * (vals.len() - 1) as f64)
                        .round() as usize)
                        .min(vals.len() - 1);
                    BandStretchInfo {
                        min_val: vals[lo_i],
                        max_val: vals[hi_i].max(vals[lo_i] + 1e-9),
                        gamma: 1.0,
                        cdf: None,
                    }
                }
                ContrastStretch::StdDev { factor } => {
                    let n = vals.len() as f64;
                    let mean = vals.iter().sum::<f64>() / n;
                    let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
                    let std = var.sqrt().max(1e-9);
                    let f = factor.abs().max(0.1);
                    BandStretchInfo {
                        min_val: mean - f * std,
                        max_val: mean + f * std,
                        gamma: 1.0,
                        cdf: None,
                    }
                }
                ContrastStretch::Gamma { gamma } => {
                    let is_u8_like = matches!(src.data, RasterSampleData::U8(_));
                    BandStretchInfo {
                        min_val: if is_u8_like { 0.0 } else { raw_min },
                        max_val: if is_u8_like { 255.0 } else { raw_max },
                        gamma: gamma.max(0.05),
                        cdf: None,
                    }
                }
                ContrastStretch::HistogramEqualize => {
                    let bins = 256usize;
                    let mut hist = vec![0usize; bins];
                    let range = (raw_max - raw_min).max(1e-12);
                    for &v in &vals {
                        let b = (((v - raw_min) / range).clamp(0.0, 1.0) * (bins - 1) as f64)
                            .round() as usize;
                        hist[b.min(bins - 1)] += 1;
                    }
                    let total = vals.len() as f64;
                    let mut cdf = vec![0.0_f64; bins];
                    let mut acc = 0usize;
                    for i in 0..bins {
                        acc += hist[i];
                        cdf[i] = acc as f64 / total;
                    }
                    BandStretchInfo {
                        min_val: raw_min,
                        max_val: raw_max,
                        gamma: 1.0,
                        cdf: Some(cdf),
                    }
                }
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn shade_pixel(
    src: &RasterTileBuffer,
    fx: f64,
    fy: f64,
    band_indices: &[usize],
    stretch: &[BandStretchInfo],
    config: &RasterRenderConfig,
    cell_dx: f64,
    cell_dy: f64,
) -> Option<[u8; 4]> {
    let b0 = *band_indices.first()?;

    // 1. Palette lookup (`RRND-10`)
    if let Some(ref palette) = config.palette {
        let v = sample_band(src, b0, fx, fy, ResamplingMethod::Nearest)?;
        let idx = v.round() as isize;
        if idx >= 0 && (idx as usize) < palette.len() {
            return Some(palette[idx as usize]);
        }
        return None;
    }

    // 2. ColorMap and/or Hillshade (`RRND-07`, `RRND-08`)
    if !config.colormap.is_empty() || config.hillshade.is_some() {
        let val = sample_band(src, b0, fx, fy, config.resampling)?;
        let shade = config
            .hillshade
            .map(|hs| compute_hillshade(src, b0, fx, fy, cell_dx, cell_dy, hs));

        if !config.colormap.is_empty() {
            let mut rgba = eval_colormap(val, &config.colormap, config.colormap_mode)?;
            if let (Some(hs_val), Some(hs_cfg)) = (shade, config.hillshade) {
                let s = hs_cfg.blend_strength.clamp(0.0, 1.0);
                let factor = (1.0 - s) + s * (hs_val * 1.4).clamp(0.25, 1.25);
                rgba[0] = (f64::from(rgba[0]) * factor).clamp(0.0, 255.0).round() as u8;
                rgba[1] = (f64::from(rgba[1]) * factor).clamp(0.0, 255.0).round() as u8;
                rgba[2] = (f64::from(rgba[2]) * factor).clamp(0.0, 255.0).round() as u8;
            }
            return Some(rgba);
        }

        if let Some(hs_val) = shade {
            let g = (hs_val.clamp(0.0, 1.0) * 255.0).round() as u8;
            return Some([g, g, g, 255]);
        }
    }

    // 3. Multi-band RGB / RGBA or Grayscale composite (`RRND-05`, `RRND-06`)
    match band_indices.len() {
        0 => None,
        1 => {
            let v = sample_band(src, band_indices[0], fx, fy, config.resampling)?;
            let g = stretch[0].normalize_to_u8(v);
            Some([g, g, g, 255])
        }
        2 => {
            let v = sample_band(src, band_indices[0], fx, fy, config.resampling)?;
            let a = sample_band(src, band_indices[1], fx, fy, config.resampling)?;
            let g = stretch[0].normalize_to_u8(v);
            let a8 = stretch[1].normalize_to_u8(a);
            Some([g, g, g, a8])
        }
        3 => {
            let r = sample_band(src, band_indices[0], fx, fy, config.resampling)?;
            let g = sample_band(src, band_indices[1], fx, fy, config.resampling)?;
            let b = sample_band(src, band_indices[2], fx, fy, config.resampling)?;
            Some([
                stretch[0].normalize_to_u8(r),
                stretch[1].normalize_to_u8(g),
                stretch[2].normalize_to_u8(b),
                255,
            ])
        }
        _ => {
            let r = sample_band(src, band_indices[0], fx, fy, config.resampling)?;
            let g = sample_band(src, band_indices[1], fx, fy, config.resampling)?;
            let b = sample_band(src, band_indices[2], fx, fy, config.resampling)?;
            let a = sample_band(src, band_indices[3], fx, fy, config.resampling)?;
            Some([
                stretch[0].normalize_to_u8(r),
                stretch[1].normalize_to_u8(g),
                stretch[2].normalize_to_u8(b),
                stretch[3].normalize_to_u8(a),
            ])
        }
    }
}

/// Evaluate a sorted ColorMap entry list in `Ramp`, `Intervals`, or `Values` mode (`RRND-07`).
#[must_use]
pub fn eval_colormap(
    value: f64,
    entries: &[(f64, RgbaColor)],
    mode: ColorMapMode,
) -> Option<[u8; 4]> {
    if entries.is_empty() || !value.is_finite() {
        return None;
    }
    match mode {
        ColorMapMode::Values => {
            for &(q, col) in entries {
                if (value - q).abs() <= 1e-6 {
                    return Some(rgba_to_u8(col, 1.0));
                }
            }
            None
        }
        ColorMapMode::Intervals => {
            for &(q, col) in entries {
                if value < q {
                    return Some(rgba_to_u8(col, 1.0));
                }
            }
            entries.last().map(|&(_, col)| rgba_to_u8(col, 1.0))
        }
        ColorMapMode::Ramp => {
            if value <= entries[0].0 {
                return Some(rgba_to_u8(entries[0].1, 1.0));
            }
            if value >= entries[entries.len() - 1].0 {
                return Some(rgba_to_u8(entries[entries.len() - 1].1, 1.0));
            }
            for w in entries.windows(2) {
                let (q0, c0) = w[0];
                let (q1, c1) = w[1];
                if value >= q0 && value <= q1 {
                    let denom = (q1 - q0).max(1e-12);
                    let t = ((value - q0) / denom) as f32;
                    let interp = RgbaColor {
                        r: c0.r + (c1.r - c0.r) * t,
                        g: c0.g + (c1.g - c0.g) * t,
                        b: c0.b + (c1.b - c0.b) * t,
                        a: c0.a + (c1.a - c0.a) * t,
                    };
                    return Some(rgba_to_u8(interp, 1.0));
                }
            }
            entries.last().map(|&(_, col)| rgba_to_u8(col, 1.0))
        }
    }
}

/// Horn's 3×3 finite-difference hillshade intensity in `[0.0, 1.0]` (`RRND-08`).
#[must_use]
pub fn compute_hillshade(
    src: &RasterTileBuffer,
    band: usize,
    fx: f64,
    fy: f64,
    cell_dx: f64,
    cell_dy: f64,
    cfg: HillshadeConfig,
) -> f64 {
    let cx = fx.round().clamp(0.0, (src.width.saturating_sub(1)) as f64) as i64;
    let cy = fy.round().clamp(0.0, (src.height.saturating_sub(1)) as f64) as i64;
    let max_x = (src.width - 1) as i64;
    let max_y = (src.height - 1) as i64;

    let center = src.sample_as_f64(band, cx as u32, cy as u32).unwrap_or(0.0);
    let get = |dx: i64, dy: i64| -> f64 {
        let sx = (cx + dx).clamp(0, max_x) as u32;
        let sy = (cy + dy).clamp(0, max_y) as u32;
        src.sample_as_f64(band, sx, sy).unwrap_or(center)
    };

    let a = get(-1, -1);
    let b = get(0, -1);
    let c = get(1, -1);
    let d = get(-1, 0);
    let f = get(1, 0);
    let g = get(-1, 1);
    let h = get(0, 1);
    let i = get(1, 1);

    let dz_dx = ((c + 2.0 * f + i) - (a + 2.0 * d + g)) / (8.0 * cell_dx.abs().max(1e-9));
    let dz_dy = ((g + 2.0 * h + i) - (a + 2.0 * b + c)) / (8.0 * cell_dy.abs().max(1e-9));

    let z = cfg.z_factor;
    let slope = (z * dz_dx).hypot(z * dz_dy).atan();
    let aspect = if dz_dx.abs() < 1e-12 && dz_dy.abs() < 1e-12 {
        0.0
    } else {
        (dz_dy).atan2(-dz_dx)
    };

    let zenith = (90.0 - cfg.altitude_deg).to_radians();
    let azimuth = (360.0 - cfg.azimuth_deg + 90.0).to_radians();

    let shade = zenith.cos() * slope.cos() + zenith.sin() * slope.sin() * (azimuth - aspect).cos();
    shade.clamp(0.0, 1.0)
}

/// Rasterize a spatial ACL allowed-area polygon into a pixel alpha mask (`RRND-11`).
fn rasterize_acl_polygon_mask(geom: &Geometry<f64>, vp: &ViewportTransform) -> Option<Mask> {
    let mut pb = PathBuilder::new();
    let mut has_poly = false;
    append_acl_geom(&mut pb, geom, vp, &mut has_poly);
    if !has_poly {
        return None;
    }
    let path = pb.finish()?;
    let mut mask_pm = Pixmap::new(vp.width, vp.height)?;
    let mut paint = Paint::default();
    paint.set_color(Color::WHITE);
    paint.anti_alias = false;
    mask_pm.fill_path(
        &path,
        &paint,
        FillRule::EvenOdd,
        Transform::identity(),
        None,
    );

    let mut mask = Mask::new(vp.width, vp.height)?;
    for (dst, px) in mask.data_mut().iter_mut().zip(mask_pm.pixels()) {
        *dst = px.alpha();
    }
    Some(mask)
}

fn append_acl_geom(
    pb: &mut PathBuilder,
    geom: &Geometry<f64>,
    vp: &ViewportTransform,
    has_poly: &mut bool,
) {
    match geom {
        Geometry::Polygon(p) => {
            append_acl_poly(pb, p, vp);
            *has_poly = true;
        }
        Geometry::MultiPolygon(mp) => {
            for p in &mp.0 {
                append_acl_poly(pb, p, vp);
                *has_poly = true;
            }
        }
        Geometry::Rect(r) => {
            append_acl_poly(pb, &r.to_polygon(), vp);
            *has_poly = true;
        }
        Geometry::GeometryCollection(gc) => {
            for g in &gc.0 {
                append_acl_geom(pb, g, vp, has_poly);
            }
        }
        _ => {}
    }
}

fn append_acl_poly(pb: &mut PathBuilder, poly: &Polygon<f64>, vp: &ViewportTransform) {
    for ring in std::iter::once(poly.exterior()).chain(poly.interiors().iter()) {
        if ring.0.len() < 3 {
            continue;
        }
        for (i, c) in ring.0.iter().enumerate() {
            let (x, y) = vp.world_to_pixel(c.x, c.y);
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        pb.close();
    }
}

#[inline]
fn premultiply_rgba8(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    let af = f32::from(a) / 255.0;
    let pm = PremultipliedColorU8::from_rgba(
        (f32::from(r) * af).round() as u8,
        (f32::from(g) * af).round() as u8,
        (f32::from(b) * af).round() as u8,
        a,
    )
    .unwrap_or(PremultipliedColorU8::TRANSPARENT);
    [pm.red(), pm.green(), pm.blue(), pm.alpha()]
}

#[inline]
fn blend_src_over(src: [u8; 4], dst: [u8; 4]) -> [u8; 4] {
    if src[3] == 255 {
        return src;
    }
    if src[3] == 0 {
        return dst;
    }
    let inv_a = 255 - u16::from(src[3]);
    [
        src[0].saturating_add(((u16::from(dst[0]) * inv_a + 127) / 255) as u8),
        src[1].saturating_add(((u16::from(dst[1]) * inv_a + 127) / 255) as u8),
        src[2].saturating_add(((u16::from(dst[2]) * inv_a + 127) / 255) as u8),
        src[3].saturating_add(((u16::from(dst[3]) * inv_a + 127) / 255) as u8),
    ]
}
