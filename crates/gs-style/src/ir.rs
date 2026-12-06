//! Strongly-typed extended StyleIR data model, dynamic expressions, rendering transforms,
//! version history (`STY-13`), and pre-compilation cache (`STY-14`).
//!
//! Clean-room implementation based on:
//! - OGC Styled Layer Descriptor (SLD) 1.0.0 (OGC 02-070)
//! - OGC Symbology Encoding (SE) 1.1.0 (OGC 05-077r4)
//! - MapLibre Style Specification v8
//!
//! All rich cartographic details serialize cleanly into [`StyleIR::metadata`] under
//! [`STYLE_EXTENSIONS_META_KEY`], keeping the core [`StyleIR`] / [`Symbolizer`] contract
//! 100% source-compatible with downstream renderers while preserving `StyleIR` as the
//! single source of truth (`STY-01`..`STY-06`, `STY-15`).

use crate::{
    ConversionReport, FeatureTypeStyleIr, RgbaColor, StyleFormat, StyleIR, StyleRule, Symbolizer,
};
use chrono::{DateTime, Utc};
use gs_cql2::{BinaryOp, Expr, Literal};
use gs_kernel::{GsError, GsResult};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Reserved metadata key storing the structured [`StyleExtensions`] payload inside [`StyleIR::metadata`].
pub const STYLE_EXTENSIONS_META_KEY: &str = "geoserver-rs:ir_extensions";

/// Metadata key carrying recommended CJK `localIdeographFontFamily` for offline MapLibre clients (`B4`).
pub const LOCAL_IDEOGRAPH_FONT_META_KEY: &str = "geoserver-rs:localIdeographFontFamily";

/// Default CJK local ideograph font stack avoiding bloated CJK SDF PBF bundles (`B4`, `MBS-07`).
pub const DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY: &str =
    "'PingFang SC', 'Microsoft YaHei', 'Noto Sans CJK SC', 'Source Han Sans SC', sans-serif";

// ---------------------------------------------------------------------------
// Dynamic Style Expressions (`STY-06`, `SLD-08`, `MBS-03`)
// ---------------------------------------------------------------------------

/// Scalar / color / array literal inside a [`StyleExpr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum StyleValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Color(RgbaColor),
    Array(Vec<StyleValue>),
}

impl StyleValue {
    /// Try coercing this value to an `f64`.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) if n.is_finite() => Some(*n),
            Self::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    /// Try coercing this value to a `bool`.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Number(n) => Some(*n != 0.0),
            Self::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" => Some(true),
                "false" | "no" | "0" | "" => Some(false),
                _ => Some(true),
            },
            Self::Null => Some(false),
            _ => None,
        }
    }

    /// Try coercing this value to a `String`.
    #[must_use]
    pub fn as_string(&self) -> Option<String> {
        match self {
            Self::String(s) => Some(s.clone()),
            Self::Number(n) => Some(format!("{n}")),
            Self::Bool(b) => Some(b.to_string()),
            Self::Color(c) => Some(c.to_css()),
            Self::Null | Self::Array(_) => None,
        }
    }

    /// Try interpreting this value as an [`RgbaColor`].
    #[must_use]
    pub fn as_color(&self) -> Option<RgbaColor> {
        match self {
            Self::Color(c) => Some(*c),
            Self::String(s) => RgbaColor::parse_css(s).ok(),
            _ => None,
        }
    }
}

/// Interpolation curve used by [`StyleExpr::Interpolate`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "base", rename_all = "snake_case")]
pub enum InterpolationMethod {
    Linear,
    Exponential(f64),
    Cubic,
    Cosine,
}

/// Threshold membership mode used by SE 1.1 `Categorize` / MapLibre `step`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CategorizeMode {
    /// Threshold value belongs to the succeeding bin (`val >= threshold`, MapLibre `step` default).
    #[default]
    Succeeding,
    /// Threshold value belongs to the preceding bin (`val > threshold`).
    Preceding,
}

/// Unary operator inside [`StyleExpr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleUnaryOp {
    Not,
    Neg,
    ToNumber,
    ToString,
    ToColor,
    Lowercase,
    Uppercase,
    Length,
    HasProperty,
}

/// Binary operator inside [`StyleExpr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleBinaryOp {
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    And,
    Or,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    In,
}

/// Unified dynamic styling expression AST (`STY-06`, `SLD-08`, `MBS-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", content = "args", rename_all = "snake_case")]
pub enum StyleExpr {
    Literal(StyleValue),
    Property(String),
    Zoom,
    ScaleDenominator,
    Env {
        name: String,
        default: Option<Box<StyleExpr>>,
    },
    Coalesce(Vec<StyleExpr>),
    Concat(Vec<StyleExpr>),
    Recode {
        input: Box<StyleExpr>,
        entries: Vec<(StyleValue, StyleExpr)>,
        fallback: Box<StyleExpr>,
    },
    Categorize {
        input: Box<StyleExpr>,
        default_value: Box<StyleExpr>,
        thresholds: Vec<(f64, StyleExpr)>,
        belongs_to: CategorizeMode,
    },
    Interpolate {
        input: Box<StyleExpr>,
        method: InterpolationMethod,
        stops: Vec<(f64, StyleExpr)>,
    },
    Case {
        branches: Vec<(StyleExpr, StyleExpr)>,
        fallback: Box<StyleExpr>,
    },
    Unary {
        op: StyleUnaryOp,
        arg: Box<StyleExpr>,
    },
    Binary {
        op: StyleBinaryOp,
        left: Box<StyleExpr>,
        right: Box<StyleExpr>,
    },
    Call {
        name: String,
        args: Vec<StyleExpr>,
    },
}

/// Runtime evaluation context for [`StyleExpr::evaluate`].
#[derive(Debug, Clone, Default)]
pub struct StyleEvalContext {
    pub properties: BTreeMap<String, StyleValue>,
    pub env: BTreeMap<String, StyleValue>,
    pub zoom: Option<f64>,
    pub scale_denominator: Option<f64>,
}

impl StyleExpr {
    /// Evaluate this expression against feature properties, zoom/scale, and `env()` bindings.
    #[must_use]
    pub fn evaluate(&self, ctx: &StyleEvalContext) -> Option<StyleValue> {
        match self {
            Self::Literal(v) => Some(v.clone()),
            Self::Property(name) => ctx.properties.get(name).cloned(),
            Self::Zoom => ctx.zoom.map(StyleValue::Number),
            Self::ScaleDenominator => ctx.scale_denominator.map(StyleValue::Number),
            Self::Env { name, default } => ctx
                .env
                .get(name)
                .cloned()
                .or_else(|| default.as_deref().and_then(|d| d.evaluate(ctx))),
            Self::Coalesce(items) => {
                for item in items {
                    if let Some(val) = item.evaluate(ctx) {
                        if !matches!(val, StyleValue::Null) {
                            return Some(val);
                        }
                    }
                }
                None
            }
            Self::Concat(parts) => {
                let mut out = String::new();
                for part in parts {
                    if let Some(val) = part.evaluate(ctx).and_then(|v| v.as_string()) {
                        out.push_str(&val);
                    }
                }
                Some(StyleValue::String(out))
            }
            Self::Recode {
                input,
                entries,
                fallback,
            } => {
                let key = input.evaluate(ctx);
                if let Some(k) = key {
                    for (candidate, result_expr) in entries {
                        if values_equal(&k, candidate) {
                            return result_expr.evaluate(ctx);
                        }
                    }
                }
                fallback.evaluate(ctx)
            }
            Self::Categorize {
                input,
                default_value,
                thresholds,
                belongs_to,
            } => {
                let Some(val) = input.evaluate(ctx).and_then(|v| v.as_f64()) else {
                    return default_value.evaluate(ctx);
                };
                let mut selected = default_value.as_ref();
                for (threshold, expr) in thresholds {
                    let hit = match belongs_to {
                        CategorizeMode::Succeeding => val >= *threshold,
                        CategorizeMode::Preceding => val > *threshold,
                    };
                    if hit {
                        selected = expr;
                    } else {
                        break;
                    }
                }
                selected.evaluate(ctx)
            }
            Self::Interpolate {
                input,
                method,
                stops,
            } => {
                if stops.is_empty() {
                    return None;
                }
                let val = input.evaluate(ctx).and_then(|v| v.as_f64())?;
                if val <= stops[0].0 {
                    return stops[0].1.evaluate(ctx);
                }
                let last = stops.last()?;
                if val >= last.0 {
                    return last.1.evaluate(ctx);
                }
                for pair in stops.windows(2) {
                    let (x0, ref e0) = pair[0];
                    let (x1, ref e1) = pair[1];
                    if val >= x0 && val <= x1 {
                        let raw_t = if (x1 - x0).abs() < f64::EPSILON {
                            0.0
                        } else {
                            (val - x0) / (x1 - x0)
                        };
                        let t = interpolate_factor(raw_t, *method);
                        let v0 = e0.evaluate(ctx)?;
                        let v1 = e1.evaluate(ctx)?;
                        return interpolate_values(&v0, &v1, t);
                    }
                }
                last.1.evaluate(ctx)
            }
            Self::Case { branches, fallback } => {
                for (cond, out) in branches {
                    if cond
                        .evaluate(ctx)
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                    {
                        return out.evaluate(ctx);
                    }
                }
                fallback.evaluate(ctx)
            }
            Self::Unary { op, arg } => match op {
                StyleUnaryOp::HasProperty => {
                    if let Self::Property(name) = arg.as_ref() {
                        Some(StyleValue::Bool(ctx.properties.contains_key(name)))
                    } else if let Some(StyleValue::String(name)) = arg.evaluate(ctx) {
                        Some(StyleValue::Bool(ctx.properties.contains_key(&name)))
                    } else {
                        Some(StyleValue::Bool(false))
                    }
                }
                StyleUnaryOp::Not => {
                    let b = arg.evaluate(ctx).and_then(|v| v.as_bool()).unwrap_or(false);
                    Some(StyleValue::Bool(!b))
                }
                StyleUnaryOp::Neg => arg
                    .evaluate(ctx)
                    .and_then(|v| v.as_f64())
                    .map(|n| StyleValue::Number(-n)),
                StyleUnaryOp::ToNumber => arg
                    .evaluate(ctx)
                    .and_then(|v| v.as_f64())
                    .map(StyleValue::Number),
                StyleUnaryOp::ToString => arg
                    .evaluate(ctx)
                    .and_then(|v| v.as_string())
                    .map(StyleValue::String),
                StyleUnaryOp::ToColor => arg
                    .evaluate(ctx)
                    .and_then(|v| v.as_color())
                    .map(StyleValue::Color),
                StyleUnaryOp::Lowercase => arg
                    .evaluate(ctx)
                    .and_then(|v| v.as_string())
                    .map(|s| StyleValue::String(s.to_lowercase())),
                StyleUnaryOp::Uppercase => arg
                    .evaluate(ctx)
                    .and_then(|v| v.as_string())
                    .map(|s| StyleValue::String(s.to_uppercase())),
                StyleUnaryOp::Length => match arg.evaluate(ctx)? {
                    StyleValue::String(s) => Some(StyleValue::Number(s.chars().count() as f64)),
                    StyleValue::Array(arr) => Some(StyleValue::Number(arr.len() as f64)),
                    _ => None,
                },
            },
            Self::Binary { op, left, right } => {
                let lv = left.evaluate(ctx);
                let rv = right.evaluate(ctx);
                match op {
                    StyleBinaryOp::And => Some(StyleValue::Bool(
                        lv.and_then(|v| v.as_bool()).unwrap_or(false)
                            && rv.and_then(|v| v.as_bool()).unwrap_or(false),
                    )),
                    StyleBinaryOp::Or => Some(StyleValue::Bool(
                        lv.and_then(|v| v.as_bool()).unwrap_or(false)
                            || rv.and_then(|v| v.as_bool()).unwrap_or(false),
                    )),
                    StyleBinaryOp::Eq => match (lv, rv) {
                        (Some(a), Some(b)) => Some(StyleValue::Bool(values_equal(&a, &b))),
                        _ => Some(StyleValue::Bool(false)),
                    },
                    StyleBinaryOp::Neq => match (lv, rv) {
                        (Some(a), Some(b)) => Some(StyleValue::Bool(!values_equal(&a, &b))),
                        _ => Some(StyleValue::Bool(true)),
                    },
                    StyleBinaryOp::Lt => compare_num(lv, rv, |a, b| a < b),
                    StyleBinaryOp::Lte => compare_num(lv, rv, |a, b| a <= b),
                    StyleBinaryOp::Gt => compare_num(lv, rv, |a, b| a > b),
                    StyleBinaryOp::Gte => compare_num(lv, rv, |a, b| a >= b),
                    StyleBinaryOp::Add => arith_num(lv, rv, |a, b| a + b),
                    StyleBinaryOp::Sub => arith_num(lv, rv, |a, b| a - b),
                    StyleBinaryOp::Mul => arith_num(lv, rv, |a, b| a * b),
                    StyleBinaryOp::Div => {
                        let a = lv.and_then(|v| v.as_f64())?;
                        let b = rv.and_then(|v| v.as_f64())?;
                        if b.abs() < f64::EPSILON {
                            None
                        } else {
                            Some(StyleValue::Number(a / b))
                        }
                    }
                    StyleBinaryOp::Mod => {
                        let a = lv.and_then(|v| v.as_f64())?;
                        let b = rv.and_then(|v| v.as_f64())?;
                        if b.abs() < f64::EPSILON {
                            None
                        } else {
                            Some(StyleValue::Number(a % b))
                        }
                    }
                    StyleBinaryOp::In => match (lv, rv) {
                        (Some(needle), Some(StyleValue::Array(items))) => Some(StyleValue::Bool(
                            items.iter().any(|item| values_equal(&needle, item)),
                        )),
                        (Some(StyleValue::String(needle)), Some(StyleValue::String(haystack))) => {
                            Some(StyleValue::Bool(haystack.contains(&needle)))
                        }
                        _ => Some(StyleValue::Bool(false)),
                    },
                }
            }
            Self::Call { name, args } => {
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "env" => {
                        let key = args.first()?.evaluate(ctx)?.as_string()?;
                        ctx.env
                            .get(&key)
                            .cloned()
                            .or_else(|| args.get(1).and_then(|d| d.evaluate(ctx)))
                    }
                    "abs" => args
                        .first()?
                        .evaluate(ctx)?
                        .as_f64()
                        .map(|n| StyleValue::Number(n.abs())),
                    "min" => args
                        .iter()
                        .filter_map(|a| a.evaluate(ctx).and_then(|v| v.as_f64()))
                        .reduce(f64::min)
                        .map(StyleValue::Number),
                    "max" => args
                        .iter()
                        .filter_map(|a| a.evaluate(ctx).and_then(|v| v.as_f64()))
                        .reduce(f64::max)
                        .map(StyleValue::Number),
                    _ => None,
                }
            }
        }
    }

    /// Return a best-effort static representative value when no runtime context is supplied
    /// (e.g. fallback color/size for static preview or SLD fallback).
    #[must_use]
    pub fn static_fallback(&self) -> Option<StyleValue> {
        let empty = StyleEvalContext::default();
        if let Some(v) = self.evaluate(&empty) {
            return Some(v);
        }
        match self {
            Self::Recode {
                entries, fallback, ..
            } => fallback
                .static_fallback()
                .or_else(|| entries.first().and_then(|(_, e)| e.static_fallback())),
            Self::Categorize {
                default_value,
                thresholds,
                ..
            } => default_value
                .static_fallback()
                .or_else(|| thresholds.first().and_then(|(_, e)| e.static_fallback())),
            Self::Interpolate { stops, .. } => stops
                .get(stops.len() / 2)
                .or_else(|| stops.first())
                .and_then(|(_, e)| e.static_fallback()),
            Self::Case { branches, fallback } => fallback
                .static_fallback()
                .or_else(|| branches.first().and_then(|(_, e)| e.static_fallback())),
            Self::Coalesce(items) => items.iter().find_map(Self::static_fallback),
            _ => None,
        }
    }

    /// Returns `true` if this expression tree references `env(...)` anywhere.
    #[must_use]
    pub fn contains_env(&self) -> bool {
        match self {
            Self::Env { .. } => true,
            Self::Call { name, args } => {
                name.eq_ignore_ascii_case("env") || args.iter().any(Self::contains_env)
            }
            Self::Coalesce(items) | Self::Concat(items) => items.iter().any(Self::contains_env),
            Self::Recode {
                input,
                entries,
                fallback,
            } => {
                input.contains_env()
                    || fallback.contains_env()
                    || entries.iter().any(|(_, e)| e.contains_env())
            }
            Self::Categorize {
                input,
                default_value,
                thresholds,
                ..
            } => {
                input.contains_env()
                    || default_value.contains_env()
                    || thresholds.iter().any(|(_, e)| e.contains_env())
            }
            Self::Interpolate { input, stops, .. } => {
                input.contains_env() || stops.iter().any(|(_, e)| e.contains_env())
            }
            Self::Case { branches, fallback } => {
                fallback.contains_env()
                    || branches
                        .iter()
                        .any(|(c, v)| c.contains_env() || v.contains_env())
            }
            Self::Unary { arg, .. } => arg.contains_env(),
            Self::Binary { left, right, .. } => left.contains_env() || right.contains_env(),
            Self::Literal(_) | Self::Property(_) | Self::Zoom | Self::ScaleDenominator => false,
        }
    }

    /// Best-effort conversion of a [`gs_cql2::Expr`] into a [`StyleExpr`].
    #[must_use]
    pub fn from_cql2(expr: &Expr) -> Self {
        match expr {
            Expr::Literal(lit) => Self::Literal(literal_to_style_value(lit)),
            Expr::Property(p) => Self::Property(p.clone()),
            Expr::Not(inner) => Self::Unary {
                op: StyleUnaryOp::Not,
                arg: Box::new(Self::from_cql2(inner)),
            },
            Expr::Neg(inner) => Self::Unary {
                op: StyleUnaryOp::Neg,
                arg: Box::new(Self::from_cql2(inner)),
            },
            Expr::Binary { op, left, right } => match op {
                BinaryOp::IntDiv => Self::Call {
                    name: "div".into(),
                    args: vec![Self::from_cql2(left), Self::from_cql2(right)],
                },
                BinaryOp::Pow => Self::Call {
                    name: "pow".into(),
                    args: vec![Self::from_cql2(left), Self::from_cql2(right)],
                },
                other => Self::Binary {
                    op: match other {
                        BinaryOp::And => StyleBinaryOp::And,
                        BinaryOp::Or => StyleBinaryOp::Or,
                        BinaryOp::Eq => StyleBinaryOp::Eq,
                        BinaryOp::Neq => StyleBinaryOp::Neq,
                        BinaryOp::Lt => StyleBinaryOp::Lt,
                        BinaryOp::Lte => StyleBinaryOp::Lte,
                        BinaryOp::Gt => StyleBinaryOp::Gt,
                        BinaryOp::Gte => StyleBinaryOp::Gte,
                        BinaryOp::Add => StyleBinaryOp::Add,
                        BinaryOp::Sub => StyleBinaryOp::Sub,
                        BinaryOp::Mul => StyleBinaryOp::Mul,
                        BinaryOp::Div | BinaryOp::IntDiv => StyleBinaryOp::Div,
                        BinaryOp::Mod | BinaryOp::Pow => StyleBinaryOp::Mod,
                    },
                    left: Box::new(Self::from_cql2(left)),
                    right: Box::new(Self::from_cql2(right)),
                },
            },
            Expr::ResourceId(ids) => Self::Binary {
                op: StyleBinaryOp::In,
                left: Box::new(Self::Property("@id".into())),
                right: Box::new(Self::Literal(StyleValue::Array(
                    ids.iter().cloned().map(StyleValue::String).collect(),
                ))),
            },
            Expr::InList {
                expr,
                items,
                negated,
            } => {
                let vals: Vec<StyleValue> = items
                    .iter()
                    .filter_map(|i| Self::from_cql2(i).static_fallback())
                    .collect();
                let in_expr = Self::Binary {
                    op: StyleBinaryOp::In,
                    left: Box::new(Self::from_cql2(expr)),
                    right: Box::new(Self::Literal(StyleValue::Array(vals))),
                };
                if *negated {
                    Self::Unary {
                        op: StyleUnaryOp::Not,
                        arg: Box::new(in_expr),
                    }
                } else {
                    in_expr
                }
            }
            Expr::Function { name, args } => {
                if name.eq_ignore_ascii_case("env") {
                    if let Some(Expr::Literal(Literal::String(env_name))) = args.first() {
                        return Self::Env {
                            name: env_name.clone(),
                            default: args.get(1).map(|d| Box::new(Self::from_cql2(d))),
                        };
                    }
                }
                Self::Call {
                    name: name.clone(),
                    args: args.iter().map(Self::from_cql2).collect(),
                }
            }
            other => Self::Call {
                name: "cql2".into(),
                args: vec![Self::Literal(StyleValue::String(format!("{other:?}")))],
            },
        }
    }
}

fn literal_to_style_value(lit: &Literal) -> StyleValue {
    match lit {
        Literal::Null => StyleValue::Null,
        Literal::Bool(b) => StyleValue::Bool(*b),
        Literal::Int(i) => StyleValue::Number(*i as f64),
        Literal::Float(f) => StyleValue::Number(*f),
        Literal::String(s) => StyleValue::String(s.clone()),
        Literal::Array(items) => {
            StyleValue::Array(items.iter().map(literal_to_style_value).collect())
        }
        Literal::Date(d) => StyleValue::String(d.format("%Y-%m-%d").to_string()),
        Literal::Timestamp(ts) => StyleValue::String(ts.to_rfc3339()),
        Literal::Interval { start, end } => StyleValue::String(format!(
            "{}/{}",
            start.map_or_else(|| "..".to_owned(), |t| t.to_rfc3339()),
            end.map_or_else(|| "..".to_owned(), |t| t.to_rfc3339()),
        )),
        Literal::BBox(b) => StyleValue::Array(vec![
            StyleValue::Number(b.min_x),
            StyleValue::Number(b.min_y),
            StyleValue::Number(b.max_x),
            StyleValue::Number(b.max_y),
        ]),
        Literal::Geometry(g) => StyleValue::String(format!("{g:?}")),
    }
}

fn values_equal(a: &StyleValue, b: &StyleValue) -> bool {
    match (a, b) {
        (StyleValue::Null, StyleValue::Null) => true,
        (StyleValue::Bool(x), StyleValue::Bool(y)) => x == y,
        (StyleValue::Number(x), StyleValue::Number(y)) => (x - y).abs() < 1e-9,
        (StyleValue::String(x), StyleValue::String(y)) => x == y,
        (StyleValue::Color(x), StyleValue::Color(y)) => x.to_u8() == y.to_u8(),
        (StyleValue::Number(n), StyleValue::String(s))
        | (StyleValue::String(s), StyleValue::Number(n)) => {
            s.trim().parse::<f64>().is_ok_and(|p| (p - n).abs() < 1e-9)
        }
        (StyleValue::Bool(bv), StyleValue::String(s))
        | (StyleValue::String(s), StyleValue::Bool(bv)) => {
            match s.trim().to_ascii_lowercase().as_str() {
                "true" => *bv,
                "false" => !*bv,
                _ => false,
            }
        }
        _ => false,
    }
}

fn compare_num(
    lv: Option<StyleValue>,
    rv: Option<StyleValue>,
    f: impl FnOnce(f64, f64) -> bool,
) -> Option<StyleValue> {
    let a = lv.and_then(|v| v.as_f64())?;
    let b = rv.and_then(|v| v.as_f64())?;
    Some(StyleValue::Bool(f(a, b)))
}

fn arith_num(
    lv: Option<StyleValue>,
    rv: Option<StyleValue>,
    f: impl FnOnce(f64, f64) -> f64,
) -> Option<StyleValue> {
    let a = lv.and_then(|v| v.as_f64())?;
    let b = rv.and_then(|v| v.as_f64())?;
    Some(StyleValue::Number(f(a, b)))
}

fn interpolate_factor(t: f64, method: InterpolationMethod) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match method {
        InterpolationMethod::Linear => t,
        InterpolationMethod::Exponential(base) => {
            if (base - 1.0).abs() < 1e-9 || base <= 0.0 {
                t
            } else {
                (base.powf(t) - 1.0) / (base - 1.0)
            }
        }
        InterpolationMethod::Cosine => 0.5 * (1.0 - (t * std::f64::consts::PI).cos()),
        InterpolationMethod::Cubic => t * t * (3.0 - 2.0 * t),
    }
}

fn interpolate_values(v0: &StyleValue, v1: &StyleValue, t: f64) -> Option<StyleValue> {
    if let (Some(c0), Some(c1)) = (v0.as_color(), v1.as_color()) {
        return Some(StyleValue::Color(c0.lerp(c1, t as f32)));
    }
    if let (Some(n0), Some(n1)) = (v0.as_f64(), v1.as_f64()) {
        return Some(StyleValue::Number(n0 + (n1 - n0) * t));
    }
    Some(if t < 0.5 { v0.clone() } else { v1.clone() })
}

// ---------------------------------------------------------------------------
// Strongly-Typed Rich Symbolizer Specifications (`STY-02`..`STY-05`, `SLD-07`, `SLD-12`)
// ---------------------------------------------------------------------------

/// Stroke line-cap style (`STY-04`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

impl LineCap {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Butt => "butt",
            Self::Round => "round",
            Self::Square => "square",
        }
    }

    #[must_use]
    pub fn from_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "round" => Self::Round,
            "square" => Self::Square,
            _ => Self::Butt,
        }
    }
}

/// Stroke line-join style (`STY-04`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

impl LineJoin {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Miter => "miter",
            Self::Round => "round",
            Self::Bevel => "bevel",
        }
    }

    #[must_use]
    pub fn from_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "round" => Self::Round,
            "bevel" => Self::Bevel,
            _ => Self::Miter,
        }
    }
}

/// Standard well-known geometric mark names (`STY-05`, OGC SE 1.1 §11.3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WellKnownMark {
    Circle,
    Square,
    Triangle,
    Star,
    Cross,
    X,
    Diamond,
    Arrow,
    Custom(String),
}

impl WellKnownMark {
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "circle" => Self::Circle,
            "square" => Self::Square,
            "triangle" => Self::Triangle,
            "star" => Self::Star,
            "cross" => Self::Cross,
            "x" => Self::X,
            "diamond" => Self::Diamond,
            "arrow" => Self::Arrow,
            other => Self::Custom(other.to_owned()),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Circle => "circle",
            Self::Square => "square",
            Self::Triangle => "triangle",
            Self::Star => "star",
            Self::Cross => "cross",
            Self::X => "x",
            Self::Diamond => "diamond",
            Self::Arrow => "arrow",
            Self::Custom(s) => s.as_str(),
        }
    }
}

/// Point / pattern mark graphic source (`STY-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum MarkKind {
    WellKnown(WellKnownMark),
    /// WKT geometry mark (`wkt://POLYGON(...)` / `wkt://LINESTRING(...)`).
    Wkt(String),
    /// Inline SVG markup.
    SvgInline(String),
    /// External image / SVG reference (`ExternalGraphic` or MapLibre sprite icon name).
    ExternalImage {
        href: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<String>,
    },
}

/// Repeating pattern fill (`STY-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphicFillSpec {
    pub graphic: Box<GraphicSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<[f32; 2]>,
    /// Explicit `<Size>` in pixels if specified on the `<GraphicFill><Graphic>`.
    /// When `None`, external raster/SVG textures tile at their natural intrinsic dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_size: Option<f32>,
}

/// Polygon / mark fill specification (`STY-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<RgbaColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_expr: Option<StyleExpr>,
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity_expr: Option<StyleExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphic_fill: Option<GraphicFillSpec>,
}

impl Default for FillSpec {
    fn default() -> Self {
        Self {
            color: Some(RgbaColor::from_u8(128, 128, 128, 255)),
            color_expr: None,
            opacity: 1.0,
            opacity_expr: None,
            graphic_fill: None,
        }
    }
}

/// Line / outline stroke specification supporting multi-stroke casings & dashes (`STY-04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrokeSpec {
    pub color: RgbaColor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_expr: Option<StyleExpr>,
    pub width: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_expr: Option<StyleExpr>,
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity_expr: Option<StyleExpr>,
    pub line_cap: LineCap,
    pub line_join: LineJoin,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dash_array: Vec<f32>,
    #[serde(default)]
    pub dash_offset: f32,
    #[serde(default)]
    pub perpendicular_offset: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphic_stroke: Option<Box<GraphicSpec>>,
    /// Additional stacked strokes for multi-stroke / casing / hatched line symbology.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_strokes: Vec<StrokeSpec>,
}

impl Default for StrokeSpec {
    fn default() -> Self {
        Self {
            color: RgbaColor::BLACK,
            color_expr: None,
            width: 1.0,
            width_expr: None,
            opacity: 1.0,
            opacity_expr: None,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            dash_array: Vec::new(),
            dash_offset: 0.0,
            perpendicular_offset: 0.0,
            graphic_stroke: None,
            additional_strokes: Vec::new(),
        }
    }
}

/// Point / marker / shield graphic specification (`STY-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphicSpec {
    pub mark: MarkKind,
    pub size: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_expr: Option<StyleExpr>,
    pub opacity: f32,
    pub rotation_deg: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_expr: Option<StyleExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<FillSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<StrokeSpec>,
    #[serde(default = "default_center_anchor")]
    pub anchor: [f32; 2],
    #[serde(default)]
    pub displacement: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_expr: Option<StyleExpr>,
}

const fn default_center_anchor() -> [f32; 2] {
    [0.5, 0.5]
}

/// Rich polygon symbolizer specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolygonSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<FillSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<StrokeSpec>,
    #[serde(default)]
    pub perpendicular_offset: f32,
    #[serde(default)]
    pub displacement: [f32; 2],
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vendor_options: BTreeMap<String, String>,
}

/// Rich line symbolizer specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineSpec {
    pub stroke: StrokeSpec,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vendor_options: BTreeMap<String, String>,
}

/// Font weight (`LBL-01`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontWeight {
    #[default]
    Normal,
    Bold,
}

/// Font style (`LBL-01`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
    Oblique,
}

/// Text halo specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextHalo {
    pub color: RgbaColor,
    pub opacity: f32,
    pub radius: f32,
}

/// Point label placement parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PointPlacement {
    pub anchor: [f32; 2],
    pub displacement: [f32; 2],
    pub rotation_deg: f32,
}

impl Default for PointPlacement {
    fn default() -> Self {
        Self {
            anchor: [0.5, 0.5],
            displacement: [0.0, 0.0],
            rotation_deg: 0.0,
        }
    }
}

/// Line label placement parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinePlacement {
    pub perpendicular_offset: f32,
    pub is_repeated: bool,
    pub initial_gap: f32,
    pub gap: f32,
    pub is_aligned: bool,
    pub generalize_line: bool,
}

impl Default for LinePlacement {
    fn default() -> Self {
        Self {
            perpendicular_offset: 0.0,
            is_repeated: false,
            initial_gap: 0.0,
            gap: 0.0,
            is_aligned: true,
            generalize_line: false,
        }
    }
}

/// Placement strategy for text labels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TextPlacement {
    Point(PointPlacement),
    Line(LinePlacement),
}

impl Default for TextPlacement {
    fn default() -> Self {
        Self::Point(PointPlacement::default())
    }
}

/// Resize behavior for label background shields (`graphic-resize`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShieldResizeMode {
    #[default]
    None,
    Stretch,
    Proportional,
}

/// Shield / graphic background placed behind a label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextShield {
    pub graphic: GraphicSpec,
    /// Padding `[top, right, bottom, left]` in pixels.
    pub margin: [f32; 4],
    pub resize_mode: ShieldResizeMode,
}

/// Rich text / label symbolizer specification (`STY-02`, `SLD-06`, `LBL-01`..`LBL-13`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSpec {
    pub label_expr: StyleExpr,
    pub font_family: Vec<String>,
    pub font_size: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size_expr: Option<StyleExpr>,
    pub font_weight: FontWeight,
    pub font_style: FontStyle,
    pub fill_color: RgbaColor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_color_expr: Option<StyleExpr>,
    pub fill_opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub halo: Option<TextHalo>,
    pub placement: TextPlacement,
    pub follow_line: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority_expr: Option<StyleExpr>,
    #[serde(default)]
    pub group: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_wrap: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_around: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_displacement: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_resolution: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goodness_of_fit: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partials: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_all_group: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shield: Option<TextShield>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vendor_options: BTreeMap<String, String>,
}

/// Raster ColorMap interpolation mode (`SLD-07`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorMapType {
    #[default]
    Ramp,
    Intervals,
    Values,
}

impl ColorMapType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ramp => "ramp",
            Self::Intervals => "intervals",
            Self::Values => "values",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "intervals" => Self::Intervals,
            "values" => Self::Values,
            _ => Self::Ramp,
        }
    }
}

/// Single stop in a raster [`ColorMapSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorMapEntry {
    pub quantity: f64,
    pub color: RgbaColor,
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Raster color map specification (`SLD-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorMapSpec {
    pub kind: ColorMapType,
    #[serde(default)]
    pub extended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodata: Option<f64>,
    pub entries: Vec<ColorMapEntry>,
}

/// Contrast enhancement algorithm (`SLD-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum ContrastMethod {
    None,
    Normalize,
    Histogram,
    MinMax { min: Option<f64>, max: Option<f64> },
    Percentile { low: f64, high: f64 },
    StdDev { factor: f64 },
}

/// Raster contrast enhancement specification (`SLD-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContrastEnhancement {
    pub method: ContrastMethod,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<f64>,
}

/// Single raster channel reference with optional per-band contrast enhancement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandRef {
    /// 1-based band index or band name (SLD `SourceChannelName`).
    pub source_channel_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast_enhancement: Option<ContrastEnhancement>,
}

impl BandRef {
    /// Parse 1-based band index if numeric.
    #[must_use]
    pub fn band_index(&self) -> Option<usize> {
        self.source_channel_name.trim().parse::<usize>().ok()
    }
}

/// Raster band / channel selection (`SLD-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ChannelSelection {
    Rgb {
        red: BandRef,
        green: BandRef,
        blue: BandRef,
    },
    Gray(BandRef),
}

/// Shaded relief / hillshade specification (`SLD-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShadedReliefSpec {
    pub brightness_only: bool,
    pub relief_factor: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub azimuth_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altitude_deg: Option<f64>,
}

/// Rich raster symbolizer specification (`SLD-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterSpec {
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_selection: Option<ChannelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_map: Option<ColorMapSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast_enhancement: Option<ContrastEnhancement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shaded_relief: Option<ShadedReliefSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness_min: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness_max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resampling: Option<String>,
}

/// MapLibre `background` layer specification (`MBS-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackgroundSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<RgbaColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_expr: Option<StyleExpr>,
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

/// MapLibre `heatmap` layer specification (`MBS-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeatmapSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<StyleExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intensity: Option<StyleExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<StyleExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<StyleExpr>,
    pub opacity: f32,
}

/// MapLibre `fill-extrusion` specification (downgraded to 2D flat fill in server `Symbolizer::Polygon`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillExtrusionSpec {
    pub fill: FillSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<StyleExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<StyleExpr>,
}

/// Strongly-typed Rendering Transformation declaration (`SLD-12`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderingTransform {
    /// Process or function identifier (e.g. `vec:Heatmap`, `vec:PointStacker`, `ras:Contour`).
    pub process_id: String,
    /// Named parameters passed to the rendering transformation.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Value>,
}

/// Rich symbolizer union stored in [`StyleExtensions`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "rich_kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum RichSymbolizer {
    Polygon(PolygonSpec),
    Line(LineSpec),
    Point(GraphicSpec),
    Text(TextSpec),
    Raster(RasterSpec),
    Background(BackgroundSpec),
    Heatmap(HeatmapSpec),
    FillExtrusion(FillExtrusionSpec),
}

/// MapLibre source type (`MBS-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    Vector,
    Raster,
    RasterDem,
    Geojson,
    Image,
    Video,
}

/// Preserved MapLibre source entry (`MBS-04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceSpec {
    pub kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minzoom: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maxzoom: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<String>,
}

/// Rich per-rule metadata preserved alongside [`StyleRule`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RichRuleData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minzoom: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maxzoom: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rich_symbolizers: Vec<RichSymbolizer>,
}

/// Rich per-FeatureTypeStyle data preserved alongside [`FeatureTypeStyleIr`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RichPassData {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<RichRuleData>,
}

/// Complete typed extension payload stored inside [`StyleIR::metadata`] under
/// [`STYLE_EXTENSIONS_META_KEY`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StyleExtensions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_layer: Option<String>,
    #[serde(default)]
    pub is_user_layer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprite_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glyphs_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_ideograph_font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<BackgroundSpec>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, SourceSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<RichPassData>,
}

// ---------------------------------------------------------------------------
// Ergonomic Methods on Preserved Core Types
// ---------------------------------------------------------------------------

impl FeatureTypeStyleIr {
    /// Parse `render_transform` JSON into a strongly-typed [`RenderingTransform`] (`SLD-12`).
    #[must_use]
    pub fn parsed_render_transform(&self) -> Option<RenderingTransform> {
        self.render_transform
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    /// Set `render_transform` from a strongly-typed [`RenderingTransform`].
    pub fn set_render_transform(&mut self, transform: RenderingTransform) {
        self.render_transform = serde_json::to_value(transform).ok();
    }
}

impl StyleIR {
    /// Create a minimal empty [`StyleIR`].
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            title: None,
            abstract_text: None,
            feature_type_styles: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }

    /// Decode the strongly-typed [`StyleExtensions`] payload if present in `metadata`.
    #[must_use]
    pub fn extensions(&self) -> Option<StyleExtensions> {
        self.metadata
            .get(STYLE_EXTENSIONS_META_KEY)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    /// Persist [`StyleExtensions`] into `metadata` in canonical JSON form so `f32`
    /// fields round-trip identically through [`Self::to_compiled_json`] / [`Self::from_compiled_json`].
    pub fn set_extensions(&mut self, ext: &StyleExtensions) {
        if let Ok(val) = serde_json::to_string(ext).and_then(|s| serde_json::from_str::<Value>(&s))
        {
            self.metadata.insert(STYLE_EXTENSIONS_META_KEY.into(), val);
        }
    }

    /// Serialize this `StyleIR` into canonical `compiled_ir_json` (`STY-15`).
    pub fn to_compiled_json(&self) -> GsResult<String> {
        serde_json::to_string(self).map_err(|e| GsError::Style {
            message: format!("failed to serialize StyleIR to compiled JSON: {e}"),
        })
    }

    /// Deserialize a `StyleIR` from `compiled_ir_json` (`STY-15`).
    pub fn from_compiled_json(json: &str) -> GsResult<Self> {
        serde_json::from_str(json).map_err(|e| GsError::Style {
            message: format!("failed to deserialize StyleIR from compiled JSON: {e}"),
        })
    }

    /// Return all rules active at `scale_denominator` across all `FeatureTypeStyleIr` passes.
    #[must_use]
    pub fn rules_for_scale(&self, scale_denominator: f64) -> Vec<&StyleRule> {
        let mut active = Vec::new();
        for fts in &self.feature_type_styles {
            for rule in &fts.rules {
                if rule.scale_range.matches(scale_denominator) {
                    active.push(rule);
                }
            }
        }
        active
    }

    /// Validate this `StyleIR` and return structured diagnostics (`STY-08`).
    #[must_use]
    pub fn validate(&self) -> Vec<crate::StyleDiagnostic> {
        crate::validate_style_ir(self)
    }

    /// Collect all icon references, font families, and external URLs referenced by this style (`STY-12`).
    #[must_use]
    pub fn collect_resources(&self) -> crate::StyleResourceRefs {
        crate::collect_style_resources(self)
    }
}

/// Convert a [`RichSymbolizer`] down to the core [`Symbolizer`] representation used by `gs-render`.
#[must_use]
pub fn project_rich_to_core_symbolizer(rich: &RichSymbolizer) -> Option<Symbolizer> {
    match rich {
        RichSymbolizer::Polygon(p) => {
            let fill_color = p.fill.as_ref().and_then(|f| {
                f.color.or_else(|| {
                    f.color_expr
                        .as_ref()
                        .and_then(StyleExpr::static_fallback)
                        .and_then(|v| v.as_color())
                })
            });
            let fill_opacity = p.fill.as_ref().map_or(1.0, |f| f.opacity);
            let stroke_color = p.stroke.as_ref().map(|s| s.color);
            let stroke_width = p.stroke.as_ref().map_or(0.0, |s| s.width);
            let dash_array = p
                .stroke
                .as_ref()
                .map(|s| s.dash_array.clone())
                .unwrap_or_default();
            Some(Symbolizer::Polygon {
                fill_color,
                fill_opacity,
                stroke_color,
                stroke_width,
                dash_array,
            })
        }
        RichSymbolizer::Line(l) => Some(Symbolizer::Line {
            stroke_color: l.stroke.color,
            stroke_width: l.stroke.width,
            stroke_opacity: l.stroke.opacity,
            dash_array: l.stroke.dash_array.clone(),
            line_cap: l.stroke.line_cap.as_str().to_owned(),
            line_join: l.stroke.line_join.as_str().to_owned(),
            offset: l.stroke.perpendicular_offset,
        }),
        RichSymbolizer::Point(g) => {
            let (mark_shape, icon_href) = match &g.mark {
                MarkKind::WellKnown(wk) => (wk.as_str().to_owned(), None),
                MarkKind::Wkt(wkt) => (format!("wkt://{wkt}"), None),
                MarkKind::SvgInline(svg) => ("svg".to_owned(), Some(svg.clone())),
                MarkKind::ExternalImage { href, .. } => ("external".to_owned(), Some(href.clone())),
            };
            Some(Symbolizer::Point {
                mark_shape,
                size: g.size,
                fill_color: g.fill.as_ref().and_then(|f| f.color),
                stroke_color: g.stroke.as_ref().map(|s| s.color),
                stroke_width: g.stroke.as_ref().map_or(0.0, |s| s.width),
                rotation_deg: g.rotation_deg,
                icon_href,
            })
        }
        RichSymbolizer::Text(t) => {
            let label_expr = expr_to_label_string(&t.label_expr);
            let priority = t
                .priority_expr
                .as_ref()
                .and_then(StyleExpr::static_fallback)
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            let mut vendor_options = t.vendor_options.clone();
            if t.follow_line {
                vendor_options
                    .entry("followLine".into())
                    .or_insert_with(|| "true".into());
            }
            if t.group {
                vendor_options
                    .entry("group".into())
                    .or_insert_with(|| "yes".into());
            }
            if let Some(rep) = t.repeat {
                vendor_options
                    .entry("repeat".into())
                    .or_insert_with(|| format!("{rep}"));
            }
            if let Some(aw) = t.auto_wrap {
                vendor_options
                    .entry("autoWrap".into())
                    .or_insert_with(|| format!("{aw}"));
            }
            if let Some(sa) = t.space_around {
                vendor_options
                    .entry("spaceAround".into())
                    .or_insert_with(|| format!("{sa}"));
            }
            if let Some(md) = t.max_displacement {
                vendor_options
                    .entry("maxDisplacement".into())
                    .or_insert_with(|| format!("{md}"));
            }
            if let Some(cr) = t.conflict_resolution {
                vendor_options
                    .entry("conflictResolution".into())
                    .or_insert_with(|| cr.to_string());
            }
            if let Some(gof) = t.goodness_of_fit {
                vendor_options
                    .entry("goodnessOfFit".into())
                    .or_insert_with(|| format!("{gof}"));
            }
            if let Some(p) = t.partials {
                vendor_options
                    .entry("partials".into())
                    .or_insert_with(|| p.to_string());
            }
            if let Some(lag) = t.label_all_group {
                vendor_options
                    .entry("labelAllGroup".into())
                    .or_insert_with(|| lag.to_string());
            }
            if matches!(t.font_weight, FontWeight::Bold) {
                vendor_options
                    .entry("fontWeight".into())
                    .or_insert_with(|| "bold".into());
            }
            if !matches!(t.font_style, FontStyle::Normal) {
                vendor_options
                    .entry("fontStyle".into())
                    .or_insert_with(|| match t.font_style {
                        FontStyle::Italic => "italic".into(),
                        FontStyle::Oblique => "oblique".into(),
                        FontStyle::Normal => "normal".into(),
                    });
            }
            match &t.placement {
                TextPlacement::Point(pp) => {
                    vendor_options
                        .entry("anchorX".into())
                        .or_insert_with(|| format!("{}", pp.anchor[0]));
                    vendor_options
                        .entry("anchorY".into())
                        .or_insert_with(|| format!("{}", pp.anchor[1]));
                    vendor_options
                        .entry("displacementX".into())
                        .or_insert_with(|| format!("{}", pp.displacement[0]));
                    vendor_options
                        .entry("displacementY".into())
                        .or_insert_with(|| format!("{}", pp.displacement[1]));
                    if pp.rotation_deg.abs() > f32::EPSILON {
                        vendor_options
                            .entry("rotation".into())
                            .or_insert_with(|| format!("{}", pp.rotation_deg));
                    }
                }
                TextPlacement::Line(lp) => {
                    vendor_options
                        .entry("perpendicularOffset".into())
                        .or_insert_with(|| format!("{}", lp.perpendicular_offset));
                }
            }
            if let Some(shield) = &t.shield {
                let shield_ref = match &shield.graphic.mark {
                    MarkKind::ExternalImage { href, .. } => href.clone(),
                    MarkKind::WellKnown(wk) => wk.as_str().to_owned(),
                    MarkKind::Wkt(w) => format!("wkt://{w}"),
                    MarkKind::SvgInline(_) => "inline-svg".into(),
                };
                vendor_options.entry("shield".into()).or_insert(shield_ref);
            }
            Some(Symbolizer::Text {
                label_expr,
                font_family: t.font_family.clone(),
                font_size: t.font_size,
                fill_color: t.fill_color.with_alpha(t.fill_opacity),
                halo_color: t.halo.as_ref().map(|h| h.color.with_alpha(h.opacity)),
                halo_radius: t.halo.as_ref().map_or(0.0, |h| h.radius),
                follow_line: t.follow_line,
                priority,
                vendor_options,
            })
        }
        RichSymbolizer::Raster(r) => {
            let band_indices = match &r.channel_selection {
                Some(ChannelSelection::Rgb { red, green, blue }) => [red, green, blue]
                    .iter()
                    .filter_map(|b| b.band_index())
                    .collect(),
                Some(ChannelSelection::Gray(g)) => g.band_index().into_iter().collect(),
                None => Vec::new(),
            };
            let (colormap, colormap_mode) = match &r.color_map {
                Some(cm) => (
                    cm.entries
                        .iter()
                        .map(|e| (e.quantity, e.color.with_alpha(e.opacity)))
                        .collect(),
                    cm.kind.as_str().to_owned(),
                ),
                None => (Vec::new(), String::new()),
            };
            let (hillshade_azimuth, hillshade_altitude) = match &r.shaded_relief {
                Some(sr) => (
                    Some(sr.azimuth_deg.unwrap_or(315.0)),
                    Some(sr.altitude_deg.unwrap_or(45.0)),
                ),
                None => (None, None),
            };
            Some(Symbolizer::Raster {
                opacity: r.opacity,
                band_indices,
                colormap,
                colormap_mode,
                hillshade_azimuth,
                hillshade_altitude,
            })
        }
        RichSymbolizer::FillExtrusion(fe) => {
            let fill_color = fe.fill.color.or_else(|| {
                fe.fill
                    .color_expr
                    .as_ref()
                    .and_then(StyleExpr::static_fallback)
                    .and_then(|v| v.as_color())
            });
            Some(Symbolizer::Polygon {
                fill_color,
                fill_opacity: fe.fill.opacity,
                stroke_color: None,
                stroke_width: 0.0,
                dash_array: Vec::new(),
            })
        }
        RichSymbolizer::Background(_) | RichSymbolizer::Heatmap(_) => None,
    }
}

/// Convert a [`StyleExpr`] label expression into a human/renderer-friendly label string.
#[must_use]
pub fn expr_to_label_string(expr: &StyleExpr) -> String {
    match expr {
        StyleExpr::Property(name) => name.clone(),
        StyleExpr::Literal(StyleValue::String(s)) => s.clone(),
        StyleExpr::Coalesce(items) => {
            for item in items {
                if let StyleExpr::Property(name) = item {
                    return name.clone();
                }
            }
            items.first().map(expr_to_label_string).unwrap_or_default()
        }
        StyleExpr::Concat(parts) => parts
            .iter()
            .map(|p| match p {
                StyleExpr::Property(name) => format!("${{{name}}}"),
                StyleExpr::Literal(StyleValue::String(s)) => s.clone(),
                other => expr_to_label_string(other),
            })
            .collect(),
        other => other
            .static_fallback()
            .and_then(|v| v.as_string())
            .unwrap_or_default(),
    }
}

// ---------------------------------------------------------------------------
// Style Version History & Rollback (`STY-13`)
// ---------------------------------------------------------------------------

/// Immutable snapshot of a single style version (`STY-13`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleVersionEntry {
    pub version: u64,
    pub created_at: DateTime<Utc>,
    pub format: StyleFormat,
    pub raw_content: String,
    pub content_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub compiled_ir: StyleIR,
}

/// Append-only style version history with atomic rollback (`STY-13`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StyleVersionHistory {
    entries: Vec<StyleVersionEntry>,
}

impl StyleVersionHistory {
    /// Create a new empty version history.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Record a new style version and return its monotonically increasing version number.
    pub fn record(
        &mut self,
        format: StyleFormat,
        raw_content: impl Into<String>,
        compiled_ir: StyleIR,
        comment: Option<String>,
    ) -> &StyleVersionEntry {
        let raw_content = raw_content.into();
        let next_version = self.entries.last().map_or(1, |e| e.version + 1);
        let content_sha256 = sha256_hex(raw_content.as_bytes());
        self.entries.push(StyleVersionEntry {
            version: next_version,
            created_at: Utc::now(),
            format,
            raw_content,
            content_sha256,
            comment,
            compiled_ir,
        });
        // Safe: just pushed.
        &self.entries[self.entries.len() - 1]
    }

    /// Return the current (latest) style version.
    #[must_use]
    pub fn current(&self) -> Option<&StyleVersionEntry> {
        self.entries.last()
    }

    /// Fetch a specific historical version by number.
    #[must_use]
    pub fn get(&self, version: u64) -> Option<&StyleVersionEntry> {
        self.entries.iter().find(|e| e.version == version)
    }

    /// Return all recorded versions in ascending order.
    #[must_use]
    pub fn list(&self) -> &[StyleVersionEntry] {
        &self.entries
    }

    /// Roll back to `target_version` by appending a new version carrying the target's content & IR.
    pub fn rollback_to(
        &mut self,
        target_version: u64,
        comment: Option<String>,
    ) -> GsResult<&StyleVersionEntry> {
        let target = self
            .get(target_version)
            .ok_or_else(|| GsError::not_found("style version", target_version.to_string()))?
            .clone();
        let rollback_comment = comment.unwrap_or_else(|| format!("rollback to v{target_version}"));
        Ok(self.record(
            target.format,
            target.raw_content,
            target.compiled_ir,
            Some(rollback_comment),
        ))
    }
}

// ---------------------------------------------------------------------------
// Thread-Safe Style Pre-Compilation Cache (`STY-14`)
// ---------------------------------------------------------------------------

/// Cache key combining source format and SHA-256 hash of raw style text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    format: StyleFormat,
    sha256: String,
}

/// Thread-safe pre-compiled `StyleIR` cache keyed by `(StyleFormat, sha256(raw))` (`STY-14`).
#[derive(Debug)]
pub struct CompiledStyleCache {
    max_entries: usize,
    entries: RwLock<HashMap<CacheKey, Arc<(StyleIR, ConversionReport)>>>,
}

impl Default for CompiledStyleCache {
    fn default() -> Self {
        Self::new(256)
    }
}

impl CompiledStyleCache {
    /// Create a cache with bounded capacity `max_entries`.
    #[must_use]
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            entries: RwLock::new(HashMap::new()),
        }
    }

    /// Lookup or compile a style source string using `compile_fn`.
    pub fn get_or_compile<F>(
        &self,
        format: StyleFormat,
        raw: &str,
        compile_fn: F,
    ) -> GsResult<Arc<(StyleIR, ConversionReport)>>
    where
        F: FnOnce(StyleFormat, &str) -> GsResult<(StyleIR, ConversionReport)>,
    {
        let key = CacheKey {
            format,
            sha256: sha256_hex(raw.as_bytes()),
        };
        if let Some(hit) = self.entries.read().get(&key).cloned() {
            return Ok(hit);
        }
        let compiled = Arc::new(compile_fn(format, raw)?);
        let mut guard = self.entries.write();
        if guard.len() >= self.max_entries {
            guard.clear();
        }
        guard.insert(key, Arc::clone(&compiled));
        Ok(compiled)
    }

    /// Return current number of cached compiled styles.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    /// Return `true` when the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.read().is_empty()
    }

    /// Clear all cached entries.
    pub fn clear(&self) {
        self.entries.write().clear();
    }
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}
