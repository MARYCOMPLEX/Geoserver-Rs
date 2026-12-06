//! SVG vector/raster output encoder and minimal PDF 1.4 map encoder (`ENC-08`, `ENC-09`).
//!
//! Clean-room implementations:
//! - SVG 1.1 XML (`image/svg+xml`) supporting vector geometry paths, symbols, text labels,
//!   and embedded PNG raster fallback.
//! - PDF 1.4 (`application/pdf`) embedding the rendered canvas as a FlateDecode RGB Image XObject
//!   with accurate cross-reference (`xref`) byte offsets and `%%EOF` trailer.

use crate::context::{
    active_rules_for_scale, eval_filter_predicate, eval_label_text, rgba_to_u8, ViewportTransform,
};
use crate::encode::image_enc::{encode_png_rgba, flatten_pixmap_rgb};
use bytes::Bytes;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use geo::Centroid;
use geo_types::Geometry;
use gs_kernel::{xml_escape, GsError, GsResult};
use gs_store_api::Feature;
use gs_style::{RgbaColor, StyleIR, Symbolizer};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write as FmtWrite;
use std::io::Write as IoWrite;
use tiny_skia::Pixmap;

/// Vector layer slice passed to [`encode_svg_vector_layers`].
#[derive(Debug, Clone)]
pub struct SvgLayerInput<'a> {
    pub name: &'a str,
    pub features: &'a [Feature],
    pub style: &'a StyleIR,
}

/// Encode styled vector layers directly into an SVG 1.1 document (`ENC-08`).
pub fn encode_svg_vector_layers(
    layers: &[SvgLayerInput<'_>],
    viewport: &ViewportTransform,
    transparent: bool,
    bg_color: [u8; 4],
    env_vars: &HashMap<String, Value>,
) -> GsResult<Bytes> {
    let w = viewport.width;
    let h = viewport.height;
    let scale_denom = viewport.scale_denominator();
    let dpi_scale = viewport.dpi_scale() as f32;

    let mut svg = String::with_capacity(4096);
    let _ = writeln!(svg, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#
    );

    if !transparent {
        let _ = writeln!(
            svg,
            r#"  <rect width="{w}" height="{h}" fill="rgb({},{},{})" fill-opacity="{:.3}"/>"#,
            bg_color[0],
            bg_color[1],
            bg_color[2],
            f32::from(bg_color[3]) / 255.0
        );
    }

    for layer in layers {
        let _ = writeln!(svg, r#"  <g id="{}">"#, xml_escape(layer.name));
        for fts in &layer.style.feature_type_styles {
            let rules = active_rules_for_scale(fts, scale_denom);
            for feat in layer.features {
                let Some(geom) = &feat.geometry else {
                    continue;
                };
                for rule in &rules {
                    if rule.else_filter {
                        continue;
                    }
                    if let Some(ref f) = rule.filter {
                        if !eval_filter_predicate(f, feat, env_vars) {
                            continue;
                        }
                    }
                    for sym in &rule.symbolizers {
                        emit_svg_symbolizer(
                            &mut svg, geom, feat, sym, viewport, dpi_scale, env_vars,
                        );
                    }
                }
            }
        }
        svg.push_str("  </g>\n");
    }

    svg.push_str("</svg>\n");
    Ok(Bytes::from(svg.into_bytes()))
}

fn emit_svg_symbolizer(
    svg: &mut String,
    geom: &Geometry<f64>,
    feat: &Feature,
    sym: &Symbolizer,
    vp: &ViewportTransform,
    dpi_scale: f32,
    env_vars: &HashMap<String, Value>,
) {
    match sym {
        Symbolizer::Polygon {
            fill_color,
            fill_opacity,
            stroke_color,
            stroke_width,
            dash_array,
        } => {
            let d = geometry_to_svg_path_d(geom, vp, true);
            if d.is_empty() {
                return;
            }
            let fill_attr = fill_color.map_or_else(|| "none".to_owned(), css_rgb);
            let f_op = fill_color.map_or(0.0, |c| c.a * *fill_opacity);
            let stroke_attr = stroke_color.map_or_else(|| "none".to_owned(), css_rgb);
            let sw = *stroke_width * dpi_scale;
            let dash = format_svg_dash(dash_array, dpi_scale);
            let _ = writeln!(
                svg,
                r#"    <path d="{d}" fill="{fill_attr}" fill-opacity="{f_op:.3}" fill-rule="evenodd" stroke="{stroke_attr}" stroke-width="{sw:.2}"{dash}/>"#
            );
        }
        Symbolizer::Line {
            stroke_color,
            stroke_width,
            stroke_opacity,
            dash_array,
            line_cap,
            line_join,
            ..
        } => {
            let d = geometry_to_svg_path_d(geom, vp, false);
            if d.is_empty() {
                return;
            }
            let stroke_attr = css_rgb(*stroke_color);
            let s_op = stroke_color.a * *stroke_opacity;
            let sw = *stroke_width * dpi_scale;
            let dash = format_svg_dash(dash_array, dpi_scale);
            let _ = writeln!(
                svg,
                r#"    <path d="{d}" fill="none" stroke="{stroke_attr}" stroke-opacity="{s_op:.3}" stroke-width="{sw:.2}" stroke-linecap="{}" stroke-linejoin="{}"{dash}/>"#,
                xml_escape(line_cap),
                xml_escape(line_join)
            );
        }
        Symbolizer::Point {
            mark_shape,
            size,
            fill_color,
            stroke_color,
            stroke_width,
            ..
        } => {
            let r = (*size * dpi_scale * 0.5).max(1.0);
            let fill_attr = fill_color.map_or_else(|| "none".to_owned(), css_rgb);
            let stroke_attr = stroke_color.map_or_else(|| "none".to_owned(), css_rgb);
            let sw = *stroke_width * dpi_scale;
            for (px, py) in svg_point_coords(geom, vp) {
                if mark_shape.eq_ignore_ascii_case("square") {
                    let _ = writeln!(
                        svg,
                        r#"    <rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="{fill_attr}" stroke="{stroke_attr}" stroke-width="{sw:.2}"/>"#,
                        px - r,
                        py - r,
                        r * 2.0,
                        r * 2.0
                    );
                } else {
                    let _ = writeln!(
                        svg,
                        r#"    <circle cx="{px:.2}" cy="{py:.2}" r="{r:.2}" fill="{fill_attr}" stroke="{stroke_attr}" stroke-width="{sw:.2}"/>"#
                    );
                }
            }
        }
        Symbolizer::Text {
            label_expr,
            font_family,
            font_size,
            fill_color,
            ..
        } => {
            let Some(text) = eval_label_text(label_expr, feat, env_vars) else {
                return;
            };
            let fam = font_family.first().map_or("sans-serif", String::as_str);
            let fs = (*font_size * dpi_scale).max(6.0);
            let fill = css_rgb(*fill_color);
            for (px, py) in svg_point_coords(geom, vp) {
                let _ = writeln!(
                    svg,
                    r#"    <text x="{px:.2}" y="{py:.2}" font-family="{}" font-size="{fs:.1}" fill="{fill}" text-anchor="middle">{}</text>"#,
                    xml_escape(fam),
                    xml_escape(&text)
                );
            }
        }
        Symbolizer::Raster { .. } => {}
    }
}

/// Wrap a rendered [`Pixmap`] as an SVG 1.1 document containing a Base64-embedded PNG image (`ENC-08`).
pub fn encode_svg_from_pixmap(pixmap: &Pixmap) -> GsResult<Bytes> {
    let png_bytes = encode_png_rgba(pixmap)?;
    let b64 = encode_base64(&png_bytes);
    let w = pixmap.width();
    let h = pixmap.height();
    let doc = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n  \
           <image width=\"{w}\" height=\"{h}\" href=\"data:image/png;base64,{b64}\"/>\n\
         </svg>\n"
    );
    Ok(Bytes::from(doc.into_bytes()))
}

/// Encode a [`Pixmap`] into a valid minimal PDF 1.4 document with a FlateDecode RGB Image XObject (`ENC-09`).
pub fn encode_pdf_from_pixmap(
    pixmap: &Pixmap,
    bg_color: [u8; 4],
    title: Option<&str>,
) -> GsResult<Bytes> {
    let w = pixmap.width();
    let h = pixmap.height();
    let rgb = flatten_pixmap_rgb(pixmap, bg_color);

    // Zlib-compress RGB pixel stream for PDF /FlateDecode
    let mut zlib = ZlibEncoder::new(Vec::with_capacity(rgb.len() / 2), Compression::fast());
    zlib.write_all(&rgb).map_err(|e| GsError::Render {
        message: format!("PDF zlib stream compression failed: {e}"),
    })?;
    let compressed_rgb = zlib.finish().map_err(|e| GsError::Render {
        message: format!("PDF zlib stream finish failed: {e}"),
    })?;

    // PDF points (72 pt/in; 1:1 with pixels for clean vector/map embedding)
    let page_w = f64::from(w);
    let page_h = f64::from(h);
    let content_stream = format!("q {page_w:.2} 0 0 {page_h:.2} 0 0 cm /Im0 Do Q\n");
    let pdf_title = title
        .unwrap_or("GeoServer-RS Map Export")
        .replace(['(', ')', '\\'], "_");

    let mut pdf: Vec<u8> = Vec::with_capacity(compressed_rgb.len() + 1024);
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets: Vec<usize> = Vec::with_capacity(7);
    offsets.push(0); // Object 0 (free entry)

    // Obj 1: Catalog
    offsets.push(pdf.len());
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // Obj 2: Pages
    offsets.push(pdf.len());
    pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

    // Obj 3: Page
    offsets.push(pdf.len());
    let page_obj = format!(
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}] \
         /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>\nendobj\n"
    );
    pdf.extend_from_slice(page_obj.as_bytes());

    // Obj 4: Image XObject (/Im0)
    offsets.push(pdf.len());
    let img_header = format!(
        "4 0 obj\n<< /Type /XObject /Subtype /Image /Width {w} /Height {h} \
         /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
        compressed_rgb.len()
    );
    pdf.extend_from_slice(img_header.as_bytes());
    pdf.extend_from_slice(&compressed_rgb);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");

    // Obj 5: Content Stream
    offsets.push(pdf.len());
    let cont_obj = format!(
        "5 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
        content_stream.len(),
        content_stream
    );
    pdf.extend_from_slice(cont_obj.as_bytes());

    // Obj 6: Info dictionary
    offsets.push(pdf.len());
    let info_obj =
        format!("6 0 obj\n<< /Title ({pdf_title}) /Producer (GeoServer-RS) >>\nendobj\n");
    pdf.extend_from_slice(info_obj.as_bytes());

    // Cross-reference table
    let xref_offset = pdf.len();
    let mut trailer_buf = String::new();
    let _ = writeln!(trailer_buf, "xref");
    let _ = writeln!(trailer_buf, "0 {}", offsets.len());
    let _ = writeln!(trailer_buf, "0000000000 65535 f ");
    for &off in &offsets[1..] {
        let _ = writeln!(trailer_buf, "{off:010} 00000 n ");
    }
    let _ = writeln!(trailer_buf, "trailer");
    let _ = writeln!(
        trailer_buf,
        "<< /Size {} /Root 1 0 R /Info 6 0 R >>",
        offsets.len()
    );
    let _ = writeln!(trailer_buf, "startxref");
    let _ = writeln!(trailer_buf, "{xref_offset}");
    let _ = writeln!(trailer_buf, "%%EOF");
    pdf.extend_from_slice(trailer_buf.as_bytes());

    Ok(Bytes::from(pdf))
}

fn css_rgb(c: RgbaColor) -> String {
    let [r, g, b, _] = rgba_to_u8(c, 1.0);
    format!("rgb({r},{g},{b})")
}

fn format_svg_dash(dash: &[f32], dpi_scale: f32) -> String {
    if dash.is_empty() {
        return String::new();
    }
    let list: Vec<String> = dash
        .iter()
        .map(|d| format!("{:.1}", (*d * dpi_scale).max(0.5)))
        .collect();
    format!(r#" stroke-dasharray="{}""#, list.join(","))
}

fn geometry_to_svg_path_d(geom: &Geometry<f64>, vp: &ViewportTransform, close: bool) -> String {
    let mut d = String::new();
    match geom {
        Geometry::Polygon(p) => {
            append_svg_ring(&mut d, &p.exterior().0, vp, true);
            for hole in p.interiors() {
                append_svg_ring(&mut d, &hole.0, vp, true);
            }
        }
        Geometry::MultiPolygon(mp) => {
            for p in &mp.0 {
                append_svg_ring(&mut d, &p.exterior().0, vp, true);
                for hole in p.interiors() {
                    append_svg_ring(&mut d, &hole.0, vp, true);
                }
            }
        }
        Geometry::LineString(ls) => append_svg_ring(&mut d, &ls.0, vp, close),
        Geometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                append_svg_ring(&mut d, &ls.0, vp, close);
            }
        }
        Geometry::Line(l) => append_svg_ring(&mut d, &[l.start, l.end], vp, close),
        Geometry::Rect(r) => append_svg_ring(&mut d, &r.to_polygon().exterior().0, vp, true),
        Geometry::Triangle(t) => append_svg_ring(&mut d, &t.to_polygon().exterior().0, vp, true),
        Geometry::GeometryCollection(gc) => {
            for g in &gc.0 {
                let sub = geometry_to_svg_path_d(g, vp, close);
                if !sub.is_empty() {
                    if !d.is_empty() {
                        d.push(' ');
                    }
                    d.push_str(&sub);
                }
            }
        }
        _ => {}
    }
    d
}

fn append_svg_ring(
    d: &mut String,
    coords: &[geo_types::Coord<f64>],
    vp: &ViewportTransform,
    close: bool,
) {
    if coords.len() < 2 {
        return;
    }
    for (i, c) in coords.iter().enumerate() {
        let (x, y) = vp.world_to_pixel(c.x, c.y);
        let cmd = if i == 0 { 'M' } else { 'L' };
        let _ = write!(d, "{cmd}{x:.2} {y:.2} ");
    }
    if close {
        d.push_str("Z ");
    }
}

fn svg_point_coords(geom: &Geometry<f64>, vp: &ViewportTransform) -> Vec<(f32, f32)> {
    match geom {
        Geometry::Point(p) => vec![vp.world_to_pixel(p.x(), p.y())],
        Geometry::MultiPoint(mp) => {
            mp.0.iter()
                .map(|p| vp.world_to_pixel(p.x(), p.y()))
                .collect()
        }
        other => other
            .centroid()
            .map(|p| vec![vp.world_to_pixel(p.x(), p.y())])
            .unwrap_or_default(),
    }
}

/// Minimal clean-room RFC 4648 standard Base64 encoder (avoids extra crate dependency).
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
