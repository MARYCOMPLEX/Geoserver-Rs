//! WorldFile (`.tfw`/`.pgw`/`.jgw`/`.gfw`/`.wfw`/`.wld`) + PNG/JPEG/GIF/WebP coverage reader (`RAS-13`).

use crate::common::{detect_crs_from_prj, extract_path_param};
use crate::raster::{resample_window, AffineGeoTransform, GeoTiffCogReader};
use crate::store_types;
use async_trait::async_trait;
use geo_types::Coord;
use gs_crs::CrsRef;
use gs_kernel::{GsError, GsResult, RequestContext};
use gs_store_api::{
    BandMetadata, ColorInterpretation, ConnectionTestResult, CoverageMetadata, CoverageReader,
    DimensionSlice, JsonSchemaParamBuilder, ParamFieldDescriptor, RasterDataType,
    RasterPixelSample, RasterReadPlan, RasterTileBuffer, StoreCapabilities, StoreFactory,
    StoreFactoryDescriptor, StoreHandle, StoreKind,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// Pure-Rust coverage reader for standard raster images paired with ESRI WorldFiles.
#[derive(Debug)]
pub struct WorldFileReader {
    image_path: PathBuf,
    worldfile_path: PathBuf,
    metadata: CoverageMetadata,
    geo_transform: AffineGeoTransform,
    /// Decoded band-interleaved `f64` samples (`width * height * bands`).
    samples: Vec<f64>,
}

impl WorldFileReader {
    /// Open a PNG/JPEG/GIF/WebP image with automatic companion worldfile & `.prj` discovery.
    pub fn open(image_path: impl AsRef<Path>, crs_override: Option<CrsRef>) -> GsResult<Self> {
        let img_path = image_path.as_ref().to_path_buf();
        if !img_path.exists() {
            return Err(GsError::not_found(
                "worldfile_image",
                img_path.display().to_string(),
            ));
        }

        let wf_path = find_worldfile(&img_path).ok_or_else(|| {
            GsError::not_found(
                "worldfile",
                format!(
                    "no companion .pgw/.jgw/.tfw/.wld found for '{}'",
                    img_path.display()
                ),
            )
        })?;
        let wf_text = fs::read_to_string(&wf_path).map_err(|e| GsError::Store {
            message: format!("failed to read worldfile '{}': {e}", wf_path.display()),
        })?;
        let geo_transform = parse_worldfile(&wf_text)?;

        let dyn_img = image::open(&img_path).map_err(|e| GsError::Store {
            message: format!("failed to decode image '{}': {e}", img_path.display()),
        })?;
        let width = dyn_img.width();
        let height = dyn_img.height();

        let (band_count, samples, color_interps) = match dyn_img {
            image::DynamicImage::ImageLuma8(gray) => (
                1usize,
                gray.as_raw().iter().map(|&b| f64::from(b)).collect(),
                vec![ColorInterpretation::GrayIndex],
            ),
            image::DynamicImage::ImageLumaA8(ga) => (
                2usize,
                ga.as_raw().iter().map(|&b| f64::from(b)).collect(),
                vec![
                    ColorInterpretation::GrayIndex,
                    ColorInterpretation::AlphaBand,
                ],
            ),
            image::DynamicImage::ImageRgb8(rgb) => (
                3usize,
                rgb.as_raw().iter().map(|&b| f64::from(b)).collect(),
                vec![
                    ColorInterpretation::RedBand,
                    ColorInterpretation::GreenBand,
                    ColorInterpretation::BlueBand,
                ],
            ),
            other => {
                let rgba = other.to_rgba8();
                (
                    4usize,
                    rgba.as_raw().iter().map(|&b| f64::from(b)).collect(),
                    vec![
                        ColorInterpretation::RedBand,
                        ColorInterpretation::GreenBand,
                        ColorInterpretation::BlueBand,
                        ColorInterpretation::AlphaBand,
                    ],
                )
            }
        };

        let crs = crs_override
            .or_else(|| {
                let prj = img_path.with_extension("prj");
                let prj_upper = img_path.with_extension("PRJ");
                fs::read_to_string(&prj)
                    .or_else(|_| fs::read_to_string(&prj_upper))
                    .ok()
                    .and_then(|wkt| detect_crs_from_prj(&wkt))
            })
            .unwrap_or_else(|| CrsRef::epsg(4326));

        let bounds = geo_transform
            .bounds(width, height)
            .ok_or_else(|| GsError::Store {
                message: format!("invalid worldfile bounds for '{}'", img_path.display()),
            })?;

        let native_name = img_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("worldfile")
            .to_owned();

        let bands: Vec<BandMetadata> = color_interps
            .into_iter()
            .enumerate()
            .map(|(idx, ci)| {
                let name = match ci {
                    ColorInterpretation::RedBand => "Red",
                    ColorInterpretation::GreenBand => "Green",
                    ColorInterpretation::BlueBand => "Blue",
                    ColorInterpretation::AlphaBand => "Alpha",
                    ColorInterpretation::GrayIndex => "Gray",
                    _ => "Band",
                }
                .to_owned();
                BandMetadata {
                    index: idx,
                    name,
                    data_type: RasterDataType::UInt8,
                    nodata: None,
                    scale: None,
                    offset: None,
                    color_interpretation: ci,
                    min_value: Some(0.0),
                    max_value: Some(255.0),
                    has_rat: false,
                }
            })
            .collect();

        debug_assert_eq!(bands.len(), band_count);

        let metadata = CoverageMetadata {
            native_name,
            crs,
            bounds,
            width,
            height,
            pixel_size_x: geo_transform.a.abs(),
            pixel_size_y: geo_transform.e.abs(),
            bands,
            overviews: Vec::new(),
            has_internal_mask: false,
            dimensions: Vec::new(),
            metadata_tags: BTreeMap::new(),
        };

        Ok(Self {
            image_path: img_path,
            worldfile_path: wf_path,
            metadata,
            geo_transform,
            samples,
        })
    }

    #[must_use]
    pub fn worldfile_path(&self) -> &Path {
        &self.worldfile_path
    }
}

/// Parse an ESRI 6-line world file (`A, D, B, E, C, F`) into an [`AffineGeoTransform`].
///
/// Per the ESRI WorldFile specification, lines 5 & 6 (`C`, `F`) are the **center** of the
/// upper-left pixel `(0, 0)`. We shift by `(-A/2 - B/2, -D/2 - E/2)` to obtain the exact
/// upper-left pixel corner origin matching GeoTIFF `RasterPixelIsArea`!
pub fn parse_worldfile(text: &str) -> GsResult<AffineGeoTransform> {
    let nums: Vec<f64> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(6)
        .map(|l| {
            l.parse::<f64>().map_err(|e| GsError::Store {
                message: format!("invalid numeric line '{l}' in worldfile: {e}"),
            })
        })
        .collect::<GsResult<_>>()?;

    if nums.len() < 6 {
        return Err(GsError::Store {
            message: format!(
                "worldfile must contain 6 affine parameters, found {}",
                nums.len()
            ),
        });
    }

    let (a, d, b, e, cx, cy) = (nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]);
    if !a.is_finite()
        || !d.is_finite()
        || !b.is_finite()
        || !e.is_finite()
        || !cx.is_finite()
        || !cy.is_finite()
    {
        return Err(GsError::Store {
            message: "worldfile contains non-finite affine coefficient".to_owned(),
        });
    }

    Ok(AffineGeoTransform {
        a,
        b,
        c: cx - 0.5 * a - 0.5 * b,
        d,
        e,
        f: cy - 0.5 * d - 0.5 * e,
    })
}

pub(crate) fn find_worldfile(image_path: &Path) -> Option<PathBuf> {
    let ext = image_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut candidates: Vec<String> = match ext.as_str() {
        "png" => vec!["pgw".into(), "pngw".into(), "wld".into()],
        "jpg" | "jpeg" => vec!["jgw".into(), "jpgw".into(), "jpegw".into(), "wld".into()],
        "tif" | "tiff" => vec!["tfw".into(), "tifw".into(), "tiffw".into(), "wld".into()],
        "gif" => vec!["gfw".into(), "gifw".into(), "wld".into()],
        "webp" => vec!["wpw".into(), "webpw".into(), "wld".into()],
        _ => vec!["wld".into()],
    };
    if !ext.is_empty() {
        candidates.push(format!("{ext}w"));
    }

    for cand_ext in candidates {
        let p = image_path.with_extension(&cand_ext);
        if p.exists() {
            return Some(p);
        }
        let upper = image_path.with_extension(cand_ext.to_ascii_uppercase());
        if upper.exists() {
            return Some(upper);
        }
    }
    None
}

#[async_trait]
impl CoverageReader for WorldFileReader {
    fn metadata(&self) -> &CoverageMetadata {
        &self.metadata
    }

    async fn read_window(
        &self,
        ctx: &RequestContext,
        plan: &RasterReadPlan,
    ) -> GsResult<RasterTileBuffer> {
        ctx.check_cancelled()?;
        let selected_bands: Vec<usize> = match &plan.bands {
            Some(list) => {
                for &b in list {
                    if b >= self.metadata.bands.len() {
                        return Err(GsError::invalid_param(
                            "bands",
                            format!("band index {b} out of range"),
                        ));
                    }
                }
                list.clone()
            }
            None => (0..self.metadata.bands.len()).collect(),
        };
        let nodata = vec![None; self.metadata.bands.len()];
        resample_window(
            ctx,
            self.metadata.width,
            self.metadata.height,
            self.metadata.bands.len(),
            &self.geo_transform,
            0,
            0,
            &self.samples,
            &selected_bands,
            &nodata,
            RasterDataType::UInt8,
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
        let ci = fc.floor() as i64;
        let ri = fr.floor() as i64;
        if ci < 0
            || ri < 0
            || ci >= i64::from(self.metadata.width)
            || ri >= i64::from(self.metadata.height)
        {
            return Ok(None);
        }
        let col = ci as u32;
        let row = ri as u32;
        let spp = self.metadata.bands.len();
        let base = ((row as usize) * (self.metadata.width as usize) + (col as usize)) * spp;
        let mut band_names = Vec::with_capacity(spp);
        let mut values = Vec::with_capacity(spp);
        for (b, bm) in self.metadata.bands.iter().enumerate() {
            band_names.push(bm.name.clone());
            values.push(self.samples.get(base + b).copied());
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

/// Factory for [`WorldFileReader`].
#[derive(Debug, Default, Clone, Copy)]
pub struct WorldFileStoreFactory;

#[async_trait]
impl StoreFactory for WorldFileStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("WorldFile Raster Image")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "Image File Path".to_owned(),
                description: "Path to a PNG, JPEG, GIF, or WebP image with a companion .pgw/.jgw/.tfw/.wld worldfile".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "crs".to_owned(),
                title: "Coordinate Reference System".to_owned(),
                description: "Optional CRS override (defaults to .prj sidecar or EPSG:4326)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::WORLDFILE.to_owned(),
            display_name: "WorldFile Image (PNG/JPEG)".to_owned(),
            description: "Georeferenced PNG/JPEG/WebP image reader using companion .pgw/.jgw/.tfw/.wld worldfiles".to_owned(),
            kind: StoreKind::Raster,
            capabilities: StoreCapabilities::default(),
            param_schema,
            secret_fields,
            file_extensions: vec![".png".to_owned(), ".jpg".to_owned(), ".jpeg".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "WorldFile image 'path' is required"))?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let crs = params
            .get("crs")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(CrsRef::parse)
            .transpose()?;
        match WorldFileReader::open(&path, crs) {
            Ok(reader) => Ok(StoreHandle::Raster(Arc::new(reader))),
            Err(err) => {
                let ext = Path::new(&path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase);
                if matches!(ext.as_deref(), Some("tif" | "tiff")) {
                    if let Ok(geotiff) = GeoTiffCogReader::open_local(&path) {
                        return Ok(StoreHandle::Raster(Arc::new(geotiff)));
                    }
                }
                Err(err)
            }
        }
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
        match WorldFileReader::open(&path, None) {
            Ok(reader) => Ok(ConnectionTestResult {
                ok: true,
                latency_ms: start.elapsed().as_millis() as u64,
                server_version: Some("ESRI-WorldFile".to_owned()),
                message: format!(
                    "WorldFile image '{}' ({}x{}) paired with '{}'",
                    reader.image_path.display(),
                    reader.metadata.width,
                    reader.metadata.height,
                    reader.worldfile_path.display()
                ),
                native_layer_count: Some(1),
            }),
            Err(err) => {
                let ext = Path::new(&path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase);
                if matches!(ext.as_deref(), Some("tif" | "tiff")) {
                    if let Ok(reader) = GeoTiffCogReader::open_local(&path) {
                        let m = reader.metadata();
                        return Ok(ConnectionTestResult {
                            ok: true,
                            latency_ms: start.elapsed().as_millis() as u64,
                            server_version: Some("OGC-GeoTIFF-WorldFile".to_owned()),
                            message: format!(
                                "TIFF WorldImage '{}' ({}x{}, {} band(s))",
                                m.native_name,
                                m.width,
                                m.height,
                                m.bands.len()
                            ),
                            native_layer_count: Some(1),
                        });
                    }
                }
                Err(err)
            }
        }
    }
}
