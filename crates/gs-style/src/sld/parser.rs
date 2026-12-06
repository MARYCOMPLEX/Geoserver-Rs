//! Clean-room OGC SLD 1.0.0 & Symbology Encoding 1.1.0 XML parser (`SLD-01`, `SLD-02`, `SLD-04`..`SLD-12`).
//!
//! Standards referenced:
//! - OGC Styled Layer Descriptor Profile of WMS 1.0.0 (OGC 02-070)
//! - OGC Symbology Encoding Implementation Specification 1.1.0 (OGC 05-077r4)
//! - OGC Filter Encoding Implementation Specification 1.1.0 (OGC 04-095)

use crate::diagnostics::codes;
use crate::ir::{
    project_rich_to_core_symbolizer, BandRef, ChannelSelection, ColorMapEntry, ColorMapSpec,
    ColorMapType, ContrastEnhancement, ContrastMethod, FillSpec, FontStyle, FontWeight,
    GraphicFillSpec, GraphicSpec, LineCap, LineJoin, LinePlacement, LineSpec, MarkKind,
    PointPlacement, PolygonSpec, RasterSpec, RenderingTransform, RichPassData, RichRuleData,
    RichSymbolizer, ShadedReliefSpec, ShieldResizeMode, StrokeSpec, StyleExpr, StyleExtensions,
    StyleValue, TextHalo, TextPlacement, TextShield, TextSpec, WellKnownMark,
};
use crate::sld::dom::{parse_xml_secure, SldSecurityLimits, XmlElement};
use crate::sld::filter::{parse_filter_element, parse_parameter_expr};
use crate::{
    ConversionReport, ConversionSeverity, FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleFormat,
    StyleIR, StyleRule,
};
use gs_kernel::{GsError, GsResult};
use serde_json::Value;
use std::collections::BTreeMap;

/// Parse an OGC SLD 1.0 or SLD 1.1 / SE 1.1 XML string into [`StyleIR`] and [`ConversionReport`].
pub fn parse_sld_with_limits(
    xml: &str,
    expected_format: Option<StyleFormat>,
    limits: &SldSecurityLimits,
) -> GsResult<(StyleIR, ConversionReport)> {
    let root = parse_xml_secure(xml, limits)?;
    if root.local_name != "StyledLayerDescriptor" && root.local_name != "FeatureTypeStyle" {
        return Err(GsError::Style {
            message: format!(
                "expected <StyledLayerDescriptor> or <FeatureTypeStyle> root element, found <{}>",
                root.qname
            ),
        });
    }

    let detected_format = detect_sld_format(&root, expected_format);
    let mut report = ConversionReport::new(Some(detected_format), None);

    // Handle standalone <FeatureTypeStyle> (SE 1.1 fragment) as well as full SLD documents.
    if root.local_name == "FeatureTypeStyle" {
        let mut rule_counter = 0usize;
        let (fts, rich_pass) = parse_feature_type_style(
            &root,
            0,
            xml,
            limits,
            &mut rule_counter,
            &mut report,
        )?;
        let name = fts
            .name
            .clone()
            .unwrap_or_else(|| "unnamed_style".to_owned());
        let mut style = StyleIR::new(name);
        style.feature_type_styles.push(fts);
        let ext = StyleExtensions {
            passes: vec![rich_pass],
            ..StyleExtensions::default()
        };
        style.set_extensions(&ext);
        return Ok((style, report));
    }

    // Locate first NamedLayer or UserLayer.
    let mut named_layer: Option<String> = None;
    let mut is_user_layer = false;
    let layer_el = if let Some(nl) = root.child("NamedLayer") {
        named_layer = nl.child("Name").map(XmlElement::text_trimmed);
        Some(nl)
    } else if let Some(ul) = root.child("UserLayer") {
        is_user_layer = true;
        named_layer = ul.child("Name").map(XmlElement::text_trimmed);
        Some(ul)
    } else {
        None
    };

    let Some(layer_el) = layer_el else {
        return Err(GsError::Style {
            message: "SLD document contains neither <NamedLayer> nor <UserLayer>".into(),
        });
    };

    // Note if additional layers exist in the same SLD document.
    let extra_layers = root
        .children_named("NamedLayer")
        .count()
        + root.children_named("UserLayer").count();
    if extra_layers > 1 {
        report.push_located(
            ConversionSeverity::Approximated,
            codes::UNSUPPORTED_SLD_ELEMENT,
            "StyledLayerDescriptor",
            xml,
            root.byte_offset,
            format!(
                "SLD document contains {extra_layers} layers; compiled first layer into StyleIR."
            ),
        );
    }

    let user_style = layer_el.child("UserStyle").ok_or_else(|| GsError::Style {
        message: format!("SLD <{}> contains no <UserStyle>", layer_el.local_name),
    })?;

    let style_name = user_style
        .child("Name")
        .map(XmlElement::text_trimmed)
        .filter(|s| !s.is_empty())
        .or_else(|| named_layer.clone())
        .unwrap_or_else(|| "unnamed_style".to_owned());

    let (title, abstract_text) = extract_title_and_abstract(user_style);

    let mut feature_type_styles = Vec::new();
    let mut rich_passes = Vec::new();
    let mut total_rules = 0usize;

    for (fts_idx, fts_el) in user_style.children_named("FeatureTypeStyle").enumerate() {
        let (fts, rich_pass) = parse_feature_type_style(
            fts_el,
            fts_idx,
            xml,
            limits,
            &mut total_rules,
            &mut report,
        )?;
        feature_type_styles.push(fts);
        rich_passes.push(rich_pass);
    }

    let mut style = StyleIR {
        name: style_name,
        title,
        abstract_text,
        feature_type_styles,
        metadata: BTreeMap::new(),
    };

    let ext = StyleExtensions {
        named_layer,
        is_user_layer,
        passes: rich_passes,
        ..StyleExtensions::default()
    };
    style.set_extensions(&ext);

    Ok((style, report))
}

fn detect_sld_format(root: &XmlElement, expected: Option<StyleFormat>) -> StyleFormat {
    if let Some(version) = root.attr("version") {
        if version.starts_with("1.1") {
            return StyleFormat::Sld11;
        }
        if version.starts_with("1.0") {
            return StyleFormat::Sld10;
        }
    }
    if root.attrs.values().any(|v| v.contains("/se"))
        || root.qname.starts_with("se:")
        || root.qname.starts_with("sld:")
    {
        return StyleFormat::Sld11;
    }
    expected.unwrap_or(StyleFormat::Sld10)
}

fn extract_title_and_abstract(el: &XmlElement) -> (Option<String>, Option<String>) {
    if let Some(desc) = el.child("Description") {
        let title = desc
            .child("Title")
            .map(XmlElement::text_trimmed)
            .filter(|s| !s.is_empty());
        let abs = desc
            .child("Abstract")
            .map(XmlElement::text_trimmed)
            .filter(|s| !s.is_empty());
        (title, abs)
    } else {
        let title = el
            .child("Title")
            .map(XmlElement::text_trimmed)
            .filter(|s| !s.is_empty());
        let abs = el
            .child("Abstract")
            .map(XmlElement::text_trimmed)
            .filter(|s| !s.is_empty());
        (title, abs)
    }
}

fn parse_feature_type_style(
    fts_el: &XmlElement,
    fts_idx: usize,
    xml: &str,
    limits: &SldSecurityLimits,
    total_rules: &mut usize,
    report: &mut ConversionReport,
) -> GsResult<(FeatureTypeStyleIr, RichPassData)> {
    let fts_path = format!("FeatureTypeStyle[{fts_idx}]");
    let name = fts_el
        .child("Name")
        .map(XmlElement::text_trimmed)
        .filter(|s| !s.is_empty());

    let mut render_transform: Option<Value> = None;
    let mut rules = Vec::new();
    let mut rich_rules = Vec::new();

    for child in fts_el.child_elements() {
        match child.local_name.as_str() {
            "Name" | "Title" | "Abstract" | "Description" | "FeatureTypeName"
            | "SemanticTypeIdentifier" => {}
            "Transformation" => {
                if let Some(rt) = parse_rendering_transform(child, &fts_path, xml, report) {
                    render_transform = serde_json::to_value(rt).ok();
                }
            }
            "Rule" => {
                *total_rules += 1;
                if *total_rules > limits.max_rules {
                    return Err(GsError::Style {
                        message: format!(
                            "SLD document exceeds maximum rule limit of {}",
                            limits.max_rules
                        ),
                    });
                }
                let rule_idx = rules.len();
                let (rule, rich_rule) =
                    parse_rule(child, &format!("{fts_path}/Rule[{rule_idx}]"), xml, report);
                rules.push(rule);
                rich_rules.push(rich_rule);
            }
            "VendorOption" => {
                let opt_name = child.attr("name").unwrap_or("unknown");
                report.push_located(
                    ConversionSeverity::Info,
                    codes::VENDOR_OPTION_APPROXIMATED,
                    format!("{fts_path}/VendorOption[@name='{opt_name}']"),
                    xml,
                    child.byte_offset,
                    format!("FeatureTypeStyle VendorOption '{opt_name}' recorded."),
                );
            }
            other => {
                report.push_located(
                    ConversionSeverity::Unsupported,
                    codes::UNSUPPORTED_SLD_ELEMENT,
                    format!("{fts_path}/{other}"),
                    xml,
                    child.byte_offset,
                    format!("Unrecognized element '<{other}>' inside FeatureTypeStyle."),
                );
            }
        }
    }

    Ok((
        FeatureTypeStyleIr {
            name,
            rules,
            render_transform,
        },
        RichPassData { rules: rich_rules },
    ))
}

/// Parse `<Transformation>` rendering transform declaration (`SLD-12`).
fn parse_rendering_transform(
    tx_el: &XmlElement,
    fts_path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> Option<RenderingTransform> {
    let func_el = tx_el.child("Function")?;
    let process_id = func_el.attr("name").unwrap_or("unknown").to_owned();
    let mut params = BTreeMap::new();

    for child in func_el.child_elements() {
        if child.local_name == "Function"
            && child
                .attr("name")
                .is_some_and(|n| n.eq_ignore_ascii_case("parameter"))
        {
            let mut arg_iter = child.child_elements();
            if let Some(key_el) = arg_iter.next() {
                let key = key_el.text_trimmed();
                let vals: Vec<Value> = arg_iter.map(xml_arg_to_json).collect();
                let val = match vals.len() {
                    0 => Value::Bool(true),
                    1 => vals.into_iter().next().unwrap_or(Value::Null),
                    _ => Value::Array(vals),
                };
                if !key.is_empty() {
                    params.insert(key, val);
                }
            }
        } else {
            report.push_located(
                ConversionSeverity::Info,
                codes::UNSUPPORTED_SLD_ELEMENT,
                format!("{fts_path}/Transformation/{}", child.local_name),
                xml,
                child.byte_offset,
                format!(
                    "Non-parameter child '<{}>' inside Transformation '{process_id}'.",
                    child.local_name
                ),
            );
        }
    }

    Some(RenderingTransform { process_id, params })
}

fn xml_arg_to_json(el: &XmlElement) -> Value {
    let text = el.text_trimmed();
    if el.local_name == "PropertyName" || el.local_name == "ValueReference" {
        return serde_json::json!({ "property": text });
    }
    if text.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if text.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    if let Ok(i) = text.parse::<i64>() {
        return Value::Number(i.into());
    }
    if let Ok(f) = text.parse::<f64>() {
        if let Some(num) = serde_json::Number::from_f64(f) {
            return Value::Number(num);
        }
    }
    Value::String(text)
}

fn parse_rule(
    rule_el: &XmlElement,
    rule_path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> (StyleRule, RichRuleData) {
    let name = rule_el
        .child("Name")
        .map(XmlElement::text_trimmed)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| rule_path.to_owned());
    let (title, _) = extract_title_and_abstract(rule_el);

    let mut filter = None;
    let mut else_filter = false;
    let mut scale_range = ScaleRange::default();
    let mut symbolizers = Vec::new();
    let mut rich_symbolizers = Vec::new();

    for child in rule_el.child_elements() {
        match child.local_name.as_str() {
            "Name" | "Title" | "Abstract" | "Description" | "LegendGraphic" => {}
            "Filter" => {
                filter = parse_filter_element(child, rule_path, xml, report);
            }
            "ElseFilter" => {
                else_filter = true;
            }
            "MinScaleDenominator" => {
                if let Ok(val) = child.text_trimmed().parse::<f64>() {
                    scale_range.min_denominator = Some(val);
                }
            }
            "MaxScaleDenominator" => {
                if let Ok(val) = child.text_trimmed().parse::<f64>() {
                    scale_range.max_denominator = Some(val);
                }
            }
            "PolygonSymbolizer" => {
                let spec = parse_polygon_symbolizer(
                    child,
                    &format!("{rule_path}/PolygonSymbolizer"),
                    xml,
                    report,
                );
                let rich = RichSymbolizer::Polygon(spec);
                if let Some(core) = project_rich_to_core_symbolizer(&rich) {
                    symbolizers.push(core);
                }
                rich_symbolizers.push(rich);
            }
            "LineSymbolizer" => {
                let spec = parse_line_symbolizer(
                    child,
                    &format!("{rule_path}/LineSymbolizer"),
                    xml,
                    report,
                );
                let rich = RichSymbolizer::Line(spec);
                if let Some(core) = project_rich_to_core_symbolizer(&rich) {
                    symbolizers.push(core);
                }
                rich_symbolizers.push(rich);
            }
            "PointSymbolizer" => {
                let spec = parse_point_symbolizer(
                    child,
                    &format!("{rule_path}/PointSymbolizer"),
                    xml,
                    report,
                );
                let rich = RichSymbolizer::Point(spec);
                if let Some(core) = project_rich_to_core_symbolizer(&rich) {
                    symbolizers.push(core);
                }
                rich_symbolizers.push(rich);
            }
            "TextSymbolizer" => {
                let spec = parse_text_symbolizer(
                    child,
                    &format!("{rule_path}/TextSymbolizer"),
                    xml,
                    report,
                );
                let rich = RichSymbolizer::Text(spec);
                if let Some(core) = project_rich_to_core_symbolizer(&rich) {
                    symbolizers.push(core);
                }
                rich_symbolizers.push(rich);
            }
            "RasterSymbolizer" => {
                let spec = parse_raster_symbolizer(
                    child,
                    &format!("{rule_path}/RasterSymbolizer"),
                    xml,
                    report,
                );
                let rich = RichSymbolizer::Raster(spec);
                if let Some(core) = project_rich_to_core_symbolizer(&rich) {
                    symbolizers.push(core);
                }
                rich_symbolizers.push(rich);
            }
            other => {
                report.push_located(
                    ConversionSeverity::Unsupported,
                    codes::UNSUPPORTED_SLD_ELEMENT,
                    format!("{rule_path}/{other}"),
                    xml,
                    child.byte_offset,
                    format!("Unsupported element '<{other}>' inside Rule."),
                );
            }
        }
    }

    (
        StyleRule {
            name,
            title,
            filter,
            else_filter,
            scale_range,
            symbolizers,
        },
        RichRuleData {
            rich_symbolizers,
            ..RichRuleData::default()
        },
    )
}

// ---------------------------------------------------------------------------
// Vector Symbolizers: Polygon, Line, Point, Text
// ---------------------------------------------------------------------------

fn parse_polygon_symbolizer(
    el: &XmlElement,
    path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> PolygonSpec {
    let mut fill = None;
    let mut stroke = None;
    let mut perpendicular_offset = 0.0f32;
    let mut displacement = [0.0f32; 2];
    let mut vendor_options = BTreeMap::new();

    for child in el.child_elements() {
        match child.local_name.as_str() {
            "Name" | "Description" | "Geometry" => {}
            "Fill" => {
                fill = Some(parse_fill(child, &format!("{path}/Fill"), xml, report));
            }
            "Stroke" => {
                stroke = Some(parse_stroke(child, &format!("{path}/Stroke"), xml, report));
            }
            "PerpendicularOffset" => {
                perpendicular_offset = child.text_trimmed().parse::<f32>().unwrap_or(0.0);
            }
            "Displacement" => {
                displacement = parse_displacement(child);
            }
            "VendorOption" => {
                if let Some(k) = child.attr("name") {
                    vendor_options.insert(k.to_owned(), child.text_trimmed());
                }
            }
            other => {
                report.push_located(
                    ConversionSeverity::Unsupported,
                    codes::UNSUPPORTED_SLD_ELEMENT,
                    format!("{path}/{other}"),
                    xml,
                    child.byte_offset,
                    format!("Unsupported element '<{other}>' inside PolygonSymbolizer."),
                );
            }
        }
    }

    PolygonSpec {
        fill,
        stroke,
        perpendicular_offset,
        displacement,
        vendor_options,
    }
}

fn parse_line_symbolizer(
    el: &XmlElement,
    path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> LineSpec {
    let mut stroke = StrokeSpec::default();
    let mut vendor_options = BTreeMap::new();

    for child in el.child_elements() {
        match child.local_name.as_str() {
            "Name" | "Description" | "Geometry" => {}
            "Stroke" => {
                stroke = parse_stroke(child, &format!("{path}/Stroke"), xml, report);
            }
            "PerpendicularOffset" => {
                stroke.perpendicular_offset = child.text_trimmed().parse::<f32>().unwrap_or(0.0);
            }
            "VendorOption" => {
                if let Some(k) = child.attr("name") {
                    vendor_options.insert(k.to_owned(), child.text_trimmed());
                }
            }
            other => {
                report.push_located(
                    ConversionSeverity::Unsupported,
                    codes::UNSUPPORTED_SLD_ELEMENT,
                    format!("{path}/{other}"),
                    xml,
                    child.byte_offset,
                    format!("Unsupported element '<{other}>' inside LineSymbolizer."),
                );
            }
        }
    }

    LineSpec {
        stroke,
        vendor_options,
    }
}

fn parse_point_symbolizer(
    el: &XmlElement,
    path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> GraphicSpec {
    if let Some(g) = el.child("Graphic") {
        parse_graphic(g, &format!("{path}/Graphic"), xml, report)
    } else {
        GraphicSpec {
            mark: MarkKind::WellKnown(WellKnownMark::Circle),
            size: 6.0,
            size_expr: None,
            opacity: 1.0,
            rotation_deg: 0.0,
            rotation_expr: None,
            fill: Some(FillSpec::default()),
            stroke: None,
            anchor: [0.5, 0.5],
            displacement: [0.0, 0.0],
            icon_expr: None,
        }
    }
}

fn parse_fill(
    el: &XmlElement,
    path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> FillSpec {
    let mut fill = FillSpec::default();
    let mut explicit_color = false;

    for child in el.child_elements() {
        match child.local_name.as_str() {
            "CssParameter" | "SvgParameter" => {
                let param = child.attr("name").unwrap_or("").to_ascii_lowercase();
                let expr = parse_parameter_expr(child, path, xml, report);
                match param.as_str() {
                    "fill" => {
                        explicit_color = true;
                        if let Some(c) = expr.static_fallback().and_then(|v| v.as_color()) {
                            fill.color = Some(c);
                        }
                        if !matches!(expr, StyleExpr::Literal(_)) {
                            fill.color_expr = Some(expr);
                        }
                    }
                    "fill-opacity" => {
                        if let Some(v) = expr.static_fallback().and_then(|v| v.as_f64()) {
                            fill.opacity = (v as f32).clamp(0.0, 1.0);
                        }
                        if !matches!(expr, StyleExpr::Literal(_)) {
                            fill.opacity_expr = Some(expr);
                        }
                    }
                    _ => {}
                }
            }
            "GraphicFill" => {
                if let Some(g_el) = child.child("Graphic") {
                    let has_explicit_size = g_el.child("Size").is_some();
                    let graphic =
                        parse_graphic(g_el, &format!("{path}/GraphicFill/Graphic"), xml, report);
                    let explicit_size = (has_explicit_size && graphic.size > 0.0).then_some(graphic.size);
                    let pattern_name = match &graphic.mark {
                        MarkKind::ExternalImage { href, .. } => Some(href.clone()),
                        MarkKind::WellKnown(wk) => Some(wk.as_str().to_owned()),
                        _ => None,
                    };
                    fill.graphic_fill = Some(GraphicFillSpec {
                        graphic: Box::new(graphic),
                        pattern_name,
                        spacing: None,
                        explicit_size,
                    });
                    if !explicit_color {
                        fill.color = None;
                    }
                }
            }
            _ => {}
        }
    }

    fill
}

fn parse_stroke(
    el: &XmlElement,
    path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> StrokeSpec {
    let mut stroke = StrokeSpec::default();

    for child in el.child_elements() {
        match child.local_name.as_str() {
            "CssParameter" | "SvgParameter" => {
                let param = child.attr("name").unwrap_or("").to_ascii_lowercase();
                let expr = parse_parameter_expr(child, path, xml, report);
                match param.as_str() {
                    "stroke" => {
                        if let Some(c) = expr.static_fallback().and_then(|v| v.as_color()) {
                            stroke.color = c;
                        }
                        if !matches!(expr, StyleExpr::Literal(_)) {
                            stroke.color_expr = Some(expr);
                        }
                    }
                    "stroke-width" => {
                        if let Some(v) = expr.static_fallback().and_then(|v| v.as_f64()) {
                            stroke.width = (v as f32).max(0.0);
                        }
                        if !matches!(expr, StyleExpr::Literal(_)) {
                            stroke.width_expr = Some(expr);
                        }
                    }
                    "stroke-opacity" => {
                        if let Some(v) = expr.static_fallback().and_then(|v| v.as_f64()) {
                            stroke.opacity = (v as f32).clamp(0.0, 1.0);
                        }
                        if !matches!(expr, StyleExpr::Literal(_)) {
                            stroke.opacity_expr = Some(expr);
                        }
                    }
                    "stroke-linecap" => {
                        if let Some(s) = expr.static_fallback().and_then(|v| v.as_string()) {
                            stroke.line_cap = LineCap::from_name(&s);
                        }
                    }
                    "stroke-linejoin" => {
                        if let Some(s) = expr.static_fallback().and_then(|v| v.as_string()) {
                            stroke.line_join = LineJoin::from_name(&s);
                        }
                    }
                    "stroke-dasharray" => {
                        let raw = child.text_trimmed();
                        stroke.dash_array = raw
                            .split(|c: char| c.is_whitespace() || c == ',')
                            .filter(|s| !s.is_empty())
                            .filter_map(|s| s.parse::<f32>().ok())
                            .filter(|v| v.is_finite() && *v >= 0.0)
                            .collect();
                    }
                    "stroke-dashoffset" => {
                        if let Some(v) = expr.static_fallback().and_then(|v| v.as_f64()) {
                            stroke.dash_offset = v as f32;
                        }
                    }
                    _ => {}
                }
            }
            "GraphicStroke" => {
                if let Some(g_el) = child.child("Graphic") {
                    let graphic = parse_graphic(
                        g_el,
                        &format!("{path}/GraphicStroke/Graphic"),
                        xml,
                        report,
                    );
                    stroke.graphic_stroke = Some(Box::new(graphic));
                }
            }
            _ => {}
        }
    }

    stroke
}

fn parse_graphic(
    el: &XmlElement,
    path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> GraphicSpec {
    let mut mark = MarkKind::WellKnown(WellKnownMark::Circle);
    let mut size = 8.0f32;
    let mut size_expr = None;
    let mut opacity = 1.0f32;
    let mut rotation_deg = 0.0f32;
    let mut rotation_expr = None;
    let mut fill = None;
    let mut stroke = None;
    let mut anchor = [0.5f32, 0.5];
    let mut displacement = [0.0f32, 0.0];

    for child in el.child_elements() {
        match child.local_name.as_str() {
            "Mark" => {
                if let Some(wkn) = child.child("WellKnownName") {
                    let raw = wkn.text_trimmed();
                    if let Some(wkt) = raw.strip_prefix("wkt://") {
                        mark = MarkKind::Wkt(wkt.to_owned());
                    } else {
                        mark = MarkKind::WellKnown(WellKnownMark::from_name(&raw));
                    }
                }
                if let Some(f) = child.child("Fill") {
                    fill = Some(parse_fill(f, &format!("{path}/Mark/Fill"), xml, report));
                }
                if let Some(s) = child.child("Stroke") {
                    stroke = Some(parse_stroke(s, &format!("{path}/Mark/Stroke"), xml, report));
                }
            }
            "ExternalGraphic" => {
                let href = child
                    .child("OnlineResource")
                    .and_then(|r| {
                        r.attr("href")
                            .or_else(|| r.attr("xlink:href"))
                            .map(str::to_owned)
                    })
                    .or_else(|| {
                        child
                            .attr("href")
                            .or_else(|| child.attr("xlink:href"))
                            .map(str::to_owned)
                    })
                    .unwrap_or_default();
                let format = child
                    .child("Format")
                    .map(XmlElement::text_trimmed)
                    .filter(|s| !s.is_empty());
                if let Some(inline) = child.child("InlineContent") {
                    mark = MarkKind::SvgInline(inline.text_raw());
                } else {
                    mark = MarkKind::ExternalImage { href, format };
                }
            }
            "Size" => {
                let expr = parse_parameter_expr(child, &format!("{path}/Size"), xml, report);
                if let Some(v) = expr.static_fallback().and_then(|v| v.as_f64()) {
                    size = (v as f32).max(0.0);
                }
                if !matches!(expr, StyleExpr::Literal(_)) {
                    size_expr = Some(expr);
                }
            }
            "Opacity" => {
                let expr = parse_parameter_expr(child, &format!("{path}/Opacity"), xml, report);
                if let Some(v) = expr.static_fallback().and_then(|v| v.as_f64()) {
                    opacity = (v as f32).clamp(0.0, 1.0);
                }
            }
            "Rotation" => {
                let expr = parse_parameter_expr(child, &format!("{path}/Rotation"), xml, report);
                if let Some(v) = expr.static_fallback().and_then(|v| v.as_f64()) {
                    rotation_deg = v as f32;
                }
                if !matches!(expr, StyleExpr::Literal(_)) {
                    rotation_expr = Some(expr);
                }
            }
            "AnchorPoint" => {
                anchor = parse_anchor_point(child);
            }
            "Displacement" => {
                displacement = parse_displacement(child);
            }
            _ => {}
        }
    }

    GraphicSpec {
        mark,
        size,
        size_expr,
        opacity,
        rotation_deg,
        rotation_expr,
        fill,
        stroke,
        anchor,
        displacement,
        icon_expr: None,
    }
}

fn parse_text_symbolizer(
    el: &XmlElement,
    path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> TextSpec {
    let mut label_expr = StyleExpr::Literal(StyleValue::String(String::new()));
    let mut font_family = Vec::new();
    let mut font_size = 11.0f32;
    let mut font_size_expr = None;
    let mut font_weight = FontWeight::Normal;
    let mut font_style = FontStyle::Normal;
    let mut fill_color = RgbaColor::BLACK;
    let mut fill_color_expr = None;
    let mut fill_opacity = 1.0f32;
    let mut halo = None;
    let mut placement = TextPlacement::default();
    let mut follow_line = false;
    let mut priority_expr = None;
    let mut group = false;
    let mut repeat = None;
    let mut auto_wrap = None;
    let mut space_around = None;
    let mut max_displacement = None;
    let mut conflict_resolution = None;
    let mut goodness_of_fit = None;
    let mut partials = None;
    let mut label_all_group = None;
    let mut shield_graphic: Option<GraphicSpec> = None;
    let mut shield_margin = [0.0f32; 4];
    let mut shield_resize = ShieldResizeMode::None;
    let mut vendor_options = BTreeMap::new();

    for child in el.child_elements() {
        match child.local_name.as_str() {
            "Name" | "Description" | "Geometry" => {}
            "Label" => {
                label_expr = parse_parameter_expr(child, &format!("{path}/Label"), xml, report);
            }
            "Font" => {
                for p in child.child_elements() {
                    if p.local_name == "CssParameter" || p.local_name == "SvgParameter" {
                        let name = p.attr("name").unwrap_or("").to_ascii_lowercase();
                        let expr = parse_parameter_expr(p, &format!("{path}/Font"), xml, report);
                        match name.as_str() {
                            "font-family" => {
                                let fam = p.text_trimmed();
                                if !fam.is_empty() {
                                    font_family.push(fam);
                                }
                            }
                            "font-size" => {
                                if let Some(v) = expr.static_fallback().and_then(|v| v.as_f64()) {
                                    font_size = (v as f32).max(1.0);
                                }
                                if !matches!(expr, StyleExpr::Literal(_)) {
                                    font_size_expr = Some(expr);
                                }
                            }
                            "font-weight" => {
                                if p.text_trimmed().eq_ignore_ascii_case("bold") {
                                    font_weight = FontWeight::Bold;
                                }
                            }
                            "font-style" => match p.text_trimmed().to_ascii_lowercase().as_str() {
                                "italic" => font_style = FontStyle::Italic,
                                "oblique" => font_style = FontStyle::Oblique,
                                _ => font_style = FontStyle::Normal,
                            },
                            _ => {}
                        }
                    }
                }
            }
            "LabelPlacement" => {
                if let Some(pp) = child.child("PointPlacement") {
                    let anchor = pp
                        .child("AnchorPoint")
                        .map(parse_anchor_point)
                        .unwrap_or([0.5, 0.5]);
                    let displacement = pp
                        .child("Displacement")
                        .map(parse_displacement)
                        .unwrap_or([0.0, 0.0]);
                    let rotation_deg = pp
                        .child("Rotation")
                        .and_then(|r| r.text_trimmed().parse::<f32>().ok())
                        .unwrap_or(0.0);
                    placement = TextPlacement::Point(PointPlacement {
                        anchor,
                        displacement,
                        rotation_deg,
                    });
                } else if let Some(lp) = child.child("LinePlacement") {
                    let perpendicular_offset = lp
                        .child("PerpendicularOffset")
                        .and_then(|v| v.text_trimmed().parse::<f32>().ok())
                        .unwrap_or(0.0);
                    let is_repeated = lp
                        .child("IsRepeated")
                        .is_some_and(|v| v.text_trimmed().eq_ignore_ascii_case("true"));
                    let initial_gap = lp
                        .child("InitialGap")
                        .and_then(|v| v.text_trimmed().parse::<f32>().ok())
                        .unwrap_or(0.0);
                    let gap = lp
                        .child("Gap")
                        .and_then(|v| v.text_trimmed().parse::<f32>().ok())
                        .unwrap_or(0.0);
                    let is_aligned = lp
                        .child("IsAligned")
                        .is_none_or(|v| !v.text_trimmed().eq_ignore_ascii_case("false"));
                    let generalize_line = lp
                        .child("GeneralizeLine")
                        .is_some_and(|v| v.text_trimmed().eq_ignore_ascii_case("true"));
                    placement = TextPlacement::Line(LinePlacement {
                        perpendicular_offset,
                        is_repeated,
                        initial_gap,
                        gap,
                        is_aligned,
                        generalize_line,
                    });
                }
            }
            "Halo" => {
                let radius = child
                    .child("Radius")
                    .and_then(|r| r.text_trimmed().parse::<f32>().ok())
                    .unwrap_or(1.0);
                let fill = child
                    .child("Fill")
                    .map(|f| parse_fill(f, &format!("{path}/Halo/Fill"), xml, report))
                    .unwrap_or_else(|| FillSpec {
                        color: Some(RgbaColor::WHITE),
                        ..FillSpec::default()
                    });
                halo = Some(TextHalo {
                    color: fill.color.unwrap_or(RgbaColor::WHITE),
                    opacity: fill.opacity,
                    radius,
                });
            }
            "Fill" => {
                let f = parse_fill(child, &format!("{path}/Fill"), xml, report);
                if let Some(c) = f.color {
                    fill_color = c;
                }
                fill_color_expr = f.color_expr;
                fill_opacity = f.opacity;
            }
            "Graphic" => {
                shield_graphic =
                    Some(parse_graphic(child, &format!("{path}/Graphic"), xml, report));
            }
            "Priority" => {
                priority_expr =
                    Some(parse_parameter_expr(child, &format!("{path}/Priority"), xml, report));
            }
            "VendorOption" => {
                if let Some(k) = child.attr("name") {
                    let v = child.text_trimmed();
                    vendor_options.insert(k.to_owned(), v.clone());
                    match k {
                        "followLine" => {
                            follow_line = v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes");
                        }
                        "group" => {
                            group = v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true");
                        }
                        "repeat" => repeat = v.parse::<f32>().ok(),
                        "autoWrap" => auto_wrap = v.parse::<f32>().ok(),
                        "spaceAround" => space_around = v.parse::<f32>().ok(),
                        "maxDisplacement" => max_displacement = v.parse::<f32>().ok(),
                        "conflictResolution" => {
                            conflict_resolution = Some(
                                v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes"),
                            );
                        }
                        "goodnessOfFit" => goodness_of_fit = v.parse::<f32>().ok(),
                        "partials" => {
                            partials = Some(
                                v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes"),
                            );
                        }
                        "labelAllGroup" => {
                            label_all_group = Some(
                                v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes"),
                            );
                        }
                        "priority" => {
                            priority_expr = Some(parse_parameter_expr(
                                child,
                                &format!("{path}/VendorOption[@name='priority']"),
                                xml,
                                report,
                            ));
                        }
                        "graphic-resize" => {
                            shield_resize = match v.to_ascii_lowercase().as_str() {
                                "stretch" => ShieldResizeMode::Stretch,
                                "proportional" => ShieldResizeMode::Proportional,
                                _ => ShieldResizeMode::None,
                            };
                        }
                        "graphic-margin" => {
                            let nums: Vec<f32> = v
                                .split_whitespace()
                                .filter_map(|s| s.parse::<f32>().ok())
                                .collect();
                            shield_margin = match nums.as_slice() {
                                [a] => [*a, *a, *a, *a],
                                [tb, lr] => [*tb, *lr, *tb, *lr],
                                [t, lr, b] => [*t, *lr, *b, *lr],
                                [t, r, b, l, ..] => [*t, *r, *b, *l],
                                [] => [0.0; 4],
                            };
                        }
                        "polygonAlign" | "forceLeftToRight" | "maxAngleDelta" | "strikethrough"
                        | "underlineText" | "charSpacing" | "wordSpacing" | "kerning"
                        | "labelPadding" | "markAlongLine" => {}
                        other => {
                            report.push_located(
                                ConversionSeverity::Info,
                                codes::VENDOR_OPTION_UNSUPPORTED,
                                format!("{path}/VendorOption[@name='{other}']"),
                                xml,
                                child.byte_offset,
                                format!("Preserved unknown TextSymbolizer VendorOption '{other}' verbatim."),
                            );
                        }
                    }
                }
            }
            other => {
                report.push_located(
                    ConversionSeverity::Unsupported,
                    codes::UNSUPPORTED_SLD_ELEMENT,
                    format!("{path}/{other}"),
                    xml,
                    child.byte_offset,
                    format!("Unsupported element '<{other}>' inside TextSymbolizer."),
                );
            }
        }
    }

    if font_family.is_empty() {
        font_family.push("Noto Sans".to_owned());
    }

    let shield = shield_graphic.map(|graphic| TextShield {
        graphic,
        margin: shield_margin,
        resize_mode: shield_resize,
    });

    TextSpec {
        label_expr,
        font_family,
        font_size,
        font_size_expr,
        font_weight,
        font_style,
        fill_color,
        fill_color_expr,
        fill_opacity,
        halo,
        placement,
        follow_line,
        priority_expr,
        group,
        repeat,
        auto_wrap,
        space_around,
        max_displacement,
        conflict_resolution,
        goodness_of_fit,
        partials,
        label_all_group,
        shield,
        vendor_options,
    }
}

fn parse_anchor_point(el: &XmlElement) -> [f32; 2] {
    let x = el
        .child("AnchorPointX")
        .and_then(|c| c.text_trimmed().parse::<f32>().ok())
        .unwrap_or(0.5);
    let y = el
        .child("AnchorPointY")
        .and_then(|c| c.text_trimmed().parse::<f32>().ok())
        .unwrap_or(0.5);
    [x, y]
}

fn parse_displacement(el: &XmlElement) -> [f32; 2] {
    let x = el
        .child("DisplacementX")
        .and_then(|c| c.text_trimmed().parse::<f32>().ok())
        .unwrap_or(0.0);
    let y = el
        .child("DisplacementY")
        .and_then(|c| c.text_trimmed().parse::<f32>().ok())
        .unwrap_or(0.0);
    [x, y]
}

// ---------------------------------------------------------------------------
// Raster Symbolizer (`SLD-07`)
// ---------------------------------------------------------------------------

fn parse_raster_symbolizer(
    el: &XmlElement,
    path: &str,
    xml: &str,
    report: &mut ConversionReport,
) -> RasterSpec {
    let mut opacity = 1.0f32;
    let mut channel_selection = None;
    let mut color_map = None;
    let mut contrast_enhancement = None;
    let mut shaded_relief = None;

    for child in el.child_elements() {
        match child.local_name.as_str() {
            "Name" | "Description" | "Geometry" | "OverlapBehavior" | "ImageOutline" => {}
            "Opacity" => {
                if let Ok(v) = child.text_trimmed().parse::<f32>() {
                    opacity = v.clamp(0.0, 1.0);
                }
            }
            "ChannelSelection" => {
                channel_selection = parse_channel_selection(child);
            }
            "ColorMap" => {
                color_map = Some(parse_color_map(child));
            }
            "ContrastEnhancement" => {
                contrast_enhancement = Some(parse_contrast_enhancement(child));
            }
            "ShadedRelief" => {
                let brightness_only = child
                    .child("BrightnessOnly")
                    .is_some_and(|v| v.text_trimmed().eq_ignore_ascii_case("true"));
                let relief_factor = child
                    .child("ReliefFactor")
                    .and_then(|v| v.text_trimmed().parse::<f64>().ok())
                    .unwrap_or(55.0);
                shaded_relief = Some(ShadedReliefSpec {
                    brightness_only,
                    relief_factor,
                    azimuth_deg: Some(315.0),
                    altitude_deg: Some(45.0),
                });
            }
            other => {
                report.push_located(
                    ConversionSeverity::Unsupported,
                    codes::UNSUPPORTED_SLD_ELEMENT,
                    format!("{path}/{other}"),
                    xml,
                    child.byte_offset,
                    format!("Unsupported element '<{other}>' inside RasterSymbolizer."),
                );
            }
        }
    }

    RasterSpec {
        opacity,
        channel_selection,
        color_map,
        contrast_enhancement,
        shaded_relief,
        brightness_min: None,
        brightness_max: None,
        saturation: None,
        contrast: None,
        resampling: None,
    }
}

fn parse_channel_selection(el: &XmlElement) -> Option<ChannelSelection> {
    if let Some(gray) = el.child("GrayChannel") {
        return Some(ChannelSelection::Gray(parse_band_ref(gray)));
    }
    let red = el.child("RedChannel").map(parse_band_ref);
    let green = el.child("GreenChannel").map(parse_band_ref);
    let blue = el.child("BlueChannel").map(parse_band_ref);
    if let (Some(red), Some(green), Some(blue)) = (red, green, blue) {
        return Some(ChannelSelection::Rgb { red, green, blue });
    }
    None
}

fn parse_band_ref(el: &XmlElement) -> BandRef {
    let source_channel_name = el
        .child("SourceChannelName")
        .map(XmlElement::text_trimmed)
        .unwrap_or_else(|| "1".to_owned());
    let contrast_enhancement = el
        .child("ContrastEnhancement")
        .map(parse_contrast_enhancement);
    BandRef {
        source_channel_name,
        contrast_enhancement,
    }
}

fn parse_contrast_enhancement(el: &XmlElement) -> ContrastEnhancement {
    let gamma = el
        .child("GammaValue")
        .and_then(|g| g.text_trimmed().parse::<f64>().ok());

    let method = if let Some(norm) = el.child("Normalize") {
        let mut algorithm = None;
        let mut min_val = None;
        let mut max_val = None;
        let mut low_pct = None;
        let mut high_pct = None;
        let mut stddev = None;
        for opt in norm.children_named("VendorOption") {
            let k = opt.attr("name").unwrap_or("");
            let v = opt.text_trimmed();
            match k {
                "algorithm" => algorithm = Some(v),
                "minValue" => min_val = v.parse::<f64>().ok(),
                "maxValue" => max_val = v.parse::<f64>().ok(),
                "lowPercentile" => low_pct = v.parse::<f64>().ok(),
                "highPercentile" => high_pct = v.parse::<f64>().ok(),
                "stdDev" | "factor" => stddev = v.parse::<f64>().ok(),
                _ => {}
            }
        }
        match algorithm.as_deref() {
            Some("StretchToMinimumMaximum") | Some("ClipToMinimumMaximum") => {
                ContrastMethod::MinMax {
                    min: min_val,
                    max: max_val,
                }
            }
            Some("Percentile") => ContrastMethod::Percentile {
                low: low_pct.unwrap_or(2.0),
                high: high_pct.unwrap_or(98.0),
            },
            Some("StdDev") => ContrastMethod::StdDev {
                factor: stddev.unwrap_or(2.0),
            },
            _ if min_val.is_some() || max_val.is_some() => ContrastMethod::MinMax {
                min: min_val,
                max: max_val,
            },
            _ => ContrastMethod::Normalize,
        }
    } else if el.child("Histogram").is_some() {
        ContrastMethod::Histogram
    } else {
        ContrastMethod::None
    };

    ContrastEnhancement { method, gamma }
}

fn parse_color_map(el: &XmlElement) -> ColorMapSpec {
    // SE 1.1: <se:ColorMap><se:Interpolate>...</se:Interpolate></se:ColorMap>
    if let Some(interp) = el.child("Interpolate") {
        let mut entries = Vec::new();
        for pt in interp.children_named("InterpolationPoint") {
            if let (Some(d), Some(v)) = (pt.child("Data"), pt.child("Value")) {
                if let (Ok(quantity), Ok(color)) = (
                    d.text_trimmed().parse::<f64>(),
                    RgbaColor::parse_css(&v.text_trimmed()),
                ) {
                    entries.push(ColorMapEntry {
                        quantity,
                        color,
                        opacity: color.a,
                        label: None,
                    });
                }
            }
        }
        return ColorMapSpec {
            kind: ColorMapType::Ramp,
            extended: false,
            nodata: None,
            entries,
        };
    }

    // SE 1.1: <se:ColorMap><se:Categorize>...</se:Categorize></se:ColorMap>
    if let Some(cat) = el.child("Categorize") {
        let mut entries = Vec::new();
        let mut pending_threshold: Option<f64> = None;
        let mut first_val = true;
        for child in cat.child_elements() {
            match child.local_name.as_str() {
                "Value" => {
                    if let Ok(color) = RgbaColor::parse_css(&child.text_trimmed()) {
                        let q = if first_val {
                            first_val = false;
                            f64::NEG_INFINITY
                        } else {
                            pending_threshold.take().unwrap_or(0.0)
                        };
                        if q.is_finite() {
                            entries.push(ColorMapEntry {
                                quantity: q,
                                color,
                                opacity: color.a,
                                label: None,
                            });
                        } else {
                            entries.push(ColorMapEntry {
                                quantity: -1e9,
                                color,
                                opacity: color.a,
                                label: Some("Below first threshold".into()),
                            });
                        }
                    }
                }
                "Threshold" => {
                    pending_threshold = child.text_trimmed().parse::<f64>().ok();
                }
                _ => {}
            }
        }
        return ColorMapSpec {
            kind: ColorMapType::Intervals,
            extended: false,
            nodata: None,
            entries,
        };
    }

    // SLD 1.0: <ColorMap type="ramp|intervals|values" extended="true">
    let kind = el
        .attr("type")
        .map(ColorMapType::from_name)
        .unwrap_or(ColorMapType::Ramp);
    let extended = el
        .attr("extended")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let mut entries = Vec::new();
    let mut nodata = None;

    for entry in el.children_named("ColorMapEntry") {
        let Some(qty_str) = entry.attr("quantity") else {
            continue;
        };
        let Ok(quantity) = qty_str.trim().parse::<f64>() else {
            continue;
        };
        let color = entry
            .attr("color")
            .and_then(|c| RgbaColor::parse_css(c).ok())
            .unwrap_or(RgbaColor::BLACK);
        let opacity = entry
            .attr("opacity")
            .and_then(|o| o.trim().parse::<f32>().ok())
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let label = entry.attr("label").map(str::to_owned);
        if opacity <= f32::EPSILON
            && label
                .as_deref()
                .is_some_and(|l| l.to_ascii_lowercase().contains("nodata"))
        {
            nodata = Some(quantity);
        }
        entries.push(ColorMapEntry {
            quantity,
            color,
            opacity,
            label,
        });
    }

    ColorMapSpec {
        kind,
        extended,
        nodata,
        entries,
    }
}
