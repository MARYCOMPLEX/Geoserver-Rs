//! Unified in-memory CQL2 expression evaluation, parameterized SQL compilation
//! (`PostGis` and `SqliteGeoPackage`), and shared vector query pipeline execution.

use crate::common::{compare_property_values, quote_sql_ident, validate_sql_ident};
use chrono::{DateTime, Utc};
use futures::stream;
use geo::{Contains, Distance, Euclidean, Intersects, Relate, Simplify, Within};
use geo_types::{Coord, Geometry, LineString, Polygon};
use gs_cql2::{ArrayOp, BinaryOp, CompiledSql, Expr, Literal, SpatialOp, SqlDialect, TemporalOp};
use gs_geo::geometry_bbox;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    DimensionSlice, DimensionValue, Feature, FeatureBatch, FeatureSchema, FeatureStream,
    PropertyValue, SortDirection, SortSpec, VectorQuery,
};
use std::cmp::Ordering;
use std::sync::Arc;

/// Evaluate a boolean filter [`Expr`] against a single [`Feature`].
pub fn eval_filter(expr: &Expr, feature: &Feature) -> GsResult<bool> {
    match eval_expr(expr, feature)? {
        Literal::Bool(b) => Ok(b),
        Literal::Null => Ok(false),
        other => Err(GsError::Filter {
            message: format!("filter expression evaluated to non-boolean value: {other:?}"),
        }),
    }
}

/// Evaluate any [`Expr`] into a [`Literal`] value for a single [`Feature`].
pub fn eval_expr(expr: &Expr, feature: &Feature) -> GsResult<Literal> {
    match expr {
        Expr::Literal(lit) => Ok(lit.clone()),
        Expr::Property(name) => {
            if name.eq_ignore_ascii_case("geometry")
                || name.eq_ignore_ascii_case("geom")
                || name.eq_ignore_ascii_case("the_geom")
            {
                if let Some(val) = feature.properties.get(name) {
                    return Ok(val.to_cql_literal());
                }
                return Ok(feature
                    .geometry
                    .clone()
                    .map_or(Literal::Null, Literal::Geometry));
            }
            if name == "id" || name == "fid" {
                if let Some(val) = feature.properties.get(name) {
                    return Ok(val.to_cql_literal());
                }
                return Ok(Literal::String(feature.id.clone()));
            }
            Ok(feature
                .properties
                .get(name)
                .map_or(Literal::Null, PropertyValue::to_cql_literal))
        }
        Expr::Not(inner) => match eval_expr(inner, feature)? {
            Literal::Bool(b) => Ok(Literal::Bool(!b)),
            Literal::Null => Ok(Literal::Null),
            other => Err(GsError::Filter {
                message: format!("NOT expects boolean, got {other:?}"),
            }),
        },
        Expr::Neg(inner) => match eval_expr(inner, feature)? {
            Literal::Int(i) => Ok(Literal::Int(i.wrapping_neg())),
            Literal::Float(f) => Ok(Literal::Float(-f)),
            Literal::Null => Ok(Literal::Null),
            other => Err(GsError::Filter {
                message: format!("unary '-' expects numeric value, got {other:?}"),
            }),
        },
        Expr::IsNull { expr, negated } => {
            let is_null = matches!(eval_expr(expr, feature)?, Literal::Null);
            Ok(Literal::Bool(if *negated { !is_null } else { is_null }))
        }
        Expr::Binary { op, left, right } => eval_binary(*op, left, right, feature),
        Expr::Like {
            expr,
            pattern,
            case_insensitive,
            escape,
        } => {
            let val = eval_expr(expr, feature)?;
            match val {
                Literal::String(s) => Ok(Literal::Bool(like_match(
                    &s,
                    pattern,
                    *case_insensitive,
                    *escape,
                ))),
                Literal::Null => Ok(Literal::Bool(false)),
                _ => Ok(Literal::Bool(false)),
            }
        }
        Expr::Between {
            expr,
            low,
            high,
            negated,
        } => {
            let v = eval_expr(expr, feature)?;
            let lo = eval_expr(low, feature)?;
            let hi = eval_expr(high, feature)?;
            if matches!(v, Literal::Null)
                || matches!(lo, Literal::Null)
                || matches!(hi, Literal::Null)
            {
                return Ok(Literal::Bool(false));
            }
            let ge_lo = compare_literals(&v, &lo).is_some_and(|o| o != Ordering::Less);
            let le_hi = compare_literals(&v, &hi).is_some_and(|o| o != Ordering::Greater);
            let inside = ge_lo && le_hi;
            Ok(Literal::Bool(if *negated { !inside } else { inside }))
        }
        Expr::InList {
            expr,
            items,
            negated,
        } => {
            let v = eval_expr(expr, feature)?;
            if matches!(v, Literal::Null) {
                return Ok(Literal::Bool(false));
            }
            let mut matched = false;
            for item in items {
                let candidate = eval_expr(item, feature)?;
                if compare_literals(&v, &candidate) == Some(Ordering::Equal) {
                    matched = true;
                    break;
                }
            }
            Ok(Literal::Bool(if *negated { !matched } else { matched }))
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            ..
        } => eval_spatial(*op, left, right, *distance, feature),
        Expr::Temporal { op, left, right } => eval_temporal(*op, left, right, feature),
        Expr::Array { op, left, right } => eval_array(*op, left, right, feature),
        Expr::Function { name, args } => eval_function(name, args, feature),
        Expr::ResourceId(ids) => Ok(Literal::Bool(ids.iter().any(|id| id == &feature.id))),
    }
}

fn eval_binary(op: BinaryOp, left: &Expr, right: &Expr, feature: &Feature) -> GsResult<Literal> {
    match op {
        BinaryOp::And => {
            let l = eval_expr(left, feature)?;
            if matches!(l, Literal::Bool(false)) {
                return Ok(Literal::Bool(false));
            }
            let r = eval_expr(right, feature)?;
            match (l, r) {
                (Literal::Bool(true), Literal::Bool(true)) => Ok(Literal::Bool(true)),
                (_, Literal::Bool(false)) => Ok(Literal::Bool(false)),
                _ => Ok(Literal::Null),
            }
        }
        BinaryOp::Or => {
            let l = eval_expr(left, feature)?;
            if matches!(l, Literal::Bool(true)) {
                return Ok(Literal::Bool(true));
            }
            let r = eval_expr(right, feature)?;
            match (l, r) {
                (_, Literal::Bool(true)) => Ok(Literal::Bool(true)),
                (Literal::Bool(false), Literal::Bool(false)) => Ok(Literal::Bool(false)),
                _ => Ok(Literal::Null),
            }
        }
        BinaryOp::Eq
        | BinaryOp::Neq
        | BinaryOp::Lt
        | BinaryOp::Lte
        | BinaryOp::Gt
        | BinaryOp::Gte => {
            let l = eval_expr(left, feature)?;
            let r = eval_expr(right, feature)?;
            if matches!(l, Literal::Null) || matches!(r, Literal::Null) {
                return Ok(Literal::Bool(false));
            }
            let ord = compare_literals(&l, &r);
            let res = match (op, ord) {
                (BinaryOp::Eq, Some(Ordering::Equal)) => true,
                (BinaryOp::Neq, Some(Ordering::Equal)) => false,
                (BinaryOp::Neq, Some(_)) => true,
                (BinaryOp::Lt, Some(Ordering::Less)) => true,
                (BinaryOp::Lte, Some(Ordering::Less | Ordering::Equal)) => true,
                (BinaryOp::Gt, Some(Ordering::Greater)) => true,
                (BinaryOp::Gte, Some(Ordering::Greater | Ordering::Equal)) => true,
                _ => false,
            };
            Ok(Literal::Bool(res))
        }
        BinaryOp::Add
        | BinaryOp::Sub
        | BinaryOp::Mul
        | BinaryOp::Div
        | BinaryOp::IntDiv
        | BinaryOp::Mod
        | BinaryOp::Pow => {
            let l = eval_expr(left, feature)?;
            let r = eval_expr(right, feature)?;
            let (Some(lf), Some(rf)) = (literal_as_f64(&l), literal_as_f64(&r)) else {
                return Ok(Literal::Null);
            };
            let out = match op {
                BinaryOp::Add => lf + rf,
                BinaryOp::Sub => lf - rf,
                BinaryOp::Mul => lf * rf,
                BinaryOp::Div => {
                    if rf == 0.0 {
                        return Ok(Literal::Null);
                    }
                    lf / rf
                }
                BinaryOp::IntDiv => {
                    if rf == 0.0 {
                        return Ok(Literal::Null);
                    }
                    return Ok(Literal::Int((lf / rf).trunc() as i64));
                }
                BinaryOp::Mod => {
                    if rf == 0.0 {
                        return Ok(Literal::Null);
                    }
                    lf % rf
                }
                BinaryOp::Pow => lf.powf(rf),
                _ => unreachable!(),
            };
            Ok(Literal::Float(out))
        }
    }
}

fn eval_spatial(
    op: SpatialOp,
    left: &Expr,
    right: &Expr,
    distance: Option<f64>,
    feature: &Feature,
) -> GsResult<Literal> {
    let l = eval_expr(left, feature)?;
    let r = eval_expr(right, feature)?;
    let lg = literal_to_geom(&l).or_else(|| feature.geometry.clone());
    let rg = literal_to_geom(&r);
    let (Some(g1), Some(g2)) = (lg, rg) else {
        return Ok(Literal::Bool(false));
    };

    let matched = match op {
        SpatialOp::BBox => match (geometry_bbox(&g1), geometry_bbox(&g2)) {
            (Some(b1), Some(b2)) => b1.intersects(&b2),
            _ => false,
        },
        SpatialOp::Intersects => g1.intersects(&g2),
        SpatialOp::Disjoint => !g1.intersects(&g2),
        SpatialOp::Contains => g1.contains(&g2),
        SpatialOp::Within => g1.is_within(&g2),
        SpatialOp::Touches => g1.relate(&g2).is_touches(),
        SpatialOp::Overlaps => g1.relate(&g2).is_overlaps(),
        SpatialOp::Crosses => g1.relate(&g2).is_crosses(),
        SpatialOp::Equals => g1.relate(&g2).is_equal_topo(),
        SpatialOp::DWithin => {
            let d = distance.unwrap_or(0.0);
            geometry_euclidean_distance(&g1, &g2) <= d
        }
        SpatialOp::Beyond => {
            let d = distance.unwrap_or(0.0);
            geometry_euclidean_distance(&g1, &g2) > d
        }
    };
    Ok(Literal::Bool(matched))
}

fn geometry_euclidean_distance(a: &Geometry<f64>, b: &Geometry<f64>) -> f64 {
    if a.intersects(b) {
        return 0.0;
    }
    match (a, b) {
        (Geometry::Point(p1), Geometry::Point(p2)) => Euclidean.distance(*p1, *p2),
        (Geometry::Point(p), Geometry::LineString(ls))
        | (Geometry::LineString(ls), Geometry::Point(p)) => Euclidean.distance(p, ls),
        (Geometry::Point(p), Geometry::Polygon(poly))
        | (Geometry::Polygon(poly), Geometry::Point(p)) => Euclidean.distance(p, poly),
        _ => match (geometry_bbox(a), geometry_bbox(b)) {
            (Some(b1), Some(b2)) => {
                let dx = (b1.min_x - b2.max_x).max(b2.min_x - b1.max_x).max(0.0);
                let dy = (b1.min_y - b2.max_y).max(b2.min_y - b1.max_y).max(0.0);
                dx.hypot(dy)
            }
            _ => f64::INFINITY,
        },
    }
}

fn eval_temporal(
    op: TemporalOp,
    left: &Expr,
    right: &Expr,
    feature: &Feature,
) -> GsResult<Literal> {
    let l = eval_expr(left, feature)?;
    let r = eval_expr(right, feature)?;
    let (Some(t1), Some(t2)) = (literal_as_datetime(&l), literal_as_datetime(&r)) else {
        return Ok(Literal::Bool(false));
    };
    let res = match op {
        TemporalOp::TBefore => t1 < t2,
        TemporalOp::TAfter => t1 > t2,
        TemporalOp::TEquals
        | TemporalOp::TIntersects
        | TemporalOp::TDuring
        | TemporalOp::TContains => t1 == t2,
        TemporalOp::TDisjoint => t1 != t2,
        TemporalOp::TMeets | TemporalOp::TBegins | TemporalOp::TEnds => t1 <= t2,
        TemporalOp::TMetBy | TemporalOp::TBegunBy | TemporalOp::TEndedBy => t1 >= t2,
        TemporalOp::TOverlaps | TemporalOp::TOverlappedBy => t1 == t2,
    };
    Ok(Literal::Bool(res))
}

fn eval_array(op: ArrayOp, left: &Expr, right: &Expr, feature: &Feature) -> GsResult<Literal> {
    let (Literal::Array(a), Literal::Array(b)) =
        (eval_expr(left, feature)?, eval_expr(right, feature)?)
    else {
        return Ok(Literal::Bool(false));
    };
    let contains_all = |sup: &[Literal], sub: &[Literal]| {
        sub.iter().all(|item| {
            sup.iter()
                .any(|x| compare_literals(x, item) == Some(Ordering::Equal))
        })
    };
    let res = match op {
        ArrayOp::AEquals => a.len() == b.len() && contains_all(&a, &b) && contains_all(&b, &a),
        ArrayOp::AContains => contains_all(&a, &b),
        ArrayOp::AContainedBy => contains_all(&b, &a),
        ArrayOp::AOverlaps => a.iter().any(|item| {
            b.iter()
                .any(|x| compare_literals(x, item) == Some(Ordering::Equal))
        }),
    };
    Ok(Literal::Bool(res))
}

fn eval_function(name: &str, args: &[Expr], feature: &Feature) -> GsResult<Literal> {
    let mut vals = Vec::with_capacity(args.len());
    for a in args {
        vals.push(eval_expr(a, feature)?);
    }
    match name.to_ascii_lowercase().as_str() {
        "lower" | "strtolowercase" => match vals.first() {
            Some(Literal::String(s)) => Ok(Literal::String(s.to_lowercase())),
            _ => Ok(Literal::Null),
        },
        "upper" | "strtouppercase" => match vals.first() {
            Some(Literal::String(s)) => Ok(Literal::String(s.to_uppercase())),
            _ => Ok(Literal::Null),
        },
        "length" | "strlength" => match vals.first() {
            Some(Literal::String(s)) => Ok(Literal::Int(s.chars().count() as i64)),
            _ => Ok(Literal::Null),
        },
        "abs" => match vals.first().and_then(literal_as_f64) {
            Some(v) => Ok(Literal::Float(v.abs())),
            None => Ok(Literal::Null),
        },
        "round" => match vals.first().and_then(literal_as_f64) {
            Some(v) => Ok(Literal::Float(v.round())),
            None => Ok(Literal::Null),
        },
        other => Err(GsError::Filter {
            message: format!("unsupported CQL2 function in store evaluator: '{other}'"),
        }),
    }
}

fn literal_to_geom(lit: &Literal) -> Option<Geometry<f64>> {
    match lit {
        Literal::Geometry(g) => Some(g.clone()),
        Literal::BBox(bb) => Some(bbox_to_polygon(*bb)),
        Literal::String(s) => gs_geo::from_wkt(s).ok(),
        _ => None,
    }
}

/// Convert a [`BBox2D`] into a closed 2D [`Geometry::Polygon`].
#[must_use]
pub fn bbox_to_polygon(bb: BBox2D) -> Geometry<f64> {
    Geometry::Polygon(Polygon::new(
        LineString::new(vec![
            Coord {
                x: bb.min_x,
                y: bb.min_y,
            },
            Coord {
                x: bb.max_x,
                y: bb.min_y,
            },
            Coord {
                x: bb.max_x,
                y: bb.max_y,
            },
            Coord {
                x: bb.min_x,
                y: bb.max_y,
            },
            Coord {
                x: bb.min_x,
                y: bb.min_y,
            },
        ]),
        Vec::new(),
    ))
}

fn literal_as_f64(lit: &Literal) -> Option<f64> {
    match lit {
        Literal::Float(f) => Some(*f),
        Literal::Int(i) => Some(*i as f64),
        Literal::String(s) => s.parse::<f64>().ok(),
        _ => None,
    }
}

fn literal_as_datetime(lit: &Literal) -> Option<DateTime<Utc>> {
    match lit {
        Literal::Timestamp(dt) => Some(*dt),
        Literal::Date(d) => d
            .and_hms_opt(0, 0, 0)
            .map(|ndt| DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc)),
        Literal::String(s) => DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.with_timezone(&Utc)),
        _ => None,
    }
}

fn compare_literals(a: &Literal, b: &Literal) -> Option<Ordering> {
    match (a, b) {
        (Literal::Int(x), Literal::Int(y)) => Some(x.cmp(y)),
        (Literal::Float(x), Literal::Float(y)) => x.partial_cmp(y),
        (Literal::Int(x), Literal::Float(y)) => (*x as f64).partial_cmp(y),
        (Literal::Float(x), Literal::Int(y)) => x.partial_cmp(&(*y as f64)),
        (Literal::Bool(x), Literal::Bool(y)) => Some(x.cmp(y)),
        (Literal::String(x), Literal::String(y)) => Some(x.cmp(y)),
        (Literal::Date(x), Literal::Date(y)) => Some(x.cmp(y)),
        (Literal::Timestamp(x), Literal::Timestamp(y)) => Some(x.cmp(y)),
        (Literal::Timestamp(x), Literal::String(y)) => DateTime::parse_from_rfc3339(y)
            .ok()
            .map(|dt| x.cmp(&dt.with_timezone(&Utc))),
        (Literal::String(x), Literal::Timestamp(y)) => DateTime::parse_from_rfc3339(x)
            .ok()
            .map(|dt| dt.with_timezone(&Utc).cmp(y)),
        _ => None,
    }
}

/// SQL `LIKE` pattern matching (`%` wildcard, `_` single-char wildcard, optional escape char).
fn like_match(text: &str, pattern: &str, case_insensitive: bool, escape: Option<char>) -> bool {
    let t: Vec<char> = if case_insensitive {
        text.to_lowercase().chars().collect()
    } else {
        text.chars().collect()
    };
    let p_raw: Vec<char> = if case_insensitive {
        pattern.to_lowercase().chars().collect()
    } else {
        pattern.chars().collect()
    };

    #[derive(Clone, Copy)]
    enum Tok {
        AnySeq,
        AnyOne,
        Char(char),
    }
    let mut toks = Vec::with_capacity(p_raw.len());
    let mut i = 0;
    while i < p_raw.len() {
        let ch = p_raw[i];
        if Some(ch) == escape && i + 1 < p_raw.len() {
            toks.push(Tok::Char(p_raw[i + 1]));
            i += 2;
        } else if ch == '%' {
            if !matches!(toks.last(), Some(Tok::AnySeq)) {
                toks.push(Tok::AnySeq);
            }
            i += 1;
        } else if ch == '_' {
            toks.push(Tok::AnyOne);
            i += 1;
        } else {
            toks.push(Tok::Char(ch));
            i += 1;
        }
    }

    let (mut ti, mut pi) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < toks.len() {
            match toks[pi] {
                Tok::AnySeq => {
                    star_pi = Some(pi);
                    star_ti = ti;
                    pi += 1;
                    continue;
                }
                Tok::AnyOne => {
                    ti += 1;
                    pi += 1;
                    continue;
                }
                Tok::Char(c) if c == t[ti] => {
                    ti += 1;
                    pi += 1;
                    continue;
                }
                _ => {}
            }
        }
        if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < toks.len() && matches!(toks[pi], Tok::AnySeq) {
        pi += 1;
    }
    pi == toks.len()
}

/// Compile a CQL2 [`Expr`] into a parameterized SQL WHERE fragment for PostGIS or SQLite/GeoPackage.
///
/// Any sub-expression that cannot be safely pushed down (e.g., complex spatial ops on SQLite without
/// SpatiaLite) is returned in [`CompiledSql::residual`] so callers run it in memory without losing
/// correctness (`EXP-15`, `EXP-19`).
pub fn compile_sql_filter(
    dialect: SqlDialect,
    expr: &Expr,
    schema: &FeatureSchema,
    start_param_index: usize,
) -> GsResult<CompiledSql> {
    let mut compiler = SqlCompiler {
        dialect,
        schema,
        params: Vec::new(),
        next_param: start_param_index.max(1),
    };
    match compiler.try_compile(expr)? {
        Some(sql) => Ok(CompiledSql {
            sql,
            params: compiler.params,
            residual: None,
        }),
        None => {
            // Split top-level AND conjunctions so pushable predicates still run in SQL!
            if let Expr::Binary {
                op: BinaryOp::And,
                left,
                right,
            } = expr
            {
                let mut pushed_parts = Vec::new();
                let mut residual_parts = Vec::new();
                let mut stack = vec![left.as_ref(), right.as_ref()];
                let mut flat = Vec::new();
                while let Some(node) = stack.pop() {
                    if let Expr::Binary {
                        op: BinaryOp::And,
                        left: l,
                        right: r,
                    } = node
                    {
                        stack.push(r);
                        stack.push(l);
                    } else {
                        flat.push(node);
                    }
                }
                let mut c = SqlCompiler {
                    dialect,
                    schema,
                    params: Vec::new(),
                    next_param: start_param_index.max(1),
                };
                for part in flat {
                    let saved_len = c.params.len();
                    let saved_idx = c.next_param;
                    if let Some(sql) = c.try_compile(part)? {
                        pushed_parts.push(format!("({sql})"));
                    } else {
                        c.params.truncate(saved_len);
                        c.next_param = saved_idx;
                        residual_parts.push(part.clone());
                    }
                }
                let sql = if pushed_parts.is_empty() {
                    "1 = 1".to_owned()
                } else {
                    pushed_parts.join(" AND ")
                };
                let residual = residual_parts.into_iter().reduce(Expr::and);
                return Ok(CompiledSql {
                    sql,
                    params: c.params,
                    residual,
                });
            }
            Ok(CompiledSql {
                sql: "1 = 1".to_owned(),
                params: Vec::new(),
                residual: Some(expr.clone()),
            })
        }
    }
}

struct SqlCompiler<'a> {
    dialect: SqlDialect,
    schema: &'a FeatureSchema,
    params: Vec<Literal>,
    next_param: usize,
}

impl<'a> SqlCompiler<'a> {
    fn push_param(&mut self, lit: Literal) -> String {
        let idx = self.next_param;
        self.next_param += 1;
        self.params.push(lit);
        match self.dialect {
            SqlDialect::PostGis => format!("${idx}"),
            SqlDialect::SqliteGeoPackage => format!("?{idx}"),
        }
    }

    fn resolve_column(&self, prop: &str) -> GsResult<Option<String>> {
        if let Some(f) = self.schema.field(prop) {
            validate_sql_ident(&f.name)?;
            return Ok(Some(quote_sql_ident(&f.name)));
        }
        if self.schema.primary_key.as_deref() == Some(prop) {
            validate_sql_ident(prop)?;
            return Ok(Some(quote_sql_ident(prop)));
        }
        if self.schema.geometry_column.as_deref() == Some(prop) {
            validate_sql_ident(prop)?;
            return Ok(Some(quote_sql_ident(prop)));
        }
        Ok(None)
    }

    fn try_compile(&mut self, expr: &Expr) -> GsResult<Option<String>> {
        match expr {
            Expr::Literal(lit) => match lit {
                Literal::Null => Ok(Some("NULL".to_owned())),
                Literal::Bool(b) => Ok(Some(if *b {
                    "TRUE".to_owned()
                } else {
                    "FALSE".to_owned()
                })),
                Literal::Int(_)
                | Literal::Float(_)
                | Literal::String(_)
                | Literal::Date(_)
                | Literal::Timestamp(_) => Ok(Some(self.push_param(lit.clone()))),
                _ => Ok(None),
            },
            Expr::Property(name) => self.resolve_column(name),
            Expr::Not(inner) => {
                let Some(s) = self.try_compile(inner)? else {
                    return Ok(None);
                };
                Ok(Some(format!("(NOT ({s}))")))
            }
            Expr::Neg(inner) => {
                let Some(s) = self.try_compile(inner)? else {
                    return Ok(None);
                };
                Ok(Some(format!("(-({s}))")))
            }
            Expr::IsNull { expr, negated } => {
                let Some(s) = self.try_compile(expr)? else {
                    return Ok(None);
                };
                Ok(Some(if *negated {
                    format!("({s} IS NOT NULL)")
                } else {
                    format!("({s} IS NULL)")
                }))
            }
            Expr::Binary { op, left, right } => {
                let Some(l) = self.try_compile(left)? else {
                    return Ok(None);
                };
                let Some(r) = self.try_compile(right)? else {
                    return Ok(None);
                };
                let op_str = match op {
                    BinaryOp::And => "AND",
                    BinaryOp::Or => "OR",
                    BinaryOp::Eq => "=",
                    BinaryOp::Neq => "<>",
                    BinaryOp::Lt => "<",
                    BinaryOp::Lte => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Gte => ">=",
                    BinaryOp::Add => "+",
                    BinaryOp::Sub => "-",
                    BinaryOp::Mul => "*",
                    BinaryOp::Div => "/",
                    BinaryOp::Mod => "%",
                    BinaryOp::IntDiv | BinaryOp::Pow => return Ok(None),
                };
                Ok(Some(format!("({l} {op_str} {r})")))
            }
            Expr::Like {
                expr,
                pattern,
                case_insensitive,
                escape,
            } => {
                let Some(s) = self.try_compile(expr)? else {
                    return Ok(None);
                };
                let p = self.push_param(Literal::String(pattern.clone()));
                let like_kw = match (self.dialect, *case_insensitive) {
                    (SqlDialect::PostGis, true) => "ILIKE",
                    _ => "LIKE",
                };
                let target = if *case_insensitive && self.dialect == SqlDialect::SqliteGeoPackage {
                    format!("LOWER({s})")
                } else {
                    s
                };
                let pat = if *case_insensitive && self.dialect == SqlDialect::SqliteGeoPackage {
                    format!("LOWER({p})")
                } else {
                    p
                };
                if let Some(esc) = escape {
                    let esc_p = self.push_param(Literal::String(esc.to_string()));
                    Ok(Some(format!("({target} {like_kw} {pat} ESCAPE {esc_p})")))
                } else {
                    Ok(Some(format!("({target} {like_kw} {pat})")))
                }
            }
            Expr::Between {
                expr,
                low,
                high,
                negated,
            } => {
                let Some(e) = self.try_compile(expr)? else {
                    return Ok(None);
                };
                let Some(lo) = self.try_compile(low)? else {
                    return Ok(None);
                };
                let Some(hi) = self.try_compile(high)? else {
                    return Ok(None);
                };
                let kw = if *negated { "NOT BETWEEN" } else { "BETWEEN" };
                Ok(Some(format!("({e} {kw} {lo} AND {hi})")))
            }
            Expr::InList {
                expr,
                items,
                negated,
            } => {
                if items.is_empty() {
                    return Ok(Some(if *negated {
                        "1 = 1".to_owned()
                    } else {
                        "1 = 0".to_owned()
                    }));
                }
                let Some(e) = self.try_compile(expr)? else {
                    return Ok(None);
                };
                let mut compiled_items = Vec::with_capacity(items.len());
                for it in items {
                    let Some(ci) = self.try_compile(it)? else {
                        return Ok(None);
                    };
                    compiled_items.push(ci);
                }
                let kw = if *negated { "NOT IN" } else { "IN" };
                Ok(Some(format!("({e} {kw} ({}))", compiled_items.join(", "))))
            }
            Expr::Spatial {
                op,
                left,
                right,
                distance,
                ..
            } => {
                if self.dialect != SqlDialect::PostGis {
                    return Ok(None);
                }
                let Some(geom_col) = self.schema.geometry_column.as_deref() else {
                    return Ok(None);
                };
                validate_sql_ident(geom_col)?;
                let gcol = quote_sql_ident(geom_col);
                let srid = self
                    .schema
                    .geometry_field()
                    .and_then(|f| f.srid)
                    .unwrap_or(4326);

                let rhs_geom = match (left.as_ref(), right.as_ref()) {
                    (_, Expr::Literal(Literal::BBox(bb))) => {
                        let p1 = self.push_param(Literal::Float(bb.min_x));
                        let p2 = self.push_param(Literal::Float(bb.min_y));
                        let p3 = self.push_param(Literal::Float(bb.max_x));
                        let p4 = self.push_param(Literal::Float(bb.max_y));
                        format!("ST_MakeEnvelope({p1}, {p2}, {p3}, {p4}, {srid})")
                    }
                    (_, Expr::Literal(Literal::Geometry(g))) => {
                        let wkt = gs_geo::to_wkt(g);
                        let pw = self.push_param(Literal::String(wkt));
                        format!("ST_GeomFromText({pw}, {srid})")
                    }
                    _ => return Ok(None),
                };

                let sql = match op {
                    SpatialOp::BBox => format!("({gcol} && {rhs_geom})"),
                    SpatialOp::Intersects => format!("ST_Intersects({gcol}, {rhs_geom})"),
                    SpatialOp::Contains => format!("ST_Contains({gcol}, {rhs_geom})"),
                    SpatialOp::Within => format!("ST_Within({gcol}, {rhs_geom})"),
                    SpatialOp::Disjoint => format!("ST_Disjoint({gcol}, {rhs_geom})"),
                    SpatialOp::Touches => format!("ST_Touches({gcol}, {rhs_geom})"),
                    SpatialOp::Overlaps => format!("ST_Overlaps({gcol}, {rhs_geom})"),
                    SpatialOp::Crosses => format!("ST_Crosses({gcol}, {rhs_geom})"),
                    SpatialOp::Equals => format!("ST_Equals({gcol}, {rhs_geom})"),
                    SpatialOp::DWithin => {
                        let pd = self.push_param(Literal::Float(distance.unwrap_or(0.0)));
                        format!("ST_DWithin({gcol}, {rhs_geom}, {pd})")
                    }
                    SpatialOp::Beyond => {
                        let pd = self.push_param(Literal::Float(distance.unwrap_or(0.0)));
                        format!("(NOT ST_DWithin({gcol}, {rhs_geom}, {pd}))")
                    }
                };
                Ok(Some(sql))
            }
            Expr::Temporal { .. }
            | Expr::Array { .. }
            | Expr::Function { .. }
            | Expr::ResourceId(_) => Ok(None),
        }
    }
}

/// Filter, clip, simplify, sort, paginate, and project an in-memory vector of features according
/// to [`VectorQuery`]. Checks [`RequestContext::check_cancelled`] at regular loop intervals.
pub fn apply_query_pipeline(
    ctx: &RequestContext,
    schema: &FeatureSchema,
    features: Vec<Feature>,
    query: &VectorQuery,
) -> GsResult<(Arc<FeatureSchema>, Vec<Feature>)> {
    let mut matched = Vec::new();
    for (idx, mut feat) in features.into_iter().enumerate() {
        if idx % 128 == 0 {
            ctx.check_cancelled()?;
        }

        // 1. BBox pre-filter
        if let Some(qbbox) = query.bbox {
            let Some(fbbox) = feat.bbox() else {
                continue;
            };
            if !fbbox.intersects(&qbbox) {
                continue;
            }
        }

        // 2. Spatial ACL clip fence filter
        if let Some(clip) = &query.clip_geometry {
            let Some(geom) = &feat.geometry else {
                continue;
            };
            if !geom.intersects(clip) {
                continue;
            }
        }

        // 3. Dimension slicing (TIME / ELEVATION / custom DIM_*)
        if !query.dimensions.is_empty() && !matches_dimensions(&feat, &query.dimensions) {
            continue;
        }

        // 4. CQL2 filter expression
        if let Some(filter) = &query.filter {
            if !eval_filter(filter, &feat)? {
                continue;
            }
        }

        // 5. Screen-space geometry simplification
        if let Some(tol) = query.simplify_tolerance {
            if tol > 0.0 {
                if let Some(geom) = feat.geometry.take() {
                    feat.geometry = Some(simplify_geometry(geom, tol));
                }
            }
        }

        matched.push(feat);
    }

    ctx.check_cancelled()?;

    // 6. Sorting
    if !query.sort_by.is_empty() {
        sort_features(&mut matched, &query.sort_by);
    }

    // 7. Pagination (offset + limit)
    let offset = usize::try_from(query.offset.unwrap_or(0)).unwrap_or(usize::MAX);
    let mut sliced: Vec<Feature> = if offset >= matched.len() {
        Vec::new()
    } else if let Some(limit) = query.limit {
        let lim = usize::try_from(limit).unwrap_or(usize::MAX);
        matched.into_iter().skip(offset).take(lim).collect()
    } else {
        matched.into_iter().skip(offset).collect()
    };

    // 8. Column projection & geometry inclusion
    let out_schema = match &query.properties {
        Some(allowed) => {
            for f in &mut sliced {
                f.retain_properties(allowed);
                if !query.include_geometry {
                    f.geometry = None;
                }
            }
            Arc::new(schema.project(allowed, query.include_geometry))
        }
        None => {
            if !query.include_geometry {
                for f in &mut sliced {
                    f.geometry = None;
                }
                let all_non_geom: Vec<String> = schema
                    .fields
                    .iter()
                    .filter(|f| !f.field_type.is_geometry())
                    .map(|f| f.name.clone())
                    .collect();
                Arc::new(schema.project(&all_non_geom, false))
            } else {
                Arc::new(schema.clone())
            }
        }
    };

    Ok((out_schema, sliced))
}

/// Check whether a feature satisfies a [`DimensionSlice`].
pub fn matches_dimensions(feat: &Feature, dims: &DimensionSlice) -> bool {
    if let Some(time_dim) = &dims.time {
        let val = feat
            .properties
            .get("timestamp")
            .or_else(|| feat.properties.get("time"))
            .or_else(|| feat.properties.get("datetime"));
        if !matches_dimension_value(val, time_dim) {
            return false;
        }
    }
    if let Some(elev_dim) = &dims.elevation {
        let val = feat
            .properties
            .get("elevation")
            .or_else(|| feat.properties.get("height"))
            .or_else(|| feat.properties.get("z"));
        if !matches_dimension_value(val, elev_dim) {
            return false;
        }
    }
    for (k, dv) in &dims.custom {
        let val = feat.properties.get(k);
        if !matches_dimension_value(val, dv) {
            return false;
        }
    }
    true
}

fn matches_dimension_value(prop: Option<&PropertyValue>, dim: &DimensionValue) -> bool {
    let Some(prop) = prop else {
        return false;
    };
    match dim {
        DimensionValue::Instant(target) => {
            property_as_datetime(prop).is_some_and(|dt| dt == *target)
        }
        DimensionValue::TimeRange { start, end } => {
            let Some(dt) = property_as_datetime(prop) else {
                return false;
            };
            let ge = start.is_none_or(|s| dt >= s);
            let le = end.is_none_or(|e| dt <= e);
            ge && le
        }
        DimensionValue::Number(target) => {
            prop.as_f64().is_some_and(|v| (v - *target).abs() <= 1e-9)
        }
        DimensionValue::NumberRange { min, max } => {
            let Some(v) = prop.as_f64() else {
                return false;
            };
            let ge = min.is_none_or(|lo| v >= lo);
            let le = max.is_none_or(|hi| v <= hi);
            ge && le
        }
        DimensionValue::Text(s) => prop.as_str() == Some(s.as_str()),
    }
}

fn property_as_datetime(prop: &PropertyValue) -> Option<DateTime<Utc>> {
    match prop {
        PropertyValue::DateTime(dt) => Some(*dt),
        PropertyValue::String(s) => DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.with_timezone(&Utc)),
        _ => None,
    }
}

/// Sort features in place according to `sort_by`.
pub fn sort_features(features: &mut [Feature], sort_by: &[SortSpec]) {
    features.sort_by(|a, b| {
        for spec in sort_by {
            let va = a.properties.get(&spec.field);
            let vb = b.properties.get(&spec.field);
            let ord = match (va, vb) {
                (Some(x), Some(y)) => compare_property_values(x, y),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            };
            let directed = match spec.direction {
                SortDirection::Asc => ord,
                SortDirection::Desc => ord.reverse(),
            };
            if directed != Ordering::Equal {
                return directed;
            }
        }
        a.id.cmp(&b.id)
    });
}

/// Simplify a 2D geometry using Ramer-Douglas-Peucker while preserving Points and Collections.
#[must_use]
pub fn simplify_geometry(geom: Geometry<f64>, tolerance: f64) -> Geometry<f64> {
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return geom;
    }
    match geom {
        Geometry::LineString(ls) => Geometry::LineString(ls.simplify(tolerance)),
        Geometry::Polygon(p) => Geometry::Polygon(p.simplify(tolerance)),
        Geometry::MultiLineString(mls) => Geometry::MultiLineString(mls.simplify(tolerance)),
        Geometry::MultiPolygon(mp) => Geometry::MultiPolygon(mp.simplify(tolerance)),
        Geometry::GeometryCollection(gc) => {
            Geometry::GeometryCollection(geo_types::GeometryCollection::new_from(
                gc.0.into_iter()
                    .map(|g| simplify_geometry(g, tolerance))
                    .collect(),
            ))
        }
        other => other,
    }
}

/// Chunk a vector of features into a [`FeatureStream`] with bounded batch size.
#[must_use]
pub fn features_to_stream(
    schema: Arc<FeatureSchema>,
    features: Vec<Feature>,
    batch_size: usize,
) -> FeatureStream {
    let chunk_size = batch_size.max(1);
    let mut batches = Vec::new();
    let mut iter = features.into_iter();
    loop {
        let chunk: Vec<Feature> = iter.by_ref().take(chunk_size).collect();
        if chunk.is_empty() {
            break;
        }
        batches.push(Ok(FeatureBatch::new(Arc::clone(&schema), chunk)));
    }
    Box::pin(stream::iter(batches))
}
