//! Raster coverage abstraction, read planning, overview selection, and pixel sampling (`SAPI-08`).

use crate::feature::PropertyValue;
use crate::query::{DimensionDomain, DimensionSlice};
use async_trait::async_trait;
use geo_types::{Coord, Geometry};
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsResult, RequestContext};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Numeric sample type for raster bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RasterDataType {
    UInt8,
    Int8,
    UInt16,
    Int16,
    UInt32,
    Int32,
    Float32,
    Float64,
}

impl RasterDataType {
    /// Bytes per pixel sample per band.
    #[must_use]
    pub const fn byte_size(self) -> usize {
        match self {
            Self::UInt8 | Self::Int8 => 1,
            Self::UInt16 | Self::Int16 => 2,
            Self::UInt32 | Self::Int32 | Self::Float32 => 4,
            Self::Float64 => 8,
        }
    }
}

/// Semantic color interpretation of a raster band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColorInterpretation {
    #[default]
    Undefined,
    GrayIndex,
    PaletteIndex,
    RedBand,
    GreenBand,
    BlueBand,
    AlphaBand,
}

/// Metadata for a single raster band.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandMetadata {
    pub index: usize,
    pub name: String,
    pub data_type: RasterDataType,
    pub nodata: Option<f64>,
    pub scale: Option<f64>,
    pub offset: Option<f64>,
    pub color_interpretation: ColorInterpretation,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub has_rat: bool,
}

/// Metadata describing one pyramid overview level in a GeoTIFF/COG.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OverviewMeta {
    pub level: usize,
    pub width: u32,
    pub height: u32,
    pub res_x: f64,
    pub res_y: f64,
}

/// Complete coverage descriptor returned by [`CoverageReader::metadata`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageMetadata {
    pub native_name: String,
    pub crs: CrsRef,
    pub bounds: BBox2D,
    pub width: u32,
    pub height: u32,
    pub pixel_size_x: f64,
    pub pixel_size_y: f64,
    pub bands: Vec<BandMetadata>,
    pub overviews: Vec<OverviewMeta>,
    pub has_internal_mask: bool,
    pub dimensions: Vec<DimensionDomain>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata_tags: BTreeMap<String, String>,
}

/// Pyramid overview selection strategy shared by WMS and WCS (`SAPI-08`, `WCS-09`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OverviewPolicy {
    /// Balance quality and throughput (pick finest overview whose resolution <= target).
    #[default]
    Auto,
    /// Prefer sharper resolution (never coarser than target).
    Quality,
    /// Prefer fastest I/O (may choose slightly coarser overview).
    Speed,
    /// Pick overview closest to target ground resolution.
    Nearest,
    /// Always read full-resolution base level (level 0).
    None,
}

/// Raster resampling kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResamplingMethod {
    #[default]
    Nearest,
    Bilinear,
    Bicubic,
}

/// Windowed raster read request plan (`SAPI-08`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterReadPlan {
    pub bbox: BBox2D,
    pub target_crs: Option<CrsRef>,
    pub out_width: u32,
    pub out_height: u32,
    /// Optional 0-based band selection; `None` reads all bands.
    pub bands: Option<Vec<usize>>,
    pub overview_policy: OverviewPolicy,
    pub resampling: ResamplingMethod,
    pub dimensions: DimensionSlice,
    /// Optional spatial fence polygon injected by ACL engine for alpha/NoData masking.
    pub acl_clip_geometry: Option<Geometry<f64>>,
}

impl RasterReadPlan {
    /// Select the optimal pyramid overview index (returning `None` for full-resolution base level).
    #[must_use]
    pub fn select_overview(&self, meta: &CoverageMetadata) -> Option<usize> {
        if self.overview_policy == OverviewPolicy::None
            || meta.overviews.is_empty()
            || self.out_width == 0
            || self.out_height == 0
        {
            return None;
        }
        let target_res = (self.bbox.width() / f64::from(self.out_width))
            .min(self.bbox.height() / f64::from(self.out_height));
        let base_res = meta.pixel_size_x.abs().min(meta.pixel_size_y.abs());
        if target_res <= base_res {
            return None;
        }

        match self.overview_policy {
            OverviewPolicy::None => None,
            OverviewPolicy::Quality | OverviewPolicy::Auto => meta
                .overviews
                .iter()
                .filter(|ov| ov.res_x.abs().max(ov.res_y.abs()) <= target_res)
                .max_by(|a, b| {
                    a.res_x
                        .abs()
                        .partial_cmp(&b.res_x.abs())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|ov| ov.level),
            OverviewPolicy::Speed => meta
                .overviews
                .iter()
                .filter(|ov| ov.res_x.abs().min(ov.res_y.abs()) <= target_res * 1.5)
                .max_by(|a, b| {
                    a.res_x
                        .abs()
                        .partial_cmp(&b.res_x.abs())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|ov| ov.level),
            OverviewPolicy::Nearest => {
                let mut best_level: Option<usize> = None;
                let mut best_diff = (base_res - target_res).abs();
                for ov in &meta.overviews {
                    let ov_res = ov.res_x.abs().min(ov.res_y.abs());
                    let diff = (ov_res - target_res).abs();
                    if diff < best_diff {
                        best_diff = diff;
                        best_level = Some(ov.level);
                    }
                }
                best_level
            }
        }
    }
}

/// Band-interleaved-by-pixel (BIP) typed sample buffer.
#[derive(Debug, Clone, PartialEq)]
pub enum RasterSampleData {
    U8(Vec<u8>),
    I8(Vec<i8>),
    U16(Vec<u16>),
    I16(Vec<i16>),
    U32(Vec<u32>),
    I32(Vec<i32>),
    F32(Vec<f32>),
    F64(Vec<f64>),
}

impl RasterSampleData {
    #[must_use]
    pub const fn data_type(&self) -> RasterDataType {
        match self {
            Self::U8(_) => RasterDataType::UInt8,
            Self::I8(_) => RasterDataType::Int8,
            Self::U16(_) => RasterDataType::UInt16,
            Self::I16(_) => RasterDataType::Int16,
            Self::U32(_) => RasterDataType::UInt32,
            Self::I32(_) => RasterDataType::Int32,
            Self::F32(_) => RasterDataType::Float32,
            Self::F64(_) => RasterDataType::Float64,
        }
    }

    /// Total element count across all bands and pixels.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::U8(v) => v.len(),
            Self::I8(v) => v.len(),
            Self::U16(v) => v.len(),
            Self::I16(v) => v.len(),
            Self::U32(v) => v.len(),
            Self::I32(v) => v.len(),
            Self::F32(v) => v.len(),
            Self::F64(v) => v.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Memory size in bytes of the sample array.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.len().saturating_mul(self.data_type().byte_size())
    }

    /// Read sample at linear index `idx` as `f64`.
    #[must_use]
    pub fn get_f64(&self, idx: usize) -> Option<f64> {
        match self {
            Self::U8(v) => v.get(idx).map(|&x| f64::from(x)),
            Self::I8(v) => v.get(idx).map(|&x| f64::from(x)),
            Self::U16(v) => v.get(idx).map(|&x| f64::from(x)),
            Self::I16(v) => v.get(idx).map(|&x| f64::from(x)),
            Self::U32(v) => v.get(idx).map(|&x| f64::from(x)),
            Self::I32(v) => v.get(idx).map(|&x| f64::from(x)),
            Self::F32(v) => v.get(idx).map(|&x| f64::from(x)),
            Self::F64(v) => v.get(idx).copied(),
        }
    }
}

/// Decoded raster window returned by [`CoverageReader::read_window`].
#[derive(Debug, Clone, PartialEq)]
pub struct RasterTileBuffer {
    pub width: u32,
    pub height: u32,
    pub band_count: usize,
    pub bounds: BBox2D,
    pub crs: CrsRef,
    pub nodata: Vec<Option<f64>>,
    pub data: RasterSampleData,
    /// Optional per-pixel validity/alpha mask (`0` = masked/transparent, `255` = opaque).
    pub alpha_mask: Option<Vec<u8>>,
}

impl RasterTileBuffer {
    /// Sample a pixel at `(x, y)` and `band` as `f64`, returning `None` if out of bounds,
    /// masked out (`alpha_mask == 0`), or equal to the band's `NoData` sentinel.
    #[must_use]
    pub fn sample_as_f64(&self, band: usize, x: u32, y: u32) -> Option<f64> {
        if x >= self.width || y >= self.height || band >= self.band_count {
            return None;
        }
        let pixel_idx = (y as usize) * (self.width as usize) + (x as usize);
        if let Some(mask) = &self.alpha_mask {
            if mask.get(pixel_idx).copied().unwrap_or(255) == 0 {
                return None;
            }
        }
        let sample_idx = pixel_idx * self.band_count + band;
        let val = self.data.get_f64(sample_idx)?;
        if let Some(Some(nd)) = self.nodata.get(band) {
            if (nd.is_nan() && val.is_nan()) || (val - nd).abs() <= f64::EPSILON {
                return None;
            }
        }
        Some(val)
    }

    /// Approximate heap byte usage (for [`gs_kernel::MemoryBudget`] accounting).
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.data.byte_len() + self.alpha_mask.as_ref().map_or(0, Vec::len)
    }
}

/// Point pixel sample returned by [`CoverageReader::sample_point`] for WMS `GetFeatureInfo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterPixelSample {
    pub coord: Coord<f64>,
    pub col: u32,
    pub row: u32,
    pub band_names: Vec<String>,
    pub values: Vec<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rat_attributes: Option<BTreeMap<String, PropertyValue>>,
}

/// Core raster coverage reader trait (`SAPI-08`).
#[async_trait]
pub trait CoverageReader: Send + Sync + 'static {
    /// Static metadata describing bounds, CRS, bands, overviews, and dimensions.
    fn metadata(&self) -> &CoverageMetadata;

    /// Read a spatial/dimensional window using the optimal pyramid overview.
    async fn read_window(
        &self,
        ctx: &RequestContext,
        plan: &RasterReadPlan,
    ) -> GsResult<RasterTileBuffer>;

    /// Sample exact band values (and optional RAT row) at a native CRS coordinate.
    async fn sample_point(
        &self,
        ctx: &RequestContext,
        coord_native: Coord<f64>,
        dimensions: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>>;
}
