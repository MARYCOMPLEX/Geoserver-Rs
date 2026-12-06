//! Constant folding, AST simplification (`EXP-16`), and property validation / mapping (`EXP-18`).

use crate::ast::{BinaryOp, Expr, Literal};
use crate::eval::{eval_array_op, eval_between_values, eval_binary_values, eval_like_value};
use crate::functions::{EvalContext, FunctionRegistry};
use crate::geom::{eval_spatial_op, eval_temporal_op};
use gs_kernel::{GsError, GsResult};
use std::collections::{BTreeMap, BTreeSet};

/// Simplify and constant-fold an [`Expr`] using the built-in deterministic function set (`EXP-16`).
///
/// Non-deterministic functions (`env()`, `now()`, `id()`) are never folded.
#[must_use]
pub fn simplify(expr: &Expr) -> Expr {
    simplify_with_registry(expr, &FunctionRegistry::with_builtins())
}

/// Simplify and constant-fold an [`Expr`] using a custom [`FunctionRegistry`] (`EXP-16`).
#[must_use]
pub fn simplify_with_registry(expr: &Expr, registry: &FunctionRegistry) -> Expr {
    match expr {
        Expr::Literal(_) | Expr::Property(_) | Expr::ResourceId(_) => expr.clone(),
        Expr::Not(inner) => {
            let folded = simplify_with_registry(inner, registry);
            match folded {
                Expr::Literal(Literal::Bool(b)) => Expr::Literal(Literal::Bool(!b)),
                Expr::Literal(Literal::Null) => Expr::Literal(Literal::Null),
                Expr::Not(double_inner) => *double_inner,
                Expr::IsNull {
                    expr: target,
                    negated,
                } => Expr::IsNull {
                    expr: target,
                    negated: !negated,
                },
                Expr::Between {
                    expr: target,
                    low,
                    high,
                    negated,
                } => Expr::Between {
                    expr: target,
                    low,
                    high,
                    negated: !negated,
                },
                Expr::InList {
                    expr: target,
                    items,
                    negated,
                } => Expr::InList {
                    expr: target,
                    items,
                    negated: !negated,
                },
                other => Expr::Not(Box::new(other)),
            }
        }
        Expr::Neg(inner) => {
            let folded = simplify_with_registry(inner, registry);
            match folded {
                Expr::Literal(Literal::Null) => Expr::Literal(Literal::Null),
                Expr::Literal(Literal::Int(i)) if i != i64::MIN => Expr::Literal(Literal::Int(-i)),
                Expr::Literal(Literal::Float(f)) => Expr::Literal(Literal::Float(-f)),
                Expr::Neg(double_inner) => *double_inner,
                other => Expr::Neg(Box::new(other)),
            }
        }
        Expr::Binary { op, left, right } => {
            let l = simplify_with_registry(left, registry);
            let r = simplify_with_registry(right, registry);
            match op {
                BinaryOp::And => match (&l, &r) {
                    (Expr::Literal(Literal::Bool(false)), _)
                    | (_, Expr::Literal(Literal::Bool(false))) => {
                        Expr::Literal(Literal::Bool(false))
                    }
                    (Expr::Literal(Literal::Bool(true)), _) => r,
                    (_, Expr::Literal(Literal::Bool(true))) => l,
                    (Expr::Literal(lv), Expr::Literal(rv)) => {
                        if let Ok(res) = eval_binary_values(BinaryOp::And, lv, rv) {
                            Expr::Literal(res)
                        } else {
                            Expr::binary(BinaryOp::And, l, r)
                        }
                    }
                    _ => Expr::binary(BinaryOp::And, l, r),
                },
                BinaryOp::Or => match (&l, &r) {
                    (Expr::Literal(Literal::Bool(true)), _)
                    | (_, Expr::Literal(Literal::Bool(true))) => Expr::Literal(Literal::Bool(true)),
                    (Expr::Literal(Literal::Bool(false)), _) => r,
                    (_, Expr::Literal(Literal::Bool(false))) => l,
                    (Expr::Literal(lv), Expr::Literal(rv)) => {
                        if let Ok(res) = eval_binary_values(BinaryOp::Or, lv, rv) {
                            Expr::Literal(res)
                        } else {
                            Expr::binary(BinaryOp::Or, l, r)
                        }
                    }
                    _ => Expr::binary(BinaryOp::Or, l, r),
                },
                other_op => {
                    if let (Expr::Literal(lv), Expr::Literal(rv)) = (&l, &r) {
                        if let Ok(res) = eval_binary_values(*other_op, lv, rv) {
                            return Expr::Literal(res);
                        }
                    }
                    Expr::binary(*other_op, l, r)
                }
            }
        }
        Expr::Like {
            expr: target,
            pattern,
            case_insensitive,
            escape,
        } => {
            let t = simplify_with_registry(target, registry);
            if let Expr::Literal(ref lit) = t {
                if let Ok(res) = eval_like_value(lit, pattern, *case_insensitive, *escape) {
                    return Expr::Literal(res);
                }
            }
            Expr::Like {
                expr: Box::new(t),
                pattern: pattern.clone(),
                case_insensitive: *case_insensitive,
                escape: *escape,
            }
        }
        Expr::Between {
            expr: target,
            low,
            high,
            negated,
        } => {
            let t = simplify_with_registry(target, registry);
            let lo = simplify_with_registry(low, registry);
            let hi = simplify_with_registry(high, registry);
            if let (Expr::Literal(tv), Expr::Literal(lov), Expr::Literal(hiv)) = (&t, &lo, &hi) {
                if let Ok(res) = eval_between_values(tv, lov, hiv, *negated) {
                    return Expr::Literal(res);
                }
            }
            Expr::Between {
                expr: Box::new(t),
                low: Box::new(lo),
                high: Box::new(hi),
                negated: *negated,
            }
        }
        Expr::InList {
            expr: target,
            items,
            negated,
        } => {
            let t = simplify_with_registry(target, registry);
            let folded_items: Vec<Expr> = items
                .iter()
                .map(|i| simplify_with_registry(i, registry))
                .collect();
            if folded_items.is_empty() {
                return Expr::Literal(Literal::Bool(*negated));
            }
            if let Expr::Literal(ref tv) = t {
                if folded_items.iter().all(|i| matches!(i, Expr::Literal(_))) {
                    let empty_props = BTreeMap::new();
                    let empty_env = BTreeMap::new();
                    let ctx = EvalContext::new(&empty_props, None, &empty_env);
                    let candidate = Expr::InList {
                        expr: Box::new(Expr::Literal(tv.clone())),
                        items: folded_items.clone(),
                        negated: *negated,
                    };
                    if let Ok(res) = crate::eval::evaluate_expr(&candidate, &ctx, registry) {
                        return Expr::Literal(res);
                    }
                }
            }
            Expr::InList {
                expr: Box::new(t),
                items: folded_items,
                negated: *negated,
            }
        }
        Expr::IsNull {
            expr: target,
            negated,
        } => {
            let t = simplify_with_registry(target, registry);
            if let Expr::Literal(ref lit) = t {
                let is_null = lit.is_null();
                return Expr::Literal(Literal::Bool(if *negated { !is_null } else { is_null }));
            }
            Expr::IsNull {
                expr: Box::new(t),
                negated: *negated,
            }
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            units,
        } => {
            let l = simplify_with_registry(left, registry);
            let r = simplify_with_registry(right, registry);
            if let (Expr::Literal(lv), Expr::Literal(rv)) = (&l, &r) {
                if let Ok(res) = eval_spatial_op(*op, lv, rv, *distance, units.as_deref()) {
                    return Expr::Literal(res);
                }
            }
            Expr::Spatial {
                op: *op,
                left: Box::new(l),
                right: Box::new(r),
                distance: *distance,
                units: units.clone(),
            }
        }
        Expr::Temporal { op, left, right } => {
            let l = simplify_with_registry(left, registry);
            let r = simplify_with_registry(right, registry);
            if let (Expr::Literal(lv), Expr::Literal(rv)) = (&l, &r) {
                if let Ok(res) = eval_temporal_op(*op, lv, rv) {
                    return Expr::Literal(res);
                }
            }
            Expr::Temporal {
                op: *op,
                left: Box::new(l),
                right: Box::new(r),
            }
        }
        Expr::Array { op, left, right } => {
            let l = simplify_with_registry(left, registry);
            let r = simplify_with_registry(right, registry);
            if let (Expr::Literal(lv), Expr::Literal(rv)) = (&l, &r) {
                if let Ok(res) = eval_array_op(*op, lv, rv) {
                    return Expr::Literal(res);
                }
            }
            Expr::Array {
                op: *op,
                left: Box::new(l),
                right: Box::new(r),
            }
        }
        Expr::Function { name, args } => {
            let folded_args: Vec<Expr> = args
                .iter()
                .map(|a| simplify_with_registry(a, registry))
                .collect();
            if registry.is_deterministic(name)
                && folded_args.iter().all(|a| matches!(a, Expr::Literal(_)))
            {
                let lit_args: Vec<Literal> = folded_args
                    .iter()
                    .map(|a| match a {
                        Expr::Literal(l) => l.clone(),
                        _ => unreachable!(),
                    })
                    .collect();
                let empty_props = BTreeMap::new();
                let empty_env = BTreeMap::new();
                let ctx = EvalContext::new(&empty_props, None, &empty_env);
                if let Ok(res) = registry.invoke(name, &lit_args, &ctx) {
                    return Expr::Literal(res);
                }
            }
            Expr::Function {
                name: name.clone(),
                args: folded_args,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Property Validation & Attribute Override Mapping (`EXP-18`)
// ---------------------------------------------------------------------------

/// Property validator and logical-to-physical column mapper (`EXP-18`).
///
/// Supports catalog attribute overrides (renaming logical names to underlying store columns),
/// hidden attribute blocking, schema/ACL allowlist validation, and default geometry aliasing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertyMapper {
    /// If `Some`, only properties in this whitelist are permitted.
    pub allowed_properties: Option<BTreeSet<String>>,
    /// Properties explicitly hidden by catalog overrides or ACL column restrictions.
    pub hidden_properties: BTreeSet<String>,
    /// Mapping from exposed logical property name -> underlying physical column name.
    pub rename_map: BTreeMap<String, String>,
    /// Optional physical name of the default geometry column (maps `""`, `"geom"`, `"the_geom"`, etc.).
    pub default_geometry_column: Option<String>,
    /// Match property names case-insensitively when looking up allowlists/renames.
    pub case_insensitive: bool,
}

impl PropertyMapper {
    /// Build a strict mapper allowing only the keys of `column_map`, rewriting each to its physical column.
    #[must_use]
    pub fn from_column_map(column_map: BTreeMap<String, String>) -> Self {
        let allowed: BTreeSet<String> = column_map.keys().cloned().collect();
        Self {
            allowed_properties: Some(allowed),
            hidden_properties: BTreeSet::new(),
            rename_map: column_map,
            default_geometry_column: None,
            case_insensitive: false,
        }
    }

    /// Hide a property (blocks any filter referencing it).
    #[must_use]
    pub fn hide_property(mut self, name: impl Into<String>) -> Self {
        self.hidden_properties.insert(name.into());
        self
    }

    /// Register a logical-to-physical rename override (e.g. `display_name -> raw_col`).
    #[must_use]
    pub fn rename_property(
        mut self,
        logical_name: impl Into<String>,
        physical_column: impl Into<String>,
    ) -> Self {
        self.rename_map
            .insert(logical_name.into(), physical_column.into());
        self
    }

    /// Set the physical default geometry column name.
    #[must_use]
    pub fn with_default_geometry(mut self, geom_col: impl Into<String>) -> Self {
        self.default_geometry_column = Some(geom_col.into());
        self
    }

    /// Enable or disable case-insensitive property lookup.
    #[must_use]
    pub const fn with_case_insensitive(mut self, enabled: bool) -> Self {
        self.case_insensitive = enabled;
        self
    }

    /// Validate and resolve a single logical property name to its physical column name.
    pub fn resolve_property(&self, logical: &str) -> GsResult<String> {
        // Check hidden set first
        let is_hidden = if self.case_insensitive {
            self.hidden_properties
                .iter()
                .any(|h| h.eq_ignore_ascii_case(logical))
        } else {
            self.hidden_properties.contains(logical)
        };
        if is_hidden {
            return Err(GsError::Filter {
                message: format!("property '{logical}' is hidden and cannot be queried"),
            });
        }

        // Check default geometry aliases
        if let Some(ref geom_col) = self.default_geometry_column {
            if logical.is_empty()
                || crate::functions::DEFAULT_GEOM_PROPERTIES
                    .iter()
                    .any(|alias| !alias.is_empty() && alias.eq_ignore_ascii_case(logical))
            {
                // Still respect explicit rename or allowlist if logical itself is explicitly mapped
                if !self.rename_map.contains_key(logical)
                    && self
                        .allowed_properties
                        .as_ref()
                        .is_none_or(|set| !set.contains(logical))
                {
                    return Ok(geom_col.clone());
                }
            }
        }

        // Check allowlist
        if let Some(ref allowed) = self.allowed_properties {
            let found = if self.case_insensitive {
                allowed.iter().any(|a| a.eq_ignore_ascii_case(logical))
            } else {
                allowed.contains(logical)
            };
            if !found {
                return Err(GsError::Filter {
                    message: format!("unknown or unauthorized filter property '{logical}'"),
                });
            }
        }

        // Apply rename map if present
        if let Some(mapped) = self.lookup_rename(logical) {
            return Ok(mapped.to_owned());
        }
        Ok(logical.to_owned())
    }

    fn lookup_rename(&self, logical: &str) -> Option<&str> {
        if let Some(v) = self.rename_map.get(logical) {
            return Some(v.as_str());
        }
        if self.case_insensitive {
            return self
                .rename_map
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(logical))
                .map(|(_, v)| v.as_str());
        }
        None
    }

    /// Recursively validate all properties in `expr` and rewrite them to physical column names.
    pub fn map_expr(&self, expr: &Expr) -> GsResult<Expr> {
        match expr {
            Expr::Literal(_) | Expr::ResourceId(_) => Ok(expr.clone()),
            Expr::Property(name) => Ok(Expr::Property(self.resolve_property(name)?)),
            Expr::Not(e) => Ok(Expr::Not(Box::new(self.map_expr(e)?))),
            Expr::Neg(e) => Ok(Expr::Neg(Box::new(self.map_expr(e)?))),
            Expr::Binary { op, left, right } => Ok(Expr::Binary {
                op: *op,
                left: Box::new(self.map_expr(left)?),
                right: Box::new(self.map_expr(right)?),
            }),
            Expr::Like {
                expr: target,
                pattern,
                case_insensitive,
                escape,
            } => Ok(Expr::Like {
                expr: Box::new(self.map_expr(target)?),
                pattern: pattern.clone(),
                case_insensitive: *case_insensitive,
                escape: *escape,
            }),
            Expr::Between {
                expr: target,
                low,
                high,
                negated,
            } => Ok(Expr::Between {
                expr: Box::new(self.map_expr(target)?),
                low: Box::new(self.map_expr(low)?),
                high: Box::new(self.map_expr(high)?),
                negated: *negated,
            }),
            Expr::InList {
                expr: target,
                items,
                negated,
            } => Ok(Expr::InList {
                expr: Box::new(self.map_expr(target)?),
                items: items
                    .iter()
                    .map(|i| self.map_expr(i))
                    .collect::<GsResult<_>>()?,
                negated: *negated,
            }),
            Expr::IsNull {
                expr: target,
                negated,
            } => Ok(Expr::IsNull {
                expr: Box::new(self.map_expr(target)?),
                negated: *negated,
            }),
            Expr::Spatial {
                op,
                left,
                right,
                distance,
                units,
            } => Ok(Expr::Spatial {
                op: *op,
                left: Box::new(self.map_expr(left)?),
                right: Box::new(self.map_expr(right)?),
                distance: *distance,
                units: units.clone(),
            }),
            Expr::Temporal { op, left, right } => Ok(Expr::Temporal {
                op: *op,
                left: Box::new(self.map_expr(left)?),
                right: Box::new(self.map_expr(right)?),
            }),
            Expr::Array { op, left, right } => Ok(Expr::Array {
                op: *op,
                left: Box::new(self.map_expr(left)?),
                right: Box::new(self.map_expr(right)?),
            }),
            Expr::Function { name, args } => Ok(Expr::Function {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|a| self.map_expr(a))
                    .collect::<GsResult<_>>()?,
            }),
        }
    }
}
