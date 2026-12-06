//! Raster image output encoders: PNG (RGBA & PNG8 quantized), JPEG, adaptive `image/vnd.jpeg-png`,
//! lossless WebP, GIF, and GeoTIFF with georeferencing tags (`ENC-01`..`ENC-07`, `ENC-20`).

use crate::context::is_geographic_crs;
use crate::RenderFormat;
use bytes::Bytes;
use flate2::write::GzEncoder;
use flate2::Compression as GzCompression;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult};
use image::codecs::gif::GifEncoder;
use image::{DynamicImage, Frame, ImageFormat, RgbaImage};
use jpeg_encoder::{ColorType as JpegColorType, Encoder as JpegEncoder};
use std::collections::HashMap;
use std::io::{Cursor, Write};
use tiff::encoder::colortype::RGBA8 as TiffRgba8;
use tiff::encoder::TiffEncoder;
use tiff::tags::Tag;
use tiny_skia::Pixmap;

/// Check whether every pixel in a `tiny_skia::Pixmap` has zero alpha (completely empty tile).
#[must_use]
pub fn is_pixmap_empty(pixmap: &Pixmap) -> bool {
    pixmap.pixels().iter().all(|p| p.alpha() == 0)
}

/// Check whether every pixel in a `tiny_skia::Pixmap` is completely opaque (`alpha == 255`) (`ENC-03`).
#[must_use]
pub fn is_pixmap_fully_opaque(pixmap: &Pixmap) -> bool {
    pixmap.pixels().iter().all(|p| p.alpha() == 255)
}

/// Convert premultiplied `tiny_skia::Pixmap` pixels into straight (unpremultiplied) RGBA8 bytes.
#[must_use]
pub fn unpremultiply_pixmap(pixmap: &Pixmap) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixmap.data().len());
    for px in pixmap.pixels() {
        let a = px.alpha();
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(&[px.red(), px.green(), px.blue(), 255]);
        } else {
            let af = f32::from(a) / 255.0;
            let r = (f32::from(px.red()) / af).min(255.0).round() as u8;
            let g = (f32::from(px.green()) / af).min(255.0).round() as u8;
            let b = (f32::from(px.blue()) / af).min(255.0).round() as u8;
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    out
}

/// Flatten a `tiny_skia::Pixmap` onto an opaque `bg_color` and return packed RGB8 bytes.
#[must_use]
pub fn flatten_pixmap_rgb(pixmap: &Pixmap, bg_color: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity((pixmap.width() as usize) * (pixmap.height() as usize) * 3);
    for px in pixmap.pixels() {
        let a = px.alpha();
        if a == 255 {
            out.push(px.red());
            out.push(px.green());
            out.push(px.blue());
        } else if a == 0 {
            out.push(bg_color[0]);
            out.push(bg_color[1]);
            out.push(bg_color[2]);
        } else {
            let inv = 255 - u16::from(a);
            let r = px
                .red()
                .saturating_add(((u16::from(bg_color[0]) * inv + 127) / 255) as u8);
            let g = px
                .green()
                .saturating_add(((u16::from(bg_color[1]) * inv + 127) / 255) as u8);
            let b = px
                .blue()
                .saturating_add(((u16::from(bg_color[2]) * inv + 127) / 255) as u8);
            out.push(r);
            out.push(g);
            out.push(b);
        }
    }
    out
}

/// Encode a `Pixmap` as 32-bit RGBA PNG (`ENC-01`).
pub fn encode_png_rgba(pixmap: &Pixmap) -> GsResult<Bytes> {
    let rgba = unpremultiply_pixmap(pixmap);
    let mut buf = Vec::with_capacity(rgba.len() / 2);
    {
        let mut encoder = png::Encoder::new(&mut buf, pixmap.width(), pixmap.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|e| GsError::Render {
            message: format!("failed to write PNG header: {e}"),
        })?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| GsError::Render {
                message: format!("failed to write PNG pixel data: {e}"),
            })?;
    }
    Ok(Bytes::from(buf))
}

/// Encode a `Pixmap` as 8-bit indexed palette PNG8 with transparency support (`ENC-01`).
///
/// Quantizes colors into a 256-entry palette using a 5-bit-per-channel histogram + median-cut
/// popularity palette, reserving palette index `0` for transparent pixels (`tRNS`).
pub fn encode_png8_palette(pixmap: &Pixmap) -> GsResult<Bytes> {
    let rgba = unpremultiply_pixmap(pixmap);
    let pixel_count = (pixmap.width() as usize) * (pixmap.height() as usize);

    // Histogram quantized to 5 bits per channel (32x32x32 color cube)
    let mut has_transparent = false;
    let mut hist: HashMap<u16, (u64, u64, u64, u64)> = HashMap::new();
    for px in rgba.chunks_exact(4) {
        if px[3] < 128 {
            has_transparent = true;
            continue;
        }
        let key = ((u16::from(px[0] >> 3)) << 10)
            | ((u16::from(px[1] >> 3)) << 5)
            | u16::from(px[2] >> 3);
        let entry = hist.entry(key).or_insert((0, 0, 0, 0));
        entry.0 += 1;
        entry.1 += u64::from(px[0]);
        entry.2 += u64::from(px[1]);
        entry.3 += u64::from(px[2]);
    }

    let mut ranked: Vec<(u64, [u8; 3])> = hist
        .into_values()
        .map(|(cnt, sr, sg, sb)| {
            (
                cnt,
                [
                    (sr / cnt).min(255) as u8,
                    (sg / cnt).min(255) as u8,
                    (sb / cnt).min(255) as u8,
                ],
            )
        })
        .collect();
    ranked.sort_by_key(|b| std::cmp::Reverse(b.0));

    let mut palette_rgb: Vec<[u8; 3]> = Vec::with_capacity(256);
    if has_transparent {
        palette_rgb.push([0, 0, 0]);
    }
    let max_opaque = if has_transparent { 255 } else { 256 };
    for (_, rgb) in ranked.into_iter().take(max_opaque) {
        palette_rgb.push(rgb);
    }
    if palette_rgb.is_empty() {
        palette_rgb.push([0, 0, 0]);
    }

    // Map every pixel to nearest palette entry (cached per 5-bit color bucket for speed)
    let start_opaque = usize::from(has_transparent);
    let mut bucket_cache: HashMap<u16, u8> = HashMap::with_capacity(512);
    let mut indices = Vec::with_capacity(pixel_count);

    for px in rgba.chunks_exact(4) {
        if has_transparent && px[3] < 128 {
            indices.push(0u8);
            continue;
        }
        let key = ((u16::from(px[0] >> 3)) << 10)
            | ((u16::from(px[1] >> 3)) << 5)
            | u16::from(px[2] >> 3);
        let idx = *bucket_cache.entry(key).or_insert_with(|| {
            let mut best_i = start_opaque.min(palette_rgb.len() - 1);
            let mut best_d = i32::MAX;
            for (i, &[pr, pg, pb]) in palette_rgb.iter().enumerate().skip(start_opaque) {
                let dr = i32::from(px[0]) - i32::from(pr);
                let dg = i32::from(px[1]) - i32::from(pg);
                let db = i32::from(px[2]) - i32::from(pb);
                let d = dr * dr + dg * dg + db * db;
                if d < best_d {
                    best_d = d;
                    best_i = i;
                    if d == 0 {
                        break;
                    }
                }
            }
            best_i as u8
        });
        indices.push(idx);
    }

    let flat_palette: Vec<u8> = palette_rgb.iter().flat_map(|c| *c).collect();
    let mut buf = Vec::with_capacity(pixel_count / 2 + 1024);
    {
        let mut encoder = png::Encoder::new(&mut buf, pixmap.width(), pixmap.height());
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.set_palette(flat_palette);
        if has_transparent {
            encoder.set_trns(vec![0u8]);
        }
        let mut writer = encoder.write_header().map_err(|e| GsError::Render {
            message: format!("failed to write PNG8 header: {e}"),
        })?;
        writer
            .write_image_data(&indices)
            .map_err(|e| GsError::Render {
                message: format!("failed to write PNG8 indexed data: {e}"),
            })?;
    }
    Ok(Bytes::from(buf))
}

/// Encode a `Pixmap` as JPEG with quality `1..=100` (`ENC-02`).
pub fn encode_jpeg(pixmap: &Pixmap, quality: u8, bg_color: [u8; 4]) -> GsResult<Bytes> {
    let rgb = flatten_pixmap_rgb(pixmap, bg_color);
    let q = quality.clamp(1, 100);
    let w = u16::try_from(pixmap.width())
        .map_err(|_| GsError::invalid_param("WIDTH", "JPEG width exceeds u16::MAX (65535)"))?;
    let h = u16::try_from(pixmap.height())
        .map_err(|_| GsError::invalid_param("HEIGHT", "JPEG height exceeds u16::MAX (65535)"))?;
    let mut buf = Vec::with_capacity(rgb.len() / 6);
    let encoder = JpegEncoder::new(&mut buf, q);
    encoder
        .encode(&rgb, w, h, JpegColorType::Rgb)
        .map_err(|e| GsError::Render {
            message: format!("failed to encode JPEG: {e}"),
        })?;
    Ok(Bytes::from(buf))
}

/// Adaptive `image/vnd.jpeg-png` encoder (`ENC-03`, §6.2):
/// scans alpha channel; emits JPEG (`"image/jpeg"`) if 100% opaque, or PNG (`"image/png"`) if
/// any pixel has transparency.
pub fn encode_jpeg_png_adaptive(
    pixmap: &Pixmap,
    quality: u8,
    bg_color: [u8; 4],
) -> GsResult<(Bytes, &'static str)> {
    if is_pixmap_fully_opaque(pixmap) {
        let bytes = encode_jpeg(pixmap, quality, bg_color)?;
        Ok((bytes, "image/jpeg"))
    } else {
        let bytes = encode_png_rgba(pixmap)?;
        Ok((bytes, "image/png"))
    }
}

/// Encode a `Pixmap` as pure-Rust lossless WebP (`ENC-04`).
pub fn encode_webp_lossless(pixmap: &Pixmap) -> GsResult<Bytes> {
    let rgba = unpremultiply_pixmap(pixmap);
    let img = RgbaImage::from_raw(pixmap.width(), pixmap.height(), rgba).ok_or_else(|| {
        GsError::Render {
            message: "failed to construct RgbaImage for WebP encoding".to_owned(),
        }
    })?;
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut cursor, ImageFormat::WebP)
        .map_err(|e| GsError::Render {
            message: format!("failed to encode lossless WebP: {e}"),
        })?;
    Ok(Bytes::from(cursor.into_inner()))
}

/// Encode a `Pixmap` as GIF (`ENC-06`).
pub fn encode_gif(pixmap: &Pixmap) -> GsResult<Bytes> {
    let rgba = unpremultiply_pixmap(pixmap);
    let img = RgbaImage::from_raw(pixmap.width(), pixmap.height(), rgba).ok_or_else(|| {
        GsError::Render {
            message: "failed to construct RgbaImage for GIF encoding".to_owned(),
        }
    })?;
    let mut buf = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut buf);
        encoder
            .encode_frame(Frame::new(img))
            .map_err(|e| GsError::Render {
                message: format!("failed to encode GIF: {e}"),
            })?;
    }
    Ok(Bytes::from(buf))
}

/// Encode a `Pixmap` as a georeferenced RGBA8 GeoTIFF with ModelPixelScale, ModelTiepoint,
/// and GeoKeyDirectory tags (`ENC-07`).
pub fn encode_geotiff(pixmap: &Pixmap, bbox: BBox2D, crs: &CrsRef) -> GsResult<Bytes> {
    let rgba = unpremultiply_pixmap(pixmap);
    let w = pixmap.width();
    let h = pixmap.height();
    let scale_x = bbox.width() / f64::from(w.max(1));
    let scale_y = bbox.height() / f64::from(h.max(1));

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut tiff = TiffEncoder::new(&mut cursor).map_err(|e| GsError::Render {
            message: format!("failed to initialize GeoTIFF encoder: {e}"),
        })?;
        let mut image = tiff
            .new_image::<TiffRgba8>(w, h)
            .map_err(|e| GsError::Render {
                message: format!("failed to create GeoTIFF image directory: {e}"),
            })?;

        // Standard GeoTIFF 1.1 georeferencing tags
        let pixel_scale: [f64; 3] = [scale_x, scale_y, 0.0];
        let tiepoint: [f64; 6] = [0.0, 0.0, 0.0, bbox.min_x, bbox.max_y, 0.0];
        let is_geo = is_geographic_crs(crs);
        let model_type: u16 = if is_geo { 2 } else { 1 };
        let epsg_code: u16 = crs
            .epsg_code()
            .and_then(|c| u16::try_from(c).ok())
            .unwrap_or(if is_geo { 4326 } else { 3857 });
        let crs_key_id: u16 = if is_geo { 2048 } else { 3072 };
        let geo_keys: [u16; 12] = [
            1, 1, 0, 2, // Version 1.1.0, 2 keys follow
            1024, 0, 1, model_type, // GTModelTypeGeoKey
            crs_key_id, 0, 1, epsg_code, // GeographicTypeGeoKey or ProjectedCSTypeGeoKey
        ];

        image
            .encoder()
            .write_tag(Tag::ModelPixelScaleTag, pixel_scale)
            .map_err(|e| GsError::Render {
                message: format!("failed to write ModelPixelScaleTag: {e}"),
            })?;
        image
            .encoder()
            .write_tag(Tag::ModelTiepointTag, tiepoint)
            .map_err(|e| GsError::Render {
                message: format!("failed to write ModelTiepointTag: {e}"),
            })?;
        image
            .encoder()
            .write_tag(Tag::GeoKeyDirectoryTag, geo_keys)
            .map_err(|e| GsError::Render {
                message: format!("failed to write GeoKeyDirectoryTag: {e}"),
            })?;

        image.write_data(&rgba).map_err(|e| GsError::Render {
            message: format!("failed to write GeoTIFF pixel data: {e}"),
        })?;
    }
    Ok(Bytes::from(cursor.into_inner()))
}

/// Dispatch a raster [`RenderFormat`] encoding for a rendered [`Pixmap`], returning `(bytes, content_type)`.
pub fn encode_pixmap_for_format(
    pixmap: &Pixmap,
    format: RenderFormat,
    bbox: BBox2D,
    crs: &CrsRef,
    bg_color: [u8; 4],
) -> GsResult<(Bytes, String)> {
    match format {
        RenderFormat::Png => Ok((encode_png_rgba(pixmap)?, format.mime_type().to_owned())),
        RenderFormat::Png8 => Ok((encode_png8_palette(pixmap)?, format.mime_type().to_owned())),
        RenderFormat::Jpeg { quality } => Ok((
            encode_jpeg(pixmap, quality, bg_color)?,
            format.mime_type().to_owned(),
        )),
        RenderFormat::JpegPng { quality } => {
            let (bytes, resolved_mime) = encode_jpeg_png_adaptive(pixmap, quality, bg_color)?;
            Ok((bytes, resolved_mime.to_owned()))
        }
        RenderFormat::WebpLossless => {
            Ok((encode_webp_lossless(pixmap)?, format.mime_type().to_owned()))
        }
        RenderFormat::Gif => Ok((encode_gif(pixmap)?, format.mime_type().to_owned())),
        RenderFormat::GeoTiff => Ok((
            encode_geotiff(pixmap, bbox, crs)?,
            format.mime_type().to_owned(),
        )),
        RenderFormat::Svg => Ok((
            crate::encode::svg_pdf::encode_svg_from_pixmap(pixmap)?,
            format.mime_type().to_owned(),
        )),
        RenderFormat::Mvt => Err(GsError::UnsupportedFormat {
            format: format.mime_type().to_owned(),
            message: "MVT is a vector tile format and cannot be encoded from a raster Pixmap"
                .to_owned(),
        }),
    }
}

/// Gzip-compress an encoded payload for HTTP content-encoding negotiation (`ENC-20`).
pub fn compress_gzip(input: &[u8]) -> GsResult<Bytes> {
    let mut enc = GzEncoder::new(Vec::with_capacity(input.len() / 2), GzCompression::fast());
    enc.write_all(input).map_err(|e| GsError::Render {
        message: format!("gzip compression failed: {e}"),
    })?;
    let out = enc.finish().map_err(|e| GsError::Render {
        message: format!("gzip finish failed: {e}"),
    })?;
    Ok(Bytes::from(out))
}
