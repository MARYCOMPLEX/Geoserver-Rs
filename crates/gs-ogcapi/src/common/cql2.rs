//! CQL2-Text and CQL2-JSON query parameter parsing & fallback evaluation (`OAC-11`).
//!
//! Delegates to an injected [`gs_cql2::FilterEngine`] when available, and provides a
//! clean-room built-in CQL2-Text / CQL2-JSON parser and in-memory evaluator so OGC API
//! endpoints remain fully functional in standalone and unit-test configurations.

use crate::common::crs::{parse_crs_param, transform_geometry};
use geo::{Contains, Intersects, Within};
use geo_types::Geometry;
use gs_cql2::{BinaryOp, Expr, FilterDialect, FilterEngine, Literal, SpatialOp, TemporalOp};
use gs_crs::{CrsRef, CrsRegistry};
use gs_geo::from_wkt;
use gs_kernel::{parse_iso8601_instant, BBox2D, GsError, GsResult};
use gs_store_api::Feature;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Hard upper bound on CQL2 AST nodes to prevent DoS (`EXP-20`).
pub const MAX_CQL2_NODES: usize = 512;

/// Hard upper bound on CQL2 nesting depth (`EXP-20`).
pub const MAX_CQL2_DEPTH: usize = 32;

/// Parsed CQL2 query parameters (`OAC-11`).
#[derive(Debug, Clone)]
pub struct ParsedCql2Filter {
    pub expr: Expr,
    pub dialect: FilterDialect,
    pub filter_crs: CrsRef,
}

/// Parse `filter`, `filter-lang`, and `filter-crs` query parameters (`OAC-11`).
pub fn parse_cql2_params(
    filter_raw: Option<&str>,
    filter_lang: Option<&str>,
    filter_crs: Option<&str>,
    engine: Option<&Arc<dyn FilterEngine>>,
) -> GsResult<Option<ParsedCql2Filter>> {
    let Some(raw) = filter_raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };

    let dialect = match filter_lang
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("cql2-text") | Some("cql-text") => FilterDialect::Cql2Text,
        Some("cql2-json") | Some("cql-json") => FilterDialect::Cql2Json,
        Some(other) => {
            return Err(GsError::invalid_param(
                "filter-lang",
                format!("unsupported filter-lang '{other}'; expected 'cql2-text' or 'cql2-json'"),
            ));
        }
    };

    let crs = match filter_crs.map(str::trim).filter(|s| !s.is_empty()) {
        Some(c) => parse_crs_param(c)?,
        None => CrsRef::crs84(),
    };

    let expr = if let Some(eng) = engine {
        eng.parse(dialect, raw)?
    } else {
        match dialect {
            FilterDialect::Cql2Text => parse_cql2_text(raw)?,
            FilterDialect::Cql2Json => parse_cql2_json(raw)?,
            _ => {
                return Err(GsError::invalid_param(
                    "filter-lang",
                    "only cql2-text and cql2-json are supported",
                ));
            }
        }
    };

    if expr.node_count() > MAX_CQL2_NODES {
        return Err(GsError::Filter {
            message: format!("filter exceeds maximum complexity of {MAX_CQL2_NODES} nodes"),
        });
    }

    Ok(Some(ParsedCql2Filter {
        expr,
        dialect,
        filter_crs: crs,
    }))
}

/// Evaluate a parsed CQL2 filter against a [`Feature`].
pub fn evaluate_filter(
    expr: &Expr,
    feature: &Feature,
    feature_crs: &CrsRef,
    filter_crs: &CrsRef,
    engine: Option<&Arc<dyn FilterEngine>>,
    crs_registry: Option<&Arc<dyn CrsRegistry>>,
) -> GsResult<bool> {
    let mut props: BTreeMap<String, Literal> = feature
        .properties
        .iter()
        .map(|(k, v)| (k.clone(), v.to_cql_literal()))
        .collect();
    props.insert("id".to_owned(), Literal::String(feature.id.clone()));

    let transformed_geom = match &feature.geometry {
        Some(g) if feature_crs != filter_crs => Some(transform_geometry(
            g,
            feature_crs,
            filter_crs,
            crs_registry,
        )?),
        Some(g) => Some(g.clone()),
        None => None,
    };

    let lit = if let Some(eng) = engine {
        eng.evaluate(expr, &props, transformed_geom.as_ref())?
    } else {
        eval_expr(expr, &props, transformed_geom.as_ref(), 0)?
    };

    match lit {
        Literal::Bool(b) => Ok(b),
        Literal::Null => Ok(false),
        other => Err(GsError::Filter {
            message: format!("filter expression evaluated to non-boolean value: {other:?}"),
        }),
    }
}

/// Parse CQL2-JSON into [`Expr`].
pub fn parse_cql2_json(input: &str) -> GsResult<Expr> {
    let val: Value = serde_json::from_str(input).map_err(|e| GsError::Filter {
        message: format!("invalid CQL2-JSON payload: {e}"),
    })?;
    parse_json_node(&val, 0)
}

fn parse_json_node(val: &Value, depth: usize) -> GsResult<Expr> {
    if depth > MAX_CQL2_DEPTH {
        return Err(GsError::Filter {
            message: "CQL2-JSON exceeds maximum nesting depth".to_owned(),
        });
    }
    match val {
        Value::Null => Ok(Expr::Literal(Literal::Null)),
        Value::Bool(b) => Ok(Expr::Literal(Literal::Bool(*b))),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(Expr::Literal(Literal::Int(i)))
            } else if let Some(f) = n.as_f64() {
                Ok(Expr::Literal(Literal::Float(f)))
            } else {
                Err(GsError::Filter {
                    message: "unsupported JSON number".to_owned(),
                })
            }
        }
        Value::String(s) => Ok(Expr::Literal(Literal::String(s.clone()))),
        Value::Array(items) => {
            let mut lits = Vec::with_capacity(items.len());
            for it in items {
                match parse_json_node(it, depth + 1)? {
                    Expr::Literal(l) => lits.push(l),
                    _ => {
                        return Err(GsError::Filter {
                            message: "array literal may only contain literal elements".to_owned(),
                        });
                    }
                }
            }
            Ok(Expr::Literal(Literal::Array(lits)))
        }
        Value::Object(map) => {
            if let Some(Value::String(prop)) = map.get("property") {
                return Ok(Expr::Property(prop.clone()));
            }
            if let Some(Value::String(ts)) = map.get("timestamp") {
                let dt = parse_iso8601_instant(ts)?;
                return Ok(Expr::Literal(Literal::Timestamp(dt)));
            }
            if let Some(Value::Array(bbox)) = map.get("bbox") {
                if bbox.len() == 4 {
                    let nums: Vec<f64> = bbox.iter().filter_map(Value::as_f64).collect();
                    if nums.len() == 4 {
                        let b =
                            BBox2D::new(nums[0], nums[1], nums[2], nums[3]).ok_or_else(|| {
                                GsError::Filter {
                                    message: "invalid bbox literal in CQL2-JSON".to_owned(),
                                }
                            })?;
                        return Ok(Expr::Literal(Literal::BBox(b)));
                    }
                }
            }
            if map.contains_key("type")
                && (map.contains_key("coordinates") || map.contains_key("geometries"))
            {
                let gj: geojson::Geometry =
                    serde_json::from_value(val.clone()).map_err(|e| GsError::Filter {
                        message: format!("invalid GeoJSON geometry in CQL2-JSON: {e}"),
                    })?;
                let geom: Geometry<f64> = gj.try_into().map_err(|e| GsError::Filter {
                    message: format!("cannot convert CQL2-JSON geometry: {e}"),
                })?;
                return Ok(Expr::Literal(Literal::Geometry(geom)));
            }
            let Some(Value::String(op)) = map.get("op") else {
                return Err(GsError::Filter {
                    message: "CQL2-JSON object missing 'op' or 'property'".to_owned(),
                });
            };
            let args =
                map.get("args")
                    .and_then(Value::as_array)
                    .ok_or_else(|| GsError::Filter {
                        message: format!("CQL2-JSON operator '{op}' requires 'args' array"),
                    })?;
            let op_lc = op.to_ascii_lowercase();
            match op_lc.as_str() {
                "and" | "or" => {
                    if args.is_empty() {
                        return Err(GsError::Filter {
                            message: format!("logical '{op}' requires at least 1 argument"),
                        });
                    }
                    let mut iter = args.iter();
                    let mut acc = parse_json_node(iter.next().expect("non-empty"), depth + 1)?;
                    let bin = if op_lc == "and" {
                        BinaryOp::And
                    } else {
                        BinaryOp::Or
                    };
                    for item in iter {
                        let rhs = parse_json_node(item, depth + 1)?;
                        acc = Expr::Binary {
                            op: bin,
                            left: Box::new(acc),
                            right: Box::new(rhs),
                        };
                    }
                    Ok(acc)
                }
                "not" => {
                    if args.len() != 1 {
                        return Err(GsError::Filter {
                            message: "'not' requires 1 argument".to_owned(),
                        });
                    }
                    Ok(Expr::Not(Box::new(parse_json_node(&args[0], depth + 1)?)))
                }
                "=" | "==" | "<>" | "!=" | "<" | "<=" | ">" | ">=" | "+" | "-" | "*" | "/"
                | "%" => {
                    if args.len() != 2 {
                        return Err(GsError::Filter {
                            message: format!("binary operator '{op}' requires 2 arguments"),
                        });
                    }
                    let bin = match op_lc.as_str() {
                        "=" | "==" => BinaryOp::Eq,
                        "<>" | "!=" => BinaryOp::Neq,
                        "<" => BinaryOp::Lt,
                        "<=" => BinaryOp::Lte,
                        ">" => BinaryOp::Gt,
                        ">=" => BinaryOp::Gte,
                        "+" => BinaryOp::Add,
                        "-" => BinaryOp::Sub,
                        "*" => BinaryOp::Mul,
                        "/" => BinaryOp::Div,
                        _ => BinaryOp::Mod,
                    };
                    Ok(Expr::Binary {
                        op: bin,
                        left: Box::new(parse_json_node(&args[0], depth + 1)?),
                        right: Box::new(parse_json_node(&args[1], depth + 1)?),
                    })
                }
                "like" => {
                    if args.len() != 2 {
                        return Err(GsError::Filter {
                            message: "'like' requires 2 arguments".to_owned(),
                        });
                    }
                    let expr = parse_json_node(&args[0], depth + 1)?;
                    let pattern = args[1].as_str().ok_or_else(|| GsError::Filter {
                        message: "'like' pattern must be string".to_owned(),
                    })?;
                    Ok(Expr::Like {
                        expr: Box::new(expr),
                        pattern: pattern.to_owned(),
                        case_insensitive: false,
                        escape: Some('\\'),
                    })
                }
                "between" => {
                    if args.len() != 3 {
                        return Err(GsError::Filter {
                            message: "'between' requires 3 arguments".to_owned(),
                        });
                    }
                    Ok(Expr::Between {
                        expr: Box::new(parse_json_node(&args[0], depth + 1)?),
                        low: Box::new(parse_json_node(&args[1], depth + 1)?),
                        high: Box::new(parse_json_node(&args[2], depth + 1)?),
                        negated: false,
                    })
                }
                "in" => {
                    if args.len() != 2 {
                        return Err(GsError::Filter {
                            message: "'in' requires 2 arguments".to_owned(),
                        });
                    }
                    let expr = parse_json_node(&args[0], depth + 1)?;
                    let list = args[1].as_array().ok_or_else(|| GsError::Filter {
                        message: "'in' second argument must be an array".to_owned(),
                    })?;
                    let items = list
                        .iter()
                        .map(|v| parse_json_node(v, depth + 1))
                        .collect::<GsResult<Vec<_>>>()?;
                    Ok(Expr::InList {
                        expr: Box::new(expr),
                        items,
                        negated: false,
                    })
                }
                "isnull" => {
                    if args.len() != 1 {
                        return Err(GsError::Filter {
                            message: "'isNull' requires 1 argument".to_owned(),
                        });
                    }
                    Ok(Expr::IsNull {
                        expr: Box::new(parse_json_node(&args[0], depth + 1)?),
                        negated: false,
                    })
                }
                "s_intersects" | "s_contains" | "s_within" | "s_disjoint" | "bbox" => {
                    if args.len() != 2 {
                        return Err(GsError::Filter {
                            message: format!("spatial operator '{op}' requires 2 arguments"),
                        });
                    }
                    let sop = match op_lc.as_str() {
                        "s_intersects" => SpatialOp::Intersects,
                        "s_contains" => SpatialOp::Contains,
                        "s_within" => SpatialOp::Within,
                        "s_disjoint" => SpatialOp::Disjoint,
                        _ => SpatialOp::BBox,
                    };
                    Ok(Expr::Spatial {
                        op: sop,
                        left: Box::new(parse_json_node(&args[0], depth + 1)?),
                        right: Box::new(parse_json_node(&args[1], depth + 1)?),
                        distance: None,
                        units: None,
                    })
                }
                "t_before" | "t_after" | "t_during" | "t_equals" => {
                    if args.len() != 2 {
                        return Err(GsError::Filter {
                            message: format!("temporal operator '{op}' requires 2 arguments"),
                        });
                    }
                    let top = match op_lc.as_str() {
                        "t_before" => TemporalOp::TBefore,
                        "t_after" => TemporalOp::TAfter,
                        "t_during" => TemporalOp::TDuring,
                        _ => TemporalOp::TEquals,
                    };
                    Ok(Expr::Temporal {
                        op: top,
                        left: Box::new(parse_json_node(&args[0], depth + 1)?),
                        right: Box::new(parse_json_node(&args[1], depth + 1)?),
                    })
                }
                other => {
                    let parsed_args = args
                        .iter()
                        .map(|a| parse_json_node(a, depth + 1))
                        .collect::<GsResult<Vec<_>>>()?;
                    Ok(Expr::Function {
                        name: other.to_owned(),
                        args: parsed_args,
                    })
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Clean-room CQL2-Text recursive-descent parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Int(i64),
    Float(f64),
    LParen,
    RParen,
    Comma,
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    Plus,
    Minus,
    Star,
    Slash,
}

fn tokenize_cql2(input: &str) -> GsResult<Vec<Tok>> {
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            ',' => {
                out.push(Tok::Comma);
                i += 1;
            }
            '+' => {
                out.push(Tok::Plus);
                i += 1;
            }
            '-' => {
                // Distinguish unary negative number vs minus
                let prev_is_val = matches!(
                    out.last(),
                    Some(Tok::Ident(_) | Tok::Int(_) | Tok::Float(_) | Tok::RParen)
                );
                if !prev_is_val && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                    let start = i;
                    i += 1;
                    let mut is_float = false;
                    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                        if bytes[i] == b'.' {
                            is_float = true;
                        }
                        i += 1;
                    }
                    let slice = &input[start..i];
                    if is_float {
                        let f: f64 = slice.parse().map_err(|_| GsError::Filter {
                            message: format!("invalid number '{slice}'"),
                        })?;
                        out.push(Tok::Float(f));
                    } else {
                        let n: i64 = slice.parse().map_err(|_| GsError::Filter {
                            message: format!("invalid integer '{slice}'"),
                        })?;
                        out.push(Tok::Int(n));
                    }
                } else {
                    out.push(Tok::Minus);
                    i += 1;
                }
            }
            '*' => {
                out.push(Tok::Star);
                i += 1;
            }
            '/' => {
                out.push(Tok::Slash);
                i += 1;
            }
            '=' => {
                out.push(Tok::Eq);
                i += 1;
            }
            '!' if i + 1 < bytes.len() && bytes[i + 1] == b'=' => {
                out.push(Tok::Neq);
                i += 2;
            }
            '<' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    out.push(Tok::Lte);
                    i += 2;
                } else if i + 1 < bytes.len() && bytes[i + 1] == b'>' {
                    out.push(Tok::Neq);
                    i += 2;
                } else {
                    out.push(Tok::Lt);
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    out.push(Tok::Gte);
                    i += 2;
                } else {
                    out.push(Tok::Gt);
                    i += 1;
                }
            }
            '\'' => {
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                            s.push('\'');
                            i += 2;
                        } else {
                            i += 1;
                            closed = true;
                            break;
                        }
                    } else {
                        let rest = &input[i..];
                        let c = rest.chars().next().expect("non-empty");
                        s.push(c);
                        i += c.len_utf8();
                    }
                }
                if !closed {
                    return Err(GsError::Filter {
                        message: "unterminated string literal in CQL2-Text".to_owned(),
                    });
                }
                out.push(Tok::Str(s));
            }
            '"' => {
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        i += 1;
                        closed = true;
                        break;
                    }
                    let rest = &input[i..];
                    let c = rest.chars().next().expect("non-empty");
                    s.push(c);
                    i += c.len_utf8();
                }
                if !closed {
                    return Err(GsError::Filter {
                        message: "unterminated quoted identifier in CQL2-Text".to_owned(),
                    });
                }
                out.push(Tok::Ident(s));
            }
            c if c.is_ascii_digit() => {
                let start = i;
                let mut is_float = false;
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    if bytes[i] == b'.' {
                        is_float = true;
                    }
                    i += 1;
                }
                let slice = &input[start..i];
                if is_float {
                    let f: f64 = slice.parse().map_err(|_| GsError::Filter {
                        message: format!("invalid number '{slice}'"),
                    })?;
                    out.push(Tok::Float(f));
                } else {
                    let n: i64 = slice.parse().map_err(|_| GsError::Filter {
                        message: format!("invalid integer '{slice}'"),
                    })?;
                    out.push(Tok::Int(n));
                }
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric()
                        || bytes[i] == b'_'
                        || bytes[i] == b'.'
                        || bytes[i] == b':')
                {
                    i += 1;
                }
                out.push(Tok::Ident(input[start..i].to_owned()));
            }
            _ => {
                return Err(GsError::Filter {
                    message: format!("unexpected character '{ch}' in CQL2-Text"),
                });
            }
        }
    }
    Ok(out)
}

/// Parse a CQL2-Text expression string into [`Expr`].
pub fn parse_cql2_text(input: &str) -> GsResult<Expr> {
    let tokens = tokenize_cql2(input)?;
    if tokens.is_empty() {
        return Err(GsError::Filter {
            message: "empty CQL2-Text filter".to_owned(),
        });
    }
    let mut parser = CqlParser { tokens, pos: 0 };
    let expr = parser.parse_or(0)?;
    if parser.pos < parser.tokens.len() {
        return Err(GsError::Filter {
            message: format!(
                "unexpected trailing token {:?} in CQL2-Text",
                parser.tokens[parser.pos]
            ),
        });
    }
    Ok(expr)
}

struct CqlParser {
    tokens: Vec<Tok>,
    pos: usize,
}

impl CqlParser {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn peek_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(s)) if s.eq_ignore_ascii_case(kw))
    }

    fn next_tok(&mut self) -> Option<Tok> {
        if self.pos < self.tokens.len() {
            let t = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(t)
        } else {
            None
        }
    }

    fn expect(&mut self, expected: &Tok) -> GsResult<()> {
        match self.next_tok() {
            Some(ref t) if t == expected => Ok(()),
            other => Err(GsError::Filter {
                message: format!("expected {expected:?}, found {other:?}"),
            }),
        }
    }

    fn parse_or(&mut self, depth: usize) -> GsResult<Expr> {
        if depth > MAX_CQL2_DEPTH {
            return Err(GsError::Filter {
                message: "CQL2-Text exceeds maximum nesting depth".to_owned(),
            });
        }
        let mut left = self.parse_and(depth + 1)?;
        while self.peek_kw("OR") {
            self.pos += 1;
            let right = self.parse_and(depth + 1)?;
            left = Expr::Binary {
                op: BinaryOp::Or,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self, depth: usize) -> GsResult<Expr> {
        let mut left = self.parse_not(depth + 1)?;
        while self.peek_kw("AND") {
            self.pos += 1;
            let right = self.parse_not(depth + 1)?;
            left = Expr::Binary {
                op: BinaryOp::And,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_not(&mut self, depth: usize) -> GsResult<Expr> {
        if self.peek_kw("NOT") {
            self.pos += 1;
            let inner = self.parse_not(depth + 1)?;
            return Ok(Expr::Not(Box::new(inner)));
        }
        self.parse_predicate(depth + 1)
    }

    fn parse_predicate(&mut self, depth: usize) -> GsResult<Expr> {
        let left = self.parse_additive(depth + 1)?;

        if self.peek_kw("IS") {
            self.pos += 1;
            let negated = if self.peek_kw("NOT") {
                self.pos += 1;
                true
            } else {
                false
            };
            if !self.peek_kw("NULL") {
                return Err(GsError::Filter {
                    message: "expected NULL after IS".to_owned(),
                });
            }
            self.pos += 1;
            return Ok(Expr::IsNull {
                expr: Box::new(left),
                negated,
            });
        }

        let negated = if self.peek_kw("NOT") {
            self.pos += 1;
            true
        } else {
            false
        };

        if self.peek_kw("LIKE") || self.peek_kw("ILIKE") {
            let case_insensitive = self.peek_kw("ILIKE");
            self.pos += 1;
            let pattern = match self.next_tok() {
                Some(Tok::Str(s)) => s,
                other => {
                    return Err(GsError::Filter {
                        message: format!("expected string pattern after LIKE, found {other:?}"),
                    });
                }
            };
            let expr = Expr::Like {
                expr: Box::new(left),
                pattern,
                case_insensitive,
                escape: Some('\\'),
            };
            return Ok(if negated {
                Expr::Not(Box::new(expr))
            } else {
                expr
            });
        }

        if self.peek_kw("BETWEEN") {
            self.pos += 1;
            let low = self.parse_additive(depth + 1)?;
            if !self.peek_kw("AND") {
                return Err(GsError::Filter {
                    message: "expected AND in BETWEEN predicate".to_owned(),
                });
            }
            self.pos += 1;
            let high = self.parse_additive(depth + 1)?;
            return Ok(Expr::Between {
                expr: Box::new(left),
                low: Box::new(low),
                high: Box::new(high),
                negated,
            });
        }

        if self.peek_kw("IN") {
            self.pos += 1;
            self.expect(&Tok::LParen)?;
            let mut items = Vec::new();
            if self.peek() != Some(&Tok::RParen) {
                loop {
                    items.push(self.parse_additive(depth + 1)?);
                    if self.peek() == Some(&Tok::Comma) {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
            }
            self.expect(&Tok::RParen)?;
            return Ok(Expr::InList {
                expr: Box::new(left),
                items,
                negated,
            });
        }

        if negated {
            return Err(GsError::Filter {
                message: "unexpected NOT in predicate".to_owned(),
            });
        }

        let op = match self.peek() {
            Some(Tok::Eq) => Some(BinaryOp::Eq),
            Some(Tok::Neq) => Some(BinaryOp::Neq),
            Some(Tok::Lt) => Some(BinaryOp::Lt),
            Some(Tok::Lte) => Some(BinaryOp::Lte),
            Some(Tok::Gt) => Some(BinaryOp::Gt),
            Some(Tok::Gte) => Some(BinaryOp::Gte),
            _ => None,
        };
        if let Some(op) = op {
            self.pos += 1;
            let right = self.parse_additive(depth + 1)?;
            return Ok(Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            });
        }

        Ok(left)
    }

    fn parse_additive(&mut self, depth: usize) -> GsResult<Expr> {
        let mut left = self.parse_multiplicative(depth + 1)?;
        while matches!(self.peek(), Some(Tok::Plus | Tok::Minus)) {
            let op = match self.next_tok() {
                Some(Tok::Plus) => BinaryOp::Add,
                _ => BinaryOp::Sub,
            };
            let right = self.parse_multiplicative(depth + 1)?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self, depth: usize) -> GsResult<Expr> {
        let mut left = self.parse_primary(depth + 1)?;
        while matches!(self.peek(), Some(Tok::Star | Tok::Slash)) {
            let op = match self.next_tok() {
                Some(Tok::Star) => BinaryOp::Mul,
                _ => BinaryOp::Div,
            };
            let right = self.parse_primary(depth + 1)?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_primary(&mut self, depth: usize) -> GsResult<Expr> {
        match self.next_tok() {
            Some(Tok::LParen) => {
                let inner = self.parse_or(depth + 1)?;
                self.expect(&Tok::RParen)?;
                Ok(inner)
            }
            Some(Tok::Int(i)) => Ok(Expr::Literal(Literal::Int(i))),
            Some(Tok::Float(f)) => Ok(Expr::Literal(Literal::Float(f))),
            Some(Tok::Str(s)) => Ok(Expr::Literal(Literal::String(s))),
            Some(Tok::Ident(ident)) => {
                if ident.eq_ignore_ascii_case("TRUE") {
                    return Ok(Expr::Literal(Literal::Bool(true)));
                }
                if ident.eq_ignore_ascii_case("FALSE") {
                    return Ok(Expr::Literal(Literal::Bool(false)));
                }
                if ident.eq_ignore_ascii_case("NULL") {
                    return Ok(Expr::Literal(Literal::Null));
                }
                // Check for WKT geometry literals: POINT(...), POLYGON(...), LINESTRING(...), etc.
                let upper = ident.to_ascii_uppercase();
                if matches!(
                    upper.as_str(),
                    "POINT"
                        | "LINESTRING"
                        | "POLYGON"
                        | "MULTIPOINT"
                        | "MULTILINESTRING"
                        | "MULTIPOLYGON"
                        | "GEOMETRYCOLLECTION"
                ) && self.peek() == Some(&Tok::LParen)
                {
                    let wkt_str = self.consume_wkt(&upper)?;
                    let geom = from_wkt(&wkt_str)?;
                    return Ok(Expr::Literal(Literal::Geometry(geom)));
                }

                // Function or spatial/temporal predicate call
                if self.peek() == Some(&Tok::LParen) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if self.peek() != Some(&Tok::RParen) {
                        loop {
                            args.push(self.parse_or(depth + 1)?);
                            if self.peek() == Some(&Tok::Comma) {
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect(&Tok::RParen)?;
                    return build_call_expr(&upper, args);
                }

                Ok(Expr::Property(ident))
            }
            other => Err(GsError::Filter {
                message: format!("unexpected token {other:?} in CQL2-Text"),
            }),
        }
    }

    fn consume_wkt(&mut self, prefix: &str) -> GsResult<String> {
        let mut s = String::from(prefix);
        let mut parens = 0usize;
        while let Some(tok) = self.next_tok() {
            match tok {
                Tok::LParen => {
                    parens += 1;
                    s.push('(');
                }
                Tok::RParen => {
                    parens = parens.saturating_sub(1);
                    s.push(')');
                    if parens == 0 {
                        return Ok(s);
                    }
                }
                Tok::Comma => s.push_str(", "),
                Tok::Int(n) => {
                    if !s.ends_with('(') && !s.ends_with(' ') {
                        s.push(' ');
                    }
                    s.push_str(&n.to_string());
                }
                Tok::Float(f) => {
                    if !s.ends_with('(') && !s.ends_with(' ') {
                        s.push(' ');
                    }
                    s.push_str(&f.to_string());
                }
                Tok::Ident(w) => {
                    if !s.ends_with('(') && !s.ends_with(' ') {
                        s.push(' ');
                    }
                    s.push_str(&w);
                }
                other => {
                    return Err(GsError::Filter {
                        message: format!("unexpected token {other:?} inside WKT geometry"),
                    });
                }
            }
        }
        Err(GsError::Filter {
            message: "unterminated WKT geometry in CQL2-Text".to_owned(),
        })
    }
}

fn build_call_expr(upper: &str, args: Vec<Expr>) -> GsResult<Expr> {
    match upper {
        "TIMESTAMP" => {
            if let [Expr::Literal(Literal::String(s))] = args.as_slice() {
                return Ok(Expr::Literal(Literal::Timestamp(parse_iso8601_instant(s)?)));
            }
            Err(GsError::Filter {
                message: "TIMESTAMP() requires a single ISO 8601 string literal".to_owned(),
            })
        }
        "BBOX" if args.len() == 5 => {
            // BBOX(geom, minx, miny, maxx, maxy)
            let nums: Vec<f64> = args[1..]
                .iter()
                .filter_map(|e| match e {
                    Expr::Literal(Literal::Float(f)) => Some(*f),
                    Expr::Literal(Literal::Int(i)) => Some(*i as f64),
                    _ => None,
                })
                .collect();
            if nums.len() != 4 {
                return Err(GsError::Filter {
                    message: "BBOX() coordinates must be numeric literals".to_owned(),
                });
            }
            let bbox =
                BBox2D::new(nums[0], nums[1], nums[2], nums[3]).ok_or_else(|| GsError::Filter {
                    message: "invalid BBOX() bounds".to_owned(),
                })?;
            Ok(Expr::Spatial {
                op: SpatialOp::BBox,
                left: Box::new(args[0].clone()),
                right: Box::new(Expr::Literal(Literal::BBox(bbox))),
                distance: None,
                units: None,
            })
        }
        "S_INTERSECTS" | "INTERSECTS" | "S_CONTAINS" | "CONTAINS" | "S_WITHIN" | "WITHIN"
        | "S_DISJOINT" | "DISJOINT" => {
            if args.len() != 2 {
                return Err(GsError::Filter {
                    message: format!("{upper}() requires 2 arguments"),
                });
            }
            let op = match upper {
                "S_INTERSECTS" | "INTERSECTS" => SpatialOp::Intersects,
                "S_CONTAINS" | "CONTAINS" => SpatialOp::Contains,
                "S_WITHIN" | "WITHIN" => SpatialOp::Within,
                _ => SpatialOp::Disjoint,
            };
            Ok(Expr::Spatial {
                op,
                left: Box::new(args[0].clone()),
                right: Box::new(args[1].clone()),
                distance: None,
                units: None,
            })
        }
        "T_BEFORE" | "T_AFTER" | "T_DURING" | "T_EQUALS" => {
            if args.len() != 2 {
                return Err(GsError::Filter {
                    message: format!("{upper}() requires 2 arguments"),
                });
            }
            let op = match upper {
                "T_BEFORE" => TemporalOp::TBefore,
                "T_AFTER" => TemporalOp::TAfter,
                "T_DURING" => TemporalOp::TDuring,
                _ => TemporalOp::TEquals,
            };
            Ok(Expr::Temporal {
                op,
                left: Box::new(args[0].clone()),
                right: Box::new(args[1].clone()),
            })
        }
        _ => Ok(Expr::Function {
            name: upper.to_ascii_lowercase(),
            args,
        }),
    }
}

// ---------------------------------------------------------------------------
// Clean-room in-memory CQL2 AST evaluator
// ---------------------------------------------------------------------------

fn eval_expr(
    expr: &Expr,
    props: &BTreeMap<String, Literal>,
    geom: Option<&Geometry<f64>>,
    depth: usize,
) -> GsResult<Literal> {
    if depth > MAX_CQL2_DEPTH {
        return Err(GsError::Filter {
            message: "filter evaluation exceeded maximum depth".to_owned(),
        });
    }
    match expr {
        Expr::Literal(l) => Ok(l.clone()),
        Expr::Property(name) => {
            if let Some(val) = props.get(name) {
                return Ok(val.clone());
            }
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "geom" | "geometry" | "the_geom" | "wkb_geometry"
            ) {
                return Ok(geom.cloned().map_or(Literal::Null, Literal::Geometry));
            }
            Ok(Literal::Null)
        }
        Expr::Not(inner) => match eval_expr(inner, props, geom, depth + 1)? {
            Literal::Bool(b) => Ok(Literal::Bool(!b)),
            Literal::Null => Ok(Literal::Null),
            _ => Err(GsError::Filter {
                message: "NOT requires boolean operand".to_owned(),
            }),
        },
        Expr::Neg(inner) => match eval_expr(inner, props, geom, depth + 1)? {
            Literal::Int(i) => Ok(Literal::Int(i.saturating_neg())),
            Literal::Float(f) => Ok(Literal::Float(-f)),
            Literal::Null => Ok(Literal::Null),
            _ => Err(GsError::Filter {
                message: "unary negation requires numeric operand".to_owned(),
            }),
        },
        Expr::ResourceId(ids) => {
            let matched = match props.get("id") {
                Some(Literal::String(fid)) => ids.iter().any(|candidate| candidate == fid),
                Some(Literal::Int(fid)) => {
                    let fid_str = fid.to_string();
                    ids.iter().any(|candidate| candidate == &fid_str)
                }
                _ => false,
            };
            Ok(Literal::Bool(matched))
        }
        Expr::IsNull { expr, negated } => {
            let is_null = matches!(eval_expr(expr, props, geom, depth + 1)?, Literal::Null);
            Ok(Literal::Bool(if *negated { !is_null } else { is_null }))
        }
        Expr::Like {
            expr,
            pattern,
            case_insensitive,
            ..
        } => {
            let val = eval_expr(expr, props, geom, depth + 1)?;
            let Literal::String(s) = val else {
                return Ok(Literal::Bool(false));
            };
            let matched = if *case_insensitive {
                sql_like_match(&s.to_ascii_lowercase(), &pattern.to_ascii_lowercase())
            } else {
                sql_like_match(&s, pattern)
            };
            Ok(Literal::Bool(matched))
        }
        Expr::Between {
            expr,
            low,
            high,
            negated,
        } => {
            let v = eval_expr(expr, props, geom, depth + 1)?;
            let l = eval_expr(low, props, geom, depth + 1)?;
            let h = eval_expr(high, props, geom, depth + 1)?;
            let inside = compare_literals(&v, &l).is_some_and(|o| o.is_ge())
                && compare_literals(&v, &h).is_some_and(|o| o.is_le());
            Ok(Literal::Bool(if *negated { !inside } else { inside }))
        }
        Expr::InList {
            expr,
            items,
            negated,
        } => {
            let v = eval_expr(expr, props, geom, depth + 1)?;
            let mut found = false;
            for item in items {
                let candidate = eval_expr(item, props, geom, depth + 1)?;
                if literals_equal(&v, &candidate) {
                    found = true;
                    break;
                }
            }
            Ok(Literal::Bool(if *negated { !found } else { found }))
        }
        Expr::Binary { op, left, right } => match op {
            BinaryOp::And => {
                let l = eval_expr(left, props, geom, depth + 1)?;
                if matches!(l, Literal::Bool(false)) {
                    return Ok(Literal::Bool(false));
                }
                let r = eval_expr(right, props, geom, depth + 1)?;
                Ok(Literal::Bool(
                    matches!(l, Literal::Bool(true)) && matches!(r, Literal::Bool(true)),
                ))
            }
            BinaryOp::Or => {
                let l = eval_expr(left, props, geom, depth + 1)?;
                if matches!(l, Literal::Bool(true)) {
                    return Ok(Literal::Bool(true));
                }
                let r = eval_expr(right, props, geom, depth + 1)?;
                Ok(Literal::Bool(matches!(r, Literal::Bool(true))))
            }
            BinaryOp::Eq => {
                let l = eval_expr(left, props, geom, depth + 1)?;
                let r = eval_expr(right, props, geom, depth + 1)?;
                Ok(Literal::Bool(literals_equal(&l, &r)))
            }
            BinaryOp::Neq => {
                let l = eval_expr(left, props, geom, depth + 1)?;
                let r = eval_expr(right, props, geom, depth + 1)?;
                Ok(Literal::Bool(!literals_equal(&l, &r)))
            }
            BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => {
                let l = eval_expr(left, props, geom, depth + 1)?;
                let r = eval_expr(right, props, geom, depth + 1)?;
                let Some(ord) = compare_literals(&l, &r) else {
                    return Ok(Literal::Bool(false));
                };
                let matched = match op {
                    BinaryOp::Lt => ord.is_lt(),
                    BinaryOp::Lte => ord.is_le(),
                    BinaryOp::Gt => ord.is_gt(),
                    BinaryOp::Gte => ord.is_ge(),
                    _ => false,
                };
                Ok(Literal::Bool(matched))
            }
            BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::IntDiv
            | BinaryOp::Mod
            | BinaryOp::Pow => {
                let l = literal_to_f64(&eval_expr(left, props, geom, depth + 1)?);
                let r = literal_to_f64(&eval_expr(right, props, geom, depth + 1)?);
                match (l, r) {
                    (Some(a), Some(b)) => {
                        let res = match op {
                            BinaryOp::Add => a + b,
                            BinaryOp::Sub => a - b,
                            BinaryOp::Mul => a * b,
                            BinaryOp::Div => {
                                if b == 0.0 {
                                    return Ok(Literal::Null);
                                }
                                a / b
                            }
                            BinaryOp::IntDiv => {
                                if b == 0.0 {
                                    return Ok(Literal::Null);
                                }
                                (a / b).trunc()
                            }
                            BinaryOp::Mod => {
                                if b == 0.0 {
                                    return Ok(Literal::Null);
                                }
                                a % b
                            }
                            BinaryOp::Pow => a.powf(b),
                            _ => unreachable!(),
                        };
                        Ok(Literal::Float(res))
                    }
                    _ => Ok(Literal::Null),
                }
            }
        },
        Expr::Spatial {
            op, left, right, ..
        } => {
            let l_geom = match eval_expr(left, props, geom, depth + 1)? {
                Literal::Geometry(g) => g,
                Literal::BBox(b) => bbox_to_geom(b),
                _ => match geom {
                    Some(g) => g.clone(),
                    None => return Ok(Literal::Bool(false)),
                },
            };
            let r_geom = match eval_expr(right, props, geom, depth + 1)? {
                Literal::Geometry(g) => g,
                Literal::BBox(b) => bbox_to_geom(b),
                _ => return Ok(Literal::Bool(false)),
            };
            let matched = match op {
                SpatialOp::BBox | SpatialOp::Intersects => l_geom.intersects(&r_geom),
                SpatialOp::Contains => l_geom.contains(&r_geom),
                SpatialOp::Within => l_geom.is_within(&r_geom),
                SpatialOp::Disjoint => !l_geom.intersects(&r_geom),
                _ => l_geom.intersects(&r_geom),
            };
            Ok(Literal::Bool(matched))
        }
        Expr::Temporal { op, left, right } => {
            let l = literal_to_timestamp(&eval_expr(left, props, geom, depth + 1)?);
            let r = literal_to_timestamp(&eval_expr(right, props, geom, depth + 1)?);
            let matched = match (l, r) {
                (Some(a), Some(b)) => match op {
                    TemporalOp::TBefore => a < b,
                    TemporalOp::TAfter => a > b,
                    TemporalOp::TEquals | TemporalOp::TDuring | TemporalOp::TIntersects => a == b,
                    _ => a == b,
                },
                _ => false,
            };
            Ok(Literal::Bool(matched))
        }
        Expr::Array { .. } => Ok(Literal::Bool(false)),
        Expr::Function { name, args } => {
            if name.eq_ignore_ascii_case("lower") {
                if let Some(a) = args.first() {
                    if let Literal::String(s) = eval_expr(a, props, geom, depth + 1)? {
                        return Ok(Literal::String(s.to_ascii_lowercase()));
                    }
                }
            } else if name.eq_ignore_ascii_case("upper") {
                if let Some(a) = args.first() {
                    if let Literal::String(s) = eval_expr(a, props, geom, depth + 1)? {
                        return Ok(Literal::String(s.to_ascii_uppercase()));
                    }
                }
            }
            Ok(Literal::Null)
        }
    }
}

fn bbox_to_geom(b: BBox2D) -> Geometry<f64> {
    Geometry::Rect(geo_types::Rect::new(
        geo_types::coord! { x: b.min_x, y: b.min_y },
        geo_types::coord! { x: b.max_x, y: b.max_y },
    ))
}

fn literal_to_f64(lit: &Literal) -> Option<f64> {
    match lit {
        Literal::Int(i) => Some(*i as f64),
        Literal::Float(f) => Some(*f),
        _ => None,
    }
}

fn literal_to_timestamp(lit: &Literal) -> Option<chrono::DateTime<chrono::Utc>> {
    match lit {
        Literal::Timestamp(dt) => Some(*dt),
        Literal::Date(d) => d.and_hms_opt(0, 0, 0).map(|ndt| ndt.and_utc()),
        Literal::Interval { start, .. } => *start,
        Literal::String(s) => parse_iso8601_instant(s).ok(),
        _ => None,
    }
}

fn literals_equal(a: &Literal, b: &Literal) -> bool {
    match (a, b) {
        (Literal::Null, Literal::Null) => true,
        (Literal::Bool(x), Literal::Bool(y)) => x == y,
        (Literal::Int(x), Literal::Int(y)) => x == y,
        (Literal::Float(x), Literal::Float(y)) => (x - y).abs() <= f64::EPSILON,
        (Literal::Int(x), Literal::Float(y)) | (Literal::Float(y), Literal::Int(x)) => {
            (*x as f64 - y).abs() <= f64::EPSILON
        }
        (Literal::String(x), Literal::String(y)) => x == y,
        (Literal::Date(x), Literal::Date(y)) => x == y,
        (Literal::Timestamp(x), Literal::Timestamp(y)) => x == y,
        _ => false,
    }
}

fn compare_literals(a: &Literal, b: &Literal) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Literal::Int(x), Literal::Int(y)) => Some(x.cmp(y)),
        (Literal::Float(x), Literal::Float(y)) => x.partial_cmp(y),
        (Literal::Int(x), Literal::Float(y)) => (*x as f64).partial_cmp(y),
        (Literal::Float(x), Literal::Int(y)) => x.partial_cmp(&(*y as f64)),
        (Literal::String(x), Literal::String(y)) => Some(x.cmp(y)),
        (Literal::Date(x), Literal::Date(y)) => Some(x.cmp(y)),
        (Literal::Timestamp(x), Literal::Timestamp(y)) => Some(x.cmp(y)),
        _ => None,
    }
}

fn sql_like_match(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '_' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '%' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '%' {
        pi += 1;
    }
    pi == p.len()
}
