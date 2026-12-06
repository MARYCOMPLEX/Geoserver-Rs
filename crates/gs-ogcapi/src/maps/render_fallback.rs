//! Clean-room fallback map/tile/legend software rasterizer used when no external
//! [`gs_render::MapRenderer`] is attached to [`crate::state::OgcApiAppState`].

use crate::common::crs::transform_geometry;
use crate::common::negotiation::ResponseFormat;
use futures::StreamExt;
use geo_types::{Coord, Geometry, LineString, Polygon};
use gs_crs::{CrsRef, CrsRegistry};
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    DimensionSlice, OverviewPolicy, RasterReadPlan, ResamplingMethod, StoreHandle, VectorQuery,
};
use gs_style::{RgbaColor, StyleIR, Symbolizer};
use image::{ImageBuffer, Rgba, RgbaImage};
use serde_json::{json, Value};
use std::io::Cursor;
use std::sync::Arc;

/// Parse `#RRGGBB`, `#RRGGBBAA`, `0xRRGGBB`, or `RRGGBB` hex color strings (`OAM-01`).
pub fn parse_bg_color(raw: Option<&str>, transparent: bool) -> GsResult<[u8; 4]> {
    let alpha = if transparent { 0 } else { 255 };
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok([255, 255, 255, alpha]);
    };
    let hex = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .or_else(|| s.strip_prefix('#'))
        .unwrap_or(s);

    if hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16)
            .map_err(|_| GsError::invalid_param("bgcolor", format!("invalid hex color '{s}'")))?;
        let g = u8::from_str_radix(&hex[2..4], 16)
            .map_err(|_| GsError::invalid_param("bgcolor", format!("invalid hex color '{s}'")))?;
        let b = u8::from_str_radix(&hex[4..6], 16)
            .map_err(|_| GsError::invalid_param("bgcolor", format!("invalid hex color '{s}'")))?;
        Ok([r, g, b, alpha])
    } else if hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16)
            .map_err(|_| GsError::invalid_param("bgcolor", format!("invalid hex color '{s}'")))?;
        let g = u8::from_str_radix(&hex[2..4], 16)
            .map_err(|_| GsError::invalid_param("bgcolor", format!("invalid hex color '{s}'")))?;
        let b = u8::from_str_radix(&hex[4..6], 16)
            .map_err(|_| GsError::invalid_param("bgcolor", format!("invalid hex color '{s}'")))?;
        let a = u8::from_str_radix(&hex[6..8], 16)
            .map_err(|_| GsError::invalid_param("bgcolor", format!("invalid hex color '{s}'")))?;
        Ok([r, g, b, if transparent { 0 } else { a }])
    } else {
        Err(GsError::invalid_param(
            "bgcolor",
            format!("expected 6 or 8 hex digits in bgcolor '{s}'"),
        ))
    }
}

/// Render one or more collections onto an RGBA canvas and encode to PNG, JPEG, WebP, or SVG.
#[allow(clippy::too_many_arguments)]
pub async fn render_collections_fallback(
    ctx: &RequestContext,
    stores: &[(StoreHandle, String, CrsRef, Option<StyleIR>)],
    bbox: BBox2D,
    target_crs: &CrsRef,
    width: u32,
    height: u32,
    bg_color: [u8; 4],
    format: ResponseFormat,
    crs_registry: Option<&Arc<dyn CrsRegistry>>,
) -> GsResult<Vec<u8>> {
    if format == ResponseFormat::Svg {
        return render_collections_svg(
            ctx,
            stores,
            bbox,
            target_crs,
            width,
            height,
            bg_color,
            crs_registry,
        )
        .await;
    }

    let mut img: RgbaImage = ImageBuffer::from_pixel(width, height, Rgba(bg_color));

    for (handle, native_name, storage_crs, style) in stores {
        ctx.check_cancelled()?;
        let (fill_rgba, stroke_rgba) = extract_colors_from_style(style.as_ref());
        match handle {
            StoreHandle::Vector(vs) => {
                let vq = VectorQuery::new(native_name);
                let mut stream = vs.query_features(ctx, &vq).await?;
                while let Some(batch) = stream.next().await {
                    let batch = batch?;
                    for feat in batch.features {
                        if let Some(ref g) = feat.geometry {
                            let projected = if storage_crs != target_crs {
                                transform_geometry(g, storage_crs, target_crs, crs_registry)
                                    .unwrap_or_else(|_| g.clone())
                            } else {
                                g.clone()
                            };
                            draw_geometry(&mut img, &projected, bbox, fill_rgba, stroke_rgba);
                        }
                    }
                }
            }
            StoreHandle::Raster(reader) => {
                let plan = RasterReadPlan {
                    bbox,
                    target_crs: Some(target_crs.clone()),
                    out_width: width,
                    out_height: height,
                    bands: None,
                    overview_policy: OverviewPolicy::Auto,
                    resampling: ResamplingMethod::Bilinear,
                    dimensions: DimensionSlice::default(),
                    acl_clip_geometry: None,
                };
                if let Ok(tile) = reader.read_window(ctx, &plan).await {
                    composite_raster(&mut img, &tile);
                }
            }
            StoreHandle::Tile(_) => {}
        }
    }

    encode_rgba_image(&img, format)
}

/// Encode an [`RgbaImage`] into PNG, JPEG, or lossless WebP bytes.
pub fn encode_rgba_image(img: &RgbaImage, format: ResponseFormat) -> GsResult<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    match format {
        ResponseFormat::Png => {
            img.write_to(&mut out, image::ImageFormat::Png)
                .map_err(|e| GsError::Render {
                    message: format!("PNG encode failed: {e}"),
                })?;
        }
        ResponseFormat::Jpeg => {
            let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
            rgb.write_to(&mut out, image::ImageFormat::Jpeg)
                .map_err(|e| GsError::Render {
                    message: format!("JPEG encode failed: {e}"),
                })?;
        }
        ResponseFormat::Webp => {
            img.write_to(&mut out, image::ImageFormat::WebP)
                .map_err(|e| GsError::Render {
                    message: format!("WebP encode failed: {e}"),
                })?;
        }
        other => {
            return Err(GsError::UnsupportedFormat {
                format: other.query_token().to_owned(),
                message: "unsupported raster output format".to_owned(),
            });
        }
    }
    Ok(out.into_inner())
}

/// Build a fallback legend graphic (PNG, SVG, or JSON) from an optional [`StyleIR`] (`OAM-03`).
pub fn render_legend_fallback(
    layer_title: &str,
    style: Option<&StyleIR>,
    width: u32,
    height: u32,
    format: ResponseFormat,
) -> GsResult<Vec<u8>> {
    let entries = extract_legend_entries(layer_title, style);

    match format {
        ResponseFormat::Json => {
            let doc = json!({
                "Legend": [{
                    "layerName": layer_title,
                    "title": layer_title,
                    "rules": entries.iter().map(|e| json!({
                        "name": e.name,
                        "title": e.title,
                        "symbolizer": e.kind,
                        "fill": format!("#{:02x}{:02x}{:02x}", e.fill[0], e.fill[1], e.fill[2]),
                        "stroke": format!("#{:02x}{:02x}{:02x}", e.stroke[0], e.stroke[1], e.stroke[2]),
                    })).collect::<Vec<Value>>()
                }]
            });
            serde_json::to_vec(&doc).map_err(|e| GsError::internal(e.to_string()))
        }
        ResponseFormat::Svg => {
            let row_h = 26u32;
            let total_h = height.max((entries.len() as u32).max(1) * row_h + 16);
            let total_w = width.max(180);
            let mut svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{total_w}\" height=\"{total_h}\" viewBox=\"0 0 {total_w} {total_h}\">\
                 <rect width=\"{total_w}\" height=\"{total_h}\" fill=\"#ffffff\" stroke=\"#cbd5e1\"/>"
            );
            for (i, entry) in entries.iter().enumerate() {
                let y = 8 + (i as u32) * row_h;
                let fill = format!(
                    "#{:02x}{:02x}{:02x}",
                    entry.fill[0], entry.fill[1], entry.fill[2]
                );
                let stroke = format!(
                    "#{:02x}{:02x}{:02x}",
                    entry.stroke[0], entry.stroke[1], entry.stroke[2]
                );
                svg.push_str(&format!(
                    "<rect x=\"10\" y=\"{y}\" width=\"18\" height=\"16\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"1.5\"/>\
                     <text x=\"36\" y=\"{}\" font-family=\"sans-serif\" font-size=\"12\" fill=\"#0f172a\">{}</text>",
                    y + 12,
                    gs_kernel::xml_escape(&entry.title)
                ));
            }
            svg.push_str("</svg>");
            Ok(svg.into_bytes())
        }
        _ => {
            let row_h = 24u32;
            let w = width.clamp(32, 1024);
            let h = height
                .max((entries.len() as u32).max(1) * row_h + 12)
                .clamp(24, 1024);
            let mut img: RgbaImage = ImageBuffer::from_pixel(w, h, Rgba([255, 255, 255, 255]));
            for (i, entry) in entries.iter().enumerate() {
                let y0 = 6 + (i as u32) * row_h;
                let y1 = (y0 + 16).min(h);
                let x0 = 8u32;
                let x1 = (x0 + 20).min(w);
                for py in y0..y1 {
                    for px in x0..x1 {
                        let is_border = px == x0 || px + 1 == x1 || py == y0 || py + 1 == y1;
                        let col = if is_border { entry.stroke } else { entry.fill };
                        img.put_pixel(px, py, Rgba(col));
                    }
                }
            }
            encode_rgba_image(
                &img,
                if format == ResponseFormat::Jpeg {
                    ResponseFormat::Jpeg
                } else {
                    ResponseFormat::Png
                },
            )
        }
    }
}

struct LegendEntry {
    name: String,
    title: String,
    kind: &'static str,
    fill: [u8; 4],
    stroke: [u8; 4],
}

fn extract_legend_entries(layer_title: &str, style: Option<&StyleIR>) -> Vec<LegendEntry> {
    let mut entries = Vec::new();
    if let Some(st) = style {
        for fts in &st.feature_type_styles {
            for rule in &fts.rules {
                let mut fill = [56, 189, 248, 200];
                let mut stroke = [3, 105, 161, 255];
                let mut kind = "polygon";
                if let Some(sym) = rule.symbolizers.first() {
                    match sym {
                        Symbolizer::Polygon {
                            fill_color,
                            stroke_color,
                            ..
                        } => {
                            if let Some(c) = fill_color {
                                fill = rgba_to_u8(*c);
                            }
                            if let Some(c) = stroke_color {
                                stroke = rgba_to_u8(*c);
                            }
                        }
                        Symbolizer::Line { stroke_color, .. } => {
                            kind = "line";
                            stroke = rgba_to_u8(*stroke_color);
                            fill = stroke;
                        }
                        Symbolizer::Point {
                            fill_color,
                            stroke_color,
                            ..
                        } => {
                            kind = "point";
                            if let Some(c) = fill_color {
                                fill = rgba_to_u8(*c);
                            }
                            if let Some(c) = stroke_color {
                                stroke = rgba_to_u8(*c);
                            }
                        }
                        Symbolizer::Raster { .. } => {
                            kind = "raster";
                            fill = [34, 197, 94, 255];
                            stroke = [21, 128, 61, 255];
                        }
                        Symbolizer::Text { fill_color, .. } => {
                            kind = "text";
                            fill = rgba_to_u8(*fill_color);
                            stroke = fill;
                        }
                    }
                }
                entries.push(LegendEntry {
                    name: rule.name.clone(),
                    title: rule.title.clone().unwrap_or_else(|| rule.name.clone()),
                    kind,
                    fill,
                    stroke,
                });
            }
        }
    }
    if entries.is_empty() {
        entries.push(LegendEntry {
            name: "default".to_owned(),
            title: layer_title.to_owned(),
            kind: "polygon",
            fill: [56, 189, 248, 200],
            stroke: [3, 105, 161, 255],
        });
    }
    entries
}

fn rgba_to_u8(c: RgbaColor) -> [u8; 4] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn extract_colors_from_style(style: Option<&StyleIR>) -> ([u8; 4], [u8; 4]) {
    let default_fill = [56, 189, 248, 170];
    let default_stroke = [3, 105, 161, 255];
    let Some(st) = style else {
        return (default_fill, default_stroke);
    };
    for fts in &st.feature_type_styles {
        for rule in &fts.rules {
            for sym in &rule.symbolizers {
                match sym {
                    Symbolizer::Polygon {
                        fill_color,
                        stroke_color,
                        ..
                    } => {
                        return (
                            fill_color.map_or(default_fill, rgba_to_u8),
                            stroke_color.map_or(default_stroke, rgba_to_u8),
                        );
                    }
                    Symbolizer::Line { stroke_color, .. } => {
                        let s = rgba_to_u8(*stroke_color);
                        return (s, s);
                    }
                    Symbolizer::Point {
                        fill_color,
                        stroke_color,
                        ..
                    } => {
                        return (
                            fill_color.map_or(default_fill, rgba_to_u8),
                            stroke_color.map_or(default_stroke, rgba_to_u8),
                        );
                    }
                    _ => {}
                }
            }
        }
    }
    (default_fill, default_stroke)
}

fn world_to_px(c: Coord<f64>, bbox: BBox2D, width: u32, height: u32) -> (f64, f64) {
    let w = bbox.width().max(1e-12);
    let h = bbox.height().max(1e-12);
    let px = (c.x - bbox.min_x) / w * f64::from(width);
    let py = (bbox.max_y - c.y) / h * f64::from(height);
    (px, py)
}

fn blend_pixel(img: &mut RgbaImage, x: i32, y: i32, src: [u8; 4]) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let dst = img.get_pixel(x as u32, y as u32).0;
    let sa = f32::from(src[3]) / 255.0;
    let da = f32::from(dst[3]) / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        return;
    }
    let blend = |sc: u8, dc: u8| -> u8 {
        ((f32::from(sc) * sa + f32::from(dc) * da * (1.0 - sa)) / out_a)
            .clamp(0.0, 255.0)
            .round() as u8
    };
    img.put_pixel(
        x as u32,
        y as u32,
        Rgba([
            blend(src[0], dst[0]),
            blend(src[1], dst[1]),
            blend(src[2], dst[2]),
            (out_a * 255.0).clamp(0.0, 255.0).round() as u8,
        ]),
    );
}

fn draw_line(img: &mut RgbaImage, x0: f64, y0: f64, x1: f64, y1: f64, color: [u8; 4]) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil().min(4096.0) as usize;
    if steps == 0 {
        blend_pixel(img, x0.round() as i32, y0.round() as i32, color);
        return;
    }
    for i in 0..=steps {
        let t = (i as f64) / (steps as f64);
        let px = (x0 + dx * t).round() as i32;
        let py = (y0 + dy * t).round() as i32;
        blend_pixel(img, px, py, color);
    }
}

fn draw_disc(img: &mut RgbaImage, cx: f64, cy: f64, radius: i32, fill: [u8; 4], stroke: [u8; 4]) {
    let cxi = cx.round() as i32;
    let cyi = cy.round() as i32;
    let r2 = radius * radius;
    let inner_r2 = (radius - 1).max(0).pow(2);
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let d2 = dx * dx + dy * dy;
            if d2 <= r2 {
                let col = if d2 >= inner_r2 { stroke } else { fill };
                blend_pixel(img, cxi + dx, cyi + dy, col);
            }
        }
    }
}

fn draw_linestring(img: &mut RgbaImage, ls: &LineString<f64>, bbox: BBox2D, stroke: [u8; 4]) {
    let (w, h) = (img.width(), img.height());
    for pair in ls.0.windows(2) {
        let (x0, y0) = world_to_px(pair[0], bbox, w, h);
        let (x1, y1) = world_to_px(pair[1], bbox, w, h);
        draw_line(img, x0, y0, x1, y1, stroke);
    }
}

fn draw_polygon(
    img: &mut RgbaImage,
    poly: &Polygon<f64>,
    bbox: BBox2D,
    fill: [u8; 4],
    stroke: [u8; 4],
) {
    let (w, h) = (img.width(), img.height());
    let pts: Vec<(f64, f64)> = poly
        .exterior()
        .0
        .iter()
        .map(|&c| world_to_px(c, bbox, w, h))
        .collect();
    if pts.len() >= 3 {
        let min_y = pts
            .iter()
            .map(|p| p.1)
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as i32;
        let max_y = pts
            .iter()
            .map(|p| p.1)
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil()
            .min(f64::from(h.saturating_sub(1))) as i32;

        let mut xs = Vec::new();
        for py in min_y..=max_y {
            xs.clear();
            let y_scan = f64::from(py) + 0.5;
            for edge in pts.windows(2) {
                let (x1, y1) = edge[0];
                let (x2, y2) = edge[1];
                if (y1 <= y_scan && y2 > y_scan) || (y2 <= y_scan && y1 > y_scan) {
                    let t = (y_scan - y1) / (y2 - y1);
                    xs.push(x1 + t * (x2 - x1));
                }
            }
            xs.sort_by(f64::total_cmp);
            for span in xs.chunks_exact(2) {
                let x_start = span[0].floor().max(0.0) as i32;
                let x_end = span[1].ceil().min(f64::from(w.saturating_sub(1))) as i32;
                for px in x_start..=x_end {
                    blend_pixel(img, px, py, fill);
                }
            }
        }
    }
    draw_linestring(img, poly.exterior(), bbox, stroke);
    for hole in poly.interiors() {
        draw_linestring(img, hole, bbox, stroke);
    }
}

fn draw_geometry(
    img: &mut RgbaImage,
    geom: &Geometry<f64>,
    bbox: BBox2D,
    fill: [u8; 4],
    stroke: [u8; 4],
) {
    let (w, h) = (img.width(), img.height());
    match geom {
        Geometry::Point(p) => {
            let (px, py) = world_to_px(p.0, bbox, w, h);
            draw_disc(img, px, py, 4, fill, stroke);
        }
        Geometry::MultiPoint(mp) => {
            for p in &mp.0 {
                let (px, py) = world_to_px(p.0, bbox, w, h);
                draw_disc(img, px, py, 4, fill, stroke);
            }
        }
        Geometry::Line(l) => {
            let (x0, y0) = world_to_px(l.start, bbox, w, h);
            let (x1, y1) = world_to_px(l.end, bbox, w, h);
            draw_line(img, x0, y0, x1, y1, stroke);
        }
        Geometry::LineString(ls) => draw_linestring(img, ls, bbox, stroke),
        Geometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                draw_linestring(img, ls, bbox, stroke);
            }
        }
        Geometry::Polygon(poly) => draw_polygon(img, poly, bbox, fill, stroke),
        Geometry::MultiPolygon(mp) => {
            for poly in &mp.0 {
                draw_polygon(img, poly, bbox, fill, stroke);
            }
        }
        Geometry::Rect(r) => draw_polygon(img, &r.to_polygon(), bbox, fill, stroke),
        Geometry::Triangle(t) => draw_polygon(img, &t.to_polygon(), bbox, fill, stroke),
        Geometry::GeometryCollection(gc) => {
            for sub in &gc.0 {
                draw_geometry(img, sub, bbox, fill, stroke);
            }
        }
    }
}

fn composite_raster(img: &mut RgbaImage, tile: &gs_store_api::RasterTileBuffer) {
    if tile.width == 0 || tile.height == 0 || tile.band_count == 0 {
        return;
    }
    let out_w = img.width();
    let out_h = img.height();

    // Find min/max for single-band grayscale auto-stretch when needed.
    let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
    if tile.band_count == 1 {
        for y in 0..tile.height {
            for x in 0..tile.width {
                if let Some(v) = tile.sample_as_f64(0, x, y) {
                    min_v = min_v.min(v);
                    max_v = max_v.max(v);
                }
            }
        }
    }
    let span = (max_v - min_v).abs().max(1e-9);

    for py in 0..out_h {
        let sy = ((u64::from(py) * u64::from(tile.height)) / u64::from(out_h))
            .min(u64::from(tile.height - 1)) as u32;
        for px in 0..out_w {
            let sx = ((u64::from(px) * u64::from(tile.width)) / u64::from(out_w))
                .min(u64::from(tile.width - 1)) as u32;

            let pixel = if tile.band_count >= 3 {
                let Some(r) = tile.sample_as_f64(0, sx, sy) else {
                    continue;
                };
                let g = tile.sample_as_f64(1, sx, sy).unwrap_or(r);
                let b = tile.sample_as_f64(2, sx, sy).unwrap_or(r);
                let a = if tile.band_count >= 4 {
                    tile.sample_as_f64(3, sx, sy).unwrap_or(255.0)
                } else {
                    255.0
                };
                [
                    r.clamp(0.0, 255.0) as u8,
                    g.clamp(0.0, 255.0) as u8,
                    b.clamp(0.0, 255.0) as u8,
                    a.clamp(0.0, 255.0) as u8,
                ]
            } else {
                let Some(v) = tile.sample_as_f64(0, sx, sy) else {
                    continue;
                };
                let norm = if min_v.is_finite() && max_v > min_v {
                    ((v - min_v) / span * 255.0).clamp(0.0, 255.0) as u8
                } else {
                    v.clamp(0.0, 255.0) as u8
                };
                [norm, norm, norm, 255]
            };
            blend_pixel(img, px as i32, py as i32, pixel);
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn render_collections_svg(
    ctx: &RequestContext,
    stores: &[(StoreHandle, String, CrsRef, Option<StyleIR>)],
    bbox: BBox2D,
    target_crs: &CrsRef,
    width: u32,
    height: u32,
    bg_color: [u8; 4],
    crs_registry: Option<&Arc<dyn CrsRegistry>>,
) -> GsResult<Vec<u8>> {
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">"
    );
    if bg_color[3] > 0 {
        svg.push_str(&format!(
            "<rect width=\"{width}\" height=\"{height}\" fill=\"#{:02x}{:02x}{:02x}\"/>",
            bg_color[0], bg_color[1], bg_color[2]
        ));
    }

    for (handle, native_name, storage_crs, style) in stores {
        let (fill, stroke) = extract_colors_from_style(style.as_ref());
        let fill_hex = format!("#{:02x}{:02x}{:02x}", fill[0], fill[1], fill[2]);
        let stroke_hex = format!("#{:02x}{:02x}{:02x}", stroke[0], stroke[1], stroke[2]);
        if let StoreHandle::Vector(vs) = handle {
            let mut stream = vs
                .query_features(ctx, &VectorQuery::new(native_name))
                .await?;
            while let Some(batch) = stream.next().await {
                for feat in batch?.features {
                    if let Some(ref g) = feat.geometry {
                        let projected = if storage_crs != target_crs {
                            transform_geometry(g, storage_crs, target_crs, crs_registry)
                                .unwrap_or_else(|_| g.clone())
                        } else {
                            g.clone()
                        };
                        append_svg_geometry(
                            &mut svg,
                            &projected,
                            bbox,
                            width,
                            height,
                            &fill_hex,
                            &stroke_hex,
                        );
                    }
                }
            }
        }
    }

    svg.push_str("</svg>");
    Ok(svg.into_bytes())
}

fn append_svg_geometry(
    svg: &mut String,
    geom: &Geometry<f64>,
    bbox: BBox2D,
    w: u32,
    h: u32,
    fill: &str,
    stroke: &str,
) {
    match geom {
        Geometry::Point(p) => {
            let (px, py) = world_to_px(p.0, bbox, w, h);
            svg.push_str(&format!(
                "<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"4\" fill=\"{fill}\" stroke=\"{stroke}\"/>"
            ));
        }
        Geometry::LineString(ls) => {
            let d = ls_to_svg_d(ls, bbox, w, h, false);
            if !d.is_empty() {
                svg.push_str(&format!(
                    "<path d=\"{d}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"1.5\"/>"
                ));
            }
        }
        Geometry::Polygon(poly) => {
            let d = ls_to_svg_d(poly.exterior(), bbox, w, h, true);
            if !d.is_empty() {
                svg.push_str(&format!(
                    "<path d=\"{d}\" fill=\"{fill}\" fill-opacity=\"0.6\" stroke=\"{stroke}\" stroke-width=\"1.5\"/>"
                ));
            }
        }
        Geometry::MultiPoint(mp) => {
            for p in &mp.0 {
                append_svg_geometry(svg, &Geometry::Point(*p), bbox, w, h, fill, stroke);
            }
        }
        Geometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                append_svg_geometry(
                    svg,
                    &Geometry::LineString(ls.clone()),
                    bbox,
                    w,
                    h,
                    fill,
                    stroke,
                );
            }
        }
        Geometry::MultiPolygon(mp) => {
            for poly in &mp.0 {
                append_svg_geometry(
                    svg,
                    &Geometry::Polygon(poly.clone()),
                    bbox,
                    w,
                    h,
                    fill,
                    stroke,
                );
            }
        }
        _ => {}
    }
}

fn ls_to_svg_d(ls: &LineString<f64>, bbox: BBox2D, w: u32, h: u32, close: bool) -> String {
    let mut d = String::new();
    for (i, &c) in ls.0.iter().enumerate() {
        let (px, py) = world_to_px(c, bbox, w, h);
        if i == 0 {
            d.push_str(&format!("M{px:.1},{py:.1}"));
        } else {
            d.push_str(&format!(" L{px:.1},{py:.1}"));
        }
    }
    if close && !d.is_empty() {
        d.push('Z');
    }
    d
}

/// Minimal clean-room Mapbox Vector Tile (MVT v2.1 Protobuf) encoder fallback (`OAT-02`).
///
/// Produces wire-valid Protobuf `Tile { repeated Layer layers = 3; }` messages per the
/// Mapbox Vector Tile Specification v2.1 without requiring external codegen.
pub fn encode_minimal_mvt(
    layer_name: &str,
    features: &[gs_store_api::Feature],
    tile_bbox: BBox2D,
    extent: u32,
) -> Vec<u8> {
    let mut layer_buf = Vec::new();
    // field 15: version = 2 (varint)
    write_varint_field(&mut layer_buf, 15, 2);
    // field 1: name (length-delimited string)
    write_bytes_field(&mut layer_buf, 1, layer_name.as_bytes());
    // field 5: extent (varint)
    write_varint_field(&mut layer_buf, 5, u64::from(extent));

    let w = tile_bbox.width().max(1e-12);
    let h = tile_bbox.height().max(1e-12);
    let to_tile = |c: Coord<f64>| -> (i32, i32) {
        let tx = ((c.x - tile_bbox.min_x) / w * f64::from(extent)).round() as i32;
        let ty = ((tile_bbox.max_y - c.y) / h * f64::from(extent)).round() as i32;
        (tx, ty)
    };

    for (idx, feat) in features.iter().enumerate() {
        let Some(ref geom) = feat.geometry else {
            continue;
        };
        let (geom_type, cmds) = encode_mvt_geometry(geom, &to_tile);
        if cmds.is_empty() {
            continue;
        }
        let mut feat_buf = Vec::new();
        // field 1: id
        write_varint_field(&mut feat_buf, 1, (idx as u64) + 1);
        // field 3: type (1=POINT, 2=LINESTRING, 3=POLYGON)
        write_varint_field(&mut feat_buf, 3, geom_type);
        // field 4: packed repeated uint32 geometry
        let mut packed_geom = Vec::new();
        for cmd in cmds {
            write_varint(&mut packed_geom, u64::from(cmd));
        }
        write_bytes_field(&mut feat_buf, 4, &packed_geom);
        // Layer field 2: repeated Feature features
        write_bytes_field(&mut layer_buf, 2, &feat_buf);
    }

    let mut tile_buf = Vec::new();
    // Tile field 3: repeated Layer layers
    write_bytes_field(&mut tile_buf, 3, &layer_buf);
    tile_buf
}

fn encode_mvt_geometry(
    geom: &Geometry<f64>,
    to_tile: &impl Fn(Coord<f64>) -> (i32, i32),
) -> (u64, Vec<u32>) {
    let mut cmds = Vec::new();
    match geom {
        Geometry::Point(p) => {
            let (x, y) = to_tile(p.0);
            cmds.push((1 << 3) | 1); // MoveTo(1)
            cmds.push(zigzag(x));
            cmds.push(zigzag(y));
            (1, cmds)
        }
        Geometry::MultiPoint(mp) => {
            if mp.0.is_empty() {
                return (1, cmds);
            }
            cmds.push(((mp.0.len() as u32) << 3) | 1);
            let (mut cx, mut cy) = (0i32, 0i32);
            for p in &mp.0 {
                let (nx, ny) = to_tile(p.0);
                cmds.push(zigzag(nx - cx));
                cmds.push(zigzag(ny - cy));
                cx = nx;
                cy = ny;
            }
            (1, cmds)
        }
        Geometry::LineString(ls) => {
            encode_mvt_line(&ls.0, false, to_tile, &mut cmds, &mut 0, &mut 0);
            (2, cmds)
        }
        Geometry::MultiLineString(mls) => {
            let (mut cx, mut cy) = (0i32, 0i32);
            for ls in &mls.0 {
                encode_mvt_line(&ls.0, false, to_tile, &mut cmds, &mut cx, &mut cy);
            }
            (2, cmds)
        }
        Geometry::Polygon(poly) => {
            let (mut cx, mut cy) = (0i32, 0i32);
            encode_mvt_line(
                &poly.exterior().0,
                true,
                to_tile,
                &mut cmds,
                &mut cx,
                &mut cy,
            );
            (3, cmds)
        }
        Geometry::MultiPolygon(mp) => {
            let (mut cx, mut cy) = (0i32, 0i32);
            for poly in &mp.0 {
                encode_mvt_line(
                    &poly.exterior().0,
                    true,
                    to_tile,
                    &mut cmds,
                    &mut cx,
                    &mut cy,
                );
            }
            (3, cmds)
        }
        _ => (0, cmds),
    }
}

fn encode_mvt_line(
    coords: &[Coord<f64>],
    close: bool,
    to_tile: &impl Fn(Coord<f64>) -> (i32, i32),
    cmds: &mut Vec<u32>,
    cx: &mut i32,
    cy: &mut i32,
) {
    let slice = if close && coords.len() >= 2 && coords.first() == coords.last() {
        &coords[..coords.len() - 1]
    } else {
        coords
    };
    if slice.len() < 2 {
        return;
    }
    let (x0, y0) = to_tile(slice[0]);
    cmds.push((1 << 3) | 1); // MoveTo(1)
    cmds.push(zigzag(x0 - *cx));
    cmds.push(zigzag(y0 - *cy));
    *cx = x0;
    *cy = y0;

    let count = (slice.len() - 1) as u32;
    cmds.push((count << 3) | 2); // LineTo(count)
    for c in &slice[1..] {
        let (nx, ny) = to_tile(*c);
        cmds.push(zigzag(nx - *cx));
        cmds.push(zigzag(ny - *cy));
        *cx = nx;
        *cy = ny;
    }
    if close {
        cmds.push((1 << 3) | 7); // ClosePath(1)
    }
}

fn zigzag(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

fn write_varint(buf: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        buf.push(((val as u8) & 0x7f) | 0x80);
        val >>= 7;
    }
    buf.push(val as u8);
}

fn write_varint_field(buf: &mut Vec<u8>, field_num: u64, val: u64) {
    write_varint(buf, field_num << 3);
    write_varint(buf, val);
}

fn write_bytes_field(buf: &mut Vec<u8>, field_num: u64, data: &[u8]) {
    write_varint(buf, (field_num << 3) | 2);
    write_varint(buf, data.len() as u64);
    buf.extend_from_slice(data);
}
