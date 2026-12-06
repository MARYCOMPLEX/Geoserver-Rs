//! Metatile raster slicing, gutter cropping, adaptive JPEG/PNG encoding,
//! and blank/empty tile detection (`TILE-08`, `TILE-14`, `RND-11`).

use crate::gridset::MetaTileSpec;
use bytes::Bytes;
use gs_kernel::{GsError, GsResult};
use gs_render::{RenderFormat, RenderedOutput};
use gs_store_api::TileCoord;
use image::{ColorType, ImageEncoder, RgbaImage};
use jpeg_encoder::{ColorType as JpegColorType, Encoder as JpegEncoder};
use std::io::Cursor;

/// One sliced tile produced from a rendered metatile.
#[derive(Debug, Clone)]
pub struct SlicedTile {
    pub coord: TileCoord,
    pub bytes: Bytes,
    pub content_type: String,
    pub is_empty: bool,
}

/// Slice a rendered metatile image into individual tiles, stripping any configured `gutter_px` (`TILE-08`).
///
/// For 1x1 metatiles with `gutter_px == 0` (including vector `Mvt`, `Svg`, `GeoTiff`, or single-tile
/// raster renders), returns the rendered bytes directly without re-decoding.
pub fn slice_metatile(
    spec: &MetaTileSpec,
    format: RenderFormat,
    rendered: &RenderedOutput,
) -> GsResult<Vec<SlicedTile>> {
    if spec.sub_tiles.is_empty() {
        return Ok(Vec::new());
    }

    // Fast path: 1x1 metatile with zero gutter or non-raster formats (MVT / SVG / GeoTIFF).
    if (spec.tiles_x == 1 && spec.tiles_y == 1 && spec.gutter_px == 0)
        || matches!(
            format,
            RenderFormat::Mvt | RenderFormat::Svg | RenderFormat::GeoTiff
        )
    {
        let coord = spec.sub_tiles[0].coord;
        let is_empty = rendered.is_empty || is_blank_tile_bytes(format, &rendered.bytes);
        return Ok(vec![SlicedTile {
            coord,
            bytes: rendered.bytes.clone(),
            content_type: rendered.content_type.clone(),
            is_empty,
        }]);
    }

    let decoded = image::load_from_memory(&rendered.bytes).map_err(|e| GsError::Render {
        message: format!("failed to decode metatile image for slicing: {e}"),
    })?;
    let rgba = decoded.to_rgba8();

    if rgba.width() < spec.render_width || rgba.height() < spec.render_height {
        return Err(GsError::Render {
            message: format!(
                "rendered metatile dimensions {}x{} smaller than expected {}x{}",
                rgba.width(),
                rgba.height(),
                spec.render_width,
                spec.render_height
            ),
        });
    }

    let mut out = Vec::with_capacity(spec.sub_tiles.len());
    for sub in &spec.sub_tiles {
        let sub_img =
            image::imageops::crop_imm(&rgba, sub.pixel_x, sub.pixel_y, sub.width, sub.height)
                .to_image();
        let is_empty = is_rgba_transparent_blank(&sub_img);
        let (bytes, content_type) = encode_sub_tile(&sub_img, format)?;
        out.push(SlicedTile {
            coord: sub.coord,
            bytes,
            content_type,
            is_empty,
        });
    }
    Ok(out)
}

/// Encode raw RGBA8 pixels into a standard PNG byte buffer.
pub fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> GsResult<Bytes> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| GsError::Render {
            message: "PNG image dimensions overflow".to_owned(),
        })?;
    if rgba.len() != expected {
        return Err(GsError::Render {
            message: format!(
                "PNG RGBA buffer length mismatch: got {}, expected {}",
                rgba.len(),
                expected
            ),
        });
    }

    let mut buf = Vec::with_capacity((width * height) as usize);
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|e| GsError::Render {
            message: format!("PNG header write failed: {e}"),
        })?;
        writer.write_image_data(rgba).map_err(|e| GsError::Render {
            message: format!("PNG pixel encode failed: {e}"),
        })?;
    }
    Ok(Bytes::from(buf))
}

/// Inspect an encoded tile buffer to determine if it is blank / empty (`TILE-14`).
#[must_use]
pub fn is_blank_tile_bytes(format: RenderFormat, bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    match format {
        RenderFormat::Mvt => false, // non-empty MVT payload
        RenderFormat::Png
        | RenderFormat::Png8
        | RenderFormat::WebpLossless
        | RenderFormat::Gif
        | RenderFormat::JpegPng { .. } => {
            if let Ok(img) = image::load_from_memory(bytes) {
                is_rgba_transparent_blank(&img.to_rgba8())
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Returns true if every pixel in `img` has `alpha == 0` (fully transparent blank tile).
#[must_use]
pub fn is_rgba_transparent_blank(img: &RgbaImage) -> bool {
    img.as_raw().chunks_exact(4).all(|px| px[3] == 0)
}

/// Returns true if every pixel in `img` has `alpha == 255` (fully opaque, ideal for JPEG).
#[must_use]
pub fn is_rgba_fully_opaque(img: &RgbaImage) -> bool {
    img.as_raw().chunks_exact(4).all(|px| px[3] == 255)
}

fn encode_sub_tile(img: &RgbaImage, format: RenderFormat) -> GsResult<(Bytes, String)> {
    match format {
        RenderFormat::Png | RenderFormat::Png8 => {
            let bytes = encode_rgba_png(img.width(), img.height(), img.as_raw())?;
            Ok((bytes, format.mime_type().to_owned()))
        }
        RenderFormat::Jpeg { quality } => {
            let bytes = encode_rgba_as_jpeg(img, quality)?;
            Ok((bytes, "image/jpeg".to_owned()))
        }
        RenderFormat::JpegPng { quality } => {
            // Adaptive transparency selection (ENC-03): fully opaque -> compact JPEG, else PNG.
            if is_rgba_fully_opaque(img) {
                let bytes = encode_rgba_as_jpeg(img, quality)?;
                Ok((bytes, "image/jpeg".to_owned()))
            } else {
                let bytes = encode_rgba_png(img.width(), img.height(), img.as_raw())?;
                Ok((bytes, "image/png".to_owned()))
            }
        }
        RenderFormat::WebpLossless => {
            let mut buf = Vec::new();
            let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut buf);
            encoder
                .write_image(
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    ColorType::Rgba8.into(),
                )
                .map_err(|e| GsError::Render {
                    message: format!("WebP lossless encode failed: {e}"),
                })?;
            Ok((Bytes::from(buf), "image/webp".to_owned()))
        }
        RenderFormat::Gif => {
            let mut buf = Cursor::new(Vec::new());
            {
                let mut encoder = image::codecs::gif::GifEncoder::new(&mut buf);
                let frame = image::Frame::new(img.clone());
                encoder.encode_frame(frame).map_err(|e| GsError::Render {
                    message: format!("GIF encode failed: {e}"),
                })?;
            }
            Ok((Bytes::from(buf.into_inner()), "image/gif".to_owned()))
        }
        other => Err(GsError::UnsupportedFormat {
            format: other.mime_type().to_owned(),
            message: "format does not support raster metatile slicing".to_owned(),
        }),
    }
}

fn encode_rgba_as_jpeg(img: &RgbaImage, quality: u8) -> GsResult<Bytes> {
    let w = u16::try_from(img.width()).map_err(|_| GsError::Render {
        message: "JPEG tile width exceeds u16::MAX".to_owned(),
    })?;
    let h = u16::try_from(img.height()).map_err(|_| GsError::Render {
        message: "JPEG tile height exceeds u16::MAX".to_owned(),
    })?;

    let mut rgb = Vec::with_capacity((img.width() * img.height() * 3) as usize);
    for px in img.as_raw().chunks_exact(4) {
        let a = u16::from(px[3]);
        if a == 255 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        } else {
            // Composite semi-transparent pixels over opaque white background for JPEG output.
            let inv_a = 255 - a;
            rgb.push(((u16::from(px[0]) * a + 255 * inv_a) / 255) as u8);
            rgb.push(((u16::from(px[1]) * a + 255 * inv_a) / 255) as u8);
            rgb.push(((u16::from(px[2]) * a + 255 * inv_a) / 255) as u8);
        }
    }

    let mut out = Vec::new();
    let encoder = JpegEncoder::new(&mut out, quality.clamp(1, 100));
    encoder
        .encode(&rgb, w, h, JpegColorType::Rgb)
        .map_err(|e| GsError::Render {
            message: format!("JPEG tile encode failed: {e}"),
        })?;
    Ok(Bytes::from(out))
}
