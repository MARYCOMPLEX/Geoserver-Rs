//! Clean-room GeoTIFF / COG and CoverageJSON encoder for OGC API - Coverages (`OACV-03`).
//!
//! Writes standard TIFF 6.0 + OGC GeoTIFF 1.1 IFD tags (`ModelPixelScaleTag`,
//! `ModelTiepointTag`, `GeoKeyDirectoryTag`, `GdalNodata`) using `tiff::encoder`.

use crate::common::crs::{crs_to_ogc_uri, is_wgs84_geographic};
use gs_kernel::{GsError, GsResult};
use gs_store_api::{CoverageMetadata, RasterSampleData, RasterTileBuffer};
use serde_json::{json, Map, Value};
use std::io::Cursor;
use tiff::encoder::colortype;
use tiff::encoder::{Compression, DeflateLevel, TiffEncoder};
use tiff::tags::Tag;

/// Encode a [`RasterTileBuffer`] into a GeoTIFF byte stream with geospatial GeoKeys (`OACV-03`).
pub fn encode_geotiff(buf: &RasterTileBuffer) -> GsResult<Vec<u8>> {
    if buf.width == 0 || buf.height == 0 || buf.band_count == 0 {
        return Err(GsError::invalid_param(
            "coverage",
            "cannot encode empty raster buffer to GeoTIFF",
        ));
    }

    let scale_x = buf.bounds.width() / f64::from(buf.width);
    let scale_y = buf.bounds.height() / f64::from(buf.height);
    let pixel_scale = [scale_x, scale_y, 0.0_f64];
    let tiepoint = [0.0_f64, 0.0, 0.0, buf.bounds.min_x, buf.bounds.max_y, 0.0];

    let epsg = buf.crs.epsg_code().unwrap_or(4326) as u16;
    let is_geog = is_wgs84_geographic(&buf.crs);
    let model_type: u16 = if is_geog { 2 } else { 1 }; // ModelTypeGeographic=2, ModelTypeProjected=1
    let crs_key: u16 = if is_geog { 2048 } else { 3072 }; // GeographicTypeGeoKey / ProjectedCSTypeGeoKey
    let geo_keys: [u16; 16] = [
        1, 1, 0, 3, // GeoKeyDirectory header: version 1.1.0, 3 keys
        1024, 0, 1, model_type, // GTModelTypeGeoKey
        1025, 0, 1, 1, // GTRasterTypeGeoKey = RasterPixelIsArea
        crs_key, 0, 1, epsg,
    ];
    let nodata_str = buf.nodata.first().and_then(|n| *n).map(|v| format!("{v}"));

    let mut cursor = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut cursor)
        .map_err(|e| GsError::internal(format!("GeoTIFF encoder init failed: {e}")))?
        .with_compression(Compression::Deflate(DeflateLevel::Balanced));

    match (&buf.data, buf.band_count) {
        (RasterSampleData::U8(v), 1) => {
            let mut img = encoder
                .new_image::<colortype::Gray8>(buf.width, buf.height)
                .map_err(map_tiff_err)?;
            write_geotiff_tags(
                img.encoder(),
                &pixel_scale,
                &tiepoint,
                &geo_keys,
                nodata_str.as_deref(),
            )?;
            img.write_data(v).map_err(map_tiff_err)?;
        }
        (RasterSampleData::U8(v), 3) => {
            let mut img = encoder
                .new_image::<colortype::RGB8>(buf.width, buf.height)
                .map_err(map_tiff_err)?;
            write_geotiff_tags(
                img.encoder(),
                &pixel_scale,
                &tiepoint,
                &geo_keys,
                nodata_str.as_deref(),
            )?;
            img.write_data(v).map_err(map_tiff_err)?;
        }
        (RasterSampleData::U8(v), 4) => {
            let mut img = encoder
                .new_image::<colortype::RGBA8>(buf.width, buf.height)
                .map_err(map_tiff_err)?;
            write_geotiff_tags(
                img.encoder(),
                &pixel_scale,
                &tiepoint,
                &geo_keys,
                nodata_str.as_deref(),
            )?;
            img.write_data(v).map_err(map_tiff_err)?;
        }
        (RasterSampleData::U16(v), 1) => {
            let mut img = encoder
                .new_image::<colortype::Gray16>(buf.width, buf.height)
                .map_err(map_tiff_err)?;
            write_geotiff_tags(
                img.encoder(),
                &pixel_scale,
                &tiepoint,
                &geo_keys,
                nodata_str.as_deref(),
            )?;
            img.write_data(v).map_err(map_tiff_err)?;
        }
        (RasterSampleData::I16(v), 1) => {
            let mut img = encoder
                .new_image::<colortype::GrayI16>(buf.width, buf.height)
                .map_err(map_tiff_err)?;
            write_geotiff_tags(
                img.encoder(),
                &pixel_scale,
                &tiepoint,
                &geo_keys,
                nodata_str.as_deref(),
            )?;
            img.write_data(v).map_err(map_tiff_err)?;
        }
        (RasterSampleData::F32(v), 1) => {
            let mut img = encoder
                .new_image::<colortype::Gray32Float>(buf.width, buf.height)
                .map_err(map_tiff_err)?;
            write_geotiff_tags(
                img.encoder(),
                &pixel_scale,
                &tiepoint,
                &geo_keys,
                nodata_str.as_deref(),
            )?;
            img.write_data(v).map_err(map_tiff_err)?;
        }
        (RasterSampleData::F32(v), 3) => {
            let mut img = encoder
                .new_image::<colortype::RGB32Float>(buf.width, buf.height)
                .map_err(map_tiff_err)?;
            write_geotiff_tags(
                img.encoder(),
                &pixel_scale,
                &tiepoint,
                &geo_keys,
                nodata_str.as_deref(),
            )?;
            img.write_data(v).map_err(map_tiff_err)?;
        }
        (RasterSampleData::F32(v), 4) => {
            let mut img = encoder
                .new_image::<colortype::RGBA32Float>(buf.width, buf.height)
                .map_err(map_tiff_err)?;
            write_geotiff_tags(
                img.encoder(),
                &pixel_scale,
                &tiepoint,
                &geo_keys,
                nodata_str.as_deref(),
            )?;
            img.write_data(v).map_err(map_tiff_err)?;
        }
        _ => {
            // Convert arbitrary band/type combinations cleanly to Float32 single-band (band 0)
            // or RGB32Float (3 bands) so all coverages encode reliably to GeoTIFF.
            let pixel_count = (buf.width as usize).saturating_mul(buf.height as usize);
            if buf.band_count >= 3 {
                let mut f32_rgb = Vec::with_capacity(pixel_count * 3);
                for y in 0..buf.height {
                    for x in 0..buf.width {
                        for b in 0..3 {
                            let val = buf.sample_as_f64(b, x, y).unwrap_or_else(|| {
                                buf.nodata.get(b).and_then(|n| *n).unwrap_or(0.0)
                            });
                            f32_rgb.push(val as f32);
                        }
                    }
                }
                let mut img = encoder
                    .new_image::<colortype::RGB32Float>(buf.width, buf.height)
                    .map_err(map_tiff_err)?;
                write_geotiff_tags(
                    img.encoder(),
                    &pixel_scale,
                    &tiepoint,
                    &geo_keys,
                    nodata_str.as_deref(),
                )?;
                img.write_data(&f32_rgb).map_err(map_tiff_err)?;
            } else {
                let mut f32_gray = Vec::with_capacity(pixel_count);
                let nd = buf.nodata.first().and_then(|n| *n).unwrap_or(f64::NAN);
                for y in 0..buf.height {
                    for x in 0..buf.width {
                        let val = buf.sample_as_f64(0, x, y).unwrap_or(nd);
                        f32_gray.push(val as f32);
                    }
                }
                let mut img = encoder
                    .new_image::<colortype::Gray32Float>(buf.width, buf.height)
                    .map_err(map_tiff_err)?;
                write_geotiff_tags(
                    img.encoder(),
                    &pixel_scale,
                    &tiepoint,
                    &geo_keys,
                    nodata_str.as_deref(),
                )?;
                img.write_data(&f32_gray).map_err(map_tiff_err)?;
            }
        }
    }

    Ok(cursor.into_inner())
}

fn write_geotiff_tags<W: std::io::Write + std::io::Seek>(
    dir: &mut tiff::encoder::DirectoryEncoder<'_, W, tiff::encoder::TiffKindStandard>,
    pixel_scale: &[f64; 3],
    tiepoint: &[f64; 6],
    geo_keys: &[u16; 16],
    nodata: Option<&str>,
) -> GsResult<()> {
    dir.write_tag(Tag::ModelPixelScaleTag, &pixel_scale[..])
        .map_err(map_tiff_err)?;
    dir.write_tag(Tag::ModelTiepointTag, &tiepoint[..])
        .map_err(map_tiff_err)?;
    dir.write_tag(Tag::GeoKeyDirectoryTag, &geo_keys[..])
        .map_err(map_tiff_err)?;
    if let Some(nd) = nodata {
        dir.write_tag(Tag::GdalNodata, nd).map_err(map_tiff_err)?;
    }
    Ok(())
}

fn map_tiff_err(e: tiff::TiffError) -> GsError {
    GsError::internal(format!("GeoTIFF encode error: {e}"))
}

/// Encode a [`RasterTileBuffer`] into OGC CoverageJSON (`application/prs.coverage+json`).
#[must_use]
pub fn encode_coverage_json(
    buf: &RasterTileBuffer,
    meta: &CoverageMetadata,
    selected_bands: &[usize],
) -> Value {
    let mut parameters = Map::new();
    let mut ranges = Map::new();

    for (local_idx, &orig_band_idx) in selected_bands.iter().enumerate() {
        let band_name = meta
            .bands
            .get(orig_band_idx)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| format!("band_{}", orig_band_idx + 1));

        parameters.insert(
            band_name.clone(),
            json!({
                "type": "Parameter",
                "observedProperty": {
                    "id": band_name,
                    "label": { "en": band_name }
                }
            }),
        );

        let mut values = Vec::with_capacity((buf.width as usize) * (buf.height as usize));
        for y in 0..buf.height {
            for x in 0..buf.width {
                match buf.sample_as_f64(local_idx, x, y) {
                    Some(v) if v.is_finite() => values.push(json!(v)),
                    _ => values.push(Value::Null),
                }
            }
        }
        ranges.insert(
            band_name,
            json!({
                "type": "NdArray",
                "dataType": "float",
                "axisNames": ["y", "x"],
                "shape": [buf.height, buf.width],
                "values": values
            }),
        );
    }

    let crs_uri = crs_to_ogc_uri(&buf.crs);
    json!({
        "type": "Coverage",
        "domain": {
            "type": "Domain",
            "domainType": "Grid",
            "axes": {
                "x": { "start": buf.bounds.min_x, "stop": buf.bounds.max_x, "num": buf.width },
                "y": { "start": buf.bounds.max_y, "stop": buf.bounds.min_y, "num": buf.height }
            },
            "referencing": [{
                "coordinates": ["x", "y"],
                "system": {
                    "type": if is_wgs84_geographic(&buf.crs) { "GeographicCRS" } else { "ProjectedCRS" },
                    "id": crs_uri
                }
            }]
        },
        "parameters": parameters,
        "ranges": ranges
    })
}
