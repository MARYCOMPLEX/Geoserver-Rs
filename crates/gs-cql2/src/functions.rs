//! Extensible function registry for CQL2/FES/SLD expression evaluation (`EXP-13`).
//!
//! Includes built-in string, math, date/temporal, geometry, conditional (`if_then_else`,
//! `coalesce`, `nullif`, `case`, `recode`, `categorize`, `interpolate`), type conversion,
//! and runtime environment (`env('key', default)`, `id()`) functions.

use crate::ast::Literal;
use crate::geom::{
    format_wkt, geometry_bbox, geometry_distance, literal_to_geometry, make_interval,
    parse_date_literal, parse_interval_bound, parse_timestamp_literal, parse_wkt,
};
use chrono::{Datelike, Timelike, Utc};
use geo::{Area, Centroid, Euclidean, Length, Validation};
use geo_types::Geometry;
use gs_kernel::{GsError, GsResult};
use regex::RegexBuilder;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// Default geometry attribute aliases resolved against `EvalContext::geometry`.
pub const DEFAULT_GEOM_PROPERTIES: &[&str] =
    &["", "geom", "the_geom", "geometry", "shape", "wkb_geometry"];

/// Evaluation context passed to the in-memory evaluator and function handlers (`EXP-14`).
#[derive(Debug, Clone)]
pub struct EvalContext<'a> {
    /// Feature attribute values keyed by property name.
    pub properties: &'a BTreeMap<String, Literal>,
    /// Optional default feature geometry.
    pub geometry: Option<&'a Geometry<f64>>,
    /// Optional feature identifier (used by `ResourceId` and `id()`).
    pub feature_id: Option<&'a str>,
    /// Runtime environment variables (e.g., WMS `ENV=key:val;...`, used by `env()`).
    pub env: &'a BTreeMap<String, Literal>,
    /// Property names treated as aliases for the default feature geometry when absent from `properties`.
    pub geometry_aliases: &'a [&'a str],
}

impl<'a> EvalContext<'a> {
    /// Create a minimal evaluation context with properties and optional geometry.
    #[must_use]
    pub fn new(
        properties: &'a BTreeMap<String, Literal>,
        geometry: Option<&'a Geometry<f64>>,
        env: &'a BTreeMap<String, Literal>,
    ) -> Self {
        Self {
            properties,
            geometry,
            feature_id: None,
            env,
            geometry_aliases: DEFAULT_GEOM_PROPERTIES,
        }
    }

    /// Attach a feature ID to the context.
    #[must_use]
    pub const fn with_feature_id(mut self, fid: &'a str) -> Self {
        self.feature_id = Some(fid);
        self
    }

    /// Resolve a property name against `properties` or fall back to `geometry` aliases.
    #[must_use]
    pub fn resolve_property(&self, name: &str) -> Literal {
        if let Some(val) = self.properties.get(name) {
            return val.clone();
        }
        if let Some(geom) = self.geometry {
            if self
                .geometry_aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
            {
                return Literal::Geometry(geom.clone());
            }
        }
        Literal::Null
    }
}

/// Function handler closure type.
pub type FunctionHandler =
    Arc<dyn Fn(&[Literal], &EvalContext<'_>) -> GsResult<Literal> + Send + Sync>;

/// Metadata describing a registered expression function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionMeta {
    pub name: String,
    pub min_args: usize,
    pub max_args: Option<usize>,
    /// `false` for runtime-dependent functions such as `env()`, `now()`, `id()`.
    pub deterministic: bool,
    pub category: &'static str,
}

#[derive(Clone)]
struct RegisteredFunction {
    meta: FunctionMeta,
    handler: FunctionHandler,
}

/// Extensible thread-safe registry of expression functions (`EXP-13`).
#[derive(Clone)]
pub struct FunctionRegistry {
    functions: BTreeMap<String, RegisteredFunction>,
}

impl fmt::Debug for FunctionRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FunctionRegistry")
            .field("count", &self.functions.len())
            .field("names", &self.functions.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Default for FunctionRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl FunctionRegistry {
    /// Create an empty registry.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            functions: BTreeMap::new(),
        }
    }

    /// Create a registry populated with all standard string, math, date, geometry,
    /// conditional, and environment functions.
    #[must_use]
    pub fn with_builtins() -> Self {
        let mut reg = Self::empty();
        register_string_functions(&mut reg);
        register_math_functions(&mut reg);
        register_date_functions(&mut reg);
        register_geometry_functions(&mut reg);
        register_conditional_functions(&mut reg);
        register_env_and_conversion_functions(&mut reg);
        reg
    }

    /// Register or override a function (lookup is case-insensitive).
    pub fn register<F>(
        &mut self,
        name: impl Into<String>,
        min_args: usize,
        max_args: Option<usize>,
        deterministic: bool,
        category: &'static str,
        handler: F,
    ) where
        F: Fn(&[Literal], &EvalContext<'_>) -> GsResult<Literal> + Send + Sync + 'static,
    {
        let canonical = name.into().to_ascii_lowercase();
        let entry = RegisteredFunction {
            meta: FunctionMeta {
                name: canonical.clone(),
                min_args,
                max_args,
                deterministic,
                category,
            },
            handler: Arc::new(handler),
        };
        self.functions.insert(canonical, entry);
    }

    /// Register an alias pointing to an already-registered function.
    pub fn register_alias(&mut self, alias: impl Into<String>, target: &str) {
        let key = target.to_ascii_lowercase();
        if let Some(existing) = self.functions.get(&key).cloned() {
            let alias_lower = alias.into().to_ascii_lowercase();
            let mut aliased = existing;
            aliased.meta.name = alias_lower.clone();
            self.functions.insert(alias_lower, aliased);
        }
    }

    /// Query metadata for a function by name (case-insensitive).
    #[must_use]
    pub fn get_meta(&self, name: &str) -> Option<&FunctionMeta> {
        self.functions
            .get(&name.to_ascii_lowercase())
            .map(|f| &f.meta)
    }

    /// Check whether a function is deterministic (safe for constant folding).
    #[must_use]
    pub fn is_deterministic(&self, name: &str) -> bool {
        self.get_meta(name).is_some_and(|m| m.deterministic)
    }

    /// Return all registered function names.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.functions.keys().map(String::as_str).collect()
    }

    /// Invoke a registered function with evaluated arguments.
    pub fn invoke(&self, name: &str, args: &[Literal], ctx: &EvalContext<'_>) -> GsResult<Literal> {
        let key = name.to_ascii_lowercase();
        let func = self.functions.get(&key).ok_or_else(|| GsError::Filter {
            message: format!("unknown filter function '{name}'"),
        })?;
        if args.len() < func.meta.min_args {
            return Err(GsError::Filter {
                message: format!(
                    "function '{name}' requires at least {} argument(s), got {}",
                    func.meta.min_args,
                    args.len()
                ),
            });
        }
        if let Some(max) = func.meta.max_args {
            if args.len() > max {
                return Err(GsError::Filter {
                    message: format!(
                        "function '{name}' accepts at most {max} argument(s), got {}",
                        args.len()
                    ),
                });
            }
        }
        (func.handler)(args, ctx)
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn literal_to_display_string(lit: &Literal) -> String {
    match lit {
        Literal::Null => String::new(),
        Literal::Bool(b) => b.to_string(),
        Literal::Int(i) => i.to_string(),
        Literal::Float(f) => f.to_string(),
        Literal::String(s) => s.clone(),
        Literal::Date(d) => d.format("%Y-%m-%d").to_string(),
        Literal::Timestamp(dt) => dt.to_rfc3339(),
        Literal::Interval { start, end } => {
            let s = start.map_or_else(|| "..".to_owned(), |d| d.to_rfc3339());
            let e = end.map_or_else(|| "..".to_owned(), |d| d.to_rfc3339());
            format!("{s}/{e}")
        }
        Literal::BBox(b) => format!("BBOX({}, {}, {}, {})", b.min_x, b.min_y, b.max_x, b.max_y),
        Literal::Geometry(g) => format_wkt(g),
        Literal::Array(items) => {
            let parts: Vec<String> = items.iter().map(literal_to_display_string).collect();
            format!("[{}]", parts.join(", "))
        }
    }
}

fn require_string(arg: &Literal, fn_name: &str) -> GsResult<Option<String>> {
    match arg {
        Literal::Null => Ok(None),
        Literal::String(s) => Ok(Some(s.clone())),
        other => Err(GsError::Filter {
            message: format!("function '{fn_name}' expects string argument, got {other:?}"),
        }),
    }
}

fn require_f64(arg: &Literal, fn_name: &str) -> GsResult<Option<f64>> {
    match arg {
        Literal::Null => Ok(None),
        Literal::Int(i) => Ok(Some(*i as f64)),
        Literal::Float(f) => Ok(Some(*f)),
        Literal::String(s) => s
            .trim()
            .parse::<f64>()
            .map(Some)
            .map_err(|_| GsError::Filter {
                message: format!("function '{fn_name}' cannot coerce '{s}' to number"),
            }),
        other => Err(GsError::Filter {
            message: format!("function '{fn_name}' expects numeric argument, got {other:?}"),
        }),
    }
}

fn fold_accents(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'A',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ø' => 'O',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
            'ñ' => 'n',
            'Ñ' => 'N',
            'ç' => 'c',
            'Ç' => 'C',
            'ý' | 'ÿ' => 'y',
            'Ý' => 'Y',
            other => other,
        })
        .collect()
}

fn geometry_length(geom: &Geometry<f64>) -> f64 {
    match geom {
        Geometry::Point(_) | Geometry::MultiPoint(_) => 0.0,
        Geometry::Line(l) => Euclidean.length(l),
        Geometry::LineString(ls) => Euclidean.length(ls),
        Geometry::MultiLineString(mls) => Euclidean.length(mls),
        Geometry::Polygon(p) => {
            Euclidean.length(p.exterior())
                + p.interiors()
                    .iter()
                    .map(|r| Euclidean.length(r))
                    .sum::<f64>()
        }
        Geometry::Rect(r) => geometry_length(&Geometry::Polygon(r.to_polygon())),
        Geometry::Triangle(t) => geometry_length(&Geometry::Polygon(t.to_polygon())),
        Geometry::MultiPolygon(mp) => {
            mp.0.iter()
                .map(|p| geometry_length(&Geometry::Polygon(p.clone())))
                .sum()
        }
        Geometry::GeometryCollection(gc) => gc.0.iter().map(geometry_length).sum(),
    }
}

fn geometry_num_points(geom: &Geometry<f64>) -> usize {
    match geom {
        Geometry::Point(_) => 1,
        Geometry::Line(_) => 2,
        Geometry::Triangle(_) => 3,
        Geometry::Rect(_) => 4,
        Geometry::LineString(ls) => ls.0.len(),
        Geometry::Polygon(p) => {
            p.exterior().0.len() + p.interiors().iter().map(|r| r.0.len()).sum::<usize>()
        }
        Geometry::MultiPoint(mp) => mp.0.len(),
        Geometry::MultiLineString(mls) => mls.0.iter().map(|l| l.0.len()).sum(),
        Geometry::MultiPolygon(mp) => {
            mp.0.iter()
                .map(|p| geometry_num_points(&Geometry::Polygon(p.clone())))
                .sum()
        }
        Geometry::GeometryCollection(gc) => gc.0.iter().map(geometry_num_points).sum(),
    }
}

fn geometry_is_empty(geom: &Geometry<f64>) -> bool {
    match geom {
        Geometry::Point(_) | Geometry::Line(_) | Geometry::Rect(_) | Geometry::Triangle(_) => false,
        Geometry::LineString(ls) => ls.0.is_empty(),
        Geometry::Polygon(p) => p.exterior().0.is_empty(),
        Geometry::MultiPoint(mp) => mp.0.is_empty(),
        Geometry::MultiLineString(mls) => mls.0.is_empty(),
        Geometry::MultiPolygon(mp) => mp.0.is_empty(),
        Geometry::GeometryCollection(gc) => gc.0.is_empty(),
    }
}

fn geometry_type_name(geom: &Geometry<f64>) -> &'static str {
    match geom {
        Geometry::Point(_) => "Point",
        Geometry::Line(_) | Geometry::LineString(_) => "LineString",
        Geometry::Polygon(_) | Geometry::Rect(_) | Geometry::Triangle(_) => "Polygon",
        Geometry::MultiPoint(_) => "MultiPoint",
        Geometry::MultiLineString(_) => "MultiLineString",
        Geometry::MultiPolygon(_) => "MultiPolygon",
        Geometry::GeometryCollection(_) => "GeometryCollection",
    }
}

// ---------------------------------------------------------------------------
// Category Registrations
// ---------------------------------------------------------------------------

fn register_string_functions(reg: &mut FunctionRegistry) {
    reg.register("lower", 1, Some(1), true, "string", |args, _| {
        Ok(match require_string(&args[0], "lower")? {
            Some(s) => Literal::String(s.to_lowercase()),
            None => Literal::Null,
        })
    });
    reg.register_alias("str_to_lower", "lower");
    reg.register_alias("strtolowercase", "lower");
    reg.register_alias("lcase", "lower");
    reg.register_alias("casei", "lower");

    reg.register("upper", 1, Some(1), true, "string", |args, _| {
        Ok(match require_string(&args[0], "upper")? {
            Some(s) => Literal::String(s.to_uppercase()),
            None => Literal::Null,
        })
    });
    reg.register_alias("str_to_upper", "upper");
    reg.register_alias("strtouppercase", "upper");
    reg.register_alias("ucase", "upper");

    reg.register("accenti", 1, Some(1), true, "string", |args, _| {
        Ok(match require_string(&args[0], "accenti")? {
            Some(s) => Literal::String(fold_accents(&s)),
            None => Literal::Null,
        })
    });

    reg.register("length", 1, Some(1), true, "string", |args, _| {
        Ok(match &args[0] {
            Literal::Null => Literal::Null,
            Literal::String(s) => Literal::Int(s.chars().count() as i64),
            Literal::Array(items) => Literal::Int(items.len() as i64),
            Literal::Geometry(g) => Literal::Float(geometry_length(g)),
            other => {
                return Err(GsError::Filter {
                    message: format!("length() unsupported for {other:?}"),
                });
            }
        })
    });
    reg.register_alias("str_length", "length");
    reg.register_alias("strlength", "length");
    reg.register_alias("char_length", "length");

    reg.register("trim", 1, Some(1), true, "string", |args, _| {
        Ok(match require_string(&args[0], "trim")? {
            Some(s) => Literal::String(s.trim().to_owned()),
            None => Literal::Null,
        })
    });
    reg.register_alias("str_trim", "trim");
    reg.register_alias("strtrim", "trim");

    reg.register("ltrim", 1, Some(1), true, "string", |args, _| {
        Ok(match require_string(&args[0], "ltrim")? {
            Some(s) => Literal::String(s.trim_start().to_owned()),
            None => Literal::Null,
        })
    });
    reg.register("rtrim", 1, Some(1), true, "string", |args, _| {
        Ok(match require_string(&args[0], "rtrim")? {
            Some(s) => Literal::String(s.trim_end().to_owned()),
            None => Literal::Null,
        })
    });

    reg.register("concat", 1, None, true, "string", |args, _| {
        let mut out = String::new();
        for a in args {
            if !a.is_null() {
                out.push_str(&literal_to_display_string(a));
            }
        }
        Ok(Literal::String(out))
    });
    reg.register_alias("str_concat", "concat");
    reg.register_alias("strconcat", "concat");
    reg.register_alias("concatenate", "concat");

    reg.register("substring", 2, Some(3), true, "string", |args, _| {
        let Some(s) = require_string(&args[0], "substring")? else {
            return Ok(Literal::Null);
        };
        let Some(start_raw) = require_f64(&args[1], "substring")? else {
            return Ok(Literal::Null);
        };
        // 1-based SQL/CQL substring start; negative or 0 clamped to 0
        let chars: Vec<char> = s.chars().collect();
        let start_idx = if start_raw <= 1.0 {
            0usize
        } else {
            (start_raw as usize).saturating_sub(1)
        };
        if start_idx >= chars.len() {
            return Ok(Literal::String(String::new()));
        }
        let slice = if args.len() == 3 {
            let Some(len_raw) = require_f64(&args[2], "substring")? else {
                return Ok(Literal::Null);
            };
            let take_len = if len_raw <= 0.0 { 0 } else { len_raw as usize };
            let end_idx = start_idx.saturating_add(take_len).min(chars.len());
            &chars[start_idx..end_idx]
        } else {
            &chars[start_idx..]
        };
        Ok(Literal::String(slice.iter().collect()))
    });
    reg.register_alias("substr", "substring");
    reg.register_alias("str_substring", "substring");

    reg.register("replace", 3, Some(3), true, "string", |args, _| {
        let (Some(s), Some(from), Some(to)) = (
            require_string(&args[0], "replace")?,
            require_string(&args[1], "replace")?,
            require_string(&args[2], "replace")?,
        ) else {
            return Ok(Literal::Null);
        };
        Ok(Literal::String(s.replace(&from, &to)))
    });
    reg.register_alias("str_replace", "replace");
    reg.register_alias("strreplace", "replace");

    reg.register("starts_with", 2, Some(2), true, "string", |args, _| {
        let (Some(s), Some(pfx)) = (
            require_string(&args[0], "starts_with")?,
            require_string(&args[1], "starts_with")?,
        ) else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Bool(s.starts_with(&pfx)))
    });
    reg.register_alias("str_starts_with", "starts_with");
    reg.register_alias("strstartswith", "starts_with");

    reg.register("ends_with", 2, Some(2), true, "string", |args, _| {
        let (Some(s), Some(sfx)) = (
            require_string(&args[0], "ends_with")?,
            require_string(&args[1], "ends_with")?,
        ) else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Bool(s.ends_with(&sfx)))
    });
    reg.register_alias("str_ends_with", "ends_with");
    reg.register_alias("strendswith", "ends_with");

    reg.register("str_index_of", 2, Some(2), true, "string", |args, _| {
        let (Some(s), Some(needle)) = (
            require_string(&args[0], "str_index_of")?,
            require_string(&args[1], "str_index_of")?,
        ) else {
            return Ok(Literal::Null);
        };
        let pos = s
            .find(&needle)
            .map_or(-1i64, |byte_idx| s[..byte_idx].chars().count() as i64);
        Ok(Literal::Int(pos))
    });
    reg.register_alias("strindexof", "str_index_of");

    reg.register("str_matches", 2, Some(2), true, "string", |args, _| {
        let (Some(s), Some(pat)) = (
            require_string(&args[0], "str_matches")?,
            require_string(&args[1], "str_matches")?,
        ) else {
            return Ok(Literal::Null);
        };
        if pat.len() > 1024 {
            return Err(GsError::Filter {
                message: "str_matches regex pattern exceeds 1024-byte safety cap".to_owned(),
            });
        }
        let re = RegexBuilder::new(&pat)
            .size_limit(1 << 20)
            .build()
            .map_err(|e| GsError::Filter {
                message: format!("invalid regex in str_matches: {e}"),
            })?;
        Ok(Literal::Bool(re.is_match(&s)))
    });
    reg.register_alias("strmatches", "str_matches");

    reg.register("str_capitalize", 1, Some(1), true, "string", |args, _| {
        let Some(s) = require_string(&args[0], "str_capitalize")? else {
            return Ok(Literal::Null);
        };
        let mut out = String::with_capacity(s.len());
        let mut cap_next = true;
        for ch in s.chars() {
            if ch.is_whitespace() {
                cap_next = true;
                out.push(ch);
            } else if cap_next {
                for up in ch.to_uppercase() {
                    out.push(up);
                }
                cap_next = false;
            } else {
                for lo in ch.to_lowercase() {
                    out.push(lo);
                }
            }
        }
        Ok(Literal::String(out))
    });
}

fn register_math_functions(reg: &mut FunctionRegistry) {
    reg.register("abs", 1, Some(1), true, "math", |args, _| match &args[0] {
        Literal::Null => Ok(Literal::Null),
        Literal::Int(i) => i
            .checked_abs()
            .map(Literal::Int)
            .ok_or_else(|| GsError::Filter {
                message: "integer overflow in abs()".to_owned(),
            }),
        Literal::Float(f) => Ok(Literal::Float(f.abs())),
        other => Err(GsError::Filter {
            message: format!("abs() expects numeric argument, got {other:?}"),
        }),
    });

    reg.register("ceil", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "ceil")? {
            Some(v) => Literal::Float(v.ceil()),
            None => Literal::Null,
        })
    });
    reg.register("floor", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "floor")? {
            Some(v) => Literal::Float(v.floor()),
            None => Literal::Null,
        })
    });
    reg.register("round", 1, Some(2), true, "math", |args, _| {
        let Some(v) = require_f64(&args[0], "round")? else {
            return Ok(Literal::Null);
        };
        if args.len() == 2 {
            let Some(digits) = require_f64(&args[1], "round")? else {
                return Ok(Literal::Null);
            };
            let factor = 10f64.powi(digits.clamp(-12.0, 12.0) as i32);
            Ok(Literal::Float((v * factor).round() / factor))
        } else {
            Ok(Literal::Float(v.round()))
        }
    });
    reg.register("trunc", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "trunc")? {
            Some(v) => Literal::Float(v.trunc()),
            None => Literal::Null,
        })
    });
    reg.register("sqrt", 1, Some(1), true, "math", |args, _| {
        let Some(v) = require_f64(&args[0], "sqrt")? else {
            return Ok(Literal::Null);
        };
        if v < 0.0 {
            return Err(GsError::Filter {
                message: format!("sqrt() domain error on negative number {v}"),
            });
        }
        Ok(Literal::Float(v.sqrt()))
    });
    reg.register("pow", 2, Some(2), true, "math", |args, _| {
        let (Some(a), Some(b)) = (require_f64(&args[0], "pow")?, require_f64(&args[1], "pow")?)
        else {
            return Ok(Literal::Null);
        };
        let r = a.powf(b);
        if !r.is_finite() {
            return Err(GsError::Filter {
                message: format!("pow({a}, {b}) produced non-finite result"),
            });
        }
        Ok(Literal::Float(r))
    });
    reg.register_alias("power", "pow");

    reg.register("exp", 1, Some(1), true, "math", |args, _| {
        let Some(v) = require_f64(&args[0], "exp")? else {
            return Ok(Literal::Null);
        };
        let r = v.exp();
        if !r.is_finite() {
            return Err(GsError::Filter {
                message: format!("exp({v}) overflowed"),
            });
        }
        Ok(Literal::Float(r))
    });
    reg.register("ln", 1, Some(1), true, "math", |args, _| {
        let Some(v) = require_f64(&args[0], "ln")? else {
            return Ok(Literal::Null);
        };
        if v <= 0.0 {
            return Err(GsError::Filter {
                message: format!("ln() domain error on {v}"),
            });
        }
        Ok(Literal::Float(v.ln()))
    });
    reg.register("log10", 1, Some(1), true, "math", |args, _| {
        let Some(v) = require_f64(&args[0], "log10")? else {
            return Ok(Literal::Null);
        };
        if v <= 0.0 {
            return Err(GsError::Filter {
                message: format!("log10() domain error on {v}"),
            });
        }
        Ok(Literal::Float(v.log10()))
    });
    reg.register_alias("log", "log10");

    reg.register("sin", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "sin")? {
            Some(v) => Literal::Float(v.sin()),
            None => Literal::Null,
        })
    });
    reg.register("cos", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "cos")? {
            Some(v) => Literal::Float(v.cos()),
            None => Literal::Null,
        })
    });
    reg.register("tan", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "tan")? {
            Some(v) => Literal::Float(v.tan()),
            None => Literal::Null,
        })
    });
    reg.register("asin", 1, Some(1), true, "math", |args, _| {
        let Some(v) = require_f64(&args[0], "asin")? else {
            return Ok(Literal::Null);
        };
        if !(-1.0..=1.0).contains(&v) {
            return Err(GsError::Filter {
                message: format!("asin() domain error on {v}"),
            });
        }
        Ok(Literal::Float(v.asin()))
    });
    reg.register("acos", 1, Some(1), true, "math", |args, _| {
        let Some(v) = require_f64(&args[0], "acos")? else {
            return Ok(Literal::Null);
        };
        if !(-1.0..=1.0).contains(&v) {
            return Err(GsError::Filter {
                message: format!("acos() domain error on {v}"),
            });
        }
        Ok(Literal::Float(v.acos()))
    });
    reg.register("atan", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "atan")? {
            Some(v) => Literal::Float(v.atan()),
            None => Literal::Null,
        })
    });
    reg.register("atan2", 2, Some(2), true, "math", |args, _| {
        let (Some(y), Some(x)) = (
            require_f64(&args[0], "atan2")?,
            require_f64(&args[1], "atan2")?,
        ) else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Float(y.atan2(x)))
    });
    reg.register("to_radians", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "to_radians")? {
            Some(v) => Literal::Float(v.to_radians()),
            None => Literal::Null,
        })
    });
    reg.register("to_degrees", 1, Some(1), true, "math", |args, _| {
        Ok(match require_f64(&args[0], "to_degrees")? {
            Some(v) => Literal::Float(v.to_degrees()),
            None => Literal::Null,
        })
    });
    reg.register("pi", 0, Some(0), true, "math", |_, _| {
        Ok(Literal::Float(std::f64::consts::PI))
    });
    reg.register("min", 2, None, true, "math", |args, _| {
        let mut best: Option<f64> = None;
        for a in args {
            let Some(v) = require_f64(a, "min")? else {
                return Ok(Literal::Null);
            };
            best = Some(best.map_or(v, |b| b.min(v)));
        }
        Ok(best.map_or(Literal::Null, Literal::Float))
    });
    reg.register("max", 2, None, true, "math", |args, _| {
        let mut best: Option<f64> = None;
        for a in args {
            let Some(v) = require_f64(a, "max")? else {
                return Ok(Literal::Null);
            };
            best = Some(best.map_or(v, |b| b.max(v)));
        }
        Ok(best.map_or(Literal::Null, Literal::Float))
    });
    reg.register("clamp", 3, Some(3), true, "math", |args, _| {
        let (Some(v), Some(lo), Some(hi)) = (
            require_f64(&args[0], "clamp")?,
            require_f64(&args[1], "clamp")?,
            require_f64(&args[2], "clamp")?,
        ) else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Float(v.clamp(lo.min(hi), lo.max(hi))))
    });
}

fn extract_datetime(arg: &Literal, fn_name: &str) -> GsResult<Option<chrono::DateTime<Utc>>> {
    match arg {
        Literal::Null => Ok(None),
        Literal::Timestamp(dt) => Ok(Some(*dt)),
        Literal::Date(d) => {
            let naive = d.and_hms_opt(0, 0, 0).expect("valid midnight");
            Ok(Some(chrono::DateTime::from_naive_utc_and_offset(
                naive, Utc,
            )))
        }
        Literal::String(s) => parse_timestamp_literal(s).map(Some),
        other => Err(GsError::Filter {
            message: format!("function '{fn_name}' expects date/timestamp, got {other:?}"),
        }),
    }
}

fn register_date_functions(reg: &mut FunctionRegistry) {
    reg.register("now", 0, Some(0), false, "date", |_, _| {
        Ok(Literal::Timestamp(Utc::now()))
    });
    reg.register("date", 1, Some(1), true, "date", |args, _| match &args[0] {
        Literal::Null => Ok(Literal::Null),
        Literal::Date(d) => Ok(Literal::Date(*d)),
        Literal::Timestamp(dt) => Ok(Literal::Date(dt.date_naive())),
        Literal::String(s) => Ok(Literal::Date(parse_date_literal(s)?)),
        other => Err(GsError::Filter {
            message: format!("date() cannot parse {other:?}"),
        }),
    });
    reg.register(
        "timestamp",
        1,
        Some(1),
        true,
        "date",
        |args, _| match &args[0] {
            Literal::Null => Ok(Literal::Null),
            Literal::Timestamp(dt) => Ok(Literal::Timestamp(*dt)),
            Literal::Date(d) => {
                let naive = d.and_hms_opt(0, 0, 0).expect("valid midnight");
                Ok(Literal::Timestamp(
                    chrono::DateTime::from_naive_utc_and_offset(naive, Utc),
                ))
            }
            Literal::String(s) => Ok(Literal::Timestamp(parse_timestamp_literal(s)?)),
            other => Err(GsError::Filter {
                message: format!("timestamp() cannot parse {other:?}"),
            }),
        },
    );
    reg.register("interval", 2, Some(2), true, "date", |args, _| {
        let start = match &args[0] {
            Literal::Null => None,
            Literal::Timestamp(dt) => Some(*dt),
            Literal::Date(d) => Some(chrono::DateTime::from_naive_utc_and_offset(
                d.and_hms_opt(0, 0, 0).expect("valid midnight"),
                Utc,
            )),
            Literal::String(s) => parse_interval_bound(s, false)?,
            other => {
                return Err(GsError::Filter {
                    message: format!("interval() invalid start {other:?}"),
                });
            }
        };
        let end = match &args[1] {
            Literal::Null => None,
            Literal::Timestamp(dt) => Some(*dt),
            Literal::Date(d) => Some(chrono::DateTime::from_naive_utc_and_offset(
                d.and_hms_nano_opt(23, 59, 59, 999_999_999)
                    .expect("valid eod"),
                Utc,
            )),
            Literal::String(s) => parse_interval_bound(s, true)?,
            other => {
                return Err(GsError::Filter {
                    message: format!("interval() invalid end {other:?}"),
                });
            }
        };
        make_interval(start, end)
    });

    reg.register("year", 1, Some(1), true, "date", |args, _| {
        Ok(match extract_datetime(&args[0], "year")? {
            Some(dt) => Literal::Int(i64::from(dt.year())),
            None => Literal::Null,
        })
    });
    reg.register("month", 1, Some(1), true, "date", |args, _| {
        Ok(match extract_datetime(&args[0], "month")? {
            Some(dt) => Literal::Int(i64::from(dt.month())),
            None => Literal::Null,
        })
    });
    reg.register("day", 1, Some(1), true, "date", |args, _| {
        Ok(match extract_datetime(&args[0], "day")? {
            Some(dt) => Literal::Int(i64::from(dt.day())),
            None => Literal::Null,
        })
    });
    reg.register("hour", 1, Some(1), true, "date", |args, _| {
        Ok(match extract_datetime(&args[0], "hour")? {
            Some(dt) => Literal::Int(i64::from(dt.hour())),
            None => Literal::Null,
        })
    });
    reg.register("minute", 1, Some(1), true, "date", |args, _| {
        Ok(match extract_datetime(&args[0], "minute")? {
            Some(dt) => Literal::Int(i64::from(dt.minute())),
            None => Literal::Null,
        })
    });
    reg.register("second", 1, Some(1), true, "date", |args, _| {
        Ok(match extract_datetime(&args[0], "second")? {
            Some(dt) => Literal::Int(i64::from(dt.second())),
            None => Literal::Null,
        })
    });
    reg.register("date_format", 2, Some(2), true, "date", |args, _| {
        let Some(dt) = extract_datetime(&args[0], "date_format")? else {
            return Ok(Literal::Null);
        };
        let Some(fmt_str) = require_string(&args[1], "date_format")? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::String(dt.format(&fmt_str).to_string()))
    });
    reg.register("date_diff_seconds", 2, Some(2), true, "date", |args, _| {
        let (Some(a), Some(b)) = (
            extract_datetime(&args[0], "date_diff_seconds")?,
            extract_datetime(&args[1], "date_diff_seconds")?,
        ) else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Int((a - b).num_seconds()))
    });
}

fn register_geometry_functions(reg: &mut FunctionRegistry) {
    reg.register("area", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Float(g.unsigned_area()))
    });
    reg.register("geom_length", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Float(geometry_length(&g)))
    });
    reg.register_alias("perimeter", "geom_length");

    reg.register("centroid", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(match g.centroid() {
            Some(pt) => Literal::Geometry(Geometry::Point(pt)),
            None => Literal::Null,
        })
    });
    reg.register("envelope", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(match geometry_bbox(&g) {
            Some(b) => Literal::BBox(b),
            None => Literal::Null,
        })
    });
    reg.register("geometry_type", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::String(geometry_type_name(&g).to_owned()))
    });
    reg.register_alias("geometrytype", "geometry_type");

    reg.register("num_points", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Int(geometry_num_points(&g) as i64))
    });
    reg.register_alias("numpoints", "num_points");

    reg.register("is_empty", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Bool(geometry_is_empty(&g)))
    });
    reg.register("is_valid", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Bool(g.is_valid()))
    });
    reg.register("distance", 2, Some(2), true, "geometry", |args, _| {
        let (Some(g1), Some(g2)) = (
            literal_to_geometry(&args[0])?,
            literal_to_geometry(&args[1])?,
        ) else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Float(geometry_distance(&g1, &g2)))
    });
    reg.register("geom_from_wkt", 1, Some(1), true, "geometry", |args, _| {
        let Some(s) = require_string(&args[0], "geom_from_wkt")? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::Geometry(parse_wkt(&s)?))
    });
    reg.register("geom_to_wkt", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(Literal::String(format_wkt(&g)))
    });
    reg.register_alias("as_wkt", "geom_to_wkt");

    reg.register("get_x", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        match g {
            Geometry::Point(p) => Ok(Literal::Float(p.x())),
            _ => Err(GsError::Filter {
                message: "get_x() requires a Point geometry".to_owned(),
            }),
        }
    });
    reg.register_alias("x", "get_x");

    reg.register("get_y", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        match g {
            Geometry::Point(p) => Ok(Literal::Float(p.y())),
            _ => Err(GsError::Filter {
                message: "get_y() requires a Point geometry".to_owned(),
            }),
        }
    });
    reg.register_alias("y", "get_y");

    reg.register("min_x", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(geometry_bbox(&g).map_or(Literal::Null, |b| Literal::Float(b.min_x)))
    });
    reg.register("min_y", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(geometry_bbox(&g).map_or(Literal::Null, |b| Literal::Float(b.min_y)))
    });
    reg.register("max_x", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(geometry_bbox(&g).map_or(Literal::Null, |b| Literal::Float(b.max_x)))
    });
    reg.register("max_y", 1, Some(1), true, "geometry", |args, _| {
        let Some(g) = literal_to_geometry(&args[0])? else {
            return Ok(Literal::Null);
        };
        Ok(geometry_bbox(&g).map_or(Literal::Null, |b| Literal::Float(b.max_y)))
    });
}

fn register_conditional_functions(reg: &mut FunctionRegistry) {
    reg.register(
        "if_then_else",
        3,
        Some(3),
        true,
        "conditional",
        |args, _| {
            let truthy = matches!(args[0], Literal::Bool(true));
            Ok(if truthy {
                args[1].clone()
            } else {
                args[2].clone()
            })
        },
    );
    reg.register_alias("iff", "if_then_else");
    reg.register_alias("if", "if_then_else");

    reg.register("coalesce", 1, None, true, "conditional", |args, _| {
        for a in args {
            if !a.is_null() {
                return Ok(a.clone());
            }
        }
        Ok(Literal::Null)
    });

    reg.register("nullif", 2, Some(2), true, "conditional", |args, _| {
        if literals_loosely_equal(&args[0], &args[1]) {
            Ok(Literal::Null)
        } else {
            Ok(args[0].clone())
        }
    });

    // Searched CASE: args = [cond1, val1, cond2, val2, ..., (optional else)]
    reg.register("case", 2, None, true, "conditional", |args, _| {
        let mut i = 0;
        while i + 1 < args.len() {
            if matches!(args[i], Literal::Bool(true)) {
                return Ok(args[i + 1].clone());
            }
            i += 2;
        }
        if i < args.len() {
            Ok(args[i].clone())
        } else {
            Ok(Literal::Null)
        }
    });

    // SLD/SE Recode: (lookup_val, key1, out1, key2, out2, ..., [fallback])
    reg.register("recode", 3, None, true, "conditional", |args, _| {
        let needle = &args[0];
        let mut i = 1;
        while i + 1 < args.len() {
            if literals_loosely_equal(needle, &args[i]) {
                return Ok(args[i + 1].clone());
            }
            i += 2;
        }
        if i < args.len() {
            Ok(args[i].clone())
        } else {
            Ok(Literal::Null)
        }
    });

    // SLD/SE Categorize: (val, v0, t1, v1, t2, v2, ...)
    reg.register("categorize", 4, None, true, "conditional", |args, _| {
        let Some(v) = require_f64(&args[0], "categorize")? else {
            return Ok(Literal::Null);
        };
        let mut selected = args[1].clone();
        let mut i = 2;
        while i + 1 < args.len() {
            let Some(threshold) = require_f64(&args[i], "categorize")? else {
                return Ok(Literal::Null);
            };
            if v >= threshold {
                selected = args[i + 1].clone();
            } else {
                break;
            }
            i += 2;
        }
        Ok(selected)
    });

    // SLD/SE Linear Numeric Interpolate: (val, x1, y1, x2, y2, ...)
    reg.register("interpolate", 5, None, true, "conditional", |args, _| {
        if (args.len() - 1) % 2 != 0 {
            return Err(GsError::Filter {
                message: "interpolate() requires (val, x1, y1, x2, y2, ...) pairs".to_owned(),
            });
        }
        let Some(v) = require_f64(&args[0], "interpolate")? else {
            return Ok(Literal::Null);
        };
        let mut pts = Vec::new();
        let mut i = 1;
        while i + 1 < args.len() {
            let Some(x) = require_f64(&args[i], "interpolate")? else {
                return Ok(Literal::Null);
            };
            let Some(y) = require_f64(&args[i + 1], "interpolate")? else {
                return Ok(Literal::Null);
            };
            pts.push((x, y));
            i += 2;
        }
        if pts.is_empty() {
            return Ok(Literal::Null);
        }
        if v <= pts[0].0 {
            return Ok(Literal::Float(pts[0].1));
        }
        for w in pts.windows(2) {
            let (x0, y0) = w[0];
            let (x1, y1) = w[1];
            if v <= x1 {
                if (x1 - x0).abs() < f64::EPSILON {
                    return Ok(Literal::Float(y1));
                }
                let t = (v - x0) / (x1 - x0);
                return Ok(Literal::Float(y0 + t * (y1 - y0)));
            }
        }
        Ok(Literal::Float(pts[pts.len() - 1].1))
    });
}

fn register_env_and_conversion_functions(reg: &mut FunctionRegistry) {
    // env('key') or env('key', default) — non-deterministic!
    reg.register("env", 1, Some(2), false, "env", |args, ctx| {
        let Some(key) = require_string(&args[0], "env")? else {
            return Ok(args.get(1).cloned().unwrap_or(Literal::Null));
        };
        if let Some(val) = ctx.env.get(&key) {
            return Ok(val.clone());
        }
        Ok(args.get(1).cloned().unwrap_or(Literal::Null))
    });

    // Feature ID helper — non-deterministic!
    reg.register("id", 0, Some(0), false, "env", |_, ctx| {
        Ok(match ctx.feature_id {
            Some(fid) => Literal::String(fid.to_owned()),
            None => Literal::Null,
        })
    });

    // Dynamic array constructor
    reg.register("array", 0, None, true, "array", |args, _| {
        Ok(Literal::Array(args.to_vec()))
    });
    reg.register(
        "array_length",
        1,
        Some(1),
        true,
        "array",
        |args, _| match &args[0] {
            Literal::Null => Ok(Literal::Null),
            Literal::Array(items) => Ok(Literal::Int(items.len() as i64)),
            other => Err(GsError::Filter {
                message: format!("array_length() expects array, got {other:?}"),
            }),
        },
    );
    reg.register_alias("cardinality", "array_length");

    // Type conversions
    reg.register("to_string", 1, Some(1), true, "conversion", |args, _| {
        if args[0].is_null() {
            Ok(Literal::Null)
        } else {
            Ok(Literal::String(literal_to_display_string(&args[0])))
        }
    });
    reg.register_alias("str", "to_string");

    reg.register(
        "to_int",
        1,
        Some(1),
        true,
        "conversion",
        |args, _| match &args[0] {
            Literal::Null => Ok(Literal::Null),
            Literal::Int(i) => Ok(Literal::Int(*i)),
            Literal::Float(f) => Ok(Literal::Int(*f as i64)),
            Literal::Bool(b) => Ok(Literal::Int(i64::from(*b))),
            Literal::String(s) => {
                s.trim()
                    .parse::<i64>()
                    .map(Literal::Int)
                    .map_err(|_| GsError::Filter {
                        message: format!("to_int() cannot parse '{s}'"),
                    })
            }
            other => Err(GsError::Filter {
                message: format!("to_int() unsupported for {other:?}"),
            }),
        },
    );
    reg.register_alias("int", "to_int");

    reg.register("to_float", 1, Some(1), true, "conversion", |args, _| {
        Ok(match require_f64(&args[0], "to_float")? {
            Some(f) => Literal::Float(f),
            None => Literal::Null,
        })
    });
    reg.register_alias("double", "to_float");

    reg.register(
        "to_bool",
        1,
        Some(1),
        true,
        "conversion",
        |args, _| match &args[0] {
            Literal::Null => Ok(Literal::Null),
            Literal::Bool(b) => Ok(Literal::Bool(*b)),
            Literal::Int(i) => Ok(Literal::Bool(*i != 0)),
            Literal::Float(f) => Ok(Literal::Bool(*f != 0.0)),
            Literal::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "t" => Ok(Literal::Bool(true)),
                "false" | "0" | "no" | "f" => Ok(Literal::Bool(false)),
                _ => Err(GsError::Filter {
                    message: format!("to_bool() cannot parse '{s}'"),
                }),
            },
            other => Err(GsError::Filter {
                message: format!("to_bool() unsupported for {other:?}"),
            }),
        },
    );
}

/// Compare two literals for semantic equality (including `Int(5) == Float(5.0)`).
#[must_use]
pub fn literals_loosely_equal(a: &Literal, b: &Literal) -> bool {
    match (a, b) {
        (Literal::Int(x), Literal::Float(y)) => (*x as f64) == *y,
        (Literal::Float(x), Literal::Int(y)) => *x == (*y as f64),
        (Literal::Array(xs), Literal::Array(ys)) => {
            xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys.iter())
                    .all(|(x, y)| literals_loosely_equal(x, y))
        }
        _ => a == b,
    }
}
