//! OGC Filter 1.0/1.1 & Symbology Encoding 1.1 expression parser/serializer for SLD (`SLD-05`, `SLD-08`).
//!
//! Clean-room implementation based on:
//! - OGC Filter Encoding Implementation Specification 1.1.0 (OGC 04-095)
//! - OGC Symbology Encoding 1.1.0 §11.6 (`Recode`, `Categorize`, `Interpolate`, `Concatenate`, `ChangeCase`)

use crate::diagnostics::codes;
use crate::ir::{
    CategorizeMode, InterpolationMethod, StyleBinaryOp, StyleExpr, StyleUnaryOp, StyleValue,
};
use crate::sld::dom::{XmlElement, XmlNode};
use crate::{ConversionReport, ConversionSeverity, RgbaColor};
use gs_cql2::{BinaryOp, Expr, Literal, SpatialOp};
use gs_kernel::{xml_escape, BBox2D};

/// Parse an `<ogc:Filter>` / `<fes:Filter>` XML element into a [`gs_cql2::Expr`].
pub fn parse_filter_element(
    filter_el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> Option<Expr> {
    let predicate = filter_el.child_elements().next()?;
    parse_predicate(predicate, path, source, report)
}

fn parse_predicate(
    el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> Option<Expr> {
    match el.local_name.as_str() {
        "And" => fold_logical(el, BinaryOp::And, path, source, report),
        "Or" => fold_logical(el, BinaryOp::Or, path, source, report),
        "Not" => {
            let child = el.child_elements().next()?;
            Some(parse_predicate(child, path, source, report)?.negate())
        }
        "PropertyIsEqualTo" => parse_binary_cmp(el, BinaryOp::Eq, path, source, report),
        "PropertyIsNotEqualTo" => parse_binary_cmp(el, BinaryOp::Neq, path, source, report),
        "PropertyIsLessThan" => parse_binary_cmp(el, BinaryOp::Lt, path, source, report),
        "PropertyIsLessThanOrEqualTo" => parse_binary_cmp(el, BinaryOp::Lte, path, source, report),
        "PropertyIsGreaterThan" => parse_binary_cmp(el, BinaryOp::Gt, path, source, report),
        "PropertyIsGreaterThanOrEqualTo" => {
            parse_binary_cmp(el, BinaryOp::Gte, path, source, report)
        }
        "PropertyIsLike" => {
            let mut children = el.child_elements();
            let lhs = children
                .next()
                .and_then(|c| parse_value_expr_cql2(c, path, source, report))?;
            let pattern = children
                .next()
                .map(XmlElement::text_trimmed)
                .unwrap_or_default();
            let wild = el.attr("wildCard").unwrap_or("*");
            let single = el.attr("singleChar").unwrap_or(".");
            let escape_char = el
                .attr("escapeChar")
                .or_else(|| el.attr("escape"))
                .and_then(|s| s.chars().next());
            let case_insensitive = el
                .attr("matchCase")
                .is_some_and(|v| v.eq_ignore_ascii_case("false"));
            // Normalize OGC Like wildcards to SQL `%` / `_` pattern for CQL2 AST.
            let mut normalized = pattern;
            if wild != "%" {
                normalized = normalized.replace(wild, "%");
            }
            if single != "_" {
                normalized = normalized.replace(single, "_");
            }
            Some(Expr::Like {
                expr: Box::new(lhs),
                pattern: normalized,
                case_insensitive,
                escape: escape_char,
            })
        }
        "PropertyIsBetween" => {
            let prop_el = el.child_elements().next()?;
            let expr = parse_value_expr_cql2(prop_el, path, source, report)?;
            let low = el
                .child("LowerBoundary")
                .and_then(|b| b.child_elements().next())
                .and_then(|c| parse_value_expr_cql2(c, path, source, report))?;
            let high = el
                .child("UpperBoundary")
                .and_then(|b| b.child_elements().next())
                .and_then(|c| parse_value_expr_cql2(c, path, source, report))?;
            Some(Expr::Between {
                expr: Box::new(expr),
                low: Box::new(low),
                high: Box::new(high),
                negated: false,
            })
        }
        "PropertyIsNull" | "PropertyIsNil" => {
            let prop_el = el.child_elements().next()?;
            let expr = parse_value_expr_cql2(prop_el, path, source, report)?;
            Some(Expr::IsNull {
                expr: Box::new(expr),
                negated: false,
            })
        }
        "BBOX" => parse_spatial(el, SpatialOp::BBox, path, source, report),
        "Intersects" => parse_spatial(el, SpatialOp::Intersects, path, source, report),
        "Contains" => parse_spatial(el, SpatialOp::Contains, path, source, report),
        "Within" => parse_spatial(el, SpatialOp::Within, path, source, report),
        "Disjoint" => parse_spatial(el, SpatialOp::Disjoint, path, source, report),
        "Touches" => parse_spatial(el, SpatialOp::Touches, path, source, report),
        "Overlaps" => parse_spatial(el, SpatialOp::Overlaps, path, source, report),
        "Crosses" => parse_spatial(el, SpatialOp::Crosses, path, source, report),
        "Equals" => parse_spatial(el, SpatialOp::Equals, path, source, report),
        "DWithin" => parse_spatial(el, SpatialOp::DWithin, path, source, report),
        "Beyond" => parse_spatial(el, SpatialOp::Beyond, path, source, report),
        "FeatureId" | "ResourceId" => {
            let fid = el
                .attr("fid")
                .or_else(|| el.attr("rid"))
                .unwrap_or_default()
                .to_owned();
            Some(Expr::Binary {
                op: BinaryOp::Eq,
                left: Box::new(Expr::Property("@id".into())),
                right: Box::new(Expr::Literal(Literal::String(fid))),
            })
        }
        other => {
            report.push_located(
                ConversionSeverity::Unsupported,
                codes::UNSUPPORTED_SLD_ELEMENT,
                format!("{path}/Filter/{other}"),
                source,
                el.byte_offset,
                format!("Unsupported OGC Filter predicate '<{other}>'."),
            );
            None
        }
    }
}

fn fold_logical(
    el: &XmlElement,
    op: BinaryOp,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> Option<Expr> {
    let mut iter = el
        .child_elements()
        .filter_map(|c| parse_predicate(c, path, source, report));
    let mut acc = iter.next()?;
    for rhs in iter {
        acc = Expr::Binary {
            op,
            left: Box::new(acc),
            right: Box::new(rhs),
        };
    }
    Some(acc)
}

fn parse_binary_cmp(
    el: &XmlElement,
    op: BinaryOp,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> Option<Expr> {
    let mut children = el.child_elements();
    let left = parse_value_expr_cql2(children.next()?, path, source, report)?;
    let right = parse_value_expr_cql2(children.next()?, path, source, report)?;
    Some(Expr::Binary {
        op,
        left: Box::new(left),
        right: Box::new(right),
    })
}

fn parse_spatial(
    el: &XmlElement,
    op: SpatialOp,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> Option<Expr> {
    let mut children = el.child_elements();
    let left_el = children.next()?;
    let left = parse_value_expr_cql2(left_el, path, source, report)
        .unwrap_or_else(|| Expr::Property("geom".into()));

    let mut right = Expr::Literal(Literal::Null);
    let mut distance = None;
    let mut units = None;

    for child in children {
        match child.local_name.as_str() {
            "Envelope" | "Box" => {
                if let Some(bbox) = parse_gml_envelope(child) {
                    right = Expr::Literal(Literal::BBox(bbox));
                }
            }
            "Distance" => {
                distance = child.text_trimmed().parse::<f64>().ok();
                units = child
                    .attr("units")
                    .or_else(|| child.attr("uom"))
                    .map(str::to_owned);
            }
            _ => {
                if let Some(val) = parse_value_expr_cql2(child, path, source, report) {
                    right = val;
                }
            }
        }
    }

    Some(Expr::Spatial {
        op,
        left: Box::new(left),
        right: Box::new(right),
        distance,
        units,
    })
}

fn parse_gml_envelope(el: &XmlElement) -> Option<BBox2D> {
    if let (Some(lc), Some(uc)) = (el.child("lowerCorner"), el.child("upperCorner")) {
        let low: Vec<f64> = lc
            .text_trimmed()
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        let high: Vec<f64> = uc
            .text_trimmed()
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        if low.len() >= 2 && high.len() >= 2 {
            return BBox2D::new(low[0], low[1], high[0], high[1]);
        }
    }
    if let Some(coords) = el.child("coordinates") {
        let nums: Vec<f64> = coords
            .text_trimmed()
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect();
        if nums.len() >= 4 {
            return BBox2D::new(nums[0], nums[1], nums[2], nums[3]);
        }
    }
    None
}

fn parse_value_expr_cql2(
    el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> Option<Expr> {
    match el.local_name.as_str() {
        "PropertyName" | "ValueReference" => Some(Expr::Property(el.text_trimmed())),
        "Literal" => Some(Expr::Literal(parse_typed_literal(&el.text_trimmed()))),
        "Add" => parse_binary_cmp(el, BinaryOp::Add, path, source, report),
        "Sub" => parse_binary_cmp(el, BinaryOp::Sub, path, source, report),
        "Mul" => parse_binary_cmp(el, BinaryOp::Mul, path, source, report),
        "Div" => parse_binary_cmp(el, BinaryOp::Div, path, source, report),
        "Function" => {
            let name = el.attr("name").unwrap_or("unknown").to_owned();
            let args: Vec<Expr> = el
                .child_elements()
                .filter_map(|c| parse_value_expr_cql2(c, path, source, report))
                .collect();
            // Recognize GeoServer `in` / `in2`..`in10` shorthand as InList when possible.
            if (name.eq_ignore_ascii_case("in")
                || (name.to_ascii_lowercase().starts_with("in")
                    && name[2..].bytes().all(|b| b.is_ascii_digit())
                    && name.len() > 2))
                && args.len() >= 2
            {
                let mut iter = args.into_iter();
                let target = iter.next()?;
                return Some(Expr::InList {
                    expr: Box::new(target),
                    items: iter.collect(),
                    negated: false,
                });
            }
            Some(Expr::Function { name, args })
        }
        other => {
            let text = el.text_trimmed();
            if !text.is_empty() && !el.has_child_elements() {
                Some(Expr::Literal(parse_typed_literal(&text)))
            } else {
                report.push_located(
                    ConversionSeverity::Approximated,
                    codes::EXPRESSION_APPROXIMATED,
                    format!("{path}/{other}"),
                    source,
                    el.byte_offset,
                    format!("Opaque OGC expression node '<{other}>' converted as string literal."),
                );
                Some(Expr::Literal(Literal::String(text)))
            }
        }
    }
}

/// Infer boolean / integer / float / string literal from an OGC `<ogc:Literal>` text body.
#[must_use]
pub fn parse_typed_literal(text: &str) -> Literal {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("true") {
        return Literal::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return Literal::Bool(false);
    }
    if trimmed.eq_ignore_ascii_case("null") {
        return Literal::Null;
    }
    if let Ok(i) = trimmed.parse::<i64>() {
        return Literal::Int(i);
    }
    if let Ok(f) = trimmed.parse::<f64>() {
        if f.is_finite() {
            return Literal::Float(f);
        }
    }
    Literal::String(trimmed.to_owned())
}

// ---------------------------------------------------------------------------
// SLD Parameter / SE 1.1 Function -> StyleExpr Parser (`SLD-08`)
// ---------------------------------------------------------------------------

/// Parse an SLD `CssParameter`, `SvgParameter`, `Label`, `Size`, `Rotation`, or `Priority`
/// element into a [`StyleExpr`].
pub fn parse_parameter_expr(
    el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    if !el.has_child_elements() {
        return literal_expr_from_text(&el.text_trimmed());
    }

    let mut parts: Vec<StyleExpr> = Vec::new();
    for node in &el.children {
        match node {
            XmlNode::Text(t) => {
                // Ignore pure formatting whitespace between sibling elements, keep meaningful literal text.
                if !t.trim().is_empty() {
                    parts.push(StyleExpr::Literal(StyleValue::String(t.clone())));
                }
            }
            XmlNode::Element(child) => {
                parts.push(parse_style_expr_element(child, path, source, report));
            }
        }
    }

    match parts.len() {
        0 => StyleExpr::Literal(StyleValue::String(String::new())),
        1 => parts
            .into_iter()
            .next()
            .unwrap_or(StyleExpr::Literal(StyleValue::Null)),
        _ => StyleExpr::Concat(parts),
    }
}

/// Parse an SLD/SE expression element (`PropertyName`, `Literal`, `Function`, `se:Recode`,
/// `se:Categorize`, `se:Interpolate`, `se:Concatenate`, `se:ChangeCase`, arithmetic).
pub fn parse_style_expr_element(
    el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    match el.local_name.as_str() {
        "PropertyName" | "ValueReference" => StyleExpr::Property(el.text_trimmed()),
        "Literal" => literal_expr_from_text(&el.text_trimmed()),
        "Add" => parse_style_binary(el, StyleBinaryOp::Add, path, source, report),
        "Sub" => parse_style_binary(el, StyleBinaryOp::Sub, path, source, report),
        "Mul" => parse_style_binary(el, StyleBinaryOp::Mul, path, source, report),
        "Div" => parse_style_binary(el, StyleBinaryOp::Div, path, source, report),
        "Recode" => parse_se_recode(el, path, source, report),
        "Categorize" => parse_se_categorize(el, path, source, report),
        "Interpolate" => parse_se_interpolate(el, path, source, report),
        "Concatenate" => {
            let parts = el
                .child_elements()
                .map(|c| parse_style_expr_element(c, path, source, report))
                .collect();
            StyleExpr::Concat(parts)
        }
        "ChangeCase" => {
            let dir = el.attr("direction").unwrap_or("toUpper");
            let arg = el
                .child_elements()
                .next()
                .map(|c| parse_style_expr_element(c, path, source, report))
                .unwrap_or(StyleExpr::Literal(StyleValue::String(String::new())));
            StyleExpr::Unary {
                op: if dir.eq_ignore_ascii_case("toLower") {
                    StyleUnaryOp::Lowercase
                } else {
                    StyleUnaryOp::Uppercase
                },
                arg: Box::new(arg),
            }
        }
        "Function" => parse_ogc_function_expr(el, path, source, report),
        _ => {
            if el.has_child_elements() {
                parse_parameter_expr(el, path, source, report)
            } else {
                literal_expr_from_text(&el.text_trimmed())
            }
        }
    }
}

fn parse_style_binary(
    el: &XmlElement,
    op: StyleBinaryOp,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    let mut children = el.child_elements();
    let left = children
        .next()
        .map(|c| parse_style_expr_element(c, path, source, report))
        .unwrap_or(StyleExpr::Literal(StyleValue::Number(0.0)));
    let right = children
        .next()
        .map(|c| parse_style_expr_element(c, path, source, report))
        .unwrap_or(StyleExpr::Literal(StyleValue::Number(0.0)));
    StyleExpr::Binary {
        op,
        left: Box::new(left),
        right: Box::new(right),
    }
}

/// Parse GeoServer / OGC `<ogc:Function name="...">` including `Recode`, `Categorize`,
/// `Interpolate`, `env`, `Concatenate`, `strToUpperCase`, `strToLowerCase` (`SLD-08`).
fn parse_ogc_function_expr(
    el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    let name = el.attr("name").unwrap_or("unknown");
    let args: Vec<StyleExpr> = el
        .child_elements()
        .map(|c| parse_style_expr_element(c, path, source, report))
        .collect();

    match name.to_ascii_lowercase().as_str() {
        "env" => {
            let key = args
                .first()
                .and_then(StyleExpr::static_fallback)
                .and_then(|v| v.as_string())
                .unwrap_or_default();
            let default = args.get(1).cloned().map(Box::new);
            StyleExpr::Env { name: key, default }
        }
        "recode" if args.len() >= 3 => {
            let input = args[0].clone();
            let mut entries = Vec::new();
            let mut idx = 1;
            while idx + 1 < args.len() {
                let key = args[idx].static_fallback().unwrap_or(StyleValue::Null);
                let val = args[idx + 1].clone();
                entries.push((key, val));
                idx += 2;
            }
            let fallback = if idx < args.len() {
                args[idx].clone()
            } else {
                entries
                    .last()
                    .map(|(_, v)| v.clone())
                    .unwrap_or(StyleExpr::Literal(StyleValue::Null))
            };
            StyleExpr::Recode {
                input: Box::new(input),
                entries,
                fallback: Box::new(fallback),
            }
        }
        "categorize" if args.len() >= 4 => {
            let input = args[0].clone();
            let default_value = args[1].clone();
            let mut thresholds = Vec::new();
            let mut belongs_to = CategorizeMode::Succeeding;
            let mut end = args.len();
            if let Some(StyleExpr::Literal(StyleValue::String(last))) = args.last() {
                if last.eq_ignore_ascii_case("preceding") {
                    belongs_to = CategorizeMode::Preceding;
                    end -= 1;
                } else if last.eq_ignore_ascii_case("succeeding") {
                    belongs_to = CategorizeMode::Succeeding;
                    end -= 1;
                }
            }
            let mut idx = 2;
            while idx + 1 < end {
                if let Some(t) = args[idx].static_fallback().and_then(|v| v.as_f64()) {
                    thresholds.push((t, args[idx + 1].clone()));
                }
                idx += 2;
            }
            StyleExpr::Categorize {
                input: Box::new(input),
                default_value: Box::new(default_value),
                thresholds,
                belongs_to,
            }
        }
        "interpolate" if args.len() >= 5 => {
            let input = args[0].clone();
            let mut method = InterpolationMethod::Linear;
            let mut end = args.len();
            // Optional trailing method/mode args (`color`/`numeric`, `linear`/`cosine`/`cubic`)
            while end > 1 {
                if let Some(StyleExpr::Literal(StyleValue::String(tag))) = args.get(end - 1) {
                    match tag.to_ascii_lowercase().as_str() {
                        "linear" => {
                            method = InterpolationMethod::Linear;
                            end -= 1;
                        }
                        "cosine" => {
                            method = InterpolationMethod::Cosine;
                            end -= 1;
                        }
                        "cubic" => {
                            method = InterpolationMethod::Cubic;
                            end -= 1;
                        }
                        "color" | "numeric" => {
                            end -= 1;
                        }
                        _ => break,
                    }
                } else {
                    break;
                }
            }
            let mut stops = Vec::new();
            let mut idx = 1;
            while idx + 1 < end {
                if let Some(x) = args[idx].static_fallback().and_then(|v| v.as_f64()) {
                    stops.push((x, args[idx + 1].clone()));
                }
                idx += 2;
            }
            StyleExpr::Interpolate {
                input: Box::new(input),
                method,
                stops,
            }
        }
        "concatenate" => StyleExpr::Concat(args),
        "strtouppercase" | "uppercase" if !args.is_empty() => StyleExpr::Unary {
            op: StyleUnaryOp::Uppercase,
            arg: Box::new(args[0].clone()),
        },
        "strtolowercase" | "lowercase" if !args.is_empty() => StyleExpr::Unary {
            op: StyleUnaryOp::Lowercase,
            arg: Box::new(args[0].clone()),
        },
        "coalesce" => StyleExpr::Coalesce(args),
        _ => StyleExpr::Call {
            name: name.to_owned(),
            args,
        },
    }
}

fn parse_se_recode(
    el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    let input = el
        .child("LookupValue")
        .map(|lv| parse_parameter_expr(lv, path, source, report))
        .unwrap_or(StyleExpr::Literal(StyleValue::Null));
    let mut entries = Vec::new();
    for item in el.children_named("MapItem") {
        let key = item
            .child("Data")
            .map(|d| style_value_from_text(&d.text_trimmed()))
            .unwrap_or(StyleValue::Null);
        let val = item
            .child("Value")
            .map(|v| parse_parameter_expr(v, path, source, report))
            .unwrap_or(StyleExpr::Literal(StyleValue::Null));
        entries.push((key, val));
    }
    let fallback = el
        .attr("fallbackValue")
        .map(literal_expr_from_text)
        .unwrap_or(StyleExpr::Literal(StyleValue::Null));
    StyleExpr::Recode {
        input: Box::new(input),
        entries,
        fallback: Box::new(fallback),
    }
}

fn parse_se_categorize(
    el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    let input = el
        .child("LookupValue")
        .map(|lv| parse_parameter_expr(lv, path, source, report))
        .unwrap_or(StyleExpr::Literal(StyleValue::Null));
    let belongs_to = match el
        .attr("threshholdsBelongTo")
        .or_else(|| el.attr("thresholdsBelongTo"))
    {
        Some(v) if v.eq_ignore_ascii_case("preceding") => CategorizeMode::Preceding,
        _ => CategorizeMode::Succeeding,
    };

    let mut default_value: Option<StyleExpr> = None;
    let mut thresholds: Vec<(f64, StyleExpr)> = Vec::new();
    let mut pending_threshold: Option<f64> = None;

    for child in el.child_elements() {
        match child.local_name.as_str() {
            "Value" => {
                let expr = parse_parameter_expr(child, path, source, report);
                if let Some(t) = pending_threshold.take() {
                    thresholds.push((t, expr));
                } else if default_value.is_none() {
                    default_value = Some(expr);
                }
            }
            "Threshold" => {
                pending_threshold = child.text_trimmed().parse::<f64>().ok();
            }
            _ => {}
        }
    }

    StyleExpr::Categorize {
        input: Box::new(input),
        default_value: Box::new(default_value.unwrap_or_else(|| {
            el.attr("fallbackValue")
                .map(literal_expr_from_text)
                .unwrap_or(StyleExpr::Literal(StyleValue::Null))
        })),
        thresholds,
        belongs_to,
    }
}

fn parse_se_interpolate(
    el: &XmlElement,
    path: &str,
    source: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    let input = el
        .child("LookupValue")
        .map(|lv| parse_parameter_expr(lv, path, source, report))
        .unwrap_or(StyleExpr::Literal(StyleValue::Null));
    let method = match el
        .attr("mode")
        .unwrap_or("linear")
        .to_ascii_lowercase()
        .as_str()
    {
        "cosine" => InterpolationMethod::Cosine,
        "cubic" => InterpolationMethod::Cubic,
        _ => InterpolationMethod::Linear,
    };
    let mut stops = Vec::new();
    for pt in el.children_named("InterpolationPoint") {
        if let (Some(d), Some(v)) = (pt.child("Data"), pt.child("Value")) {
            if let Ok(x) = d.text_trimmed().parse::<f64>() {
                stops.push((x, parse_parameter_expr(v, path, source, report)));
            }
        }
    }
    StyleExpr::Interpolate {
        input: Box::new(input),
        method,
        stops,
    }
}

/// Convert raw text inside a parameter or literal into a typed [`StyleValue`].
#[must_use]
pub fn style_value_from_text(text: &str) -> StyleValue {
    let trimmed = text.trim();
    if trimmed.starts_with('#') {
        if let Ok(c) = RgbaColor::from_hex(trimmed) {
            return StyleValue::Color(c);
        }
    }
    if trimmed.eq_ignore_ascii_case("true") {
        return StyleValue::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return StyleValue::Bool(false);
    }
    if let Ok(n) = trimmed.parse::<f64>() {
        if n.is_finite() {
            return StyleValue::Number(n);
        }
    }
    StyleValue::String(trimmed.to_owned())
}

/// Wrap [`style_value_from_text`] in [`StyleExpr::Literal`].
#[must_use]
pub fn literal_expr_from_text(text: &str) -> StyleExpr {
    StyleExpr::Literal(style_value_from_text(text))
}

// ---------------------------------------------------------------------------
// CQL2 Expr -> OGC Filter XML Serializer (`SLD-03`)
// ---------------------------------------------------------------------------

/// Serialize a [`gs_cql2::Expr`] into an `<ogc:Filter>...</ogc:Filter>` XML block.
pub fn write_ogc_filter(expr: &Expr, indent: &str, out: &mut String) {
    out.push_str(indent);
    out.push_str("<ogc:Filter>\n");
    write_ogc_predicate(expr, &format!("{indent}  "), out);
    out.push_str(indent);
    out.push_str("</ogc:Filter>\n");
}

fn write_ogc_predicate(expr: &Expr, indent: &str, out: &mut String) {
    let next = format!("{indent}  ");
    match expr {
        Expr::Binary { op, left, right } => match op {
            BinaryOp::And | BinaryOp::Or => {
                let tag = if matches!(op, BinaryOp::And) {
                    "ogc:And"
                } else {
                    "ogc:Or"
                };
                out.push_str(&format!("{indent}<{tag}>\n"));
                write_ogc_predicate(left, &next, out);
                write_ogc_predicate(right, &next, out);
                out.push_str(&format!("{indent}</{tag}>\n"));
            }
            BinaryOp::Eq
            | BinaryOp::Neq
            | BinaryOp::Lt
            | BinaryOp::Lte
            | BinaryOp::Gt
            | BinaryOp::Gte => {
                let tag = match op {
                    BinaryOp::Eq => "ogc:PropertyIsEqualTo",
                    BinaryOp::Neq => "ogc:PropertyIsNotEqualTo",
                    BinaryOp::Lt => "ogc:PropertyIsLessThan",
                    BinaryOp::Lte => "ogc:PropertyIsLessThanOrEqualTo",
                    BinaryOp::Gt => "ogc:PropertyIsGreaterThan",
                    BinaryOp::Gte => "ogc:PropertyIsGreaterThanOrEqualTo",
                    _ => "ogc:PropertyIsEqualTo",
                };
                out.push_str(&format!("{indent}<{tag}>\n"));
                write_ogc_value(left, &next, out);
                write_ogc_value(right, &next, out);
                out.push_str(&format!("{indent}</{tag}>\n"));
            }
            _ => {
                write_ogc_value(expr, indent, out);
            }
        },
        Expr::Not(inner) => {
            out.push_str(&format!("{indent}<ogc:Not>\n"));
            write_ogc_predicate(inner, &next, out);
            out.push_str(&format!("{indent}</ogc:Not>\n"));
        }
        Expr::Like {
            expr,
            pattern,
            case_insensitive,
            escape,
        } => {
            let esc = escape.unwrap_or('\\');
            let match_case = if *case_insensitive { "false" } else { "true" };
            out.push_str(&format!(
                "{indent}<ogc:PropertyIsLike wildCard=\"%\" singleChar=\"_\" escapeChar=\"{esc}\" matchCase=\"{match_case}\">\n"
            ));
            write_ogc_value(expr, &next, out);
            out.push_str(&format!(
                "{next}<ogc:Literal>{}</ogc:Literal>\n",
                xml_escape(pattern)
            ));
            out.push_str(&format!("{indent}</ogc:PropertyIsLike>\n"));
        }
        Expr::Between {
            expr,
            low,
            high,
            negated,
        } => {
            if *negated {
                out.push_str(&format!("{indent}<ogc:Not>\n"));
            }
            let inner_indent = if *negated { &next } else { indent };
            let child_indent = format!("{inner_indent}  ");
            out.push_str(&format!("{inner_indent}<ogc:PropertyIsBetween>\n"));
            write_ogc_value(expr, &child_indent, out);
            out.push_str(&format!("{child_indent}<ogc:LowerBoundary>\n"));
            write_ogc_value(low, &format!("{child_indent}  "), out);
            out.push_str(&format!("{child_indent}</ogc:LowerBoundary>\n"));
            out.push_str(&format!("{child_indent}<ogc:UpperBoundary>\n"));
            write_ogc_value(high, &format!("{child_indent}  "), out);
            out.push_str(&format!("{child_indent}</ogc:UpperBoundary>\n"));
            out.push_str(&format!("{inner_indent}</ogc:PropertyIsBetween>\n"));
            if *negated {
                out.push_str(&format!("{indent}</ogc:Not>\n"));
            }
        }
        Expr::InList {
            expr,
            items,
            negated,
        } => {
            if items.is_empty() {
                return;
            }
            if *negated {
                out.push_str(&format!("{indent}<ogc:Not>\n"));
            }
            let base = if *negated { &next } else { indent };
            if items.len() == 1 {
                let eq = Expr::Binary {
                    op: BinaryOp::Eq,
                    left: expr.clone(),
                    right: Box::new(items[0].clone()),
                };
                write_ogc_predicate(&eq, base, out);
            } else {
                out.push_str(&format!("{base}<ogc:Or>\n"));
                let child = format!("{base}  ");
                for item in items {
                    let eq = Expr::Binary {
                        op: BinaryOp::Eq,
                        left: expr.clone(),
                        right: Box::new(item.clone()),
                    };
                    write_ogc_predicate(&eq, &child, out);
                }
                out.push_str(&format!("{base}</ogc:Or>\n"));
            }
            if *negated {
                out.push_str(&format!("{indent}</ogc:Not>\n"));
            }
        }
        Expr::IsNull { expr, negated } => {
            if *negated {
                out.push_str(&format!("{indent}<ogc:Not>\n"));
            }
            let base = if *negated { &next } else { indent };
            out.push_str(&format!("{base}<ogc:PropertyIsNull>\n"));
            write_ogc_value(expr, &format!("{base}  "), out);
            out.push_str(&format!("{base}</ogc:PropertyIsNull>\n"));
            if *negated {
                out.push_str(&format!("{indent}</ogc:Not>\n"));
            }
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            units,
        } => {
            let tag = match op {
                SpatialOp::BBox => "ogc:BBOX",
                SpatialOp::Intersects => "ogc:Intersects",
                SpatialOp::Contains => "ogc:Contains",
                SpatialOp::Within => "ogc:Within",
                SpatialOp::Disjoint => "ogc:Disjoint",
                SpatialOp::Touches => "ogc:Touches",
                SpatialOp::Overlaps => "ogc:Overlaps",
                SpatialOp::Crosses => "ogc:Crosses",
                SpatialOp::Equals => "ogc:Equals",
                SpatialOp::DWithin => "ogc:DWithin",
                SpatialOp::Beyond => "ogc:Beyond",
            };
            out.push_str(&format!("{indent}<{tag}>\n"));
            write_ogc_value(left, &next, out);
            if let Expr::Literal(Literal::BBox(b)) = right.as_ref() {
                out.push_str(&format!(
                    "{next}<gml:Envelope xmlns:gml=\"http://www.opengis.net/gml\">\n"
                ));
                out.push_str(&format!(
                    "{next}  <gml:lowerCorner>{} {}</gml:lowerCorner>\n",
                    b.min_x, b.min_y
                ));
                out.push_str(&format!(
                    "{next}  <gml:upperCorner>{} {}</gml:upperCorner>\n",
                    b.max_x, b.max_y
                ));
                out.push_str(&format!("{next}</gml:Envelope>\n"));
            } else {
                write_ogc_value(right, &next, out);
            }
            if let Some(d) = distance {
                let u = units.as_deref().unwrap_or("m");
                out.push_str(&format!(
                    "{next}<ogc:Distance units=\"{}\">{d}</ogc:Distance>\n",
                    xml_escape(u)
                ));
            }
            out.push_str(&format!("{indent}</{tag}>\n"));
        }
        _ => {
            write_ogc_value(expr, indent, out);
        }
    }
}

fn write_ogc_value(expr: &Expr, indent: &str, out: &mut String) {
    let next = format!("{indent}  ");
    match expr {
        Expr::Property(p) => {
            out.push_str(&format!(
                "{indent}<ogc:PropertyName>{}</ogc:PropertyName>\n",
                xml_escape(p)
            ));
        }
        Expr::Literal(lit) => {
            let text = match lit {
                Literal::Null => "null".to_owned(),
                Literal::Bool(b) => b.to_string(),
                Literal::Int(i) => i.to_string(),
                Literal::Float(f) => format!("{f}"),
                Literal::String(s) => s.clone(),
                Literal::Date(d) => d.format("%Y-%m-%d").to_string(),
                Literal::Timestamp(ts) => ts.to_rfc3339(),
                Literal::Interval { start, end } => format!(
                    "{}/{}",
                    start.map_or_else(|| "..".to_owned(), |t| t.to_rfc3339()),
                    end.map_or_else(|| "..".to_owned(), |t| t.to_rfc3339()),
                ),
                Literal::BBox(b) => format!("{},{},{},{}", b.min_x, b.min_y, b.max_x, b.max_y),
                Literal::Geometry(g) => format!("{g:?}"),
                Literal::Array(arr) => format!("{arr:?}"),
            };
            out.push_str(&format!(
                "{indent}<ogc:Literal>{}</ogc:Literal>\n",
                xml_escape(&text)
            ));
        }
        Expr::Binary { op, left, right } => {
            let tag = match op {
                BinaryOp::Add => "ogc:Add",
                BinaryOp::Sub => "ogc:Sub",
                BinaryOp::Mul => "ogc:Mul",
                BinaryOp::Div => "ogc:Div",
                _ => "ogc:Add",
            };
            out.push_str(&format!("{indent}<{tag}>\n"));
            write_ogc_value(left, &next, out);
            write_ogc_value(right, &next, out);
            out.push_str(&format!("{indent}</{tag}>\n"));
        }
        Expr::Function { name, args } => {
            out.push_str(&format!(
                "{indent}<ogc:Function name=\"{}\">\n",
                xml_escape(name)
            ));
            for arg in args {
                write_ogc_value(arg, &next, out);
            }
            out.push_str(&format!("{indent}</ogc:Function>\n"));
        }
        other => {
            out.push_str(&format!(
                "{indent}<ogc:Literal>{}</ogc:Literal>\n",
                xml_escape(&format!("{other:?}"))
            ));
        }
    }
}

/// Serialize a [`StyleExpr`] inside an SLD `CssParameter` / `SvgParameter` or `<Label>`.
pub fn write_style_expr_xml(expr: &StyleExpr, is_se11: bool, indent: &str, out: &mut String) {
    let next = format!("{indent}  ");
    match expr {
        StyleExpr::Literal(val) => {
            let s = style_value_to_xml_text(val);
            out.push_str(&xml_escape(&s));
        }
        StyleExpr::Property(name) => {
            out.push_str(&format!(
                "<ogc:PropertyName>{}</ogc:PropertyName>",
                xml_escape(name)
            ));
        }
        StyleExpr::Env { name, default } => {
            out.push('\n');
            out.push_str(&format!("{indent}<ogc:Function name=\"env\">\n"));
            out.push_str(&format!(
                "{next}<ogc:Literal>{}</ogc:Literal>\n",
                xml_escape(name)
            ));
            if let Some(def) = default {
                out.push_str(&format!("{next}<ogc:Literal>"));
                write_style_expr_xml(def, is_se11, &next, out);
                out.push_str("</ogc:Literal>\n");
            }
            out.push_str(&format!("{indent}</ogc:Function>\n"));
        }
        StyleExpr::Concat(parts) => {
            for part in parts {
                write_style_expr_xml(part, is_se11, indent, out);
            }
        }
        StyleExpr::Coalesce(parts) => {
            if let Some(first) = parts.first() {
                write_style_expr_xml(first, is_se11, indent, out);
            }
        }
        StyleExpr::Recode {
            input,
            entries,
            fallback,
        } => {
            out.push('\n');
            if is_se11 {
                let fb = fallback
                    .static_fallback()
                    .map(|v| style_value_to_xml_text(&v))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "{indent}<se:Recode fallbackValue=\"{}\">\n",
                    xml_escape(&fb)
                ));
                out.push_str(&format!("{next}<se:LookupValue>"));
                write_style_expr_xml(input, is_se11, &next, out);
                out.push_str("</se:LookupValue>\n");
                for (k, v) in entries {
                    out.push_str(&format!("{next}<se:MapItem>\n"));
                    out.push_str(&format!(
                        "{next}  <se:Data>{}</se:Data>\n",
                        xml_escape(&style_value_to_xml_text(k))
                    ));
                    out.push_str(&format!("{next}  <se:Value>"));
                    write_style_expr_xml(v, is_se11, &next, out);
                    out.push_str("</se:Value>\n");
                    out.push_str(&format!("{next}</se:MapItem>\n"));
                }
                out.push_str(&format!("{indent}</se:Recode>\n"));
            } else {
                out.push_str(&format!("{indent}<ogc:Function name=\"Recode\">\n"));
                write_ogc_arg_expr(input, &next, out);
                for (k, v) in entries {
                    out.push_str(&format!(
                        "{next}<ogc:Literal>{}</ogc:Literal>\n",
                        xml_escape(&style_value_to_xml_text(k))
                    ));
                    write_ogc_arg_expr(v, &next, out);
                }
                out.push_str(&format!("{indent}</ogc:Function>\n"));
            }
        }
        StyleExpr::Categorize {
            input,
            default_value,
            thresholds,
            belongs_to,
        } => {
            out.push('\n');
            let mode = match belongs_to {
                CategorizeMode::Succeeding => "succeeding",
                CategorizeMode::Preceding => "preceding",
            };
            if is_se11 {
                out.push_str(&format!(
                    "{indent}<se:Categorize fallbackValue=\"\" threshholdsBelongTo=\"{mode}\">\n"
                ));
                out.push_str(&format!("{next}<se:LookupValue>"));
                write_style_expr_xml(input, is_se11, &next, out);
                out.push_str("</se:LookupValue>\n");
                out.push_str(&format!("{next}<se:Value>"));
                write_style_expr_xml(default_value, is_se11, &next, out);
                out.push_str("</se:Value>\n");
                for (t, v) in thresholds {
                    out.push_str(&format!("{next}<se:Threshold>{t}</se:Threshold>\n"));
                    out.push_str(&format!("{next}<se:Value>"));
                    write_style_expr_xml(v, is_se11, &next, out);
                    out.push_str("</se:Value>\n");
                }
                out.push_str(&format!("{indent}</se:Categorize>\n"));
            } else {
                out.push_str(&format!("{indent}<ogc:Function name=\"Categorize\">\n"));
                write_ogc_arg_expr(input, &next, out);
                write_ogc_arg_expr(default_value, &next, out);
                for (t, v) in thresholds {
                    out.push_str(&format!("{next}<ogc:Literal>{t}</ogc:Literal>\n"));
                    write_ogc_arg_expr(v, &next, out);
                }
                out.push_str(&format!("{next}<ogc:Literal>{mode}</ogc:Literal>\n"));
                out.push_str(&format!("{indent}</ogc:Function>\n"));
            }
        }
        StyleExpr::Interpolate {
            input,
            method,
            stops,
        } => {
            out.push('\n');
            let mode = match method {
                InterpolationMethod::Cosine => "cosine",
                InterpolationMethod::Cubic => "cubic",
                InterpolationMethod::Linear | InterpolationMethod::Exponential(_) => "linear",
            };
            let is_color = stops
                .first()
                .and_then(|(_, e)| e.static_fallback())
                .and_then(|v| v.as_color())
                .is_some();
            let method_str = if is_color { "color" } else { "numeric" };
            if is_se11 {
                out.push_str(&format!(
                    "{indent}<se:Interpolate fallbackValue=\"\" method=\"{method_str}\" mode=\"{mode}\">\n"
                ));
                out.push_str(&format!("{next}<se:LookupValue>"));
                write_style_expr_xml(input, is_se11, &next, out);
                out.push_str("</se:LookupValue>\n");
                for (x, v) in stops {
                    out.push_str(&format!("{next}<se:InterpolationPoint>\n"));
                    out.push_str(&format!("{next}  <se:Data>{x}</se:Data>\n"));
                    out.push_str(&format!("{next}  <se:Value>"));
                    write_style_expr_xml(v, is_se11, &next, out);
                    out.push_str("</se:Value>\n");
                    out.push_str(&format!("{next}</se:InterpolationPoint>\n"));
                }
                out.push_str(&format!("{indent}</se:Interpolate>\n"));
            } else {
                out.push_str(&format!("{indent}<ogc:Function name=\"Interpolate\">\n"));
                write_ogc_arg_expr(input, &next, out);
                for (x, v) in stops {
                    out.push_str(&format!("{next}<ogc:Literal>{x}</ogc:Literal>\n"));
                    write_ogc_arg_expr(v, &next, out);
                }
                out.push_str(&format!("{next}<ogc:Literal>{method_str}</ogc:Literal>\n"));
                out.push_str(&format!("{next}<ogc:Literal>{mode}</ogc:Literal>\n"));
                out.push_str(&format!("{indent}</ogc:Function>\n"));
            }
        }
        other => {
            if let Some(fb) = other.static_fallback() {
                out.push_str(&xml_escape(&style_value_to_xml_text(&fb)));
            }
        }
    }
}

fn write_ogc_arg_expr(expr: &StyleExpr, indent: &str, out: &mut String) {
    match expr {
        StyleExpr::Property(name) => {
            out.push_str(&format!(
                "{indent}<ogc:PropertyName>{}</ogc:PropertyName>\n",
                xml_escape(name)
            ));
        }
        StyleExpr::Literal(val) => {
            out.push_str(&format!(
                "{indent}<ogc:Literal>{}</ogc:Literal>\n",
                xml_escape(&style_value_to_xml_text(val))
            ));
        }
        other => {
            let text = other
                .static_fallback()
                .map(|v| style_value_to_xml_text(&v))
                .unwrap_or_default();
            out.push_str(&format!(
                "{indent}<ogc:Literal>{}</ogc:Literal>\n",
                xml_escape(&text)
            ));
        }
    }
}

fn style_value_to_xml_text(val: &StyleValue) -> String {
    match val {
        StyleValue::Null => String::new(),
        StyleValue::Bool(b) => b.to_string(),
        StyleValue::Number(n) => format!("{n}"),
        StyleValue::String(s) => s.clone(),
        StyleValue::Color(c) => c.to_hex(),
        StyleValue::Array(items) => items
            .iter()
            .map(style_value_to_xml_text)
            .collect::<Vec<_>>()
            .join(" "),
    }
}
