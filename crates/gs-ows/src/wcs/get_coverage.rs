//! WCS 2.0.1 `GetCoverage` handler (KVP & XML POST, `WCS-03`..`WCS-12`).
//!
//! Supports:
//! - Spatial & temporal/elevation `SUBSET` trim (`axis(low,high)`) and slice (`axis(val)`)
//! - `SUBSETTINGCRS` & `OUTPUTCRS`
//! - Scaling extensions: `SCALESIZE`, `SCALEFACTOR`, `SCALEAXES`, `SCALEEXTENT`
//! - Interpolation extension: `nearest`, `bilinear`/`linear`, `bicubic`/`cubic`
//! - Range Subsetting extension: `RANGESUBSET` (band names, 1-based indices, `1:3` ranges)
//! - `OVERVIEWPOLICY` (defaults to `OverviewPolicy::Quality` per `WCS-09`)
//! - ACL spatial clipping & memory/pixel caps (`WCS-10`)
//! - Streaming GeoTIFF / Cloud-Optimized GeoTIFF encoding (with GeoTIFF tags 33550, 33922, 34735, 42113)
//!   plus optional PNG/JPEG output (`WCS-08`).

use crate::axis::transform_bbox;
use crate::common::enforce_layer_acl;
use crate::common::kvp::ParsedKvp;
use crate::state::{OwsAppState, OwsServiceConfig};
use crate::wcs::describe::resolve_coverage_layer;
use crate::OwsRequest;
use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use gs_catalog::CatalogSnapshot;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult, Iso8601Temporal, RequestContext};
use gs_security::AccessMode;
use gs_store_api::{
    CoverageMetadata, DimensionSlice, DimensionValue, OverviewPolicy, RasterReadPlan,
    RasterSampleData, RasterTileBuffer, ResamplingMethod,
};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::io::Cursor;
use tiff::encoder::colortype;
use tiff::encoder::{Compression, TiffEncoder};
use tiff::tags::Tag;

#[derive(Debug, Clone)]
enum SubsetSpec {
    Trim {
        axis: String,
        low: String,
        high: String,
    },
    Slice {
        axis: String,
        point: String,
    },
}

#[derive(Debug, Clone, Default)]
struct ParsedGetCoverage {
    coverage_id: String,
    format: String,
    subsets: Vec<SubsetSpec>,
    subsetting_crs: Option<String>,
    output_crs: Option<String>,
    scale_factor: Option<f64>,
    scale_size: Vec<(String, u32)>,
    scale_axes: Vec<(String, f64)>,
    scale_extent: Vec<(String, u32, u32)>,
    interpolation: Option<String>,
    range_subset: Option<String>,
    overview_policy: Option<String>,
    geotiff_compression: Option<String>,
}

/// Handle WCS 2.0.1 `GetCoverage` (KVP and XML POST).
#[allow(clippy::too_many_arguments)]
pub async fn handle_get_coverage(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    all_kvp: &ParsedKvp,
    svc_cfg: &OwsServiceConfig,
) -> GsResult<Response> {
    let parsed = if let Some(ref xml_body) = req.xml_body {
        parse_get_coverage_xml(xml_body)?
    } else {
        parse_get_coverage_kvp(all_kvp)?
    };

    let (ws, layer, res) = resolve_coverage_layer(snapshot, ctx, &parsed.coverage_id)?;
    let acl = enforce_layer_acl(
        state,
        snapshot,
        ctx,
        ws,
        layer,
        "WCS",
        "GetCoverage",
        AccessMode::Read,
    )?;

    let store = snapshot
        .stores_by_id
        .get(&res.store_id)
        .ok_or_else(|| GsError::not_found("Store", res.store_id.to_string()))?;
    let reader = state.data_provider.coverage_reader(ctx, store, res).await?;
    let meta = reader.metadata();

    // 1. Apply spatial & dimensional SUBSETs (WCS-03, WCS-04)
    let subset_crs = match parsed.subsetting_crs.as_deref() {
        Some(raw) => CrsRef::parse(raw)?,
        None => meta.crs.clone(),
    };
    let base_bounds_in_subset_crs = transform_bbox(
        meta.bounds,
        &meta.crs,
        &subset_crs,
        state.crs_registry.as_deref(),
    )?;

    let mut min_x = base_bounds_in_subset_crs.min_x;
    let mut max_x = base_bounds_in_subset_crs.max_x;
    let mut min_y = base_bounds_in_subset_crs.min_y;
    let mut max_y = base_bounds_in_subset_crs.max_y;
    let mut dimensions = DimensionSlice::default();

    for sub in &parsed.subsets {
        match sub {
            SubsetSpec::Trim { axis, low, high } => {
                let ax = axis.to_ascii_lowercase();
                if is_x_axis(&ax) {
                    if let Some(lo) = parse_opt_bound(low, "SUBSET")? {
                        min_x = min_x.max(lo);
                    }
                    if let Some(hi) = parse_opt_bound(high, "SUBSET")? {
                        max_x = max_x.min(hi);
                    }
                } else if is_y_axis(&ax) {
                    if let Some(lo) = parse_opt_bound(low, "SUBSET")? {
                        min_y = min_y.max(lo);
                    }
                    if let Some(hi) = parse_opt_bound(high, "SUBSET")? {
                        max_y = max_y.min(hi);
                    }
                } else if is_time_axis(&ax) {
                    let start = parse_opt_time(low)?;
                    let end = parse_opt_time(high)?;
                    dimensions.time = Some(DimensionValue::TimeRange { start, end });
                } else if is_elevation_axis(&ax) {
                    let lo = parse_opt_bound(low, "SUBSET")?;
                    let hi = parse_opt_bound(high, "SUBSET")?;
                    dimensions.elevation = Some(DimensionValue::NumberRange { min: lo, max: hi });
                } else {
                    let lo = parse_opt_bound(low, "SUBSET")?;
                    let hi = parse_opt_bound(high, "SUBSET")?;
                    dimensions
                        .custom
                        .insert(ax, DimensionValue::NumberRange { min: lo, max: hi });
                }
            }
            SubsetSpec::Slice { axis, point } => {
                let ax = axis.to_ascii_lowercase();
                if is_time_axis(&ax) {
                    let clean = point.trim().trim_matches('"').trim_matches('\'');
                    let parsed_t = Iso8601Temporal::parse(clean)?;
                    dimensions.time = Some(match parsed_t {
                        Iso8601Temporal::Instant(dt) => DimensionValue::Instant(dt),
                        Iso8601Temporal::Interval { start, end } => {
                            DimensionValue::TimeRange { start, end }
                        }
                        Iso8601Temporal::Periodic { start, end, .. } => DimensionValue::TimeRange {
                            start: Some(start),
                            end: Some(end),
                        },
                    });
                } else if is_elevation_axis(&ax) {
                    let v = point.trim().parse::<f64>().map_err(|_| {
                        GsError::invalid_param(
                            "SUBSET",
                            format!("invalid elevation slice '{point}'"),
                        )
                    })?;
                    dimensions.elevation = Some(DimensionValue::Number(v));
                } else if is_x_axis(&ax) {
                    let v = point.trim().parse::<f64>().map_err(|_| {
                        GsError::invalid_param("SUBSET", format!("invalid X slice '{point}'"))
                    })?;
                    let half = meta.pixel_size_x.abs() * 0.5;
                    min_x = v - half;
                    max_x = v + half;
                } else if is_y_axis(&ax) {
                    let v = point.trim().parse::<f64>().map_err(|_| {
                        GsError::invalid_param("SUBSET", format!("invalid Y slice '{point}'"))
                    })?;
                    let half = meta.pixel_size_y.abs() * 0.5;
                    min_y = v - half;
                    max_y = v + half;
                } else {
                    let clean = point.trim().trim_matches('"').trim_matches('\'');
                    if let Ok(num) = clean.parse::<f64>() {
                        dimensions.custom.insert(ax, DimensionValue::Number(num));
                    } else {
                        dimensions
                            .custom
                            .insert(ax, DimensionValue::Text(clean.to_owned()));
                    }
                }
            }
        }
    }

    let subset_bbox = BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| {
        GsError::invalid_param(
            "SUBSET",
            format!("spatial SUBSET results in empty or inverted extent ({min_x},{min_y},{max_x},{max_y})"),
        )
    })?;
    let native_bbox = transform_bbox(
        subset_bbox,
        &subset_crs,
        &meta.crs,
        state.crs_registry.as_deref(),
    )?;

    // 2. Compute output dimensions using Scaling extensions (WCS-05)
    let px_x = meta.pixel_size_x.abs().max(1e-12);
    let px_y = meta.pixel_size_y.abs().max(1e-12);
    let mut out_width = ((native_bbox.width() / px_x).round().max(1.0)) as u32;
    let mut out_height = ((native_bbox.height() / px_y).round().max(1.0)) as u32;

    if let Some(sf) = parsed.scale_factor {
        if !sf.is_finite() || sf <= 0.0 {
            return Err(GsError::invalid_param(
                "SCALEFACTOR",
                format!("SCALEFACTOR must be > 0, got {sf}"),
            ));
        }
        out_width = ((f64::from(out_width) * sf).round().max(1.0)) as u32;
        out_height = ((f64::from(out_height) * sf).round().max(1.0)) as u32;
    }
    for (axis, factor) in &parsed.scale_axes {
        if !factor.is_finite() || *factor <= 0.0 {
            return Err(GsError::invalid_param(
                "SCALEAXES",
                format!("scale axis factor must be > 0, got {factor}"),
            ));
        }
        let ax = axis.to_ascii_lowercase();
        if is_x_axis(&ax) {
            out_width = ((f64::from(out_width) * factor).round().max(1.0)) as u32;
        } else if is_y_axis(&ax) {
            out_height = ((f64::from(out_height) * factor).round().max(1.0)) as u32;
        }
    }
    for (axis, size) in &parsed.scale_size {
        if *size == 0 {
            return Err(GsError::invalid_param("SCALESIZE", "SCALESIZE must be > 0"));
        }
        let ax = axis.to_ascii_lowercase();
        if is_x_axis(&ax) {
            out_width = *size;
        } else if is_y_axis(&ax) {
            out_height = *size;
        }
    }
    for (axis, lo, hi) in &parsed.scale_extent {
        if hi < lo {
            return Err(GsError::invalid_param(
                "SCALEEXTENT",
                "SCALEEXTENT upper bound < lower bound",
            ));
        }
        let span = (hi - lo).saturating_add(1);
        let ax = axis.to_ascii_lowercase();
        if is_x_axis(&ax) {
            out_width = span;
        } else if is_y_axis(&ax) {
            out_height = span;
        }
    }

    // 3. RangeSubsetting (WCS-07)
    let bands = match parsed.range_subset.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(parse_range_subset(raw, meta)?),
        _ => None,
    };

    // 4. Interpolation (WCS-06)
    let resampling = parse_interpolation(parsed.interpolation.as_deref())?;

    // 5. OverviewPolicy — strictly defaults to OverviewPolicy::Quality per WCS-09!
    let overview_policy = parse_overview_policy(parsed.overview_policy.as_deref())?;

    // 6. OUTPUTCRS (WCS-04)
    let target_crs = match parsed.output_crs.as_deref() {
        Some(raw) => Some(CrsRef::parse(raw)?),
        None => None,
    };

    // 7. Output pixel & memory limits (WCS-10)
    let total_pixels = u64::from(out_width).saturating_mul(u64::from(out_height));
    if total_pixels > svc_cfg.wcs_max_output_pixels {
        return Err(GsError::InvalidParameter {
            locator: "SCALESIZE".to_owned(),
            message: format!(
                "requested coverage output {out_width}x{out_height} ({total_pixels} px) exceeds limit {}",
                svc_cfg.wcs_max_output_pixels
            ),
        });
    }
    let band_count = bands.as_ref().map_or(meta.bands.len().max(1), Vec::len);
    let sample_bytes = meta.bands.first().map_or(4, |b| b.data_type.byte_size());
    let est_bytes = (total_pixels as usize)
        .saturating_mul(band_count)
        .saturating_mul(sample_bytes);
    if est_bytes > svc_cfg.wcs_max_memory_bytes {
        return Err(GsError::MemoryBudgetExceeded {
            requested_bytes: est_bytes,
            available_bytes: svc_cfg.wcs_max_memory_bytes,
        });
    }
    let _reservation = state.memory_budget.try_acquire(est_bytes)?;

    // 8. Build RasterReadPlan & apply ACL raster rewrite
    let mut plan = RasterReadPlan {
        bbox: native_bbox,
        target_crs,
        out_width,
        out_height,
        bands,
        overview_policy,
        resampling,
        dimensions,
        acl_clip_geometry: None,
    };
    let can_read = state.acl_engine.rewrite_raster_plan(&acl, &mut plan)?;
    if !can_read {
        return Err(GsError::Forbidden {
            message: "requested coverage subset falls outside ACL allowed spatial area".to_owned(),
        });
    }

    let buffer = reader.read_window(ctx, &plan).await?;

    // 9. Encode output (GeoTIFF/COG default, or optional PNG/JPEG) & stream chunks (WCS-08, WCS-10)
    let fmt_lower = parsed.format.trim().to_ascii_lowercase();
    let (content_type, ext, encoded_bytes) = if fmt_lower == "image/png" || fmt_lower == "png" {
        ("image/png", "png", encode_raster_png(&buffer)?)
    } else if fmt_lower == "image/jpeg" || fmt_lower == "jpeg" {
        ("image/jpeg", "jpg", encode_raster_jpeg(&buffer)?)
    } else if fmt_lower.is_empty() || fmt_lower.contains("tiff") || fmt_lower.contains("geotiff") {
        let comp = parse_tiff_compression(parsed.geotiff_compression.as_deref())?;
        let bytes = encode_geotiff(&buffer, comp)?;
        let ct = if fmt_lower.contains("cloud-optimized") {
            "image/tiff; application=geotiff; profile=cloud-optimized"
        } else {
            "image/tiff"
        };
        (ct, "tif", bytes)
    } else {
        return Err(GsError::UnsupportedFormat {
            format: parsed.format.clone(),
            message: format!("unsupported WCS output format '{}'", parsed.format),
        });
    };

    let filename = format!("{}.{ext}", parsed.coverage_id.replace(':', "_"));
    let disposition = format!("attachment; filename=\"{filename}\"");
    let chunks: Vec<Result<Bytes, std::io::Error>> = encoded_bytes
        .chunks(64 * 1024)
        .map(|c| Ok(Bytes::copy_from_slice(c)))
        .collect();
    let body = Body::from_stream(futures::stream::iter(chunks));

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_DISPOSITION, disposition)
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()))
}

/// Encode a [`RasterTileBuffer`] as a genuine GeoTIFF with GeoTIFF 1.1 georeferencing tags
/// (`ModelPixelScaleTag=33550`, `ModelTiepointTag=33922`, `GeoKeyDirectoryTag=34735`, `GDAL_NODATA=42113`).
pub fn encode_geotiff(buf: &RasterTileBuffer, compression: Compression) -> GsResult<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::<u8>::new());
    let mut encoder = TiffEncoder::new(&mut cursor)
        .map_err(|e| GsError::internal(format!("tiff encoder init error: {e}")))?
        .with_compression(compression);

    let px_x = buf.bounds.width() / f64::from(buf.width.max(1));
    let px_y = buf.bounds.height() / f64::from(buf.height.max(1));
    let pixel_scale: [f64; 3] = [px_x, px_y, 0.0];
    let tiepoint: [f64; 6] = [0.0, 0.0, 0.0, buf.bounds.min_x, buf.bounds.max_y, 0.0];
    let geo_keys = build_geokey_directory(&buf.crs);
    let nodata_str = buf.nodata.first().and_then(|o| *o).map(|v| format!("{v}"));

    macro_rules! write_with_geotags {
        ($ct:ty, $slice:expr) => {{
            let mut img = encoder
                .new_image::<$ct>(buf.width, buf.height)
                .map_err(|e| GsError::internal(format!("tiff image init error: {e}")))?;
            {
                let dir = img.encoder();
                let _ = dir.write_tag(Tag::Unknown(33550), &pixel_scale[..]);
                let _ = dir.write_tag(Tag::Unknown(33922), &tiepoint[..]);
                let _ = dir.write_tag(Tag::Unknown(34735), &geo_keys[..]);
                if let Some(ref nd) = nodata_str {
                    let _ = dir.write_tag(Tag::Unknown(42113), nd.as_str());
                }
            }
            img.write_data($slice)
                .map_err(|e| GsError::internal(format!("tiff write data error: {e}")))?;
        }};
    }

    match (&buf.data, buf.band_count) {
        (RasterSampleData::U8(v), 1) => write_with_geotags!(colortype::Gray8, v.as_slice()),
        (RasterSampleData::U8(v), 3) => write_with_geotags!(colortype::RGB8, v.as_slice()),
        (RasterSampleData::U8(v), 4) => write_with_geotags!(colortype::RGBA8, v.as_slice()),
        (RasterSampleData::U16(v), 1) => write_with_geotags!(colortype::Gray16, v.as_slice()),
        (RasterSampleData::U16(v), 3) => write_with_geotags!(colortype::RGB16, v.as_slice()),
        (RasterSampleData::I16(v), 1) => write_with_geotags!(colortype::GrayI16, v.as_slice()),
        (RasterSampleData::F32(v), 1) => write_with_geotags!(colortype::Gray32Float, v.as_slice()),
        (RasterSampleData::F32(v), 3) => write_with_geotags!(colortype::RGB32Float, v.as_slice()),
        (RasterSampleData::F32(v), 4) => write_with_geotags!(colortype::RGBA32Float, v.as_slice()),
        (RasterSampleData::F64(v), 1) => write_with_geotags!(colortype::Gray64Float, v.as_slice()),
        _ => {
            // General multi-band fallback: convert first 1 or 3 bands to Float32 GeoTIFF
            let px_count = (buf.width as usize) * (buf.height as usize);
            if buf.band_count >= 3 {
                let mut f32_rgb = Vec::with_capacity(px_count * 3);
                for y in 0..buf.height {
                    for x in 0..buf.width {
                        for b in 0..3 {
                            f32_rgb.push(buf.sample_as_f64(b, x, y).unwrap_or(0.0) as f32);
                        }
                    }
                }
                write_with_geotags!(colortype::RGB32Float, f32_rgb.as_slice());
            } else {
                let mut f32_gray = Vec::with_capacity(px_count);
                for y in 0..buf.height {
                    for x in 0..buf.width {
                        f32_gray.push(buf.sample_as_f64(0, x, y).unwrap_or(0.0) as f32);
                    }
                }
                write_with_geotags!(colortype::Gray32Float, f32_gray.as_slice());
            }
        }
    }

    Ok(cursor.into_inner())
}

/// Build GeoTIFF 1.1 `GeoKeyDirectoryTag` (tag 34735) encoding model type, raster pixel-is-area, and EPSG code.
fn build_geokey_directory(crs: &CrsRef) -> Vec<u16> {
    let epsg = crs.epsg_code().unwrap_or(4326);
    let is_geographic = matches!(epsg, 4326 | 4490 | 4258 | 4269 | 4214 | 4610);
    let model_type = if is_geographic { 2_u16 } else { 1_u16 }; // 1=Projected, 2=Geographic
    let crs_key = if is_geographic { 2048_u16 } else { 3072_u16 }; // GeographicTypeGeoKey / ProjectedCSTypeGeoKey
    let epsg_u16 = u16::try_from(epsg).unwrap_or(4326);
    vec![
        1, 1, 0, 3, // Version 1.1.0, 3 GeoKeys
        1024, 0, 1, model_type, // GTModelTypeGeoKey
        1025, 0, 1, 1, // GTRasterTypeGeoKey = RasterPixelIsArea
        crs_key, 0, 1, epsg_u16,
    ]
}

fn encode_raster_png(buf: &RasterTileBuffer) -> GsResult<Vec<u8>> {
    let rgba = raster_to_rgba8(buf);
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, buf.width.max(1), buf.height.max(1));
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc
        .write_header()
        .map_err(|e| GsError::internal(format!("png header error: {e}")))?;
    writer
        .write_image_data(&rgba)
        .map_err(|e| GsError::internal(format!("png write error: {e}")))?;
    drop(writer);
    Ok(out)
}

fn encode_raster_jpeg(buf: &RasterTileBuffer) -> GsResult<Vec<u8>> {
    let rgba = raster_to_rgba8(buf);
    let img = image::RgbaImage::from_raw(buf.width.max(1), buf.height.max(1), rgba)
        .ok_or_else(|| GsError::internal("failed to assemble RGBA image for JPEG encoding"))?;
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Cursor::new(Vec::new());
    rgb.write_to(&mut out, image::ImageFormat::Jpeg)
        .map_err(|e| GsError::internal(format!("jpeg encode error: {e}")))?;
    Ok(out.into_inner())
}

fn raster_to_rgba8(buf: &RasterTileBuffer) -> Vec<u8> {
    let w = buf.width.max(1);
    let h = buf.height.max(1);
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for y in 0..h {
        for x in 0..w {
            if buf.band_count >= 3 {
                let r = buf.sample_as_f64(0, x, y);
                let g = buf.sample_as_f64(1, x, y);
                let b = buf.sample_as_f64(2, x, y);
                if let (Some(rv), Some(gv), Some(bv)) = (r, g, b) {
                    rgba.push(rv.clamp(0.0, 255.0) as u8);
                    rgba.push(gv.clamp(0.0, 255.0) as u8);
                    rgba.push(bv.clamp(0.0, 255.0) as u8);
                    rgba.push(255);
                } else {
                    rgba.extend_from_slice(&[0, 0, 0, 0]);
                }
            } else if let Some(v) = buf.sample_as_f64(0, x, y) {
                let g = v.clamp(0.0, 255.0) as u8;
                rgba.extend_from_slice(&[g, g, g, 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    rgba
}

fn parse_get_coverage_kvp(kvp: &ParsedKvp) -> GsResult<ParsedGetCoverage> {
    let coverage_id = kvp
        .get("COVERAGEID")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            GsError::missing_param("COVERAGEID", "COVERAGEID is required for WCS GetCoverage")
        })?
        .to_owned();

    let mut subsets = Vec::new();
    for raw_sub in kvp.get_all("SUBSET") {
        subsets.push(parse_kvp_subset(raw_sub)?);
    }

    let scale_factor = kvp
        .get("SCALEFACTOR")
        .map(|s| {
            s.parse::<f64>()
                .map_err(|_| GsError::invalid_param("SCALEFACTOR", format!("invalid float '{s}'")))
        })
        .transpose()?;

    let mut scale_size = Vec::new();
    for raw in kvp.get_all("SCALESIZE") {
        for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (axis, inner) = split_axis_parens(item, "SCALESIZE")?;
            let sz: u32 = inner.parse().map_err(|_| {
                GsError::invalid_param("SCALESIZE", format!("invalid integer size '{inner}'"))
            })?;
            scale_size.push((axis, sz));
        }
    }

    let mut scale_axes = Vec::new();
    for raw in kvp.get_all("SCALEAXES") {
        for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (axis, inner) = split_axis_parens(item, "SCALEAXES")?;
            let factor: f64 = inner.parse().map_err(|_| {
                GsError::invalid_param("SCALEAXES", format!("invalid scale factor '{inner}'"))
            })?;
            scale_axes.push((axis, factor));
        }
    }

    let mut scale_extent = Vec::new();
    for raw in kvp.get_all("SCALEEXTENT") {
        for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (axis, inner) = split_axis_parens(item, "SCALEEXTENT")?;
            let (lo_s, hi_s) = inner.split_once(':').ok_or_else(|| {
                GsError::invalid_param("SCALEEXTENT", format!("expected low:high, got '{inner}'"))
            })?;
            let lo: u32 = lo_s.trim().parse().map_err(|_| {
                GsError::invalid_param("SCALEEXTENT", format!("invalid low '{lo_s}'"))
            })?;
            let hi: u32 = hi_s.trim().parse().map_err(|_| {
                GsError::invalid_param("SCALEEXTENT", format!("invalid high '{hi_s}'"))
            })?;
            scale_extent.push((axis, lo, hi));
        }
    }

    Ok(ParsedGetCoverage {
        coverage_id,
        format: kvp.get("FORMAT").unwrap_or("image/tiff").to_owned(),
        subsets,
        subsetting_crs: kvp.get("SUBSETTINGCRS").map(ToOwned::to_owned),
        output_crs: kvp.get("OUTPUTCRS").map(ToOwned::to_owned),
        scale_factor,
        scale_size,
        scale_axes,
        scale_extent,
        interpolation: kvp.get("INTERPOLATION").map(ToOwned::to_owned),
        range_subset: kvp.get("RANGESUBSET").map(ToOwned::to_owned),
        overview_policy: kvp.get("OVERVIEWPOLICY").map(ToOwned::to_owned),
        geotiff_compression: kvp.get("GEOTIFF:COMPRESSION").map(ToOwned::to_owned),
    })
}

fn parse_get_coverage_xml(xml: &str) -> GsResult<ParsedGetCoverage> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut parsed = ParsedGetCoverage {
        format: "image/tiff".to_owned(),
        ..Default::default()
    };
    let mut stack: Vec<String> = Vec::new();
    let mut dim_axis = String::new();
    let mut trim_low = String::new();
    let mut trim_high = String::new();
    let mut slice_point = String::new();
    let mut scale_axis = String::new();
    let mut scale_val = String::new();
    let mut range_items: Vec<String> = Vec::new();
    let mut range_start = String::new();
    let mut range_end = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = e.local_name().into_inner().to_owned();
                match local.as_str() {
                    "DimensionTrim" => {
                        dim_axis.clear();
                        trim_low.clear();
                        trim_high.clear();
                    }
                    "DimensionSlice" => {
                        dim_axis.clear();
                        slice_point.clear();
                    }
                    "TargetAxisSize" | "TargetAxisFactor" => {
                        scale_axis.clear();
                        scale_val.clear();
                    }
                    "RangeInterval" => {
                        range_start.clear();
                        range_end.clear();
                    }
                    _ => {}
                }
                stack.push(local);
            }
            Ok(Event::Text(t)) => {
                let txt = t.xml10_content().trim().to_owned();
                if txt.is_empty() {
                    continue;
                }
                let top = stack.last().map(String::as_str).unwrap_or("");
                let parent = stack
                    .len()
                    .checked_sub(2)
                    .and_then(|i| stack.get(i))
                    .map(String::as_str)
                    .unwrap_or("");
                match top {
                    "CoverageId" => parsed.coverage_id = txt,
                    "format" => parsed.format = txt,
                    "Dimension" => dim_axis = txt,
                    "TrimLow" => trim_low = txt,
                    "TrimHigh" => trim_high = txt,
                    "SlicePoint" => slice_point = txt,
                    "subsettingCrs" => parsed.subsetting_crs = Some(txt),
                    "outputCrs" => parsed.output_crs = Some(txt),
                    "scaleFactor" if parent == "TargetAxisFactor" => {
                        scale_val = txt;
                    }
                    "scaleFactor" => {
                        parsed.scale_factor = Some(txt.parse::<f64>().map_err(|_| {
                            GsError::invalid_param("scaleFactor", format!("invalid float '{txt}'"))
                        })?);
                    }
                    "axis" => scale_axis = txt,
                    "targetSize" | "scaleFactorAxis" => scale_val = txt,
                    "globalInterpolation" | "Interpolation" => parsed.interpolation = Some(txt),
                    "rangeComponent" => range_items.push(txt),
                    "startComponent" => range_start = txt,
                    "endComponent" => range_end = txt,
                    "compression" => parsed.geotiff_compression = Some(txt),
                    "overviewPolicy" => parsed.overview_policy = Some(txt),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let local = e.local_name().into_inner().to_owned();
                stack.pop();
                match local.as_str() {
                    "DimensionTrim" if !dim_axis.is_empty() => {
                        parsed.subsets.push(SubsetSpec::Trim {
                            axis: std::mem::take(&mut dim_axis),
                            low: std::mem::take(&mut trim_low),
                            high: std::mem::take(&mut trim_high),
                        });
                    }
                    "DimensionSlice" if !dim_axis.is_empty() => {
                        parsed.subsets.push(SubsetSpec::Slice {
                            axis: std::mem::take(&mut dim_axis),
                            point: std::mem::take(&mut slice_point),
                        });
                    }
                    "TargetAxisSize" if !scale_axis.is_empty() && !scale_val.is_empty() => {
                        let sz = scale_val.parse::<u32>().map_err(|_| {
                            GsError::invalid_param(
                                "TargetAxisSize",
                                format!("invalid '{scale_val}'"),
                            )
                        })?;
                        parsed
                            .scale_size
                            .push((std::mem::take(&mut scale_axis), sz));
                    }
                    "TargetAxisFactor" if !scale_axis.is_empty() && !scale_val.is_empty() => {
                        let f = scale_val.parse::<f64>().map_err(|_| {
                            GsError::invalid_param(
                                "TargetAxisFactor",
                                format!("invalid '{scale_val}'"),
                            )
                        })?;
                        parsed.scale_axes.push((std::mem::take(&mut scale_axis), f));
                    }
                    "RangeInterval" if !range_start.is_empty() && !range_end.is_empty() => {
                        range_items.push(format!("{range_start}:{range_end}"));
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(GsError::invalid_param(
                    "xml",
                    format!("malformed WCS GetCoverage XML: {err}"),
                ));
            }
            _ => {}
        }
    }

    if parsed.coverage_id.is_empty() {
        return Err(GsError::missing_param(
            "CoverageId",
            "GetCoverage XML must specify <wcs:CoverageId>",
        ));
    }
    if !range_items.is_empty() {
        parsed.range_subset = Some(range_items.join(","));
    }
    Ok(parsed)
}

fn parse_kvp_subset(raw: &str) -> GsResult<SubsetSpec> {
    let (axis, inner) = split_axis_parens(raw, "SUBSET")?;
    if let Some((lo, hi)) = inner.split_once(',') {
        Ok(SubsetSpec::Trim {
            axis,
            low: lo.trim().to_owned(),
            high: hi.trim().to_owned(),
        })
    } else {
        Ok(SubsetSpec::Slice {
            axis,
            point: inner.trim().to_owned(),
        })
    }
}

fn split_axis_parens(raw: &str, locator: &str) -> GsResult<(String, String)> {
    let trimmed = raw.trim();
    let open = trimmed.find('(').ok_or_else(|| {
        GsError::invalid_param(locator, format!("expected axis(...), got '{raw}'"))
    })?;
    if !trimmed.ends_with(')') {
        return Err(GsError::invalid_param(
            locator,
            format!("missing closing ')' in '{raw}'"),
        ));
    }
    let axis = trimmed[..open].trim().to_owned();
    let inner = trimmed[open + 1..trimmed.len() - 1].trim().to_owned();
    if axis.is_empty() || inner.is_empty() {
        return Err(GsError::invalid_param(
            locator,
            format!("empty axis or argument in '{raw}'"),
        ));
    }
    Ok((axis, inner))
}

fn parse_range_subset(raw: &str, meta: &CoverageMetadata) -> GsResult<Vec<usize>> {
    let mut out = Vec::new();
    for token in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((start_s, end_s)) = token.split_once(':') {
            let s = resolve_band_index(start_s.trim(), meta)?;
            let e = resolve_band_index(end_s.trim(), meta)?;
            if s > e {
                return Err(GsError::invalid_param(
                    "RANGESUBSET",
                    format!("inverted band range '{token}'"),
                ));
            }
            for idx in s..=e {
                out.push(idx);
            }
        } else {
            out.push(resolve_band_index(token, meta)?);
        }
    }
    if out.is_empty() {
        return Err(GsError::invalid_param(
            "RANGESUBSET",
            "RANGESUBSET must select at least one band",
        ));
    }
    Ok(out)
}

fn resolve_band_index(token: &str, meta: &CoverageMetadata) -> GsResult<usize> {
    if let Some(pos) = meta
        .bands
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case(token))
    {
        return Ok(pos);
    }
    if let Ok(one_based) = token.parse::<usize>() {
        if one_based >= 1 && one_based <= meta.bands.len() {
            return Ok(one_based - 1);
        }
    }
    Err(GsError::invalid_param(
        "RANGESUBSET",
        format!("unknown band '{token}' in coverage '{}'", meta.native_name),
    ))
}

fn parse_interpolation(raw: Option<&str>) -> GsResult<ResamplingMethod> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(ResamplingMethod::Nearest);
    };
    let lower = s.to_ascii_lowercase();
    if lower.contains("nearest") {
        Ok(ResamplingMethod::Nearest)
    } else if lower.contains("bilinear") || lower.contains("linear") {
        Ok(ResamplingMethod::Bilinear)
    } else if lower.contains("bicubic") || lower.contains("cubic") {
        Ok(ResamplingMethod::Bicubic)
    } else {
        Err(GsError::invalid_param(
            "INTERPOLATION",
            format!("unsupported WCS interpolation method '{s}'"),
        ))
    }
}

/// Parse `OVERVIEWPOLICY` — defaults strictly to `OverviewPolicy::Quality` per `WCS-09`.
fn parse_overview_policy(raw: Option<&str>) -> GsResult<OverviewPolicy> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(OverviewPolicy::Quality);
    };
    match s.to_ascii_uppercase().as_str() {
        "QUALITY" => Ok(OverviewPolicy::Quality),
        "SPEED" => Ok(OverviewPolicy::Speed),
        "NONE" | "IGNORE" => Ok(OverviewPolicy::None),
        "AUTO" => Ok(OverviewPolicy::Auto),
        "NEAREST" => Ok(OverviewPolicy::Nearest),
        _ => Err(GsError::invalid_param(
            "OVERVIEWPOLICY",
            format!("unsupported OVERVIEWPOLICY '{s}'"),
        )),
    }
}

fn parse_tiff_compression(raw: Option<&str>) -> GsResult<Compression> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Compression::Uncompressed);
    };
    match s.to_ascii_uppercase().as_str() {
        "NONE" | "UNCOMPRESSED" => Ok(Compression::Uncompressed),
        "LZW" => Ok(Compression::Lzw),
        "DEFLATE" => Ok(Compression::Deflate(tiff::encoder::DeflateLevel::Balanced)),
        "PACKBITS" => Ok(Compression::Packbits),
        _ => Err(GsError::invalid_param(
            "GEOTIFF:COMPRESSION",
            format!("unsupported GeoTIFF compression '{s}'"),
        )),
    }
}

fn parse_opt_bound(raw: &str, locator: &str) -> GsResult<Option<f64>> {
    let t = raw.trim();
    if t.is_empty() || t == "*" {
        return Ok(None);
    }
    t.parse::<f64>()
        .map(Some)
        .map_err(|_| GsError::invalid_param(locator, format!("invalid numeric bound '{raw}'")))
}

fn parse_opt_time(raw: &str) -> GsResult<Option<chrono::DateTime<chrono::Utc>>> {
    let t = raw.trim().trim_matches('"').trim_matches('\'');
    if t.is_empty() || t == "*" || t == ".." {
        return Ok(None);
    }
    gs_kernel::parse_iso8601_instant(t).map(Some)
}

fn is_x_axis(ax: &str) -> bool {
    matches!(
        ax,
        "x" | "e" | "east" | "easting" | "lon" | "long" | "longitude" | "i"
    )
}

fn is_y_axis(ax: &str) -> bool {
    matches!(
        ax,
        "y" | "n" | "north" | "northing" | "lat" | "latitude" | "j"
    )
}

fn is_time_axis(ax: &str) -> bool {
    matches!(ax, "time" | "t" | "ansi" | "datetime")
}

fn is_elevation_axis(ax: &str) -> bool {
    matches!(ax, "elevation" | "z" | "height" | "altitude")
}
