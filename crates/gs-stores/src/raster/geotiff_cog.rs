//! Pure-Rust GeoTIFF / Cloud-Optimized GeoTIFF (COG) coverage reader (`RAS-01`..`RAS-10`, `R2`).
//!
//! Features:
//! - IFD & pyramid overview discovery (`OverviewMeta`, internal transparency masks).
//! - Both tiled (`TileWidth`/`TileLength`) and striped (`RowsPerStrip`) chunked reading.
//! - GeoKeys (`GeoKeyDirectoryTag` 34735), `ModelPixelScaleTag` (33550), `ModelTiepointTag` (33922),
//!   and 4×4 `ModelTransformationTag` (34264).
//! - `GdalNodata` (42113) and `GDAL_METADATA` XML (42112: band descriptions, scale, offset, stats).
//! - Data types: `UInt8`, `Int8`, `UInt16`, `Int16`, `UInt32`, `Int32`, `Float32`, `Float64`, multi-band.
//! - Compressions: Uncompressed (1), LZW (5), Deflate (8 / OldDeflate 32946), PackBits (32773).
//! - **Explicit `gdal-ext` guidance (`R2`, `RAS-10`)** for unsupported compressions (e.g. LERC 34887,
//!   ZSTD 50000, WebP 50001, JPEG2000 34712, JPEG-XL 50002).
//! - Local filesystem AND `object_store::ObjectStore` Range reader with cached 64 KiB blocks (`RAS-08`).

use crate::common::{detect_crs_from_prj, extract_path_param};
use crate::raster::{
    compute_band_stats, is_nodata_value, resample_window, AffineGeoTransform, RasterBandStats,
};
use crate::store_types;
use async_trait::async_trait;
use dashmap::DashMap;
use geo_types::Coord;
use gs_crs::CrsRef;
use gs_kernel::{GsError, GsResult, RequestContext};
use gs_store_api::{
    BandMetadata, ColorInterpretation, ConnectionTestResult, CoverageMetadata, CoverageReader,
    DimensionSlice, JsonSchemaParamBuilder, OverviewMeta, ParamFieldDescriptor, RasterDataType,
    RasterPixelSample, RasterReadPlan, RasterTileBuffer, StoreCapabilities, StoreFactory,
    StoreFactoryDescriptor, StoreHandle, StoreKind,
};
use object_store::{ObjectStore, ObjectStoreExt};
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use tiff::decoder::{ChunkType, Decoder, DecodingResult, Limits};
use tiff::tags::{
    CompressionMethod, PhotometricInterpretation, PlanarConfiguration, SampleFormat, Tag,
};
use tiff::TiffError;

const TAG_GDAL_METADATA: u16 = 42112;
const COMPRESSION_LERC: u16 = 34887;
const COMPRESSION_JPEG2000: u16 = 34712;
const COMPRESSION_ZSTD: u16 = 50000;
const COMPRESSION_WEBP: u16 = 50001;
const COMPRESSION_JXL: u16 = 50002;
const OBJECT_STORE_BLOCK_SIZE: u64 = 65_536;
const MAX_COG_CACHED_BLOCKS: usize = 512;

/// Backing byte source for [`GeoTiffCogReader`].
#[derive(Clone)]
enum CogSource {
    Local(PathBuf),
    ObjectStore {
        store: Arc<dyn ObjectStore>,
        path: object_store::path::Path,
        total_len: u64,
        block_cache: Arc<DashMap<u64, bytes::Bytes>>,
    },
}

#[derive(Debug, Clone)]
struct IfdSummary {
    ifd_index: usize,
    width: u32,
    height: u32,
    samples_per_pixel: usize,
    data_type: RasterDataType,
    compression_code: u16,
    planar: PlanarConfiguration,
    chunk_type: ChunkType,
    chunk_width: u32,
    chunk_height: u32,
    is_mask: bool,
}

/// Pure-Rust GeoTIFF / COG coverage reader implementing [`CoverageReader`].
pub struct GeoTiffCogReader {
    source: CogSource,
    metadata: CoverageMetadata,
    geo_transform: AffineGeoTransform,
    base_ifd: IfdSummary,
    /// Map from overview level (`1..=N`) to IFD metadata.
    overview_ifds: BTreeMap<usize, IfdSummary>,
}

impl std::fmt::Debug for GeoTiffCogReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeoTiffCogReader")
            .field("native_name", &self.metadata.native_name)
            .field("width", &self.metadata.width)
            .field("height", &self.metadata.height)
            .field("bands", &self.metadata.bands.len())
            .field("overviews", &self.metadata.overviews.len())
            .finish()
    }
}

impl GeoTiffCogReader {
    /// Open a local GeoTIFF or COG file and parse its IFDs, GeoKeys, and metadata tags.
    pub fn open_local(path: impl AsRef<Path>) -> GsResult<Self> {
        Self::open_local_with_fallback_prj(path, None)
    }

    /// Open a local GeoTIFF or COG file with an optional fallback WKT/PRJ string (e.g. from a
    /// parent ImageMosaic directory) used when neither GeoKeys nor a sidecar `.prj` are present.
    pub(crate) fn open_local_with_fallback_prj(
        path: impl AsRef<Path>,
        fallback_prj: Option<&str>,
    ) -> GsResult<Self> {
        let path_buf = path.as_ref().to_path_buf();
        if !path_buf.exists() {
            return Err(GsError::not_found(
                "geotiff_file",
                path_buf.display().to_string(),
            ));
        }
        let native_name = path_buf
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("geotiff")
            .to_owned();
        let file = File::open(&path_buf).map_err(|e| GsError::Store {
            message: format!("failed to open GeoTIFF '{}': {e}", path_buf.display()),
        })?;
        let prj_fallback = std::fs::read_to_string(path_buf.with_extension("prj"))
            .or_else(|_| std::fs::read_to_string(path_buf.with_extension("PRJ")))
            .ok()
            .or_else(|| fallback_prj.map(str::to_owned));
        let worldfile_fallback = crate::raster::worldfile::find_worldfile(&path_buf)
            .and_then(|wf| std::fs::read_to_string(wf).ok())
            .and_then(|txt| crate::raster::worldfile::parse_worldfile(&txt).ok());

        let (metadata, geo_transform, base_ifd, overview_ifds) = inspect_tiff(
            BufReader::new(file),
            &native_name,
            prj_fallback.as_deref(),
            worldfile_fallback,
        )?;

        Ok(Self {
            source: CogSource::Local(path_buf),
            metadata,
            geo_transform,
            base_ifd,
            overview_ifds,
        })
    }

    /// Open a GeoTIFF / COG from any [`object_store::ObjectStore`] using cached Range reads (`RAS-08`).
    pub async fn open_object_store(
        store: Arc<dyn ObjectStore>,
        object_path: object_store::path::Path,
    ) -> GsResult<Self> {
        let meta = store.head(&object_path).await.map_err(|e| GsError::Store {
            message: format!("failed to stat COG object '{object_path}': {e}"),
        })?;
        let total_len = meta.size;
        let block_cache = Arc::new(DashMap::new());
        let native_name = PathBuf::from(object_path.as_ref())
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("cog")
            .to_owned();

        let store_c = Arc::clone(&store);
        let path_c = object_path.clone();
        let cache_c = block_cache.clone();
        let handle = tokio::runtime::Handle::current();

        let (metadata, geo_transform, base_ifd, overview_ifds) =
            tokio::task::spawn_blocking(move || -> GsResult<_> {
                let reader =
                    ObjectStoreSeekReader::new(store_c, path_c, total_len, cache_c, handle);
                inspect_tiff(reader, &native_name, None, None)
            })
            .await
            .map_err(|e| GsError::internal(format!("COG inspect task error: {e}")))??;

        Ok(Self {
            source: CogSource::ObjectStore {
                store,
                path: object_path,
                total_len,
                block_cache,
            },
            metadata,
            geo_transform,
            base_ifd,
            overview_ifds,
        })
    }

    /// Return the parsed 2D affine pixel-to-map transform of the base IFD.
    #[must_use]
    pub const fn geo_transform(&self) -> AffineGeoTransform {
        self.geo_transform
    }

    /// Compute full-resolution band statistics & histogram (`RAS-15`).
    pub async fn compute_statistics(
        &self,
        ctx: &RequestContext,
        band: usize,
        num_bins: usize,
    ) -> GsResult<RasterBandStats> {
        let plan = RasterReadPlan {
            bbox: self.metadata.bounds,
            target_crs: None,
            out_width: self.metadata.width,
            out_height: self.metadata.height,
            bands: Some(vec![band]),
            overview_policy: gs_store_api::OverviewPolicy::None,
            resampling: gs_store_api::ResamplingMethod::Nearest,
            dimensions: DimensionSlice::default(),
            acl_clip_geometry: None,
        };
        let buf = self.read_window(ctx, &plan).await?;
        let mut stats = compute_band_stats(&buf, 0, num_bins);
        stats.band_index = band;
        Ok(stats)
    }

    fn read_region_sync<R: Read + Seek>(
        ctx: &RequestContext,
        reader: R,
        ifd: &IfdSummary,
        col0: u32,
        row0: u32,
        win_w: u32,
        win_h: u32,
    ) -> GsResult<Vec<f64>> {
        validate_supported_compression(ifd.compression_code)?;

        let mut limits = Limits::default();
        limits.decoding_buffer_size = 512 * 1024 * 1024;
        let mut decoder = Decoder::new(reader)
            .map_err(map_tiff_err)?
            .with_limits(limits);
        if ifd.ifd_index > 0 {
            decoder.seek_to_image(ifd.ifd_index).map_err(map_tiff_err)?;
        }

        let spp = ifd.samples_per_pixel;
        let mut out = vec![0.0f64; (win_w as usize) * (win_h as usize) * spp];

        let cw = ifd.chunk_width.max(1);
        let ch = ifd.chunk_height.max(1);
        let chunks_across = ifd.width.div_ceil(cw);
        let chunks_down = ifd.height.div_ceil(ch);
        let chunks_per_plane = chunks_across * chunks_down;

        let cx_min = col0 / cw;
        let cx_max = (col0 + win_w - 1) / cw;
        let cy_min = row0 / ch;
        let cy_max = (row0 + win_h - 1) / ch;

        match ifd.planar {
            PlanarConfiguration::Chunky => {
                for cy in cy_min..=cy_max {
                    ctx.check_cancelled()?;
                    for cx in cx_min..=cx_max {
                        let chunk_idx = cy * chunks_across + cx;
                        let (data_w, data_h) = decoder.chunk_data_dimensions(chunk_idx);
                        let decoded = decoder.read_chunk(chunk_idx).map_err(map_tiff_err)?;
                        let f64_chunk = decoding_result_to_f64(&decoded);

                        let chunk_origin_x = cx * cw;
                        let chunk_origin_y = cy * ch;
                        let copy_x0 = col0.max(chunk_origin_x);
                        let copy_y0 = row0.max(chunk_origin_y);
                        let copy_x1 = (col0 + win_w).min(chunk_origin_x + data_w);
                        let copy_y1 = (row0 + win_h).min(chunk_origin_y + data_h);

                        for y in copy_y0..copy_y1 {
                            let sy = (y - chunk_origin_y) as usize;
                            let dy = (y - row0) as usize;
                            for x in copy_x0..copy_x1 {
                                let sx = (x - chunk_origin_x) as usize;
                                let dx = (x - col0) as usize;
                                let src_base = (sy * (data_w as usize) + sx) * spp;
                                let dst_base = (dy * (win_w as usize) + dx) * spp;
                                for b in 0..spp {
                                    if let Some(&v) = f64_chunk.get(src_base + b) {
                                        out[dst_base + b] = v;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            PlanarConfiguration::Planar => {
                for band in 0..spp {
                    for cy in cy_min..=cy_max {
                        ctx.check_cancelled()?;
                        for cx in cx_min..=cx_max {
                            let chunk_idx =
                                (band as u32) * chunks_per_plane + cy * chunks_across + cx;
                            let (data_w, data_h) = decoder.chunk_data_dimensions(chunk_idx);
                            let decoded = decoder.read_chunk(chunk_idx).map_err(map_tiff_err)?;
                            let f64_chunk = decoding_result_to_f64(&decoded);

                            let chunk_origin_x = cx * cw;
                            let chunk_origin_y = cy * ch;
                            let copy_x0 = col0.max(chunk_origin_x);
                            let copy_y0 = row0.max(chunk_origin_y);
                            let copy_x1 = (col0 + win_w).min(chunk_origin_x + data_w);
                            let copy_y1 = (row0 + win_h).min(chunk_origin_y + data_h);

                            for y in copy_y0..copy_y1 {
                                let sy = (y - chunk_origin_y) as usize;
                                let dy = (y - row0) as usize;
                                for x in copy_x0..copy_x1 {
                                    let sx = (x - chunk_origin_x) as usize;
                                    let dx = (x - col0) as usize;
                                    let src_idx = sy * (data_w as usize) + sx;
                                    let dst_idx = (dy * (win_w as usize) + dx) * spp + band;
                                    if let Some(&v) = f64_chunk.get(src_idx) {
                                        out[dst_idx] = v;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            other => {
                return Err(GsError::UnsupportedFormat {
                    format: format!("geotiff-planar-{other:?}"),
                    message: format!(
                        "GeoTIFF PlanarConfiguration '{other:?}' is not supported by the \
                         pure-Rust reader. Enable the 'gdal-ext' feature (gs-store-gdal) \
                         to read this raster."
                    ),
                });
            }
        }

        Ok(out)
    }

    async fn read_region(
        &self,
        ctx: &RequestContext,
        ifd: IfdSummary,
        col0: u32,
        row0: u32,
        win_w: u32,
        win_h: u32,
    ) -> GsResult<Vec<f64>> {
        let ctx_c = ctx.clone();
        match &self.source {
            CogSource::Local(path) => {
                let p = path.clone();
                tokio::task::spawn_blocking(move || {
                    let file = File::open(&p).map_err(|e| GsError::Store {
                        message: format!("failed to open GeoTIFF '{}': {e}", p.display()),
                    })?;
                    Self::read_region_sync(
                        &ctx_c,
                        BufReader::new(file),
                        &ifd,
                        col0,
                        row0,
                        win_w,
                        win_h,
                    )
                })
                .await
                .map_err(|e| GsError::internal(format!("GeoTIFF read task panicked: {e}")))?
            }
            CogSource::ObjectStore {
                store,
                path,
                total_len,
                block_cache,
            } => {
                let s = Arc::clone(store);
                let p = path.clone();
                let len = *total_len;
                let cache = block_cache.clone();
                let handle = tokio::runtime::Handle::current();
                tokio::task::spawn_blocking(move || {
                    let reader = ObjectStoreSeekReader::new(s, p, len, cache, handle);
                    Self::read_region_sync(&ctx_c, reader, &ifd, col0, row0, win_w, win_h)
                })
                .await
                .map_err(|e| GsError::internal(format!("COG object_store task panicked: {e}")))?
            }
        }
    }
}

/// Validate that the TIFF compression code is supported by our pure-Rust reader.
///
/// Emits a crystal-clear actionable message pointing users to `gdal-ext` (`gs-store-gdal`)
/// for LERC, ZSTD, WebP, JPEG2000, JPEG-XL, or other non-baseline formats (`R2`, `RAS-10`).
pub fn validate_supported_compression(code: u16) -> GsResult<()> {
    match CompressionMethod::from_u16_exhaustive(code) {
        CompressionMethod::None
        | CompressionMethod::LZW
        | CompressionMethod::Deflate
        | CompressionMethod::OldDeflate
        | CompressionMethod::PackBits
        | CompressionMethod::ModernJPEG => Ok(()),
        other => {
            let label = match code {
                COMPRESSION_LERC => "LERC",
                COMPRESSION_ZSTD => "ZSTD",
                COMPRESSION_WEBP => "WebP",
                COMPRESSION_JPEG2000 => "JPEG2000",
                COMPRESSION_JXL => "JPEG-XL",
                6 => "Old-Style JPEG",
                _ => match other {
                    CompressionMethod::ZSTD => "ZSTD",
                    CompressionMethod::WebP => "WebP",
                    CompressionMethod::JPEG => "Old-Style JPEG",
                    _ => "unknown/proprietary",
                },
            };
            Err(GsError::UnsupportedFormat {
                format: format!("geotiff-compression-{label}"),
                message: format!(
                    "GeoTIFF compression '{label}' (TIFF tag 259 = {code}) is not supported by \
                     the pure-Rust GeoTIFF/COG reader. Please enable the 'gdal-ext' feature \
                     (gs-store-gdal) to read this raster."
                ),
            })
        }
    }
}

fn map_tiff_err(err: TiffError) -> GsError {
    match err {
        TiffError::UnsupportedError(tiff::TiffUnsupportedError::UnsupportedCompressionMethod(
            m,
        )) => match validate_supported_compression(m.to_u16()) {
            Err(e) => e,
            Ok(()) => GsError::UnsupportedFormat {
                format: format!("geotiff-compression-{m:?}"),
                message: format!(
                    "GeoTIFF compression '{m:?}' is not supported by the pure-Rust reader. \
                         Enable the 'gdal-ext' feature (gs-store-gdal) to read this raster."
                ),
            },
        },
        TiffError::UnsupportedError(u) => GsError::UnsupportedFormat {
            format: "geotiff".to_owned(),
            message: format!(
                "GeoTIFF feature not supported by pure-Rust reader ({u:?}). \
                 Enable the 'gdal-ext' feature (gs-store-gdal) for full GDAL format coverage."
            ),
        },
        other => GsError::Store {
            message: format!("GeoTIFF decode error: {other}"),
        },
    }
}

fn inspect_tiff<R: Read + Seek>(
    reader: R,
    native_name: &str,
    prj_fallback: Option<&str>,
    worldfile_fallback: Option<AffineGeoTransform>,
) -> GsResult<(
    CoverageMetadata,
    AffineGeoTransform,
    IfdSummary,
    BTreeMap<usize, IfdSummary>,
)> {
    let mut decoder = Decoder::new(reader).map_err(map_tiff_err)?;

    let base_ifd = inspect_current_ifd(&mut decoder, 0)?;
    // Explicitly check compression upfront so LERC/ZSTD/WebP give an immediate clear gdal-ext error (`R2`)!
    validate_supported_compression(base_ifd.compression_code)?;

    let geo_transform = parse_geotransform(
        &mut decoder,
        base_ifd.width,
        base_ifd.height,
        worldfile_fallback,
    )?;
    let crs = parse_geokeys_crs(&mut decoder)
        .or_else(|| prj_fallback.and_then(detect_crs_from_prj))
        .unwrap_or_else(|| CrsRef::epsg(4326));
    let bounds = geo_transform
        .bounds(base_ifd.width, base_ifd.height)
        .ok_or_else(|| GsError::Store {
            message: format!("GeoTIFF '{native_name}' has invalid non-finite bounds"),
        })?;

    // Parse GDAL_NODATA (42113)
    let nodata = decoder
        .find_tag(Tag::GdalNodata)
        .ok()
        .flatten()
        .and_then(|v| v.into_string().ok())
        .and_then(|s| parse_nodata_string(&s));

    // Parse GDAL_METADATA XML (42112) (`RAS-06`)
    let gdal_meta = decoder
        .find_tag(Tag::Unknown(TAG_GDAL_METADATA))
        .ok()
        .flatten()
        .and_then(|v| v.into_string().ok())
        .map(|xml| parse_gdal_metadata_xml(&xml))
        .unwrap_or_default();

    let photometric = decoder
        .find_tag_unsigned::<u16>(Tag::PhotometricInterpretation)
        .ok()
        .flatten()
        .and_then(PhotometricInterpretation::from_u16)
        .unwrap_or(PhotometricInterpretation::BlackIsZero);

    let mut bands = Vec::with_capacity(base_ifd.samples_per_pixel);
    for b in 0..base_ifd.samples_per_pixel {
        let color_interpretation = match (photometric, base_ifd.samples_per_pixel, b) {
            (PhotometricInterpretation::RGB, _, 0) => ColorInterpretation::RedBand,
            (PhotometricInterpretation::RGB, _, 1) => ColorInterpretation::GreenBand,
            (PhotometricInterpretation::RGB, _, 2) => ColorInterpretation::BlueBand,
            (PhotometricInterpretation::RGB, n, 3) if n >= 4 => ColorInterpretation::AlphaBand,
            (PhotometricInterpretation::RGBPalette, _, 0) => ColorInterpretation::PaletteIndex,
            (
                PhotometricInterpretation::BlackIsZero | PhotometricInterpretation::WhiteIsZero,
                1,
                0,
            ) => ColorInterpretation::GrayIndex,
            (
                PhotometricInterpretation::BlackIsZero | PhotometricInterpretation::WhiteIsZero,
                2,
                0,
            ) => ColorInterpretation::GrayIndex,
            (
                PhotometricInterpretation::BlackIsZero | PhotometricInterpretation::WhiteIsZero,
                2,
                1,
            ) => ColorInterpretation::AlphaBand,
            _ => ColorInterpretation::Undefined,
        };
        let b_meta = gdal_meta.band_tags.get(&b);
        let default_name = match color_interpretation {
            ColorInterpretation::RedBand => "Red".to_owned(),
            ColorInterpretation::GreenBand => "Green".to_owned(),
            ColorInterpretation::BlueBand => "Blue".to_owned(),
            ColorInterpretation::AlphaBand => "Alpha".to_owned(),
            _ => format!("band_{}", b + 1),
        };
        let name = b_meta
            .and_then(|m| m.get("DESCRIPTION"))
            .cloned()
            .unwrap_or(default_name);
        let scale = b_meta
            .and_then(|m| m.get("SCALE"))
            .and_then(|s| s.parse().ok());
        let offset = b_meta
            .and_then(|m| m.get("OFFSET"))
            .and_then(|s| s.parse().ok());
        let min_value = b_meta
            .and_then(|m| m.get("STATISTICS_MINIMUM"))
            .and_then(|s| s.parse().ok());
        let max_value = b_meta
            .and_then(|m| m.get("STATISTICS_MAXIMUM"))
            .and_then(|s| s.parse().ok());

        bands.push(BandMetadata {
            index: b,
            name,
            data_type: base_ifd.data_type,
            nodata,
            scale,
            offset,
            color_interpretation,
            min_value,
            max_value,
            has_rat: false,
        });
    }

    // Walk remaining IFDs to discover pyramid overviews & internal masks (`RAS-01`, `RAS-05`)
    let mut overviews = Vec::new();
    let mut overview_ifds = BTreeMap::new();
    let mut has_internal_mask = false;
    let mut ifd_idx = 1usize;
    while decoder.more_images() {
        if decoder.next_image().is_err() {
            break;
        }
        if let Ok(summary) = inspect_current_ifd(&mut decoder, ifd_idx) {
            if summary.is_mask {
                has_internal_mask = true;
            } else if summary.width < base_ifd.width || summary.height < base_ifd.height {
                let level = overviews.len() + 1;
                let res_x = geo_transform.a.abs()
                    * (f64::from(base_ifd.width) / f64::from(summary.width.max(1)));
                let res_y = geo_transform.e.abs()
                    * (f64::from(base_ifd.height) / f64::from(summary.height.max(1)));
                overviews.push(OverviewMeta {
                    level,
                    width: summary.width,
                    height: summary.height,
                    res_x,
                    res_y,
                });
                overview_ifds.insert(level, summary);
            }
        }
        ifd_idx += 1;
    }

    let metadata = CoverageMetadata {
        native_name: native_name.to_owned(),
        crs,
        bounds,
        width: base_ifd.width,
        height: base_ifd.height,
        pixel_size_x: geo_transform.a.abs(),
        pixel_size_y: geo_transform.e.abs(),
        bands,
        overviews,
        has_internal_mask,
        dimensions: Vec::new(),
        metadata_tags: gdal_meta.dataset_tags,
    };

    Ok((metadata, geo_transform, base_ifd, overview_ifds))
}

fn inspect_current_ifd<R: Read + Seek>(
    decoder: &mut Decoder<R>,
    ifd_index: usize,
) -> GsResult<IfdSummary> {
    let (width, height) = decoder.dimensions().map_err(map_tiff_err)?;
    let compression_code = decoder
        .find_tag_unsigned::<u16>(Tag::Compression)
        .map_err(map_tiff_err)?
        .unwrap_or(1);
    let samples_per_pixel = usize::from(
        decoder
            .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)
            .map_err(map_tiff_err)?
            .unwrap_or(1),
    );
    let bits_per_sample = decoder
        .find_tag(Tag::BitsPerSample)
        .map_err(map_tiff_err)?
        .and_then(|v| v.into_u16_vec().ok())
        .and_then(|v| v.first().copied())
        .unwrap_or(8);
    let sample_format_raw = decoder
        .find_tag(Tag::SampleFormat)
        .map_err(map_tiff_err)?
        .and_then(|v| v.into_u16_vec().ok())
        .and_then(|v| v.first().copied())
        .unwrap_or(1);
    let sample_format = SampleFormat::from_u16_exhaustive(sample_format_raw);
    let data_type = map_raster_data_type(sample_format, bits_per_sample)?;

    let planar = decoder
        .find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
        .map_err(map_tiff_err)?
        .and_then(PlanarConfiguration::from_u16)
        .unwrap_or(PlanarConfiguration::Chunky);

    let subfile_type = decoder
        .find_tag_unsigned::<u32>(Tag::NewSubfileType)
        .ok()
        .flatten()
        .unwrap_or(0);
    let is_mask = (subfile_type & 4) != 0;

    let chunk_type = decoder.get_chunk_type();
    let (chunk_width, chunk_height) = decoder.chunk_dimensions();

    Ok(IfdSummary {
        ifd_index,
        width,
        height,
        samples_per_pixel,
        data_type,
        compression_code,
        planar,
        chunk_type,
        chunk_width,
        chunk_height,
        is_mask,
    })
}

fn map_raster_data_type(sf: SampleFormat, bits: u16) -> GsResult<RasterDataType> {
    match (sf, bits) {
        (SampleFormat::Uint, 8) => Ok(RasterDataType::UInt8),
        (SampleFormat::Int, 8) => Ok(RasterDataType::Int8),
        (SampleFormat::Uint, 16) => Ok(RasterDataType::UInt16),
        (SampleFormat::Int, 16) => Ok(RasterDataType::Int16),
        (SampleFormat::Uint, 32) => Ok(RasterDataType::UInt32),
        (SampleFormat::Int, 32) => Ok(RasterDataType::Int32),
        (SampleFormat::IEEEFP, 32) => Ok(RasterDataType::Float32),
        (SampleFormat::IEEEFP, 64) => Ok(RasterDataType::Float64),
        _ => Err(GsError::UnsupportedFormat {
            format: format!("tiff-sample-{sf:?}-{bits}bit"),
            message: format!(
                "GeoTIFF sample format {sf:?} with {bits} bits/sample is not supported by the \
                 pure-Rust COG reader; enable 'gdal-ext' (gs-store-gdal) to read this raster."
            ),
        }),
    }
}

fn parse_geotransform<R: Read + Seek>(
    decoder: &mut Decoder<R>,
    _width: u32,
    height: u32,
    worldfile_fallback: Option<AffineGeoTransform>,
) -> GsResult<AffineGeoTransform> {
    // 1. Check ModelTransformationTag (34264) — 4x4 affine matrix (16 doubles)
    if let Ok(Some(val)) = decoder.find_tag(Tag::ModelTransformationTag) {
        if let Ok(m) = val.into_f64_vec() {
            if m.len() >= 16 {
                return Ok(AffineGeoTransform {
                    a: m[0],
                    b: m[1],
                    c: m[3],
                    d: m[4],
                    e: m[5],
                    f: m[7],
                });
            }
        }
    }

    // 2. Check ModelPixelScaleTag (33550) + ModelTiepointTag (33922)
    let scale = decoder
        .find_tag(Tag::ModelPixelScaleTag)
        .ok()
        .flatten()
        .and_then(|v| v.into_f64_vec().ok());
    let tiepoint = decoder
        .find_tag(Tag::ModelTiepointTag)
        .ok()
        .flatten()
        .and_then(|v| v.into_f64_vec().ok());

    if let (Some(sc), Some(tp)) = (scale, tiepoint) {
        if sc.len() >= 2 && tp.len() >= 6 && sc[0] > 0.0 && sc[1] > 0.0 {
            let (i, j, x, y) = (tp[0], tp[1], tp[3], tp[4]);
            let origin_x = x - i * sc[0];
            let origin_y = y + j * sc[1];
            return Ok(AffineGeoTransform::north_up(
                origin_x, origin_y, sc[0], sc[1],
            ));
        }
    }

    // 3. Companion ESRI worldfile (.tfw/.wld) fallback when GeoTIFF tags are absent
    if let Some(gt) = worldfile_fallback {
        return Ok(gt);
    }

    // 4. Fallback pixel-space identity if unreferenced plain TIFF
    Ok(AffineGeoTransform::north_up(
        0.0,
        f64::from(height),
        1.0,
        1.0,
    ))
}

fn parse_geokeys_crs<R: Read + Seek>(decoder: &mut Decoder<R>) -> Option<CrsRef> {
    let dir = decoder
        .find_tag(Tag::GeoKeyDirectoryTag)
        .ok()
        .flatten()?
        .into_u16_vec()
        .ok()?;
    if dir.len() < 4 {
        return None;
    }
    let num_keys = usize::from(dir[3]);
    let mut projected_epsg: Option<u32> = None;
    let mut geographic_epsg: Option<u32> = None;

    for k in 0..num_keys {
        let base = 4 + k * 4;
        if base + 3 >= dir.len() {
            break;
        }
        let key_id = dir[base];
        let tiff_tag_loc = dir[base + 1];
        let count = dir[base + 2];
        let value_offset = dir[base + 3];
        if tiff_tag_loc == 0 && count == 1 {
            match key_id {
                // ProjectedCSTypeGeoKey (3072)
                3072 if value_offset != 32767 && value_offset > 0 => {
                    projected_epsg = Some(u32::from(value_offset));
                }
                // GeographicTypeGeoKey (2048)
                2048 if value_offset != 32767 && value_offset > 0 => {
                    geographic_epsg = Some(u32::from(value_offset));
                }
                _ => {}
            }
        }
    }

    projected_epsg.or(geographic_epsg).map(CrsRef::epsg)
}

fn parse_nodata_string(raw: &str) -> Option<f64> {
    let s = raw.trim().trim_end_matches('\0').trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    s.parse::<f64>().ok()
}

#[derive(Default)]
struct ParsedGdalMetadata {
    dataset_tags: BTreeMap<String, String>,
    band_tags: BTreeMap<usize, BTreeMap<String, String>>,
}

fn parse_gdal_metadata_xml(xml: &str) -> ParsedGdalMetadata {
    let mut out = ParsedGdalMetadata::default();
    let mut reader = XmlReader::from_str(xml);
    let mut current_name: Option<String> = None;
    let mut current_sample: Option<usize> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref().eq_ignore_ascii_case("Item") => {
                current_name = None;
                current_sample = None;
                for attr in e.attributes().flatten() {
                    let key: &str = attr.key.as_ref();
                    let val: &str = attr.value.as_ref();
                    if key.eq_ignore_ascii_case("name") {
                        current_name = Some(val.to_owned());
                    } else if key.eq_ignore_ascii_case("sample") {
                        current_sample = val.parse::<usize>().ok();
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(name) = current_name.take() {
                    let val = t.as_ref().trim().to_owned();
                    match current_sample {
                        Some(b) => {
                            out.band_tags.entry(b).or_default().insert(name, val);
                        }
                        None => {
                            out.dataset_tags.insert(name, val);
                        }
                    }
                }
            }
            Ok(Event::End(e)) if e.name().as_ref().eq_ignore_ascii_case("Item") => {
                current_name = None;
                current_sample = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn decoding_result_to_f64(res: &DecodingResult) -> Vec<f64> {
    match res {
        DecodingResult::U8(v) => v.iter().map(|&x| f64::from(x)).collect(),
        DecodingResult::U16(v) => v.iter().map(|&x| f64::from(x)).collect(),
        DecodingResult::U32(v) => v.iter().map(|&x| f64::from(x)).collect(),
        DecodingResult::U64(v) => v.iter().map(|&x| x as f64).collect(),
        DecodingResult::I8(v) => v.iter().map(|&x| f64::from(x)).collect(),
        DecodingResult::I16(v) => v.iter().map(|&x| f64::from(x)).collect(),
        DecodingResult::I32(v) => v.iter().map(|&x| f64::from(x)).collect(),
        DecodingResult::I64(v) => v.iter().map(|&x| x as f64).collect(),
        DecodingResult::F32(v) => v.iter().map(|&x| f64::from(x)).collect(),
        DecodingResult::F64(v) => v.clone(),
        DecodingResult::F16(v) => v.iter().map(|&x| f64::from(x.to_f32())).collect(),
    }
}

/// Seekable adapter over [`object_store::ObjectStore`] with 64 KiB cached Range blocks (`RAS-08`).
struct ObjectStoreSeekReader {
    store: Arc<dyn ObjectStore>,
    path: object_store::path::Path,
    total_len: u64,
    cache: Arc<DashMap<u64, bytes::Bytes>>,
    handle: tokio::runtime::Handle,
    pos: u64,
}

impl ObjectStoreSeekReader {
    fn new(
        store: Arc<dyn ObjectStore>,
        path: object_store::path::Path,
        total_len: u64,
        cache: Arc<DashMap<u64, bytes::Bytes>>,
        handle: tokio::runtime::Handle,
    ) -> Self {
        Self {
            store,
            path,
            total_len,
            cache,
            handle,
            pos: 0,
        }
    }

    fn fetch_block(&self, block_idx: u64) -> io::Result<bytes::Bytes> {
        if let Some(hit) = self.cache.get(&block_idx) {
            return Ok(hit.value().clone());
        }
        let start = block_idx.saturating_mul(OBJECT_STORE_BLOCK_SIZE);
        let end = start
            .saturating_add(OBJECT_STORE_BLOCK_SIZE)
            .min(self.total_len);
        if start >= end {
            return Ok(bytes::Bytes::new());
        }
        let store = Arc::clone(&self.store);
        let path = self.path.clone();
        let bytes = self.handle.block_on(async move {
            store
                .get_range(&path, start..end)
                .await
                .map_err(|e| io::Error::other(e.to_string()))
        })?;
        if self.cache.len() >= MAX_COG_CACHED_BLOCKS {
            self.cache.clear();
        }
        self.cache.insert(block_idx, bytes.clone());
        Ok(bytes)
    }
}

impl Read for ObjectStoreSeekReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.total_len {
            return Ok(0);
        }
        let block_idx = self.pos / OBJECT_STORE_BLOCK_SIZE;
        let offset = (self.pos % OBJECT_STORE_BLOCK_SIZE) as usize;
        let block = self.fetch_block(block_idx)?;
        if offset >= block.len() {
            return Ok(0);
        }
        let avail = &block[offset..];
        let n = buf.len().min(avail.len());
        buf[..n].copy_from_slice(&avail[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for ObjectStoreSeekReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(off) => i128::from(off),
            SeekFrom::Current(d) => i128::from(self.pos) + i128::from(d),
            SeekFrom::End(d) => i128::from(self.total_len) + i128::from(d),
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot seek before start of COG object",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

#[async_trait]
impl CoverageReader for GeoTiffCogReader {
    fn metadata(&self) -> &CoverageMetadata {
        &self.metadata
    }

    async fn read_window(
        &self,
        ctx: &RequestContext,
        plan: &RasterReadPlan,
    ) -> GsResult<RasterTileBuffer> {
        ctx.check_cancelled()?;
        if plan.out_width == 0 || plan.out_height == 0 {
            return Err(GsError::invalid_param(
                "dimensions",
                "output width and height must be positive",
            ));
        }

        let selected_bands: Vec<usize> = match &plan.bands {
            Some(list) => {
                for &b in list {
                    if b >= self.metadata.bands.len() {
                        return Err(GsError::invalid_param(
                            "bands",
                            format!(
                                "band index {b} out of range (coverage has {} band(s))",
                                self.metadata.bands.len()
                            ),
                        ));
                    }
                }
                list.clone()
            }
            None => (0..self.metadata.bands.len()).collect(),
        };

        let nodata_per_band: Vec<Option<f64>> =
            self.metadata.bands.iter().map(|b| b.nodata).collect();

        // Check overlap with coverage bounds
        let Some(overlap) = self.metadata.bounds.intersection(&plan.bbox) else {
            let empty =
                vec![
                    0.0;
                    (plan.out_width as usize) * (plan.out_height as usize) * selected_bands.len()
                ];
            return Ok(RasterTileBuffer {
                width: plan.out_width,
                height: plan.out_height,
                band_count: selected_bands.len(),
                bounds: plan.bbox,
                crs: self.metadata.crs.clone(),
                nodata: selected_bands
                    .iter()
                    .map(|&b| nodata_per_band.get(b).copied().flatten())
                    .collect(),
                data: crate::raster::f64_vec_to_sample_data(&empty, self.base_ifd.data_type),
                alpha_mask: Some(vec![
                    0u8;
                    (plan.out_width as usize) * (plan.out_height as usize)
                ]),
            });
        };

        // Pick optimal pyramid overview IFD (`SAPI-08`)
        let (ifd, transform) = match plan
            .select_overview(&self.metadata)
            .and_then(|lvl| self.overview_ifds.get(&lvl))
        {
            Some(ov) => (
                ov.clone(),
                self.geo_transform.for_overview(
                    self.base_ifd.width,
                    self.base_ifd.height,
                    ov.width,
                    ov.height,
                ),
            ),
            None => (self.base_ifd.clone(), self.geo_transform),
        };

        let _chunk_type = ifd.chunk_type;
        let corners = [
            transform.map_to_pixel(overlap.min_x, overlap.min_y),
            transform.map_to_pixel(overlap.max_x, overlap.min_y),
            transform.map_to_pixel(overlap.min_x, overlap.max_y),
            transform.map_to_pixel(overlap.max_x, overlap.max_y),
        ];
        let mut min_c = f64::INFINITY;
        let mut max_c = f64::NEG_INFINITY;
        let mut min_r = f64::INFINITY;
        let mut max_r = f64::NEG_INFINITY;
        for (c, r) in corners.into_iter().flatten() {
            min_c = min_c.min(c);
            max_c = max_c.max(c);
            min_r = min_r.min(r);
            max_r = max_r.max(r);
        }

        // Pad by 2 pixels for bilinear/bicubic interpolation borders
        let col0 =
            (min_c.floor() as i64 - 2).clamp(0, i64::from(ifd.width.saturating_sub(1))) as u32;
        let row0 =
            (min_r.floor() as i64 - 2).clamp(0, i64::from(ifd.height.saturating_sub(1))) as u32;
        let col1 =
            (max_c.ceil() as i64 + 2).clamp(i64::from(col0) + 1, i64::from(ifd.width)) as u32;
        let row1 =
            (max_r.ceil() as i64 + 2).clamp(i64::from(row0) + 1, i64::from(ifd.height)) as u32;
        let win_w = col1.saturating_sub(col0).max(1);
        let win_h = row1.saturating_sub(row0).max(1);

        let src_samples = self
            .read_region(ctx, ifd.clone(), col0, row0, win_w, win_h)
            .await?;

        resample_window(
            ctx,
            win_w,
            win_h,
            ifd.samples_per_pixel,
            &transform,
            col0,
            row0,
            &src_samples,
            &selected_bands,
            &nodata_per_band,
            ifd.data_type,
            plan.bbox,
            self.metadata.crs.clone(),
            plan.out_width,
            plan.out_height,
            plan.resampling,
            plan.acl_clip_geometry.as_ref(),
        )
    }

    async fn sample_point(
        &self,
        ctx: &RequestContext,
        coord_native: Coord<f64>,
        _dimensions: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>> {
        ctx.check_cancelled()?;
        let Some((fc, fr)) = self
            .geo_transform
            .map_to_pixel(coord_native.x, coord_native.y)
        else {
            return Ok(None);
        };
        let col_i = fc.floor() as i64;
        let row_i = fr.floor() as i64;
        if col_i < 0
            || row_i < 0
            || col_i >= i64::from(self.base_ifd.width)
            || row_i >= i64::from(self.base_ifd.height)
        {
            return Ok(None);
        }
        let col = col_i as u32;
        let row = row_i as u32;
        let samples = self
            .read_region(ctx, self.base_ifd.clone(), col, row, 1, 1)
            .await?;

        let mut values = Vec::with_capacity(self.metadata.bands.len());
        let mut band_names = Vec::with_capacity(self.metadata.bands.len());
        for (b, meta) in self.metadata.bands.iter().enumerate() {
            band_names.push(meta.name.clone());
            let raw = samples.get(b).copied();
            let val = raw.and_then(|v| {
                if is_nodata_value(v, meta.nodata) {
                    None
                } else {
                    Some(v)
                }
            });
            values.push(val);
        }

        Ok(Some(RasterPixelSample {
            coord: coord_native,
            col,
            row,
            band_names,
            values,
            rat_attributes: None,
        }))
    }
}

/// Factory for local GeoTIFF stores (`store_types::GEOTIFF`).
#[derive(Debug, Default, Clone, Copy)]
pub struct GeoTiffStoreFactory;

#[async_trait]
impl StoreFactory for GeoTiffStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("GeoTIFF Raster Store")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "GeoTIFF File Path".to_owned(),
                description: "Path to a local GeoTIFF (.tif/.tiff) raster file".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::GEOTIFF.to_owned(),
            display_name: "GeoTIFF".to_owned(),
            description: "Pure-Rust GeoTIFF coverage reader supporting strips, tiles, overviews, GeoKeys, NoData, and Deflate/LZW/PackBits".to_owned(),
            kind: StoreKind::Raster,
            capabilities: StoreCapabilities {
                raster_overviews: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![".tif".to_owned(), ".tiff".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "GeoTIFF 'path' is required"))?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        Ok(StoreHandle::Raster(Arc::new(GeoTiffCogReader::open_local(
            path,
        )?)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        self.validate_params(params)?;
        let start = Instant::now();
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let reader = GeoTiffCogReader::open_local(path)?;
        let m = reader.metadata();
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some("OGC-GeoTIFF-1.1".to_owned()),
            message: format!(
                "GeoTIFF '{}' ({}x{}, {} band(s), {} overview(s))",
                m.native_name,
                m.width,
                m.height,
                m.bands.len(),
                m.overviews.len()
            ),
            native_layer_count: Some(1),
        })
    }
}

/// Factory for Cloud-Optimized GeoTIFF (`store_types::COG`) supporting local & `object_store`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CogStoreFactory;

#[async_trait]
impl StoreFactory for CogStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) =
            JsonSchemaParamBuilder::new("Cloud-Optimized GeoTIFF (COG)")
                .field(ParamFieldDescriptor {
                    name: "path".to_owned(),
                    title: "Local Path or Object Path".to_owned(),
                    description: "Path to a local COG file or object_store path".to_owned(),
                    json_type: "string".to_owned(),
                    required: true,
                    secret: false,
                    default_value: None,
                    enum_values: Vec::new(),
                })
                .field(ParamFieldDescriptor {
                    name: "root_dir".to_owned(),
                    title: "Object Store Root Directory".to_owned(),
                    description:
                        "Optional local object_store root directory for Range-based access"
                            .to_owned(),
                    json_type: "string".to_owned(),
                    required: false,
                    secret: false,
                    default_value: None,
                    enum_values: Vec::new(),
                })
                .build();
        StoreFactoryDescriptor {
            type_id: store_types::COG.to_owned(),
            display_name: "Cloud-Optimized GeoTIFF (COG)".to_owned(),
            description: "Cloud-Optimized GeoTIFF reader with IFD overview selection and object_store Range block cache".to_owned(),
            kind: StoreKind::Raster,
            capabilities: StoreCapabilities {
                raster_overviews: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![".cog".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "COG 'path' is required"))?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        if let Some(root_dir) = params
            .get("root_dir")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let fs_store = object_store::local::LocalFileSystem::new_with_prefix(root_dir)
                .map_err(|e| GsError::Store {
                    message: format!("failed to open object_store root '{root_dir}': {e}"),
                })?;
            let obj_path = object_store::path::Path::from(path.as_str());
            let reader = GeoTiffCogReader::open_object_store(Arc::new(fs_store), obj_path).await?;
            return Ok(StoreHandle::Raster(Arc::new(reader)));
        }
        Ok(StoreHandle::Raster(Arc::new(GeoTiffCogReader::open_local(
            path,
        )?)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        let start = Instant::now();
        match self.open(ctx, params).await? {
            StoreHandle::Raster(r) => {
                let m = r.metadata();
                Ok(ConnectionTestResult {
                    ok: true,
                    latency_ms: start.elapsed().as_millis() as u64,
                    server_version: Some("COG-1.0".to_owned()),
                    message: format!(
                        "COG '{}' ready ({}x{}, {} overview(s))",
                        m.native_name,
                        m.width,
                        m.height,
                        m.overviews.len()
                    ),
                    native_layer_count: Some(1),
                })
            }
            _ => Err(GsError::internal("unexpected handle kind")),
        }
    }
}
