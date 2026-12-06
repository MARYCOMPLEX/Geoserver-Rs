//! Clean-room OGC SLD 1.0.0 & Symbology Encoding 1.1.0 XML serializer (`SLD-03`, `SLD-09`).
//!
//! Emits well-formed, XML-escaped SLD 1.0 (`StyleFormat::Sld10`) or SLD 1.1 / SE 1.1
//! (`StyleFormat::Sld11`) documents from [`StyleIR`], always accompanied by a structured
//! [`ConversionReport`] documenting any approximated or unsupported MapLibre-only constructs.

use crate::diagnostics::codes;
use crate::ir::{
    ChannelSelection, ColorMapEntry, ColorMapSpec, ColorMapType, ContrastEnhancement,
    ContrastMethod, FillSpec, FontStyle, FontWeight, GraphicSpec, LineSpec, MarkKind, PolygonSpec,
    RasterSpec, RenderingTransform, RichSymbolizer, ShieldResizeMode, StrokeSpec, StyleExpr,
    TextPlacement, TextSpec,
};
use crate::sld::filter::{write_ogc_filter, write_style_expr_xml};
use crate::{
    ConversionReport, ConversionSeverity, FeatureTypeStyleIr, StyleFormat, StyleIR, StyleRule,
    Symbolizer,
};
use gs_kernel::{xml_escape, GsError, GsResult};
use serde_json::Value;

/// Serialize a [`StyleIR`] to OGC SLD 1.0 (`StyleFormat::Sld10`) or SE 1.1 (`StyleFormat::Sld11`).
pub fn emit_sld(style: &StyleIR, target: StyleFormat) -> GsResult<(String, ConversionReport)> {
    let is_se11 = match target {
        StyleFormat::Sld10 => false,
        StyleFormat::Sld11 => true,
        StyleFormat::MaplibreJson => {
            return Err(GsError::Style {
                message: "emit_sld requires StyleFormat::Sld10 or StyleFormat::Sld11".into(),
            });
        }
    };

    let mut report = ConversionReport::new(None, Some(target));
    let ext = style.extensions().unwrap_or_default();

    if ext.background.is_some() {
        report.push_coded(
            ConversionSeverity::Unsupported,
            codes::BACKGROUND_UNSUPPORTED_IN_SLD,
            "StyleIR.background",
            "MapLibre background layer has no direct SLD symbolizer equivalent; configure WMS BGCOLOR instead.",
        );
    }

    let mut out = String::with_capacity(2048);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");

    let (sld_p, se_p, param_tag) = if is_se11 {
        out.push_str(
            "<sld:StyledLayerDescriptor version=\"1.1.0\"\n  \
             xmlns:sld=\"http://www.opengis.net/sld\"\n  \
             xmlns:se=\"http://www.opengis.net/se\"\n  \
             xmlns:ogc=\"http://www.opengis.net/ogc\"\n  \
             xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n",
        );
        ("sld:", "se:", "se:SvgParameter")
    } else {
        out.push_str(
            "<StyledLayerDescriptor version=\"1.0.0\"\n  \
             xmlns=\"http://www.opengis.net/sld\"\n  \
             xmlns:ogc=\"http://www.opengis.net/ogc\"\n  \
             xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n",
        );
        ("", "", "CssParameter")
    };

    let layer_tag = if ext.is_user_layer {
        format!("{sld_p}UserLayer")
    } else {
        format!("{sld_p}NamedLayer")
    };
    let layer_name = ext
        .named_layer
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&style.name);

    out.push_str(&format!("  <{layer_tag}>\n"));
    out.push_str(&format!(
        "    <{se_p}Name>{}</{se_p}Name>\n",
        xml_escape(layer_name)
    ));
    out.push_str(&format!("    <{sld_p}UserStyle>\n"));
    out.push_str(&format!(
        "      <{se_p}Name>{}</{se_p}Name>\n",
        xml_escape(&style.name)
    ));

    write_description(
        style.title.as_deref(),
        style.abstract_text.as_deref(),
        is_se11,
        se_p,
        "      ",
        &mut out,
    );

    for (fts_idx, fts) in style.feature_type_styles.iter().enumerate() {
        let rich_pass = ext.passes.get(fts_idx);
        write_feature_type_style(
            fts,
            fts_idx,
            rich_pass,
            is_se11,
            se_p,
            param_tag,
            &mut out,
            &mut report,
        );
    }

    out.push_str(&format!("    </{sld_p}UserStyle>\n"));
    out.push_str(&format!("  </{layer_tag}>\n"));
    out.push_str(&format!("</{sld_p}StyledLayerDescriptor>\n"));

    Ok((out, report))
}

fn write_description(
    title: Option<&str>,
    abstract_text: Option<&str>,
    is_se11: bool,
    se_p: &str,
    indent: &str,
    out: &mut String,
) {
    if title.is_none() && abstract_text.is_none() {
        return;
    }
    if is_se11 {
        out.push_str(&format!("{indent}<{se_p}Description>\n"));
        if let Some(t) = title {
            out.push_str(&format!(
                "{indent}  <{se_p}Title>{}</{se_p}Title>\n",
                xml_escape(t)
            ));
        }
        if let Some(a) = abstract_text {
            out.push_str(&format!(
                "{indent}  <{se_p}Abstract>{}</{se_p}Abstract>\n",
                xml_escape(a)
            ));
        }
        out.push_str(&format!("{indent}</{se_p}Description>\n"));
    } else {
        if let Some(t) = title {
            out.push_str(&format!("{indent}<Title>{}</Title>\n", xml_escape(t)));
        }
        if let Some(a) = abstract_text {
            out.push_str(&format!("{indent}<Abstract>{}</Abstract>\n", xml_escape(a)));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_feature_type_style(
    fts: &FeatureTypeStyleIr,
    fts_idx: usize,
    rich_pass: Option<&crate::ir::RichPassData>,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    out: &mut String,
    report: &mut ConversionReport,
) {
    out.push_str(&format!("      <{se_p}FeatureTypeStyle>\n"));
    if let Some(name) = &fts.name {
        out.push_str(&format!(
            "        <{se_p}Name>{}</{se_p}Name>\n",
            xml_escape(name)
        ));
    }

    if let Some(rt) = fts.parsed_render_transform() {
        write_rendering_transform(&rt, "        ", out);
    }

    for (rule_idx, rule) in fts.rules.iter().enumerate() {
        let rich_rule = rich_pass.and_then(|p| p.rules.get(rule_idx));
        write_rule(
            rule,
            &format!("FeatureTypeStyle[{fts_idx}]/Rule[{rule_idx}]"),
            rich_rule,
            is_se11,
            se_p,
            param_tag,
            out,
            report,
        );
    }

    out.push_str(&format!("      </{se_p}FeatureTypeStyle>\n"));
}

fn write_rendering_transform(rt: &RenderingTransform, indent: &str, out: &mut String) {
    out.push_str(&format!("{indent}<Transformation>\n"));
    out.push_str(&format!(
        "{indent}  <ogc:Function name=\"{}\">\n",
        xml_escape(&rt.process_id)
    ));
    for (k, v) in &rt.params {
        out.push_str(&format!("{indent}    <ogc:Function name=\"parameter\">\n"));
        out.push_str(&format!(
            "{indent}      <ogc:Literal>{}</ogc:Literal>\n",
            xml_escape(k)
        ));
        write_transform_param_val(v, &format!("{indent}      "), out);
        out.push_str(&format!("{indent}    </ogc:Function>\n"));
    }
    out.push_str(&format!("{indent}  </ogc:Function>\n"));
    out.push_str(&format!("{indent}</Transformation>\n"));
}

fn write_transform_param_val(v: &Value, indent: &str, out: &mut String) {
    match v {
        Value::Object(map) if map.len() == 1 && map.contains_key("property") => {
            if let Some(p) = map.get("property").and_then(Value::as_str) {
                out.push_str(&format!(
                    "{indent}<ogc:PropertyName>{}</ogc:PropertyName>\n",
                    xml_escape(p)
                ));
            }
        }
        Value::Array(items) => {
            for item in items {
                write_transform_param_val(item, indent, out);
            }
        }
        Value::String(s) => {
            out.push_str(&format!(
                "{indent}<ogc:Literal>{}</ogc:Literal>\n",
                xml_escape(s)
            ));
        }
        other => {
            out.push_str(&format!(
                "{indent}<ogc:Literal>{}</ogc:Literal>\n",
                xml_escape(&other.to_string())
            ));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_rule(
    rule: &StyleRule,
    rule_path: &str,
    rich_rule: Option<&crate::ir::RichRuleData>,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    out: &mut String,
    report: &mut ConversionReport,
) {
    out.push_str(&format!("        <{se_p}Rule>\n"));
    if !rule.name.is_empty() {
        out.push_str(&format!(
            "          <{se_p}Name>{}</{se_p}Name>\n",
            xml_escape(&rule.name)
        ));
    }
    write_description(
        rule.title.as_deref(),
        None,
        is_se11,
        se_p,
        "          ",
        out,
    );

    if let Some(filter) = &rule.filter {
        write_ogc_filter(filter, "          ", out);
    }
    if rule.else_filter {
        out.push_str(&format!("          <{se_p}ElseFilter/>\n"));
    }
    if let Some(min_s) = rule.scale_range.min_denominator {
        out.push_str(&format!(
            "          <{se_p}MinScaleDenominator>{min_s}</{se_p}MinScaleDenominator>\n"
        ));
    }
    if let Some(max_s) = rule.scale_range.max_denominator {
        out.push_str(&format!(
            "          <{se_p}MaxScaleDenominator>{max_s}</{se_p}MaxScaleDenominator>\n"
        ));
    }

    if let Some(rr) = rich_rule.filter(|r| !r.rich_symbolizers.is_empty()) {
        for rich in &rr.rich_symbolizers {
            match rich {
                RichSymbolizer::Polygon(p) => {
                    write_polygon_spec(p, is_se11, se_p, param_tag, "          ", out);
                }
                RichSymbolizer::Line(l) => {
                    write_line_spec(l, is_se11, se_p, param_tag, "          ", out);
                }
                RichSymbolizer::Point(g) => {
                    write_point_spec(g, is_se11, se_p, param_tag, "          ", out);
                }
                RichSymbolizer::Text(t) => {
                    write_text_spec(t, is_se11, se_p, param_tag, "          ", out);
                }
                RichSymbolizer::Raster(r) => {
                    write_raster_spec(r, is_se11, se_p, "          ", out);
                }
                RichSymbolizer::FillExtrusion(fe) => {
                    report.push_coded(
                        ConversionSeverity::Approximated,
                        codes::FILL_EXTRUSION_DOWNGRADED,
                        rule_path,
                        "MapLibre fill-extrusion exported to SLD as 2D PolygonSymbolizer (3D height dropped).",
                    );
                    let poly = PolygonSpec {
                        fill: Some(fe.fill.clone()),
                        stroke: None,
                        perpendicular_offset: 0.0,
                        displacement: [0.0; 2],
                        vendor_options: Default::default(),
                    };
                    write_polygon_spec(&poly, is_se11, se_p, param_tag, "          ", out);
                }
                RichSymbolizer::Heatmap(_) => {
                    report.push_coded(
                        ConversionSeverity::Approximated,
                        codes::HEATMAP_APPROXIMATED,
                        rule_path,
                        "MapLibre heatmap layer approximated via SLD FeatureTypeStyle Transformation.",
                    );
                }
                RichSymbolizer::Background(_) => {
                    report.push_coded(
                        ConversionSeverity::Unsupported,
                        codes::BACKGROUND_UNSUPPORTED_IN_SLD,
                        rule_path,
                        "MapLibre background symbolizer omitted in SLD export.",
                    );
                }
            }
        }
    } else {
        for sym in &rule.symbolizers {
            write_core_symbolizer(sym, is_se11, se_p, param_tag, "          ", out);
        }
    }

    out.push_str(&format!("        </{se_p}Rule>\n"));
}

fn write_core_symbolizer(
    sym: &Symbolizer,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    indent: &str,
    out: &mut String,
) {
    match sym {
        Symbolizer::Polygon {
            fill_color,
            fill_opacity,
            stroke_color,
            stroke_width,
            dash_array,
        } => {
            let poly = PolygonSpec {
                fill: fill_color.map(|c| FillSpec {
                    color: Some(c),
                    opacity: *fill_opacity,
                    ..FillSpec::default()
                }),
                stroke: stroke_color.map(|c| StrokeSpec {
                    color: c,
                    width: *stroke_width,
                    dash_array: dash_array.clone(),
                    ..StrokeSpec::default()
                }),
                perpendicular_offset: 0.0,
                displacement: [0.0; 2],
                vendor_options: Default::default(),
            };
            write_polygon_spec(&poly, is_se11, se_p, param_tag, indent, out);
        }
        Symbolizer::Line {
            stroke_color,
            stroke_width,
            stroke_opacity,
            dash_array,
            line_cap,
            line_join,
            offset,
        } => {
            let line = LineSpec {
                stroke: StrokeSpec {
                    color: *stroke_color,
                    width: *stroke_width,
                    opacity: *stroke_opacity,
                    dash_array: dash_array.clone(),
                    line_cap: crate::ir::LineCap::from_name(line_cap),
                    line_join: crate::ir::LineJoin::from_name(line_join),
                    perpendicular_offset: *offset,
                    ..StrokeSpec::default()
                },
                vendor_options: Default::default(),
            };
            write_line_spec(&line, is_se11, se_p, param_tag, indent, out);
        }
        Symbolizer::Point {
            mark_shape,
            size,
            fill_color,
            stroke_color,
            stroke_width,
            rotation_deg,
            icon_href,
        } => {
            let mark = if let Some(href) = icon_href {
                MarkKind::ExternalImage {
                    href: href.clone(),
                    format: Some("image/svg+xml".into()),
                }
            } else if let Some(wkt) = mark_shape.strip_prefix("wkt://") {
                MarkKind::Wkt(wkt.to_owned())
            } else {
                MarkKind::WellKnown(crate::ir::WellKnownMark::from_name(mark_shape))
            };
            let g = GraphicSpec {
                mark,
                size: *size,
                size_expr: None,
                opacity: 1.0,
                rotation_deg: *rotation_deg,
                rotation_expr: None,
                fill: fill_color.map(|c| FillSpec {
                    color: Some(c),
                    ..FillSpec::default()
                }),
                stroke: stroke_color.map(|c| StrokeSpec {
                    color: c,
                    width: *stroke_width,
                    ..StrokeSpec::default()
                }),
                anchor: [0.5, 0.5],
                displacement: [0.0, 0.0],
                icon_expr: None,
            };
            write_point_spec(&g, is_se11, se_p, param_tag, indent, out);
        }
        Symbolizer::Text {
            label_expr,
            font_family,
            font_size,
            fill_color,
            halo_color,
            halo_radius,
            follow_line,
            priority,
            vendor_options,
        } => {
            let t = TextSpec {
                label_expr: StyleExpr::Property(label_expr.clone()),
                font_family: font_family.clone(),
                font_size: *font_size,
                font_size_expr: None,
                font_weight: FontWeight::Normal,
                font_style: FontStyle::Normal,
                fill_color: *fill_color,
                fill_color_expr: None,
                fill_opacity: fill_color.a,
                halo: halo_color.map(|c| crate::ir::TextHalo {
                    color: c,
                    opacity: c.a,
                    radius: *halo_radius,
                }),
                placement: TextPlacement::default(),
                follow_line: *follow_line,
                priority_expr: if priority.abs() > f32::EPSILON {
                    Some(StyleExpr::Literal(crate::ir::StyleValue::Number(
                        f64::from(*priority),
                    )))
                } else {
                    None
                },
                group: false,
                repeat: None,
                auto_wrap: None,
                space_around: None,
                max_displacement: None,
                conflict_resolution: None,
                goodness_of_fit: None,
                partials: None,
                label_all_group: None,
                shield: None,
                vendor_options: vendor_options.clone(),
            };
            write_text_spec(&t, is_se11, se_p, param_tag, indent, out);
        }
        Symbolizer::Raster {
            opacity,
            band_indices,
            colormap,
            colormap_mode,
            hillshade_azimuth,
            hillshade_altitude,
        } => {
            let channel_selection = match band_indices.as_slice() {
                [r, g, b] => Some(ChannelSelection::Rgb {
                    red: crate::ir::BandRef {
                        source_channel_name: r.to_string(),
                        contrast_enhancement: None,
                    },
                    green: crate::ir::BandRef {
                        source_channel_name: g.to_string(),
                        contrast_enhancement: None,
                    },
                    blue: crate::ir::BandRef {
                        source_channel_name: b.to_string(),
                        contrast_enhancement: None,
                    },
                }),
                [g] => Some(ChannelSelection::Gray(crate::ir::BandRef {
                    source_channel_name: g.to_string(),
                    contrast_enhancement: None,
                })),
                _ => None,
            };
            let color_map = if !colormap.is_empty() {
                Some(ColorMapSpec {
                    kind: ColorMapType::from_name(colormap_mode),
                    extended: false,
                    nodata: None,
                    entries: colormap
                        .iter()
                        .map(|(q, c)| ColorMapEntry {
                            quantity: *q,
                            color: *c,
                            opacity: c.a,
                            label: None,
                        })
                        .collect(),
                })
            } else {
                None
            };
            let shaded_relief = if hillshade_azimuth.is_some() || hillshade_altitude.is_some() {
                Some(crate::ir::ShadedReliefSpec {
                    brightness_only: false,
                    relief_factor: 1.5,
                    azimuth_deg: *hillshade_azimuth,
                    altitude_deg: *hillshade_altitude,
                })
            } else {
                None
            };
            let r = RasterSpec {
                opacity: *opacity,
                channel_selection,
                color_map,
                contrast_enhancement: None,
                shaded_relief,
                brightness_min: None,
                brightness_max: None,
                saturation: None,
                contrast: None,
                resampling: None,
            };
            write_raster_spec(&r, is_se11, se_p, indent, out);
        }
    }
}

fn write_polygon_spec(
    p: &PolygonSpec,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    indent: &str,
    out: &mut String,
) {
    out.push_str(&format!("{indent}<{se_p}PolygonSymbolizer>\n"));
    let child = format!("{indent}  ");
    if let Some(fill) = &p.fill {
        write_fill(fill, is_se11, se_p, param_tag, &child, out);
    }
    if let Some(stroke) = &p.stroke {
        write_stroke(stroke, is_se11, se_p, param_tag, &child, out);
    }
    if p.perpendicular_offset.abs() > f32::EPSILON {
        out.push_str(&format!(
            "{child}<{se_p}PerpendicularOffset>{}</{se_p}PerpendicularOffset>\n",
            p.perpendicular_offset
        ));
    }
    for (k, v) in &p.vendor_options {
        out.push_str(&format!(
            "{child}<VendorOption name=\"{}\">{}</VendorOption>\n",
            xml_escape(k),
            xml_escape(v)
        ));
    }
    out.push_str(&format!("{indent}</{se_p}PolygonSymbolizer>\n"));
}

fn write_line_spec(
    l: &LineSpec,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    indent: &str,
    out: &mut String,
) {
    // Emit primary stroke and any additional multi-strokes as stacked LineSymbolizers.
    let mut strokes = vec![&l.stroke];
    strokes.extend(l.stroke.additional_strokes.iter());
    for stroke in strokes {
        out.push_str(&format!("{indent}<{se_p}LineSymbolizer>\n"));
        let child = format!("{indent}  ");
        write_stroke(stroke, is_se11, se_p, param_tag, &child, out);
        if stroke.perpendicular_offset.abs() > f32::EPSILON {
            out.push_str(&format!(
                "{child}<{se_p}PerpendicularOffset>{}</{se_p}PerpendicularOffset>\n",
                stroke.perpendicular_offset
            ));
        }
        for (k, v) in &l.vendor_options {
            out.push_str(&format!(
                "{child}<VendorOption name=\"{}\">{}</VendorOption>\n",
                xml_escape(k),
                xml_escape(v)
            ));
        }
        out.push_str(&format!("{indent}</{se_p}LineSymbolizer>\n"));
    }
}

fn write_point_spec(
    g: &GraphicSpec,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    indent: &str,
    out: &mut String,
) {
    out.push_str(&format!("{indent}<{se_p}PointSymbolizer>\n"));
    write_graphic(g, is_se11, se_p, param_tag, &format!("{indent}  "), out);
    out.push_str(&format!("{indent}</{se_p}PointSymbolizer>\n"));
}

fn write_fill(
    f: &FillSpec,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    indent: &str,
    out: &mut String,
) {
    let child = format!("{indent}  ");
    out.push_str(&format!("{indent}<{se_p}Fill>\n"));
    if let Some(gf) = &f.graphic_fill {
        out.push_str(&format!("{child}<{se_p}GraphicFill>\n"));
        write_graphic(
            &gf.graphic,
            is_se11,
            se_p,
            param_tag,
            &format!("{child}  "),
            out,
        );
        out.push_str(&format!("{child}</{se_p}GraphicFill>\n"));
    }
    if let Some(expr) = &f.color_expr {
        out.push_str(&format!("{child}<{param_tag} name=\"fill\">"));
        write_style_expr_xml(expr, is_se11, &format!("{child}  "), out);
        out.push_str(&format!("</{param_tag}>\n"));
    } else if let Some(c) = f.color {
        out.push_str(&format!(
            "{child}<{param_tag} name=\"fill\">{}</{param_tag}>\n",
            c.to_hex()
        ));
    }
    if let Some(expr) = &f.opacity_expr {
        out.push_str(&format!("{child}<{param_tag} name=\"fill-opacity\">"));
        write_style_expr_xml(expr, is_se11, &format!("{child}  "), out);
        out.push_str(&format!("</{param_tag}>\n"));
    } else if (f.opacity - 1.0).abs() > 1e-4 {
        out.push_str(&format!(
            "{child}<{param_tag} name=\"fill-opacity\">{}</{param_tag}>\n",
            f.opacity
        ));
    }
    out.push_str(&format!("{indent}</{se_p}Fill>\n"));
}

fn write_stroke(
    s: &StrokeSpec,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    indent: &str,
    out: &mut String,
) {
    let child = format!("{indent}  ");
    out.push_str(&format!("{indent}<{se_p}Stroke>\n"));
    if let Some(gs) = &s.graphic_stroke {
        out.push_str(&format!("{child}<{se_p}GraphicStroke>\n"));
        write_graphic(gs, is_se11, se_p, param_tag, &format!("{child}  "), out);
        out.push_str(&format!("{child}</{se_p}GraphicStroke>\n"));
    }
    if let Some(expr) = &s.color_expr {
        out.push_str(&format!("{child}<{param_tag} name=\"stroke\">"));
        write_style_expr_xml(expr, is_se11, &format!("{child}  "), out);
        out.push_str(&format!("</{param_tag}>\n"));
    } else {
        out.push_str(&format!(
            "{child}<{param_tag} name=\"stroke\">{}</{param_tag}>\n",
            s.color.to_hex()
        ));
    }
    if let Some(expr) = &s.width_expr {
        out.push_str(&format!("{child}<{param_tag} name=\"stroke-width\">"));
        write_style_expr_xml(expr, is_se11, &format!("{child}  "), out);
        out.push_str(&format!("</{param_tag}>\n"));
    } else {
        out.push_str(&format!(
            "{child}<{param_tag} name=\"stroke-width\">{}</{param_tag}>\n",
            s.width
        ));
    }
    if (s.opacity - 1.0).abs() > 1e-4 {
        out.push_str(&format!(
            "{child}<{param_tag} name=\"stroke-opacity\">{}</{param_tag}>\n",
            s.opacity
        ));
    }
    if s.line_cap != crate::ir::LineCap::Butt {
        out.push_str(&format!(
            "{child}<{param_tag} name=\"stroke-linecap\">{}</{param_tag}>\n",
            s.line_cap.as_str()
        ));
    }
    if s.line_join != crate::ir::LineJoin::Miter {
        out.push_str(&format!(
            "{child}<{param_tag} name=\"stroke-linejoin\">{}</{param_tag}>\n",
            s.line_join.as_str()
        ));
    }
    if !s.dash_array.is_empty() {
        let joined = s
            .dash_array
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!(
            "{child}<{param_tag} name=\"stroke-dasharray\">{joined}</{param_tag}>\n"
        ));
    }
    if s.dash_offset.abs() > f32::EPSILON {
        out.push_str(&format!(
            "{child}<{param_tag} name=\"stroke-dashoffset\">{}</{param_tag}>\n",
            s.dash_offset
        ));
    }
    out.push_str(&format!("{indent}</{se_p}Stroke>\n"));
}

fn write_graphic(
    g: &GraphicSpec,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    indent: &str,
    out: &mut String,
) {
    let child = format!("{indent}  ");
    out.push_str(&format!("{indent}<{se_p}Graphic>\n"));
    match &g.mark {
        MarkKind::WellKnown(wk) => {
            out.push_str(&format!("{child}<{se_p}Mark>\n"));
            out.push_str(&format!(
                "{child}  <{se_p}WellKnownName>{}</{se_p}WellKnownName>\n",
                xml_escape(wk.as_str())
            ));
            if let Some(fill) = &g.fill {
                write_fill(fill, is_se11, se_p, param_tag, &format!("{child}  "), out);
            }
            if let Some(stroke) = &g.stroke {
                write_stroke(stroke, is_se11, se_p, param_tag, &format!("{child}  "), out);
            }
            out.push_str(&format!("{child}</{se_p}Mark>\n"));
        }
        MarkKind::Wkt(wkt) => {
            out.push_str(&format!("{child}<{se_p}Mark>\n"));
            out.push_str(&format!(
                "{child}  <{se_p}WellKnownName>wkt://{}</{se_p}WellKnownName>\n",
                xml_escape(wkt)
            ));
            if let Some(fill) = &g.fill {
                write_fill(fill, is_se11, se_p, param_tag, &format!("{child}  "), out);
            }
            if let Some(stroke) = &g.stroke {
                write_stroke(stroke, is_se11, se_p, param_tag, &format!("{child}  "), out);
            }
            out.push_str(&format!("{child}</{se_p}Mark>\n"));
        }
        MarkKind::ExternalImage { href, format } => {
            out.push_str(&format!("{child}<{se_p}ExternalGraphic>\n"));
            out.push_str(&format!(
                "{child}  <{se_p}OnlineResource xlink:type=\"simple\" xlink:href=\"{}\"/>\n",
                xml_escape(href)
            ));
            let fmt = format.as_deref().unwrap_or("image/svg+xml");
            out.push_str(&format!(
                "{child}  <{se_p}Format>{}</{se_p}Format>\n",
                xml_escape(fmt)
            ));
            out.push_str(&format!("{child}</{se_p}ExternalGraphic>\n"));
        }
        MarkKind::SvgInline(svg) => {
            out.push_str(&format!("{child}<{se_p}ExternalGraphic>\n"));
            out.push_str(&format!(
                "{child}  <{se_p}InlineContent encoding=\"xml\">{}</{se_p}InlineContent>\n",
                xml_escape(svg)
            ));
            out.push_str(&format!(
                "{child}  <{se_p}Format>image/svg+xml</{se_p}Format>\n"
            ));
            out.push_str(&format!("{child}</{se_p}ExternalGraphic>\n"));
        }
    }
    if (g.opacity - 1.0).abs() > 1e-4 {
        out.push_str(&format!(
            "{child}<{se_p}Opacity>{}</{se_p}Opacity>\n",
            g.opacity
        ));
    }
    out.push_str(&format!("{child}<{se_p}Size>{}</{se_p}Size>\n", g.size));
    if g.rotation_deg.abs() > f32::EPSILON {
        out.push_str(&format!(
            "{child}<{se_p}Rotation>{}</{se_p}Rotation>\n",
            g.rotation_deg
        ));
    }
    out.push_str(&format!("{indent}</{se_p}Graphic>\n"));
}

fn write_text_spec(
    t: &TextSpec,
    is_se11: bool,
    se_p: &str,
    param_tag: &str,
    indent: &str,
    out: &mut String,
) {
    let child = format!("{indent}  ");
    out.push_str(&format!("{indent}<{se_p}TextSymbolizer>\n"));
    out.push_str(&format!("{child}<{se_p}Label>"));
    write_style_expr_xml(&t.label_expr, is_se11, &format!("{child}  "), out);
    out.push_str(&format!("</{se_p}Label>\n"));

    out.push_str(&format!("{child}<{se_p}Font>\n"));
    for fam in &t.font_family {
        out.push_str(&format!(
            "{child}  <{param_tag} name=\"font-family\">{}</{param_tag}>\n",
            xml_escape(fam)
        ));
    }
    out.push_str(&format!(
        "{child}  <{param_tag} name=\"font-size\">{}</{param_tag}>\n",
        t.font_size
    ));
    if matches!(t.font_weight, FontWeight::Bold) {
        out.push_str(&format!(
            "{child}  <{param_tag} name=\"font-weight\">bold</{param_tag}>\n"
        ));
    }
    match t.font_style {
        FontStyle::Italic => out.push_str(&format!(
            "{child}  <{param_tag} name=\"font-style\">italic</{param_tag}>\n"
        )),
        FontStyle::Oblique => out.push_str(&format!(
            "{child}  <{param_tag} name=\"font-style\">oblique</{param_tag}>\n"
        )),
        FontStyle::Normal => {}
    }
    out.push_str(&format!("{child}</{se_p}Font>\n"));

    out.push_str(&format!("{child}<{se_p}LabelPlacement>\n"));
    match &t.placement {
        TextPlacement::Point(pp) => {
            out.push_str(&format!("{child}  <{se_p}PointPlacement>\n"));
            out.push_str(&format!("{child}    <{se_p}AnchorPoint>\n"));
            out.push_str(&format!(
                "{child}      <{se_p}AnchorPointX>{}</{se_p}AnchorPointX>\n",
                pp.anchor[0]
            ));
            out.push_str(&format!(
                "{child}      <{se_p}AnchorPointY>{}</{se_p}AnchorPointY>\n",
                pp.anchor[1]
            ));
            out.push_str(&format!("{child}    </{se_p}AnchorPoint>\n"));
            if pp.displacement[0].abs() > f32::EPSILON || pp.displacement[1].abs() > f32::EPSILON {
                out.push_str(&format!("{child}    <{se_p}Displacement>\n"));
                out.push_str(&format!(
                    "{child}      <{se_p}DisplacementX>{}</{se_p}DisplacementX>\n",
                    pp.displacement[0]
                ));
                out.push_str(&format!(
                    "{child}      <{se_p}DisplacementY>{}</{se_p}DisplacementY>\n",
                    pp.displacement[1]
                ));
                out.push_str(&format!("{child}    </{se_p}Displacement>\n"));
            }
            if pp.rotation_deg.abs() > f32::EPSILON {
                out.push_str(&format!(
                    "{child}    <{se_p}Rotation>{}</{se_p}Rotation>\n",
                    pp.rotation_deg
                ));
            }
            out.push_str(&format!("{child}  </{se_p}PointPlacement>\n"));
        }
        TextPlacement::Line(lp) => {
            out.push_str(&format!("{child}  <{se_p}LinePlacement>\n"));
            out.push_str(&format!(
                "{child}    <{se_p}PerpendicularOffset>{}</{se_p}PerpendicularOffset>\n",
                lp.perpendicular_offset
            ));
            if is_se11 && lp.is_repeated {
                out.push_str(&format!(
                    "{child}    <{se_p}IsRepeated>true</{se_p}IsRepeated>\n"
                ));
            }
            out.push_str(&format!("{child}  </{se_p}LinePlacement>\n"));
        }
    }
    out.push_str(&format!("{child}</{se_p}LabelPlacement>\n"));

    if let Some(halo) = &t.halo {
        out.push_str(&format!("{child}<{se_p}Halo>\n"));
        out.push_str(&format!(
            "{child}  <{se_p}Radius>{}</{se_p}Radius>\n",
            halo.radius
        ));
        let hf = FillSpec {
            color: Some(halo.color),
            opacity: halo.opacity,
            ..FillSpec::default()
        };
        write_fill(&hf, is_se11, se_p, param_tag, &format!("{child}  "), out);
        out.push_str(&format!("{child}</{se_p}Halo>\n"));
    }

    let tf = FillSpec {
        color: Some(t.fill_color),
        color_expr: t.fill_color_expr.clone(),
        opacity: t.fill_opacity,
        ..FillSpec::default()
    };
    write_fill(&tf, is_se11, se_p, param_tag, &child, out);

    if let Some(shield) = &t.shield {
        write_graphic(&shield.graphic, is_se11, se_p, param_tag, &child, out);
    }

    if let Some(prio) = &t.priority_expr {
        out.push_str(&format!("{child}<Priority>"));
        write_style_expr_xml(prio, is_se11, &format!("{child}  "), out);
        out.push_str("</Priority>\n");
    }

    // Emit structured + verbatim vendor options cleanly without duplication.
    let mut emitted_opts = t.vendor_options.clone();
    if t.follow_line {
        emitted_opts.insert("followLine".into(), "true".into());
    }
    if t.group {
        emitted_opts.insert("group".into(), "yes".into());
    }
    if let Some(rep) = t.repeat {
        emitted_opts.insert("repeat".into(), format!("{rep}"));
    }
    if let Some(aw) = t.auto_wrap {
        emitted_opts.insert("autoWrap".into(), format!("{aw}"));
    }
    if let Some(sa) = t.space_around {
        emitted_opts.insert("spaceAround".into(), format!("{sa}"));
    }
    if let Some(md) = t.max_displacement {
        emitted_opts.insert("maxDisplacement".into(), format!("{md}"));
    }
    if let Some(cr) = t.conflict_resolution {
        emitted_opts.insert("conflictResolution".into(), cr.to_string());
    }
    if let Some(gof) = t.goodness_of_fit {
        emitted_opts.insert("goodnessOfFit".into(), format!("{gof}"));
    }
    if let Some(p) = t.partials {
        emitted_opts.insert("partials".into(), p.to_string());
    }
    if let Some(lag) = t.label_all_group {
        emitted_opts.insert("labelAllGroup".into(), lag.to_string());
    }
    if let Some(shield) = &t.shield {
        if shield.resize_mode != ShieldResizeMode::None {
            let mode = match shield.resize_mode {
                ShieldResizeMode::Stretch => "stretch",
                ShieldResizeMode::Proportional => "proportional",
                ShieldResizeMode::None => "none",
            };
            emitted_opts.insert("graphic-resize".into(), mode.into());
        }
        if shield.margin.iter().any(|m| m.abs() > f32::EPSILON) {
            emitted_opts.insert(
                "graphic-margin".into(),
                format!(
                    "{} {} {} {}",
                    shield.margin[0], shield.margin[1], shield.margin[2], shield.margin[3]
                ),
            );
        }
    }
    for (k, v) in &emitted_opts {
        out.push_str(&format!(
            "{child}<VendorOption name=\"{}\">{}</VendorOption>\n",
            xml_escape(k),
            xml_escape(v)
        ));
    }

    out.push_str(&format!("{indent}</{se_p}TextSymbolizer>\n"));
}

fn write_raster_spec(r: &RasterSpec, is_se11: bool, se_p: &str, indent: &str, out: &mut String) {
    let child = format!("{indent}  ");
    out.push_str(&format!("{indent}<{se_p}RasterSymbolizer>\n"));
    out.push_str(&format!(
        "{child}<{se_p}Opacity>{}</{se_p}Opacity>\n",
        r.opacity
    ));

    if let Some(cs) = &r.channel_selection {
        out.push_str(&format!("{child}<{se_p}ChannelSelection>\n"));
        match cs {
            ChannelSelection::Rgb { red, green, blue } => {
                write_band_channel("RedChannel", red, se_p, &format!("{child}  "), out);
                write_band_channel("GreenChannel", green, se_p, &format!("{child}  "), out);
                write_band_channel("BlueChannel", blue, se_p, &format!("{child}  "), out);
            }
            ChannelSelection::Gray(g) => {
                write_band_channel("GrayChannel", g, se_p, &format!("{child}  "), out);
            }
        }
        out.push_str(&format!("{child}</{se_p}ChannelSelection>\n"));
    }

    if let Some(cm) = &r.color_map {
        write_color_map(cm, is_se11, se_p, &child, out);
    }

    if let Some(ce) = &r.contrast_enhancement {
        write_contrast_enhancement(ce, se_p, &child, out);
    }

    if let Some(sr) = &r.shaded_relief {
        out.push_str(&format!("{child}<{se_p}ShadedRelief>\n"));
        out.push_str(&format!(
            "{child}  <{se_p}BrightnessOnly>{}</{se_p}BrightnessOnly>\n",
            sr.brightness_only
        ));
        out.push_str(&format!(
            "{child}  <{se_p}ReliefFactor>{}</{se_p}ReliefFactor>\n",
            sr.relief_factor
        ));
        out.push_str(&format!("{child}</{se_p}ShadedRelief>\n"));
    }

    out.push_str(&format!("{indent}</{se_p}RasterSymbolizer>\n"));
}

fn write_band_channel(
    tag: &str,
    band: &crate::ir::BandRef,
    se_p: &str,
    indent: &str,
    out: &mut String,
) {
    out.push_str(&format!("{indent}<{se_p}{tag}>\n"));
    out.push_str(&format!(
        "{indent}  <{se_p}SourceChannelName>{}</{se_p}SourceChannelName>\n",
        xml_escape(&band.source_channel_name)
    ));
    if let Some(ce) = &band.contrast_enhancement {
        write_contrast_enhancement(ce, se_p, &format!("{indent}  "), out);
    }
    out.push_str(&format!("{indent}</{se_p}{tag}>\n"));
}

fn write_contrast_enhancement(
    ce: &ContrastEnhancement,
    se_p: &str,
    indent: &str,
    out: &mut String,
) {
    out.push_str(&format!("{indent}<{se_p}ContrastEnhancement>\n"));
    match &ce.method {
        ContrastMethod::None => {}
        ContrastMethod::Normalize => {
            out.push_str(&format!("{indent}  <{se_p}Normalize/>\n"));
        }
        ContrastMethod::Histogram => {
            out.push_str(&format!("{indent}  <{se_p}Histogram/>\n"));
        }
        ContrastMethod::MinMax { min, max } => {
            out.push_str(&format!("{indent}  <{se_p}Normalize>\n"));
            out.push_str(&format!(
                "{indent}    <VendorOption name=\"algorithm\">StretchToMinimumMaximum</VendorOption>\n"
            ));
            if let Some(lo) = min {
                out.push_str(&format!(
                    "{indent}    <VendorOption name=\"minValue\">{lo}</VendorOption>\n"
                ));
            }
            if let Some(hi) = max {
                out.push_str(&format!(
                    "{indent}    <VendorOption name=\"maxValue\">{hi}</VendorOption>\n"
                ));
            }
            out.push_str(&format!("{indent}  </{se_p}Normalize>\n"));
        }
        ContrastMethod::Percentile { low, high } => {
            out.push_str(&format!("{indent}  <{se_p}Normalize>\n"));
            out.push_str(&format!(
                "{indent}    <VendorOption name=\"algorithm\">Percentile</VendorOption>\n"
            ));
            out.push_str(&format!(
                "{indent}    <VendorOption name=\"lowPercentile\">{low}</VendorOption>\n"
            ));
            out.push_str(&format!(
                "{indent}    <VendorOption name=\"highPercentile\">{high}</VendorOption>\n"
            ));
            out.push_str(&format!("{indent}  </{se_p}Normalize>\n"));
        }
        ContrastMethod::StdDev { factor } => {
            out.push_str(&format!("{indent}  <{se_p}Normalize>\n"));
            out.push_str(&format!(
                "{indent}    <VendorOption name=\"algorithm\">StdDev</VendorOption>\n"
            ));
            out.push_str(&format!(
                "{indent}    <VendorOption name=\"stdDev\">{factor}</VendorOption>\n"
            ));
            out.push_str(&format!("{indent}  </{se_p}Normalize>\n"));
        }
    }
    if let Some(g) = ce.gamma {
        out.push_str(&format!(
            "{indent}  <{se_p}GammaValue>{g}</{se_p}GammaValue>\n"
        ));
    }
    out.push_str(&format!("{indent}</{se_p}ContrastEnhancement>\n"));
}

fn write_color_map(cm: &ColorMapSpec, is_se11: bool, se_p: &str, indent: &str, out: &mut String) {
    if is_se11 && cm.kind == ColorMapType::Ramp {
        out.push_str(&format!("{indent}<{se_p}ColorMap>\n"));
        out.push_str(&format!(
            "{indent}  <{se_p}Interpolate fallbackValue=\"#000000\" method=\"color\" mode=\"linear\">\n"
        ));
        out.push_str(&format!(
            "{indent}    <{se_p}LookupValue>Rasterdata</{se_p}LookupValue>\n"
        ));
        for e in &cm.entries {
            out.push_str(&format!("{indent}    <{se_p}InterpolationPoint>\n"));
            out.push_str(&format!(
                "{indent}      <{se_p}Data>{}</{se_p}Data>\n",
                e.quantity
            ));
            out.push_str(&format!(
                "{indent}      <{se_p}Value>{}</{se_p}Value>\n",
                e.color.to_hex()
            ));
            out.push_str(&format!("{indent}    </{se_p}InterpolationPoint>\n"));
        }
        out.push_str(&format!("{indent}  </{se_p}Interpolate>\n"));
        out.push_str(&format!("{indent}</{se_p}ColorMap>\n"));
    } else {
        let ext_attr = if cm.extended {
            " extended=\"true\""
        } else {
            ""
        };
        out.push_str(&format!(
            "{indent}<{se_p}ColorMap type=\"{}\"{ext_attr}>\n",
            cm.kind.as_str()
        ));
        for e in &cm.entries {
            let label_attr = match &e.label {
                Some(lbl) => format!(" label=\"{}\"", xml_escape(lbl)),
                None => String::new(),
            };
            out.push_str(&format!(
                "{indent}  <{se_p}ColorMapEntry color=\"{}\" quantity=\"{}\" opacity=\"{}\"{label_attr}/>\n",
                e.color.to_hex(),
                e.quantity,
                e.opacity,
            ));
        }
        out.push_str(&format!("{indent}</{se_p}ColorMap>\n"));
    }
}
