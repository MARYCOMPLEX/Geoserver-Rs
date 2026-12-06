//! Pure-Rust raster coverage drivers (`RAS-01`..`RAS-16`): GeoTIFF / Cloud-Optimized GeoTIFF
//! (COG) and WorldFile + PNG/JPEG readers, plus shared affine georeferencing, resampling,
//! ACL fence masking, and band statistics/histogram helpers.

pub mod geotiff_cog;
pub mod worldfile;

pub use geotiff_cog::{CogStoreFactory, GeoTiffCogReader, GeoTiffStoreFactory};
pub use worldfile::{WorldFileReader, WorldFileStoreFactory};

use geo::Contains;
use geo_types::{Geometry, Point};
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{RasterDataType, RasterSampleData, RasterTileBuffer, ResamplingMethod};
use serde::{Deserialize, Serialize};

/// 2D affine pixel-to-map transformation (`X = a*col + b*row + c`, `Y = d*col + e*row + f`).
///
/// Matches standard GDAL / ESRI WorldFile / GeoTIFF `ModelTransformation` conventions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AffineGeoTransform {
    /// Pixel width (X scale, typically positive).
    pub a: f64,
    /// Row rotation / shear (typically 0).
    pub b: f64,
    /// Upper-left corner X coordinate (`origin_x`).
    pub c: f64,
    /// Column rotation / shear (typically 0).
    pub d: f64,
    /// Pixel height (Y scale, typically negative for north-up rasters).
    pub e: f64,
    /// Upper-left corner Y coordinate (`origin_y`).
    pub f: f64,
}

impl AffineGeoTransform {
    /// Construct a north-up axis-aligned transform from upper-left origin and positive pixel sizes.
    #[must_use]
    pub const fn north_up(origin_x: f64, origin_y: f64, scale_x: f64, scale_y: f64) -> Self {
        Self {
            a: scale_x,
            b: 0.0,
            c: origin_x,
            d: 0.0,
            e: -scale_y,
            f: origin_y,
        }
    }

    /// Transform fractional pixel coordinates `(col, row)` to native map coordinates `(x, y)`.
    #[must_use]
    pub fn pixel_to_map(&self, col: f64, row: f64) -> (f64, f64) {
        (
            self.a * col + self.b * row + self.c,
            self.d * col + self.e * row + self.f,
        )
    }

    /// Invert affine transform to map native coordinates `(x, y)` back to fractional `(col, row)`.
    #[must_use]
    pub fn map_to_pixel(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let det = self.a * self.e - self.b * self.d;
        if det.abs() < 1e-18 || !det.is_finite() {
            return None;
        }
        let dx = x - self.c;
        let dy = y - self.f;
        let col = (self.e * dx - self.b * dy) / det;
        let row = (-self.d * dx + self.a * dy) / det;
        Some((col, row))
    }

    /// Compute the bounding box covering all 4 corners of a `width x height` raster.
    #[must_use]
    pub fn bounds(&self, width: u32, height: u32) -> Option<BBox2D> {
        let w = f64::from(width);
        let h = f64::from(height);
        let corners = [
            self.pixel_to_map(0.0, 0.0),
            self.pixel_to_map(w, 0.0),
            self.pixel_to_map(0.0, h),
            self.pixel_to_map(w, h),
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
        BBox2D::new(min_x, min_y, max_x, max_y)
    }

    /// Scale this transform to an overview grid of size `(ov_width, ov_height)`.
    #[must_use]
    pub fn for_overview(
        &self,
        base_width: u32,
        base_height: u32,
        ov_width: u32,
        ov_height: u32,
    ) -> Self {
        let sx = f64::from(base_width) / f64::from(ov_width.max(1));
        let sy = f64::from(base_height) / f64::from(ov_height.max(1));
        Self {
            a: self.a * sx,
            b: self.b * sy,
            c: self.c,
            d: self.d * sx,
            e: self.e * sy,
            f: self.f,
        }
    }
}

/// Band summary statistics and histogram buckets (`RAS-15`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterBandStats {
    pub band_index: usize,
    pub valid_count: u64,
    pub nodata_count: u64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
    pub stddev: Option<f64>,
    pub histogram_bins: Vec<u64>,
}

/// Compute statistics and optional histogram over a single band of a [`RasterTileBuffer`] (`RAS-15`).
#[must_use]
pub fn compute_band_stats(buf: &RasterTileBuffer, band: usize, num_bins: usize) -> RasterBandStats {
    let mut valid_vals = Vec::new();
    let mut nodata_count = 0u64;
    for y in 0..buf.height {
        for x in 0..buf.width {
            match buf.sample_as_f64(band, x, y) {
                Some(v) if v.is_finite() => valid_vals.push(v),
                _ => nodata_count += 1,
            }
        }
    }

    if valid_vals.is_empty() {
        return RasterBandStats {
            band_index: band,
            valid_count: 0,
            nodata_count,
            min: None,
            max: None,
            mean: None,
            stddev: None,
            histogram_bins: vec![0; num_bins],
        };
    }

    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut sum = 0.0f64;
    for &v in &valid_vals {
        if v < min {
            min = v;
        }
        if v > max {
            max = v;
        }
        sum += v;
    }
    let n = valid_vals.len() as f64;
    let mean = sum / n;
    let var = valid_vals
        .iter()
        .map(|&v| {
            let d = v - mean;
            d * d
        })
        .sum::<f64>()
        / n;
    let stddev = var.sqrt();

    let mut bins = vec![0u64; num_bins];
    if num_bins > 0 {
        let span = (max - min).max(1e-12);
        for &v in &valid_vals {
            let norm = ((v - min) / span).clamp(0.0, 1.0);
            let idx = ((norm * (num_bins as f64)).floor() as usize).min(num_bins - 1);
            bins[idx] += 1;
        }
    }

    RasterBandStats {
        band_index: band,
        valid_count: valid_vals.len() as u64,
        nodata_count,
        min: Some(min),
        max: Some(max),
        mean: Some(mean),
        stddev: Some(stddev),
        histogram_bins: bins,
    }
}

/// Check whether a floating-point pixel value equals a configured `NoData` sentinel.
#[must_use]
pub fn is_nodata_value(val: f64, nodata: Option<f64>) -> bool {
    if !val.is_finite() {
        return true;
    }
    match nodata {
        Some(nd) if nd.is_nan() => val.is_nan(),
        Some(nd) => (val - nd).abs() <= 1e-6_f64.max(nd.abs() * 1e-6),
        None => false,
    }
}

/// Resample a band-interleaved `f64` source raster window onto a target `(out_w, out_h)` grid
/// over `target_bbox`, preserving NoData and optional ACL clip polygon masking.
#[allow(clippy::too_many_arguments)]
pub fn resample_window(
    ctx: &RequestContext,
    src_width: u32,
    src_height: u32,
    src_bands: usize,
    src_transform: &AffineGeoTransform,
    src_col_offset: u32,
    src_row_offset: u32,
    src_samples: &[f64],
    selected_bands: &[usize],
    nodata_per_band: &[Option<f64>],
    out_data_type: RasterDataType,
    target_bbox: BBox2D,
    target_crs: gs_crs::CrsRef,
    out_width: u32,
    out_height: u32,
    method: ResamplingMethod,
    acl_clip: Option<&Geometry<f64>>,
) -> GsResult<RasterTileBuffer> {
    if out_width == 0 || out_height == 0 {
        return Err(GsError::invalid_param(
            "dimensions",
            "raster output width and height must be positive",
        ));
    }
    let out_bands = selected_bands.len();
    let total_pixels = (out_width as usize)
        .checked_mul(out_height as usize)
        .ok_or_else(|| GsError::InvalidParameter {
            locator: "dimensions".to_owned(),
            message: "output raster pixel count overflow".to_owned(),
        })?;
    let total_samples =
        total_pixels
            .checked_mul(out_bands)
            .ok_or_else(|| GsError::InvalidParameter {
                locator: "dimensions".to_owned(),
                message: "output raster sample count overflow".to_owned(),
            })?;

    let mut out_f64 = vec![0.0f64; total_samples];
    let mut alpha_mask = vec![0u8; total_pixels];

    let dx = target_bbox.width() / f64::from(out_width);
    let dy = target_bbox.height() / f64::from(out_height);

    let read_src = |col: i64, row: i64, band: usize| -> Option<f64> {
        let local_c = col - i64::from(src_col_offset);
        let local_r = row - i64::from(src_row_offset);
        if local_c < 0
            || local_r < 0
            || local_c >= i64::from(src_width)
            || local_r >= i64::from(src_height)
            || band >= src_bands
        {
            return None;
        }
        let idx =
            ((local_r as usize) * (src_width as usize) + (local_c as usize)) * src_bands + band;
        let v = *src_samples.get(idx)?;
        let nd = nodata_per_band.get(band).copied().flatten();
        if is_nodata_value(v, nd) {
            None
        } else {
            Some(v)
        }
    };

    for oy in 0..out_height {
        if oy % 32 == 0 {
            ctx.check_cancelled()?;
        }
        let map_y = target_bbox.max_y - (f64::from(oy) + 0.5) * dy;
        for ox in 0..out_width {
            let map_x = target_bbox.min_x + (f64::from(ox) + 0.5) * dx;
            let pixel_idx = (oy as usize) * (out_width as usize) + (ox as usize);

            if let Some(clip) = acl_clip {
                if !clip.contains(&Point::new(map_x, map_y)) {
                    alpha_mask[pixel_idx] = 0;
                    for (bi, &src_b) in selected_bands.iter().enumerate() {
                        let nd = nodata_per_band.get(src_b).copied().flatten().unwrap_or(0.0);
                        out_f64[pixel_idx * out_bands + bi] = nd;
                    }
                    continue;
                }
            }

            let Some((fcol, frow)) = src_transform.map_to_pixel(map_x, map_y) else {
                continue;
            };

            let mut any_valid = false;
            for (bi, &src_b) in selected_bands.iter().enumerate() {
                let sampled = match method {
                    ResamplingMethod::Nearest => {
                        let c = fcol.floor() as i64;
                        let r = frow.floor() as i64;
                        read_src(c, r, src_b)
                    }
                    ResamplingMethod::Bilinear => {
                        sample_bilinear(fcol - 0.5, frow - 0.5, src_b, &read_src)
                    }
                    ResamplingMethod::Bicubic => {
                        sample_bicubic(fcol - 0.5, frow - 0.5, src_b, &read_src)
                    }
                };
                match sampled {
                    Some(v) => {
                        out_f64[pixel_idx * out_bands + bi] = v;
                        any_valid = true;
                    }
                    None => {
                        let nd = nodata_per_band.get(src_b).copied().flatten().unwrap_or(0.0);
                        out_f64[pixel_idx * out_bands + bi] = nd;
                    }
                }
            }
            alpha_mask[pixel_idx] = if any_valid { 255 } else { 0 };
        }
    }

    let out_nodata: Vec<Option<f64>> = selected_bands
        .iter()
        .map(|&b| nodata_per_band.get(b).copied().flatten())
        .collect();

    let data = f64_vec_to_sample_data(&out_f64, out_data_type);
    Ok(RasterTileBuffer {
        width: out_width,
        height: out_height,
        band_count: out_bands,
        bounds: target_bbox,
        crs: target_crs,
        nodata: out_nodata,
        data,
        alpha_mask: Some(alpha_mask),
    })
}

fn sample_bilinear<F: Fn(i64, i64, usize) -> Option<f64>>(
    cx: f64,
    cy: f64,
    band: usize,
    read: &F,
) -> Option<f64> {
    let x0 = cx.floor() as i64;
    let y0 = cy.floor() as i64;
    let fx = cx - (x0 as f64);
    let fy = cy - (y0 as f64);

    let weights = [
        (x0, y0, (1.0 - fx) * (1.0 - fy)),
        (x0 + 1, y0, fx * (1.0 - fy)),
        (x0, y0 + 1, (1.0 - fx) * fy),
        (x0 + 1, y0 + 1, fx * fy),
    ];
    let mut num = 0.0;
    let mut den = 0.0;
    for (x, y, w) in weights {
        if let Some(v) = read(x, y, band) {
            num += v * w;
            den += w;
        }
    }
    if den > 1e-12 {
        Some(num / den)
    } else {
        None
    }
}

fn catmull_rom(t: f64) -> f64 {
    let a = t.abs();
    if a <= 1.0 {
        1.5 * a * a * a - 2.5 * a * a + 1.0
    } else if a < 2.0 {
        -0.5 * a * a * a + 2.5 * a * a - 4.0 * a + 2.0
    } else {
        0.0
    }
}

fn sample_bicubic<F: Fn(i64, i64, usize) -> Option<f64>>(
    cx: f64,
    cy: f64,
    band: usize,
    read: &F,
) -> Option<f64> {
    let x0 = cx.floor() as i64;
    let y0 = cy.floor() as i64;
    let fx = cx - (x0 as f64);
    let fy = cy - (y0 as f64);

    let mut num = 0.0;
    let mut den = 0.0;
    for dy in -1..=2 {
        let wy = catmull_rom(fy - (dy as f64));
        for dx in -1..=2 {
            let wx = catmull_rom(fx - (dx as f64));
            let w = wx * wy;
            if let Some(v) = read(x0 + dx, y0 + dy, band) {
                num += v * w;
                den += w;
            }
        }
    }
    if den.abs() > 1e-12 {
        Some(num / den)
    } else {
        sample_bilinear(cx, cy, band, read)
    }
}

/// Convert an `f64` sample array into the target [`RasterSampleData`] variant.
#[must_use]
pub fn f64_vec_to_sample_data(vals: &[f64], dt: RasterDataType) -> RasterSampleData {
    match dt {
        RasterDataType::UInt8 => RasterSampleData::U8(
            vals.iter()
                .map(|&v| v.round().clamp(0.0, 255.0) as u8)
                .collect(),
        ),
        RasterDataType::Int8 => RasterSampleData::I8(
            vals.iter()
                .map(|&v| v.round().clamp(-128.0, 127.0) as i8)
                .collect(),
        ),
        RasterDataType::UInt16 => RasterSampleData::U16(
            vals.iter()
                .map(|&v| v.round().clamp(0.0, f64::from(u16::MAX)) as u16)
                .collect(),
        ),
        RasterDataType::Int16 => RasterSampleData::I16(
            vals.iter()
                .map(|&v| v.round().clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16)
                .collect(),
        ),
        RasterDataType::UInt32 => RasterSampleData::U32(
            vals.iter()
                .map(|&v| v.round().clamp(0.0, f64::from(u32::MAX)) as u32)
                .collect(),
        ),
        RasterDataType::Int32 => RasterSampleData::I32(
            vals.iter()
                .map(|&v| v.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32)
                .collect(),
        ),
        RasterDataType::Float32 => RasterSampleData::F32(vals.iter().map(|&v| v as f32).collect()),
        RasterDataType::Float64 => RasterSampleData::F64(vals.to_vec()),
    }
}
