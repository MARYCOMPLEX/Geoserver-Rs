//! MapLibre Style Spec v8 expression & filter translator (`MBS-03`, `MBS-08`).
//!
//! Clean-room bidirectional translation between:
//! - MapLibre JSON expressions (`match`, `case`, `interpolate`, `step`, `get`, `has`, `zoom`,
//!   `coalesce`, `literal`, `concat`, `in`, arithmetic, comparisons, logical ops) <-> [`StyleExpr`]
//! - MapLibre modern & legacy filters <-> [`gs_cql2::Expr`]

use crate::diagnostics::codes;
use crate::ir::{InterpolationMethod, StyleBinaryOp, StyleExpr, StyleUnaryOp, StyleValue};
use crate::{ConversionReport, ConversionSeverity, RgbaColor};
use gs_cql2::{BinaryOp, Expr, Literal};
use serde_json::{json, Value};

/// Parse a MapLibre JSON expression (or scalar literal) into a [`StyleExpr`].
pub fn parse_maplibre_expr(val: &Value, path: &str, report: &mut ConversionReport) -> StyleExpr {
    match val {
        Value::Null => StyleExpr::Literal(StyleValue::Null),
        Value::Bool(b) => StyleExpr::Literal(StyleValue::Bool(*b)),
        Value::Number(n) => StyleExpr::Literal(StyleValue::Number(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => {
            if s.starts_with('#') || s.starts_with("rgb(") || s.starts_with("rgba(") {
                if let Ok(c) = RgbaColor::parse_css(s) {
                    return StyleExpr::Literal(StyleValue::Color(c));
                }
            }
            StyleExpr::Literal(StyleValue::String(s.clone()))
        }
        Value::Array(arr) => parse_expr_array(arr, path, report),
        Value::Object(_) => StyleExpr::Literal(StyleValue::String(val.to_string())),
    }
}

fn parse_expr_array(arr: &[Value], path: &str, report: &mut ConversionReport) -> StyleExpr {
    let Some(op) = arr.first().and_then(Value::as_str) else {
        let items = arr.iter().map(json_to_style_value).collect();
        return StyleExpr::Literal(StyleValue::Array(items));
    };

    match op {
        "literal" => {
            let v = arr
                .get(1)
                .map(json_to_style_value)
                .unwrap_or(StyleValue::Null);
            StyleExpr::Literal(v)
        }
        "get" => {
            let prop = arr
                .get(1)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            StyleExpr::Property(prop)
        }
        "has" => {
            let prop = arr
                .get(1)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            StyleExpr::Unary {
                op: StyleUnaryOp::HasProperty,
                arg: Box::new(StyleExpr::Property(prop)),
            }
        }
        "zoom" => StyleExpr::Zoom,
        "coalesce" => StyleExpr::Coalesce(
            arr[1..]
                .iter()
                .map(|v| parse_maplibre_expr(v, path, report))
                .collect(),
        ),
        "concat" => StyleExpr::Concat(
            arr[1..]
                .iter()
                .map(|v| parse_maplibre_expr(v, path, report))
                .collect(),
        ),
        "match" if arr.len() >= 4 => {
            let input = parse_maplibre_expr(&arr[1], path, report);
            let fallback = parse_maplibre_expr(&arr[arr.len() - 1], path, report);
            let mut entries = Vec::new();
            let mut i = 2;
            while i + 1 < arr.len() - 1 {
                let output = parse_maplibre_expr(&arr[i + 1], path, report);
                if let Value::Array(labels) = &arr[i] {
                    for lbl in labels {
                        entries.push((json_to_style_value(lbl), output.clone()));
                    }
                } else {
                    entries.push((json_to_style_value(&arr[i]), output));
                }
                i += 2;
            }
            StyleExpr::Recode {
                input: Box::new(input),
                entries,
                fallback: Box::new(fallback),
            }
        }
        "case" if arr.len() >= 4 => {
            let fallback = parse_maplibre_expr(&arr[arr.len() - 1], path, report);
            let mut branches = Vec::new();
            let mut i = 1;
            while i + 1 < arr.len() - 1 {
                let cond = parse_maplibre_expr(&arr[i], path, report);
                let out = parse_maplibre_expr(&arr[i + 1], path, report);
                branches.push((cond, out));
                i += 2;
            }
            StyleExpr::Case {
                branches,
                fallback: Box::new(fallback),
            }
        }
        "step" if arr.len() >= 5 => {
            let input = parse_maplibre_expr(&arr[1], path, report);
            let default_value = parse_maplibre_expr(&arr[2], path, report);
            let mut thresholds = Vec::new();
            let mut i = 3;
            while i + 1 < arr.len() {
                if let Some(stop) = arr[i].as_f64() {
                    let out = parse_maplibre_expr(&arr[i + 1], path, report);
                    thresholds.push((stop, out));
                }
                i += 2;
            }
            StyleExpr::Categorize {
                input: Box::new(input),
                default_value: Box::new(default_value),
                thresholds,
                belongs_to: crate::ir::CategorizeMode::Succeeding,
            }
        }
        "interpolate" | "interpolate-hcl" | "interpolate-lab" if arr.len() >= 5 => {
            let method = parse_interp_method(&arr[1]);
            let input = parse_maplibre_expr(&arr[2], path, report);
            let mut stops = Vec::new();
            let mut i = 3;
            while i + 1 < arr.len() {
                if let Some(stop) = arr[i].as_f64() {
                    let out = parse_maplibre_expr(&arr[i + 1], path, report);
                    stops.push((stop, out));
                }
                i += 2;
            }
            StyleExpr::Interpolate {
                input: Box::new(input),
                method,
                stops,
            }
        }
        "!" if arr.len() >= 2 => StyleExpr::Unary {
            op: StyleUnaryOp::Not,
            arg: Box::new(parse_maplibre_expr(&arr[1], path, report)),
        },
        "to-number" if arr.len() >= 2 => StyleExpr::Unary {
            op: StyleUnaryOp::ToNumber,
            arg: Box::new(parse_maplibre_expr(&arr[1], path, report)),
        },
        "to-string" if arr.len() >= 2 => StyleExpr::Unary {
            op: StyleUnaryOp::ToString,
            arg: Box::new(parse_maplibre_expr(&arr[1], path, report)),
        },
        "to-color" if arr.len() >= 2 => StyleExpr::Unary {
            op: StyleUnaryOp::ToColor,
            arg: Box::new(parse_maplibre_expr(&arr[1], path, report)),
        },
        "downcase" if arr.len() >= 2 => StyleExpr::Unary {
            op: StyleUnaryOp::Lowercase,
            arg: Box::new(parse_maplibre_expr(&arr[1], path, report)),
        },
        "upcase" if arr.len() >= 2 => StyleExpr::Unary {
            op: StyleUnaryOp::Uppercase,
            arg: Box::new(parse_maplibre_expr(&arr[1], path, report)),
        },
        "length" if arr.len() >= 2 => StyleExpr::Unary {
            op: StyleUnaryOp::Length,
            arg: Box::new(parse_maplibre_expr(&arr[1], path, report)),
        },
        "all" => fold_style_binary(&arr[1..], StyleBinaryOp::And, path, report),
        "any" => fold_style_binary(&arr[1..], StyleBinaryOp::Or, path, report),
        "==" if arr.len() >= 3 => binary_style(StyleBinaryOp::Eq, &arr[1], &arr[2], path, report),
        "!=" if arr.len() >= 3 => binary_style(StyleBinaryOp::Neq, &arr[1], &arr[2], path, report),
        "<" if arr.len() >= 3 => binary_style(StyleBinaryOp::Lt, &arr[1], &arr[2], path, report),
        "<=" if arr.len() >= 3 => binary_style(StyleBinaryOp::Lte, &arr[1], &arr[2], path, report),
        ">" if arr.len() >= 3 => binary_style(StyleBinaryOp::Gt, &arr[1], &arr[2], path, report),
        ">=" if arr.len() >= 3 => binary_style(StyleBinaryOp::Gte, &arr[1], &arr[2], path, report),
        "+" => fold_style_binary(&arr[1..], StyleBinaryOp::Add, path, report),
        "*" => fold_style_binary(&arr[1..], StyleBinaryOp::Mul, path, report),
        "-" if arr.len() == 2 => StyleExpr::Unary {
            op: StyleUnaryOp::Neg,
            arg: Box::new(parse_maplibre_expr(&arr[1], path, report)),
        },
        "-" if arr.len() >= 3 => binary_style(StyleBinaryOp::Sub, &arr[1], &arr[2], path, report),
        "/" if arr.len() >= 3 => binary_style(StyleBinaryOp::Div, &arr[1], &arr[2], path, report),
        "%" if arr.len() >= 3 => binary_style(StyleBinaryOp::Mod, &arr[1], &arr[2], path, report),
        "in" if arr.len() >= 3 => binary_style(StyleBinaryOp::In, &arr[1], &arr[2], path, report),
        "rgb" if arr.len() >= 4 => {
            if let (Some(r), Some(g), Some(b)) = (arr[1].as_f64(), arr[2].as_f64(), arr[3].as_f64())
            {
                return StyleExpr::Literal(StyleValue::Color(RgbaColor::new(
                    (r / 255.0) as f32,
                    (g / 255.0) as f32,
                    (b / 255.0) as f32,
                    1.0,
                )));
            }
            StyleExpr::Call {
                name: "rgb".into(),
                args: arr[1..]
                    .iter()
                    .map(|v| parse_maplibre_expr(v, path, report))
                    .collect(),
            }
        }
        "rgba" if arr.len() >= 5 => {
            if let (Some(r), Some(g), Some(b), Some(a)) = (
                arr[1].as_f64(),
                arr[2].as_f64(),
                arr[3].as_f64(),
                arr[4].as_f64(),
            ) {
                return StyleExpr::Literal(StyleValue::Color(RgbaColor::new(
                    (r / 255.0) as f32,
                    (g / 255.0) as f32,
                    (b / 255.0) as f32,
                    a as f32,
                )));
            }
            StyleExpr::Call {
                name: "rgba".into(),
                args: arr[1..]
                    .iter()
                    .map(|v| parse_maplibre_expr(v, path, report))
                    .collect(),
            }
        }
        other => {
            report.push_coded(
                ConversionSeverity::Info,
                codes::EXPRESSION_APPROXIMATED,
                path,
                format!(
                    "Preserved MapLibre expression operator '{other}' as generic function call."
                ),
            );
            StyleExpr::Call {
                name: other.to_owned(),
                args: arr[1..]
                    .iter()
                    .map(|v| parse_maplibre_expr(v, path, report))
                    .collect(),
            }
        }
    }
}

fn parse_interp_method(v: &Value) -> InterpolationMethod {
    let Some(arr) = v.as_array() else {
        return InterpolationMethod::Linear;
    };
    match arr.first().and_then(Value::as_str) {
        Some("exponential") => {
            let base = arr.get(1).and_then(Value::as_f64).unwrap_or(1.0);
            InterpolationMethod::Exponential(base)
        }
        Some("cubic-bezier") => InterpolationMethod::Cubic,
        _ => InterpolationMethod::Linear,
    }
}

fn binary_style(
    op: StyleBinaryOp,
    lhs: &Value,
    rhs: &Value,
    path: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    StyleExpr::Binary {
        op,
        left: Box::new(parse_maplibre_expr(lhs, path, report)),
        right: Box::new(parse_maplibre_expr(rhs, path, report)),
    }
}

fn fold_style_binary(
    items: &[Value],
    op: StyleBinaryOp,
    path: &str,
    report: &mut ConversionReport,
) -> StyleExpr {
    let mut iter = items.iter().map(|v| parse_maplibre_expr(v, path, report));
    let Some(mut acc) = iter.next() else {
        return StyleExpr::Literal(StyleValue::Bool(true));
    };
    for rhs in iter {
        acc = StyleExpr::Binary {
            op,
            left: Box::new(acc),
            right: Box::new(rhs),
        };
    }
    acc
}

fn json_to_style_value(val: &Value) -> StyleValue {
    match val {
        Value::Null => StyleValue::Null,
        Value::Bool(b) => StyleValue::Bool(*b),
        Value::Number(n) => StyleValue::Number(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => {
            if s.starts_with('#') {
                if let Ok(c) = RgbaColor::from_hex(s) {
                    return StyleValue::Color(c);
                }
            }
            StyleValue::String(s.clone())
        }
        Value::Array(arr) => StyleValue::Array(arr.iter().map(json_to_style_value).collect()),
        Value::Object(_) => StyleValue::String(val.to_string()),
    }
}

/// Emit a [`StyleExpr`] as a MapLibre Style Spec v8 JSON expression (`MBS-03`, `MBS-05`).
pub fn emit_maplibre_expr(expr: &StyleExpr, path: &str, report: &mut ConversionReport) -> Value {
    match expr {
        StyleExpr::Literal(v) => style_value_to_json(v),
        StyleExpr::Property(p) => json!(["get", p]),
        StyleExpr::Zoom => json!(["zoom"]),
        StyleExpr::ScaleDenominator => {
            report.push_coded(
                ConversionSeverity::Approximated,
                codes::EXPRESSION_APPROXIMATED,
                path,
                "ScaleDenominator expression approximated as MapLibre ['zoom'] expression.",
            );
            json!(["zoom"])
        }
        StyleExpr::Env { name, default } => {
            let fallback = default
                .as_deref()
                .map(|d| emit_maplibre_expr(d, path, report))
                .unwrap_or(Value::Null);
            report.push_coded(
                ConversionSeverity::Approximated,
                codes::ENV_FUNCTION_DEFAULT_SUBSTITUTED,
                path,
                format!("SLD env('{name}') substituted with its static default value in MapLibre export."),
            );
            fallback
        }
        StyleExpr::Coalesce(items) => {
            let mut arr = vec![Value::String("coalesce".into())];
            for item in items {
                arr.push(emit_maplibre_expr(item, path, report));
            }
            Value::Array(arr)
        }
        StyleExpr::Concat(parts) => {
            let mut arr = vec![Value::String("concat".into())];
            for part in parts {
                arr.push(emit_maplibre_expr(part, path, report));
            }
            Value::Array(arr)
        }
        StyleExpr::Recode {
            input,
            entries,
            fallback,
        } => {
            let mut arr = vec![
                Value::String("match".into()),
                emit_maplibre_expr(input, path, report),
            ];
            for (k, v) in entries {
                arr.push(style_value_to_json(k));
                arr.push(emit_maplibre_expr(v, path, report));
            }
            arr.push(emit_maplibre_expr(fallback, path, report));
            Value::Array(arr)
        }
        StyleExpr::Categorize {
            input,
            default_value,
            thresholds,
            ..
        } => {
            let mut arr = vec![
                Value::String("step".into()),
                emit_maplibre_expr(input, path, report),
                emit_maplibre_expr(default_value, path, report),
            ];
            for (t, v) in thresholds {
                arr.push(json!(t));
                arr.push(emit_maplibre_expr(v, path, report));
            }
            Value::Array(arr)
        }
        StyleExpr::Interpolate {
            input,
            method,
            stops,
        } => {
            let interp = match method {
                InterpolationMethod::Linear => json!(["linear"]),
                InterpolationMethod::Exponential(base) => json!(["exponential", base]),
                InterpolationMethod::Cubic => json!(["cubic-bezier", 0.42, 0.0, 0.58, 1.0]),
                InterpolationMethod::Cosine => json!(["cubic-bezier", 0.37, 0.0, 0.63, 1.0]),
            };
            let mut arr = vec![
                Value::String("interpolate".into()),
                interp,
                emit_maplibre_expr(input, path, report),
            ];
            for (x, v) in stops {
                arr.push(json!(x));
                arr.push(emit_maplibre_expr(v, path, report));
            }
            Value::Array(arr)
        }
        StyleExpr::Case { branches, fallback } => {
            let mut arr = vec![Value::String("case".into())];
            for (cond, out) in branches {
                arr.push(emit_maplibre_expr(cond, path, report));
                arr.push(emit_maplibre_expr(out, path, report));
            }
            arr.push(emit_maplibre_expr(fallback, path, report));
            Value::Array(arr)
        }
        StyleExpr::Unary { op, arg } => match op {
            StyleUnaryOp::HasProperty => {
                if let StyleExpr::Property(p) = arg.as_ref() {
                    json!(["has", p])
                } else {
                    json!(["has", emit_maplibre_expr(arg, path, report)])
                }
            }
            StyleUnaryOp::Not => json!(["!", emit_maplibre_expr(arg, path, report)]),
            StyleUnaryOp::Neg => json!(["-", 0, emit_maplibre_expr(arg, path, report)]),
            StyleUnaryOp::ToNumber => json!(["to-number", emit_maplibre_expr(arg, path, report)]),
            StyleUnaryOp::ToString => json!(["to-string", emit_maplibre_expr(arg, path, report)]),
            StyleUnaryOp::ToColor => json!(["to-color", emit_maplibre_expr(arg, path, report)]),
            StyleUnaryOp::Lowercase => json!(["downcase", emit_maplibre_expr(arg, path, report)]),
            StyleUnaryOp::Uppercase => json!(["upcase", emit_maplibre_expr(arg, path, report)]),
            StyleUnaryOp::Length => json!(["length", emit_maplibre_expr(arg, path, report)]),
        },
        StyleExpr::Binary { op, left, right } => {
            let op_str = match op {
                StyleBinaryOp::Eq => "==",
                StyleBinaryOp::Neq => "!=",
                StyleBinaryOp::Lt => "<",
                StyleBinaryOp::Lte => "<=",
                StyleBinaryOp::Gt => ">",
                StyleBinaryOp::Gte => ">=",
                StyleBinaryOp::And => "all",
                StyleBinaryOp::Or => "any",
                StyleBinaryOp::Add => "+",
                StyleBinaryOp::Sub => "-",
                StyleBinaryOp::Mul => "*",
                StyleBinaryOp::Div => "/",
                StyleBinaryOp::Mod => "%",
                StyleBinaryOp::In => "in",
            };
            let rhs = if matches!(op, StyleBinaryOp::In) {
                match right.as_ref() {
                    StyleExpr::Literal(StyleValue::Array(items)) => {
                        let arr: Vec<Value> = items.iter().map(style_value_to_json).collect();
                        json!(["literal", arr])
                    }
                    _ => emit_maplibre_expr(right, path, report),
                }
            } else {
                emit_maplibre_expr(right, path, report)
            };
            json!([op_str, emit_maplibre_expr(left, path, report), rhs])
        }
        StyleExpr::Call { name, args } => {
            let mut arr = vec![Value::String(name.clone())];
            for a in args {
                arr.push(emit_maplibre_expr(a, path, report));
            }
            Value::Array(arr)
        }
    }
}

fn style_value_to_json(val: &StyleValue) -> Value {
    match val {
        StyleValue::Null => Value::Null,
        StyleValue::Bool(b) => Value::Bool(*b),
        StyleValue::Number(n) => json!(n),
        StyleValue::String(s) => Value::String(s.clone()),
        StyleValue::Color(c) => Value::String(c.to_css()),
        StyleValue::Array(items) => Value::Array(items.iter().map(style_value_to_json).collect()),
    }
}

// ---------------------------------------------------------------------------
// MapLibre Filter JSON <-> gs_cql2::Expr
// ---------------------------------------------------------------------------

/// Parse a MapLibre layer `filter` (modern expression syntax OR legacy v7 syntax) into [`gs_cql2::Expr`].
pub fn parse_maplibre_filter(
    val: &Value,
    path: &str,
    report: &mut ConversionReport,
) -> Option<Expr> {
    let arr = val.as_array()?;
    let op = arr.first()?.as_str()?;

    match op {
        "all" => fold_cql2_logical(&arr[1..], BinaryOp::And, path, report),
        "any" => fold_cql2_logical(&arr[1..], BinaryOp::Or, path, report),
        "none" => fold_cql2_logical(&arr[1..], BinaryOp::Or, path, report).map(Expr::negate),
        "!" => arr
            .get(1)
            .and_then(|c| parse_maplibre_filter(c, path, report))
            .map(Expr::negate),
        "==" | "!=" | "<" | "<=" | ">" | ">=" if arr.len() >= 3 => {
            let bin_op = match op {
                "==" => BinaryOp::Eq,
                "!=" => BinaryOp::Neq,
                "<" => BinaryOp::Lt,
                "<=" => BinaryOp::Lte,
                ">" => BinaryOp::Gt,
                ">=" => BinaryOp::Gte,
                _ => BinaryOp::Eq,
            };
            // Support BOTH legacy `["==", "prop", "val"]` and modern `["==", ["get", "prop"], "val"]`.
            let left = parse_filter_operand(&arr[1], true);
            let right = parse_filter_operand(&arr[2], false);
            Some(Expr::Binary {
                op: bin_op,
                left: Box::new(left),
                right: Box::new(right),
            })
        }
        "in" | "!in" if arr.len() >= 3 => {
            let negated = op == "!in";
            // Modern: `["in", ["get", "category"], ["literal", ["a", "b"]]]`
            if arr.len() == 3 && arr[1].is_array() {
                let target = parse_filter_operand(&arr[1], true);
                let items = extract_literal_list(&arr[2]);
                return Some(Expr::InList {
                    expr: Box::new(target),
                    items,
                    negated,
                });
            }
            // Legacy: `["in", "category", "a", "b"]`
            let target = parse_filter_operand(&arr[1], true);
            let items: Vec<Expr> = arr[2..]
                .iter()
                .map(|v| Expr::Literal(json_to_cql2_literal(v)))
                .collect();
            Some(Expr::InList {
                expr: Box::new(target),
                items,
                negated,
            })
        }
        "has" if arr.len() >= 2 => {
            let prop = arr[1].as_str().unwrap_or_default().to_owned();
            Some(Expr::IsNull {
                expr: Box::new(Expr::Property(prop)),
                negated: true,
            })
        }
        "!has" if arr.len() >= 2 => {
            let prop = arr[1].as_str().unwrap_or_default().to_owned();
            Some(Expr::IsNull {
                expr: Box::new(Expr::Property(prop)),
                negated: false,
            })
        }
        other => {
            report.push_coded(
                ConversionSeverity::Approximated,
                codes::EXPRESSION_APPROXIMATED,
                path,
                format!("Unsupported MapLibre filter operator '{other}' omitted from CQL2 filter."),
            );
            None
        }
    }
}

fn fold_cql2_logical(
    items: &[Value],
    op: BinaryOp,
    path: &str,
    report: &mut ConversionReport,
) -> Option<Expr> {
    let mut iter = items
        .iter()
        .filter_map(|v| parse_maplibre_filter(v, path, report));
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

fn parse_filter_operand(val: &Value, prefer_property_on_string: bool) -> Expr {
    if let Some(arr) = val.as_array() {
        if arr.first().and_then(Value::as_str) == Some("get") {
            if let Some(prop) = arr.get(1).and_then(Value::as_str) {
                return Expr::Property(prop.to_owned());
            }
        }
        if arr.first().and_then(Value::as_str) == Some("literal") {
            if let Some(lit) = arr.get(1) {
                return Expr::Literal(json_to_cql2_literal(lit));
            }
        }
    }
    if prefer_property_on_string {
        if let Some(s) = val.as_str() {
            return Expr::Property(s.to_owned());
        }
    }
    Expr::Literal(json_to_cql2_literal(val))
}

fn extract_literal_list(val: &Value) -> Vec<Expr> {
    if let Some(arr) = val.as_array() {
        if arr.first().and_then(Value::as_str) == Some("literal") {
            if let Some(Value::Array(inner)) = arr.get(1) {
                return inner
                    .iter()
                    .map(|v| Expr::Literal(json_to_cql2_literal(v)))
                    .collect();
            }
        }
        return arr
            .iter()
            .map(|v| Expr::Literal(json_to_cql2_literal(v)))
            .collect();
    }
    vec![Expr::Literal(json_to_cql2_literal(val))]
}

fn json_to_cql2_literal(val: &Value) -> Literal {
    match val {
        Value::Null => Literal::Null,
        Value::Bool(b) => Literal::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Literal::Int(i)
            } else {
                Literal::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => Literal::String(s.clone()),
        Value::Array(arr) => Literal::Array(arr.iter().map(json_to_cql2_literal).collect()),
        Value::Object(_) => Literal::String(val.to_string()),
    }
}

/// Convert a [`gs_cql2::Expr`] into a MapLibre Style Spec v8 filter JSON array (`MBS-03`, `MBS-08`).
///
/// Spatial predicates cannot be evaluated on client-side vector tiles; they return `None`
/// and log [`codes::SPATIAL_FILTER_UNSUPPORTED_IN_MAPLIBRE`] in `report`.
pub fn emit_maplibre_filter(
    expr: &Expr,
    path: &str,
    report: &mut ConversionReport,
) -> Option<Value> {
    match expr {
        Expr::Binary { op, left, right } => match op {
            BinaryOp::And | BinaryOp::Or => {
                let tag = if matches!(op, BinaryOp::And) {
                    "all"
                } else {
                    "any"
                };
                let mut parts = Vec::new();
                collect_logical_children(expr, *op, path, report, &mut parts);
                if parts.is_empty() {
                    None
                } else if parts.len() == 1 {
                    parts.into_iter().next()
                } else {
                    let mut arr = vec![Value::String(tag.into())];
                    arr.extend(parts);
                    Some(Value::Array(arr))
                }
            }
            BinaryOp::Eq
            | BinaryOp::Neq
            | BinaryOp::Lt
            | BinaryOp::Lte
            | BinaryOp::Gt
            | BinaryOp::Gte => {
                let tag = match op {
                    BinaryOp::Eq => "==",
                    BinaryOp::Neq => "!=",
                    BinaryOp::Lt => "<",
                    BinaryOp::Lte => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Gte => ">=",
                    _ => "==",
                };
                let l = emit_cql2_operand(left, path, report)?;
                let r = emit_cql2_operand(right, path, report)?;
                Some(json!([tag, l, r]))
            }
            _ => None,
        },
        Expr::Not(inner) => {
            let sub = emit_maplibre_filter(inner, path, report)?;
            Some(json!(["!", sub]))
        }
        Expr::Neg(inner) => {
            let sub = emit_cql2_operand(inner, path, report)?;
            Some(json!(["-", 0, sub]))
        }
        Expr::ResourceId(ids) => Some(json!(["in", ["id"], ["literal", ids]])),
        Expr::Between {
            expr,
            low,
            high,
            negated,
        } => {
            let v = emit_cql2_operand(expr, path, report)?;
            let lo = emit_cql2_operand(low, path, report)?;
            let hi = emit_cql2_operand(high, path, report)?;
            let between = json!(["all", [">=", v.clone(), lo], ["<=", v, hi]]);
            if *negated {
                Some(json!(["!", between]))
            } else {
                Some(between)
            }
        }
        Expr::InList {
            expr,
            items,
            negated,
        } => {
            let v = emit_cql2_operand(expr, path, report)?;
            let list: Vec<Value> = items
                .iter()
                .filter_map(|i| emit_cql2_operand(i, path, report))
                .collect();
            let in_expr = json!(["in", v, ["literal", list]]);
            if *negated {
                Some(json!(["!", in_expr]))
            } else {
                Some(in_expr)
            }
        }
        Expr::IsNull { expr, negated } => {
            if let Expr::Property(prop) = expr.as_ref() {
                if *negated {
                    Some(json!(["has", prop]))
                } else {
                    Some(json!(["!", ["has", prop]]))
                }
            } else {
                None
            }
        }
        Expr::Like {
            expr,
            pattern,
            case_insensitive,
            ..
        } => {
            let v = emit_cql2_operand(expr, path, report)?;
            report.push_coded(
                ConversionSeverity::Approximated,
                codes::EXPRESSION_APPROXIMATED,
                path,
                format!(
                    "SQL LIKE pattern '{pattern}' approximated as substring 'in' expression in MapLibre."
                ),
            );
            let needle = pattern.trim_matches('%').trim_matches('_');
            if *case_insensitive {
                Some(json!([
                    "in",
                    needle.to_lowercase(),
                    ["downcase", ["to-string", v]]
                ]))
            } else {
                Some(json!(["in", needle, ["to-string", v]]))
            }
        }
        Expr::Spatial { op, .. } => {
            report.push_coded(
                ConversionSeverity::Unsupported,
                codes::SPATIAL_FILTER_UNSUPPORTED_IN_MAPLIBRE,
                path,
                format!(
                    "Spatial filter predicate '{op:?}' inside style Rule cannot be evaluated in client-side MapLibre MVT layers; use server-side WMS rendering."
                ),
            );
            None
        }
        Expr::Temporal { .. } | Expr::Array { .. } => {
            report.push_coded(
                ConversionSeverity::Unsupported,
                codes::EXPRESSION_APPROXIMATED,
                path,
                "Temporal/array filter predicate has no direct MapLibre filter equivalent.",
            );
            None
        }
        Expr::Property(_) | Expr::Literal(_) | Expr::Function { .. } => {
            emit_cql2_operand(expr, path, report)
        }
    }
}

fn collect_logical_children(
    expr: &Expr,
    target_op: BinaryOp,
    path: &str,
    report: &mut ConversionReport,
    out: &mut Vec<Value>,
) {
    if let Expr::Binary { op, left, right } = expr {
        if *op == target_op {
            collect_logical_children(left, target_op, path, report, out);
            collect_logical_children(right, target_op, path, report, out);
            return;
        }
    }
    if let Some(v) = emit_maplibre_filter(expr, path, report) {
        out.push(v);
    }
}

fn emit_cql2_operand(expr: &Expr, path: &str, report: &mut ConversionReport) -> Option<Value> {
    match expr {
        Expr::Property(p) => Some(json!(["get", p])),
        Expr::Literal(lit) => Some(cql2_literal_to_json(lit)),
        Expr::Binary { op, left, right } => {
            let sym = match op {
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                BinaryOp::Div | BinaryOp::IntDiv => "/",
                BinaryOp::Mod => "%",
                BinaryOp::Pow => "^",
                _ => return emit_maplibre_filter(expr, path, report),
            };
            let l = emit_cql2_operand(left, path, report)?;
            let r = emit_cql2_operand(right, path, report)?;
            Some(json!([sym, l, r]))
        }
        Expr::Neg(inner) => {
            let sub = emit_cql2_operand(inner, path, report)?;
            Some(json!(["-", 0, sub]))
        }
        Expr::Function { name, args } => {
            if name.eq_ignore_ascii_case("env") {
                let key = args
                    .first()
                    .and_then(|a| match a {
                        Expr::Literal(Literal::String(s)) => Some(s.as_str()),
                        _ => None,
                    })
                    .unwrap_or("env");
                report.push_coded(
                    ConversionSeverity::Approximated,
                    codes::ENV_FUNCTION_DEFAULT_SUBSTITUTED,
                    path,
                    format!("Substituted default value for SLD env('{key}') in MapLibre filter."),
                );
                return args
                    .get(1)
                    .and_then(|d| emit_cql2_operand(d, path, report))
                    .or(Some(Value::Null));
            }
            let style_expr = StyleExpr::from_cql2(expr);
            Some(emit_maplibre_expr(&style_expr, path, report))
        }
        _ => emit_maplibre_filter(expr, path, report),
    }
}

fn cql2_literal_to_json(lit: &Literal) -> Value {
    match lit {
        Literal::Null => Value::Null,
        Literal::Bool(b) => Value::Bool(*b),
        Literal::Int(i) => json!(i),
        Literal::Float(f) => json!(f),
        Literal::String(s) => Value::String(s.clone()),
        Literal::Date(d) => Value::String(d.format("%Y-%m-%d").to_string()),
        Literal::Timestamp(ts) => Value::String(ts.to_rfc3339()),
        Literal::Interval { start, end } => Value::String(format!(
            "{}/{}",
            start.map_or_else(|| "..".to_owned(), |t| t.to_rfc3339()),
            end.map_or_else(|| "..".to_owned(), |t| t.to_rfc3339()),
        )),
        Literal::BBox(b) => json!([b.min_x, b.min_y, b.max_x, b.max_y]),
        Literal::Geometry(g) => Value::String(format!("{g:?}")),
        Literal::Array(items) => Value::Array(items.iter().map(cql2_literal_to_json).collect()),
    }
}
