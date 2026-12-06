//! In-memory Filter & Expression AST evaluator (`EXP-14`).
//!
//! Implements SQL/CQL2 three-valued logic, numeric promotion, ReDoS-free iterative DP
//! `LIKE`/`ILIKE` matching, OGC spatial/temporal/array predicates, and extensible
//! function evaluation via [`FunctionRegistry`].

use crate::ast::{ArrayOp, BinaryOp, Expr, Literal};
use crate::functions::{literals_loosely_equal, EvalContext, FunctionRegistry};
use crate::geom::{eval_spatial_op, eval_temporal_op, parse_timestamp_literal};
use chrono::{DateTime, TimeZone, Utc};
use gs_kernel::{GsError, GsResult};
use std::cmp::Ordering;

/// Evaluate an [`Expr`] in memory against `ctx` using `registry` (`EXP-14`).
pub fn evaluate_expr(
    expr: &Expr,
    ctx: &EvalContext<'_>,
    registry: &FunctionRegistry,
) -> GsResult<Literal> {
    match expr {
        Expr::Literal(lit) => Ok(lit.clone()),
        Expr::Property(name) => Ok(ctx.resolve_property(name)),
        Expr::ResourceId(ids) => {
            let matched = ctx
                .feature_id
                .is_some_and(|fid| ids.iter().any(|candidate| candidate == fid));
            Ok(Literal::Bool(matched))
        }
        Expr::Not(inner) => match evaluate_expr(inner, ctx, registry)? {
            Literal::Bool(b) => Ok(Literal::Bool(!b)),
            Literal::Null => Ok(Literal::Null),
            other => Err(GsError::Filter {
                message: format!("NOT expects boolean operand, got {other:?}"),
            }),
        },
        Expr::Neg(inner) => match evaluate_expr(inner, ctx, registry)? {
            Literal::Null => Ok(Literal::Null),
            Literal::Int(i) => i
                .checked_neg()
                .map(Literal::Int)
                .ok_or_else(|| GsError::Filter {
                    message: "integer overflow in unary negation".to_owned(),
                }),
            Literal::Float(f) => Ok(Literal::Float(-f)),
            other => Err(GsError::Filter {
                message: format!("unary '-' expects numeric operand, got {other:?}"),
            }),
        },
        Expr::Binary { op, left, right } => match op {
            BinaryOp::And => eval_and(left, right, ctx, registry),
            BinaryOp::Or => eval_or(left, right, ctx, registry),
            _ => {
                let l = evaluate_expr(left, ctx, registry)?;
                let r = evaluate_expr(right, ctx, registry)?;
                eval_binary_values(*op, &l, &r)
            }
        },
        Expr::Like {
            expr: target,
            pattern,
            case_insensitive,
            escape,
        } => {
            let val = evaluate_expr(target, ctx, registry)?;
            eval_like_value(&val, pattern, *case_insensitive, *escape)
        }
        Expr::Between {
            expr: target,
            low,
            high,
            negated,
        } => {
            let v = evaluate_expr(target, ctx, registry)?;
            let lo = evaluate_expr(low, ctx, registry)?;
            let hi = evaluate_expr(high, ctx, registry)?;
            eval_between_values(&v, &lo, &hi, *negated)
        }
        Expr::InList {
            expr: target,
            items,
            negated,
        } => {
            if items.is_empty() {
                return Ok(Literal::Bool(*negated));
            }
            let v = evaluate_expr(target, ctx, registry)?;
            if v.is_null() {
                return Ok(Literal::Null);
            }
            let mut saw_null = false;
            for item in items {
                let iv = evaluate_expr(item, ctx, registry)?;
                if iv.is_null() {
                    saw_null = true;
                } else if literals_loosely_equal(&v, &iv) {
                    return Ok(Literal::Bool(!*negated));
                }
            }
            if saw_null {
                Ok(Literal::Null)
            } else {
                Ok(Literal::Bool(*negated))
            }
        }
        Expr::IsNull {
            expr: target,
            negated,
        } => {
            let v = evaluate_expr(target, ctx, registry)?;
            let is_null = v.is_null();
            Ok(Literal::Bool(if *negated { !is_null } else { is_null }))
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            units,
        } => {
            let l = evaluate_expr(left, ctx, registry)?;
            let r = evaluate_expr(right, ctx, registry)?;
            eval_spatial_op(*op, &l, &r, *distance, units.as_deref())
        }
        Expr::Temporal { op, left, right } => {
            let l = evaluate_expr(left, ctx, registry)?;
            let r = evaluate_expr(right, ctx, registry)?;
            eval_temporal_op(*op, &l, &r)
        }
        Expr::Array { op, left, right } => {
            let l = evaluate_expr(left, ctx, registry)?;
            let r = evaluate_expr(right, ctx, registry)?;
            eval_array_op(*op, &l, &r)
        }
        Expr::Function { name, args } => {
            // Short-circuit conditional functions so unchosen branches never error (e.g. div by 0)
            if name.eq_ignore_ascii_case("if_then_else")
                || name.eq_ignore_ascii_case("iff")
                || name.eq_ignore_ascii_case("if")
            {
                if args.len() != 3 {
                    return Err(GsError::Filter {
                        message: format!("'{name}' requires exactly 3 arguments"),
                    });
                }
                let cond = evaluate_expr(&args[0], ctx, registry)?;
                return if matches!(cond, Literal::Bool(true)) {
                    evaluate_expr(&args[1], ctx, registry)
                } else {
                    evaluate_expr(&args[2], ctx, registry)
                };
            }
            if name.eq_ignore_ascii_case("case") {
                let mut i = 0;
                while i + 1 < args.len() {
                    let cond = evaluate_expr(&args[i], ctx, registry)?;
                    if matches!(cond, Literal::Bool(true)) {
                        return evaluate_expr(&args[i + 1], ctx, registry);
                    }
                    i += 2;
                }
                return if i < args.len() {
                    evaluate_expr(&args[i], ctx, registry)
                } else {
                    Ok(Literal::Null)
                };
            }

            let mut evaluated = Vec::with_capacity(args.len());
            for arg in args {
                evaluated.push(evaluate_expr(arg, ctx, registry)?);
            }
            registry.invoke(name, &evaluated, ctx)
        }
    }
}

/// Evaluate an [`Expr`] as a boolean filter predicate (`Null` maps to `false`).
pub fn evaluate_predicate(
    expr: &Expr,
    ctx: &EvalContext<'_>,
    registry: &FunctionRegistry,
) -> GsResult<bool> {
    match evaluate_expr(expr, ctx, registry)? {
        Literal::Bool(b) => Ok(b),
        Literal::Null => Ok(false),
        other => Err(GsError::Filter {
            message: format!("filter predicate must evaluate to boolean or null, got {other:?}"),
        }),
    }
}

fn eval_and(
    left: &Expr,
    right: &Expr,
    ctx: &EvalContext<'_>,
    registry: &FunctionRegistry,
) -> GsResult<Literal> {
    match evaluate_expr(left, ctx, registry)? {
        Literal::Bool(false) => Ok(Literal::Bool(false)),
        Literal::Bool(true) => match evaluate_expr(right, ctx, registry)? {
            Literal::Bool(b) => Ok(Literal::Bool(b)),
            Literal::Null => Ok(Literal::Null),
            other => Err(GsError::Filter {
                message: format!("AND expects boolean operand, got {other:?}"),
            }),
        },
        Literal::Null => match evaluate_expr(right, ctx, registry)? {
            Literal::Bool(false) => Ok(Literal::Bool(false)),
            Literal::Bool(true) | Literal::Null => Ok(Literal::Null),
            other => Err(GsError::Filter {
                message: format!("AND expects boolean operand, got {other:?}"),
            }),
        },
        other => Err(GsError::Filter {
            message: format!("AND expects boolean operand, got {other:?}"),
        }),
    }
}

fn eval_or(
    left: &Expr,
    right: &Expr,
    ctx: &EvalContext<'_>,
    registry: &FunctionRegistry,
) -> GsResult<Literal> {
    match evaluate_expr(left, ctx, registry)? {
        Literal::Bool(true) => Ok(Literal::Bool(true)),
        Literal::Bool(false) => match evaluate_expr(right, ctx, registry)? {
            Literal::Bool(b) => Ok(Literal::Bool(b)),
            Literal::Null => Ok(Literal::Null),
            other => Err(GsError::Filter {
                message: format!("OR expects boolean operand, got {other:?}"),
            }),
        },
        Literal::Null => match evaluate_expr(right, ctx, registry)? {
            Literal::Bool(true) => Ok(Literal::Bool(true)),
            Literal::Bool(false) | Literal::Null => Ok(Literal::Null),
            other => Err(GsError::Filter {
                message: format!("OR expects boolean operand, got {other:?}"),
            }),
        },
        other => Err(GsError::Filter {
            message: format!("OR expects boolean operand, got {other:?}"),
        }),
    }
}

/// Pure evaluation of binary comparisons & arithmetic on two concrete [`Literal`] values.
pub fn eval_binary_values(op: BinaryOp, left: &Literal, right: &Literal) -> GsResult<Literal> {
    if op == BinaryOp::And {
        return match (left, right) {
            (Literal::Bool(false), _) | (_, Literal::Bool(false)) => Ok(Literal::Bool(false)),
            (Literal::Bool(true), Literal::Bool(true)) => Ok(Literal::Bool(true)),
            (Literal::Null, Literal::Bool(true))
            | (Literal::Bool(true), Literal::Null)
            | (Literal::Null, Literal::Null) => Ok(Literal::Null),
            _ => Err(GsError::Filter {
                message: format!("AND expects boolean operands, got {left:?} and {right:?}"),
            }),
        };
    }
    if op == BinaryOp::Or {
        return match (left, right) {
            (Literal::Bool(true), _) | (_, Literal::Bool(true)) => Ok(Literal::Bool(true)),
            (Literal::Bool(false), Literal::Bool(false)) => Ok(Literal::Bool(false)),
            (Literal::Null, Literal::Bool(false))
            | (Literal::Bool(false), Literal::Null)
            | (Literal::Null, Literal::Null) => Ok(Literal::Null),
            _ => Err(GsError::Filter {
                message: format!("OR expects boolean operands, got {left:?} and {right:?}"),
            }),
        };
    }

    if left.is_null() || right.is_null() {
        return Ok(Literal::Null);
    }

    if op.is_comparison() {
        let ord = compare_literals(left, right)?;
        let res = match op {
            BinaryOp::Eq => ord == Ordering::Equal,
            BinaryOp::Neq => ord != Ordering::Equal,
            BinaryOp::Lt => ord == Ordering::Less,
            BinaryOp::Lte => ord != Ordering::Greater,
            BinaryOp::Gt => ord == Ordering::Greater,
            BinaryOp::Gte => ord != Ordering::Less,
            _ => unreachable!(),
        };
        return Ok(Literal::Bool(res));
    }

    eval_arithmetic_values(op, left, right)
}

fn compare_literals(left: &Literal, right: &Literal) -> GsResult<Ordering> {
    match (left, right) {
        (Literal::Int(a), Literal::Int(b)) => Ok(a.cmp(b)),
        (Literal::Float(a), Literal::Float(b)) => a.partial_cmp(b).ok_or_else(|| GsError::Filter {
            message: "cannot compare NaN float values".to_owned(),
        }),
        (Literal::Int(a), Literal::Float(b)) => {
            (*a as f64).partial_cmp(b).ok_or_else(|| GsError::Filter {
                message: "cannot compare NaN float values".to_owned(),
            })
        }
        (Literal::Float(a), Literal::Int(b)) => {
            a.partial_cmp(&(*b as f64)).ok_or_else(|| GsError::Filter {
                message: "cannot compare NaN float values".to_owned(),
            })
        }
        (Literal::String(a), Literal::String(b)) => Ok(a.cmp(b)),
        (Literal::Bool(a), Literal::Bool(b)) => Ok(a.cmp(b)),
        (Literal::Date(a), Literal::Date(b)) => Ok(a.cmp(b)),
        (Literal::Timestamp(a), Literal::Timestamp(b)) => Ok(a.cmp(b)),
        (Literal::Date(d), Literal::Timestamp(ts)) => {
            let dt = Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).expect("valid midnight"));
            Ok(dt.cmp(ts))
        }
        (Literal::Timestamp(ts), Literal::Date(d)) => {
            let dt = Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).expect("valid midnight"));
            Ok(ts.cmp(&dt))
        }
        (Literal::String(s), Literal::Timestamp(ts)) => {
            let dt: DateTime<Utc> = parse_timestamp_literal(s)?;
            Ok(dt.cmp(ts))
        }
        (Literal::Timestamp(ts), Literal::String(s)) => {
            let dt: DateTime<Utc> = parse_timestamp_literal(s)?;
            Ok(ts.cmp(&dt))
        }
        (Literal::String(s), Literal::Date(d)) => {
            let dt: DateTime<Utc> = parse_timestamp_literal(s)?;
            let target = Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).expect("valid midnight"));
            Ok(dt.cmp(&target))
        }
        (Literal::Date(d), Literal::String(s)) => {
            let dt: DateTime<Utc> = parse_timestamp_literal(s)?;
            let target = Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).expect("valid midnight"));
            Ok(target.cmp(&dt))
        }
        (a, b) => Err(GsError::Filter {
            message: format!("cannot compare incompatible types {a:?} and {b:?}"),
        }),
    }
}

fn eval_arithmetic_values(op: BinaryOp, left: &Literal, right: &Literal) -> GsResult<Literal> {
    match (op, left, right) {
        (BinaryOp::Add, Literal::Int(a), Literal::Int(b)) => a
            .checked_add(*b)
            .map(Literal::Int)
            .ok_or_else(|| GsError::Filter {
                message: "integer overflow in '+'".to_owned(),
            }),
        (BinaryOp::Sub, Literal::Int(a), Literal::Int(b)) => a
            .checked_sub(*b)
            .map(Literal::Int)
            .ok_or_else(|| GsError::Filter {
                message: "integer overflow in '-'".to_owned(),
            }),
        (BinaryOp::Mul, Literal::Int(a), Literal::Int(b)) => a
            .checked_mul(*b)
            .map(Literal::Int)
            .ok_or_else(|| GsError::Filter {
                message: "integer overflow in '*'".to_owned(),
            }),
        (BinaryOp::IntDiv, Literal::Int(a), Literal::Int(b)) => {
            if *b == 0 {
                return Err(GsError::Filter {
                    message: "division by zero in 'div'".to_owned(),
                });
            }
            a.checked_div(*b)
                .map(Literal::Int)
                .ok_or_else(|| GsError::Filter {
                    message: "integer overflow in 'div'".to_owned(),
                })
        }
        (BinaryOp::Mod, Literal::Int(a), Literal::Int(b)) => {
            if *b == 0 {
                return Err(GsError::Filter {
                    message: "modulo by zero in '%'".to_owned(),
                });
            }
            a.checked_rem(*b)
                .map(Literal::Int)
                .ok_or_else(|| GsError::Filter {
                    message: "integer overflow in '%'".to_owned(),
                })
        }
        _ => {
            let a = left.as_f64().ok_or_else(|| GsError::Filter {
                message: format!(
                    "arithmetic '{}' requires numeric left operand, got {left:?}",
                    op.as_symbol()
                ),
            })?;
            let b = right.as_f64().ok_or_else(|| GsError::Filter {
                message: format!(
                    "arithmetic '{}' requires numeric right operand, got {right:?}",
                    op.as_symbol()
                ),
            })?;
            let res = match op {
                BinaryOp::Add => a + b,
                BinaryOp::Sub => a - b,
                BinaryOp::Mul => a * b,
                BinaryOp::Div => {
                    if b == 0.0 {
                        return Err(GsError::Filter {
                            message: "division by zero in '/'".to_owned(),
                        });
                    }
                    a / b
                }
                BinaryOp::IntDiv => {
                    if b == 0.0 {
                        return Err(GsError::Filter {
                            message: "division by zero in 'div'".to_owned(),
                        });
                    }
                    let q = (a / b).trunc();
                    if !q.is_finite() || q < (i64::MIN as f64) || q > (i64::MAX as f64) {
                        return Err(GsError::Filter {
                            message: "integer overflow in 'div'".to_owned(),
                        });
                    }
                    return Ok(Literal::Int(q as i64));
                }
                BinaryOp::Mod => {
                    if b == 0.0 {
                        return Err(GsError::Filter {
                            message: "modulo by zero in '%'".to_owned(),
                        });
                    }
                    a % b
                }
                BinaryOp::Pow => a.powf(b),
                _ => unreachable!(),
            };
            if !res.is_finite() {
                return Err(GsError::Filter {
                    message: format!("arithmetic '{}' produced non-finite result", op.as_symbol()),
                });
            }
            Ok(Literal::Float(res))
        }
    }
}

/// Evaluate SQL/CQL2 `LIKE` / `ILIKE` on a value using an $O(N \cdot M)$ ReDoS-safe DP matcher.
pub fn eval_like_value(
    val: &Literal,
    pattern: &str,
    case_insensitive: bool,
    escape: Option<char>,
) -> GsResult<Literal> {
    match val {
        Literal::Null => Ok(Literal::Null),
        Literal::String(s) => Ok(Literal::Bool(like_match(
            s,
            pattern,
            case_insensitive,
            escape.unwrap_or('\\'),
        ))),
        other => Err(GsError::Filter {
            message: format!("LIKE expects string value, got {other:?}"),
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LikeAtom {
    AnySeq,
    AnyChar,
    Char(char),
}

fn compile_like_atoms(pattern: &str, escape: char, case_insensitive: bool) -> Vec<LikeAtom> {
    let mut atoms = Vec::new();
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        if ch == escape {
            if let Some(escaped) = chars.next() {
                if case_insensitive {
                    for lc in escaped.to_lowercase() {
                        atoms.push(LikeAtom::Char(lc));
                    }
                } else {
                    atoms.push(LikeAtom::Char(escaped));
                }
            } else {
                atoms.push(LikeAtom::Char(escape));
            }
        } else if ch == '%' {
            if atoms.last() != Some(&LikeAtom::AnySeq) {
                atoms.push(LikeAtom::AnySeq);
            }
        } else if ch == '_' {
            atoms.push(LikeAtom::AnyChar);
        } else if case_insensitive {
            for lc in ch.to_lowercase() {
                atoms.push(LikeAtom::Char(lc));
            }
        } else {
            atoms.push(LikeAtom::Char(ch));
        }
    }
    atoms
}

/// Guaranteed polynomial-time ($O(N \cdot M)$) SQL `LIKE`/`ILIKE` matcher immune to ReDoS.
#[must_use]
pub fn like_match(text: &str, pattern: &str, case_insensitive: bool, escape: char) -> bool {
    let haystack: Vec<char> = if case_insensitive {
        text.to_lowercase().chars().collect()
    } else {
        text.chars().collect()
    };
    let atoms = compile_like_atoms(pattern, escape, case_insensitive);
    let m = atoms.len();

    let mut dp = vec![false; m + 1];
    dp[0] = true;
    for (j, atom) in atoms.iter().enumerate() {
        if *atom == LikeAtom::AnySeq {
            dp[j + 1] = dp[j];
        }
    }

    let mut next = vec![false; m + 1];
    for ch in haystack {
        next.fill(false);
        for (j, atom) in atoms.iter().enumerate() {
            match *atom {
                LikeAtom::AnySeq => {
                    // '%' matches zero chars (next[j]) or consumes `ch` (dp[j+1])
                    next[j + 1] = next[j] || dp[j + 1];
                }
                LikeAtom::AnyChar => {
                    next[j + 1] = dp[j];
                }
                LikeAtom::Char(expected) => {
                    if ch == expected {
                        next[j + 1] = dp[j];
                    }
                }
            }
        }
        std::mem::swap(&mut dp, &mut next);
    }

    dp[m]
}

/// Evaluate `BETWEEN` / `NOT BETWEEN` with SQL three-valued logic.
pub fn eval_between_values(
    v: &Literal,
    lo: &Literal,
    hi: &Literal,
    negated: bool,
) -> GsResult<Literal> {
    let gte_lo = eval_binary_values(BinaryOp::Gte, v, lo)?;
    let lte_hi = eval_binary_values(BinaryOp::Lte, v, hi)?;
    let inside = eval_binary_values(BinaryOp::And, &gte_lo, &lte_hi)?;
    if negated {
        match inside {
            Literal::Bool(b) => Ok(Literal::Bool(!b)),
            Literal::Null => Ok(Literal::Null),
            _ => unreachable!(),
        }
    } else {
        Ok(inside)
    }
}

/// Evaluate OGC CQL2 array predicates (`EXP-11`, OGC 21-065r2 §7.15).
pub fn eval_array_op(op: ArrayOp, left: &Literal, right: &Literal) -> GsResult<Literal> {
    if left.is_null() || right.is_null() {
        return Ok(Literal::Null);
    }
    let (Literal::Array(a), Literal::Array(b)) = (left, right) else {
        return Err(GsError::Filter {
            message: format!(
                "{} expects two array operands, got {left:?} and {right:?}",
                op.cql2_name()
            ),
        });
    };

    let contains_item = |haystack: &[Literal], needle: &Literal| -> bool {
        haystack.iter().any(|x| literals_loosely_equal(x, needle))
    };

    let matched = match op {
        ArrayOp::AContains => b.iter().all(|item| contains_item(a, item)),
        ArrayOp::AContainedBy => a.iter().all(|item| contains_item(b, item)),
        ArrayOp::AEquals => {
            b.iter().all(|item| contains_item(a, item))
                && a.iter().all(|item| contains_item(b, item))
        }
        ArrayOp::AOverlaps => a.iter().any(|item| contains_item(b, item)),
    };
    Ok(Literal::Bool(matched))
}
