//! Parameterized SQL compiler (`EXP-15`) and pushdown splitter (`EXP-19`).
//!
//! Security guarantee:
//! - ALL literal values (strings, numbers, booleans, dates, timestamps, WKT geometries,
//!   BBOX bounds, distances, LIKE patterns, escape chars, resource IDs, array values)
//!   are ALWAYS emitted as bound parameters (`$1..$n` for PostGIS, `?1..?n` for SQLite).
//! - User-controlled values are NEVER interpolated into SQL text.
//! - Column identifiers are strictly resolved through a whitelist `column_map` and
//!   validated against [`validate_sql_identifier`] before double-quoting.

use crate::ast::{ArrayOp, BinaryOp, CompiledSql, Expr, Literal, SpatialOp, SqlDialect, TemporalOp};
use crate::geom::{format_wkt, geometry_bbox, normalize_distance};
use gs_kernel::{BBox2D, GsError, GsResult};
use std::collections::{BTreeMap, BTreeSet};

/// Placeholder syntax style for SQL compilation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceholderStyle {
    /// PostgreSQL numbered parameters: `$1`, `$2`, ...
    DollarNumbered,
    /// SQLite numbered parameters: `?1`, `?2`, ...
    QuestionNumbered,
    /// Positional `?` parameters.
    QuestionPositional,
}

/// Optional GeoPackage R-tree index configuration for SQLite spatial BBOX pushdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpkgRtreeConfig {
    /// Name of the R-tree virtual table (e.g. `rtree_cities_geom`).
    pub rtree_table: String,
    /// Feature primary-key column in the base table (e.g. `fid`).
    pub id_column: String,
    /// Geometry column name indexed by this R-tree (e.g. `geom`).
    pub geom_column: String,
}

/// Target store capabilities guiding [`split_pushdown`] and [`compile_sql_with_config`] (`EXP-19`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlCompilerConfig {
    pub dialect: SqlDialect,
    pub placeholder_style: PlaceholderStyle,
    /// Optional PostGIS SRID bound into `ST_GeomFromText($1, $2)` and `ST_MakeEnvelope(..., $5)`.
    pub srid: Option<i32>,
    /// Whether native spatial SQL functions (`ST_*`) are available.
    pub supports_spatial: bool,
    /// Whether native PostgreSQL array operators (`@>`, `<@`, `&&`) are available.
    pub supports_arrays: bool,
    /// Whether `POWER(a, b)` is available.
    pub supports_pow: bool,
    /// Optional primary-key column for pushing down `Expr::ResourceId`.
    pub resource_id_column: Option<String>,
    /// Optional GeoPackage R-tree index configuration for SQLite BBOX pre-filtering.
    pub gpkg_rtree: Option<GpkgRtreeConfig>,
    /// Whitelist of lowercase function names allowed to compile into SQL.
    pub pushable_functions: BTreeSet<String>,
}

impl SqlCompilerConfig {
    /// Construct default configuration for a [`SqlDialect`].
    #[must_use]
    pub fn for_dialect(dialect: SqlDialect) -> Self {
        let mut fns: BTreeSet<String> = [
            "lower",
            "str_to_lower",
            "casei",
            "upper",
            "str_to_upper",
            "length",
            "str_length",
            "char_length",
            "trim",
            "str_trim",
            "ltrim",
            "rtrim",
            "replace",
            "str_replace",
            "substring",
            "substr",
            "str_substring",
            "abs",
            "round",
            "coalesce",
            "nullif",
        ]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();

        match dialect {
            SqlDialect::PostGis => {
                for extra in [
                    "concat",
                    "str_concat",
                    "ceil",
                    "floor",
                    "sqrt",
                    "pow",
                    "power",
                    "exp",
                    "ln",
                    "log10",
                    "sin",
                    "cos",
                    "tan",
                    "area",
                    "centroid",
                    "distance",
                    "geometry_type",
                    "num_points",
                    "is_empty",
                    "is_valid",
                ] {
                    fns.insert(extra.to_owned());
                }
                Self {
                    dialect,
                    placeholder_style: PlaceholderStyle::DollarNumbered,
                    srid: None,
                    supports_spatial: true,
                    supports_arrays: true,
                    supports_pow: true,
                    resource_id_column: None,
                    gpkg_rtree: None,
                    pushable_functions: fns,
                }
            }
            SqlDialect::SqliteGeoPackage => Self {
                dialect,
                placeholder_style: PlaceholderStyle::QuestionNumbered,
                srid: None,
                supports_spatial: false,
                supports_arrays: false,
                supports_pow: false,
                resource_id_column: None,
                gpkg_rtree: None,
                pushable_functions: fns,
            },
        }
    }

    /// Set PostGIS SRID for spatial literal construction.
    #[must_use]
    pub const fn with_srid(mut self, srid: i32) -> Self {
        self.srid = Some(srid);
        self
    }

    /// Configure primary key column for `ResourceId` pushdown.
    #[must_use]
    pub fn with_resource_id_column(mut self, col: impl Into<String>) -> Self {
        self.resource_id_column = Some(col.into());
        self
    }

    /// Configure a GeoPackage R-tree table for SQLite spatial BBOX pushdown.
    #[must_use]
    pub fn with_gpkg_rtree(mut self, cfg: GpkgRtreeConfig) -> Self {
        self.gpkg_rtree = Some(cfg);
        self
    }

    /// Override placeholder style (e.g. positional `?`).
    #[must_use]
    pub const fn with_placeholder_style(mut self, style: PlaceholderStyle) -> Self {
        self.placeholder_style = style;
        self
    }
}

/// Result of splitting an expression into SQL-pushable and in-memory residual halves (`EXP-19`).
#[derive(Debug, Clone, PartialEq)]
pub struct PushdownPlan {
    /// Conjunctive subset guaranteed safe to execute in SQL.
    pub pushdown: Option<Expr>,
    /// Remainder that must be evaluated in memory against fetched features.
    pub residual: Option<Expr>,
}

/// Strictly validate a SQL identifier (single `col` or qualified `table.col`) to prevent SQLi.
pub fn validate_sql_identifier(ident: &str) -> GsResult<()> {
    if ident.is_empty() || ident.len() > 128 {
        return Err(GsError::Filter {
            message: format!("invalid SQL identifier length for '{ident}'"),
        });
    }
    let segments: Vec<&str> = ident.split('.').collect();
    if segments.len() > 2 {
        return Err(GsError::Filter {
            message: format!("SQL identifier '{ident}' has too many dot segments"),
        });
    }
    for seg in segments {
        let bytes = seg.as_bytes();
        if bytes.is_empty() || !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
            return Err(GsError::Filter {
                message: format!("unsafe SQL identifier segment '{seg}' in '{ident}'"),
            });
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            return Err(GsError::Filter {
                message: format!("unsafe character in SQL identifier '{ident}'"),
            });
        }
    }
    Ok(())
}

fn quote_sql_identifier(ident: &str) -> GsResult<String> {
    validate_sql_identifier(ident)?;
    let parts: Vec<String> = ident.split('.').map(|seg| format!("\"{seg}\"")).collect();
    Ok(parts.join("."))
}

/// Split an [`Expr`] into `(pushdown, residual)` according to target capabilities (`EXP-19`).
///
/// Guarantees exact semantic equivalence: evaluating `pushdown` in SQL followed by `residual`
/// in memory yields the exact same matching rows as evaluating the original `expr` in memory.
#[must_use]
pub fn split_pushdown(
    expr: &Expr,
    config: &SqlCompilerConfig,
    column_map: &BTreeMap<String, String>,
) -> PushdownPlan {
    match expr {
        // Top-level AND decomposes cleanly: (P1 AND P2) in SQL, (R1 AND R2) in memory
        Expr::Binary {
            op: BinaryOp::And,
            left,
            right,
        } => {
            let l = split_pushdown(left, config, column_map);
            let r = split_pushdown(right, config, column_map);
            let pushdown = combine_and(l.pushdown, r.pushdown);
            let residual = combine_and(l.residual, r.residual);
            PushdownPlan { pushdown, residual }
        }
        // OR can ONLY push down if BOTH branches are 100% pushable
        Expr::Binary {
            op: BinaryOp::Or, ..
        } => {
            if is_fully_pushable(expr, config, column_map) {
                PushdownPlan {
                    pushdown: Some(expr.clone()),
                    residual: None,
                }
            } else {
                PushdownPlan {
                    pushdown: None,
                    residual: Some(expr.clone()),
                }
            }
        }
        // NOT can ONLY push down if inner expression is 100% pushable
        Expr::Not(_) => {
            if is_fully_pushable(expr, config, column_map) {
                PushdownPlan {
                    pushdown: Some(expr.clone()),
                    residual: None,
                }
            } else {
                PushdownPlan {
                    pushdown: None,
                    residual: Some(expr.clone()),
                }
            }
        }
        // Special GeoPackage R-tree pre-filter: for topological spatial ops (except Disjoint/Beyond),
        // push a conservative BBOX pre-filter to SQLite R-tree AND keep exact predicate in residual!
        Expr::Spatial {
            op,
            left,
            right,
            ..
        } if config.dialect == SqlDialect::SqliteGeoPackage
            && !config.supports_spatial
            && config.gpkg_rtree.is_some() =>
        {
            if *op == SpatialOp::BBox && can_push_sqlite_rtree_bbox(left, right, config, column_map) {
                return PushdownPlan {
                    pushdown: Some(expr.clone()),
                    residual: None,
                };
            }
            if matches!(
                op,
                SpatialOp::Intersects
                    | SpatialOp::Contains
                    | SpatialOp::Within
                    | SpatialOp::Touches
                    | SpatialOp::Overlaps
                    | SpatialOp::Crosses
                    | SpatialOp::Equals
            ) {
                if let Some(bbox) = extract_literal_bbox(right) {
                    let prefilter = Expr::Spatial {
                        op: SpatialOp::BBox,
                        left: left.clone(),
                        right: Box::new(Expr::Literal(Literal::BBox(bbox))),
                        distance: None,
                        units: None,
                    };
                    if can_push_sqlite_rtree_bbox(
                        left,
                        &Expr::Literal(Literal::BBox(bbox)),
                        config,
                        column_map,
                    ) {
                        return PushdownPlan {
                            pushdown: Some(prefilter),
                            residual: Some(expr.clone()),
                        };
                    }
                }
            }
            PushdownPlan {
                pushdown: None,
                residual: Some(expr.clone()),
            }
        }
        other => {
            if is_fully_pushable(other, config, column_map) {
                PushdownPlan {
                    pushdown: Some(other.clone()),
                    residual: None,
                }
            } else {
                PushdownPlan {
                    pushdown: None,
                    residual: Some(other.clone()),
                }
            }
        }
    }
}

fn combine_and(a: Option<Expr>, b: Option<Expr>) -> Option<Expr> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.and(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

fn extract_literal_bbox(expr: &Expr) -> Option<BBox2D> {
    match expr {
        Expr::Literal(Literal::BBox(b)) => Some(*b),
        Expr::Literal(Literal::Geometry(g)) => geometry_bbox(g),
        _ => None,
    }
}

fn can_push_sqlite_rtree_bbox(
    left: &Expr,
    right: &Expr,
    config: &SqlCompilerConfig,
    column_map: &BTreeMap<String, String>,
) -> bool {
    let Some(ref rtree) = config.gpkg_rtree else {
        return false;
    };
    if validate_sql_identifier(&rtree.rtree_table).is_err()
        || validate_sql_identifier(&rtree.id_column).is_err()
    {
        return false;
    }
    let Expr::Property(prop) = left else {
        return false;
    };
    let mapped = column_map.get(prop).map(String::as_str).unwrap_or(prop);
    mapped.eq_ignore_ascii_case(&rtree.geom_column) && extract_literal_bbox(right).is_some()
}

fn is_fully_pushable(
    expr: &Expr,
    config: &SqlCompilerConfig,
    column_map: &BTreeMap<String, String>,
) -> bool {
    match expr {
        Expr::Literal(lit) => match lit {
            Literal::Interval { .. } => false,
            Literal::Array(_) => config.supports_arrays,
            Literal::Geometry(_) | Literal::BBox(_) => config.supports_spatial,
            _ => true,
        },
        Expr::Property(name) => column_map
            .get(name)
            .is_some_and(|col| validate_sql_identifier(col).is_ok()),
        Expr::ResourceId(_) => config
            .resource_id_column
            .as_deref()
            .is_some_and(|col| validate_sql_identifier(col).is_ok()),
        Expr::Not(e) | Expr::Neg(e) | Expr::IsNull { expr: e, .. } => {
            is_fully_pushable(e, config, column_map)
        }
        Expr::Like { expr: e, .. } => is_fully_pushable(e, config, column_map),
        Expr::Binary { op, left, right } => {
            if *op == BinaryOp::Pow && !config.supports_pow {
                return false;
            }
            is_fully_pushable(left, config, column_map)
                && is_fully_pushable(right, config, column_map)
        }
        Expr::Between {
            expr: target,
            low,
            high,
            ..
        } => {
            is_fully_pushable(target, config, column_map)
                && is_fully_pushable(low, config, column_map)
                && is_fully_pushable(high, config, column_map)
        }
        Expr::InList {
            expr: target,
            items,
            ..
        } => {
            is_fully_pushable(target, config, column_map)
                && items
                    .iter()
                    .all(|i| is_fully_pushable(i, config, column_map))
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            units,
        } => {
            if config.dialect == SqlDialect::SqliteGeoPackage && !config.supports_spatial {
                return *op == SpatialOp::BBox
                    && can_push_sqlite_rtree_bbox(left, right, config, column_map);
            }
            if !config.supports_spatial {
                return false;
            }
            if matches!(op, SpatialOp::DWithin | SpatialOp::Beyond) {
                let Some(d) = distance else {
                    return false;
                };
                if normalize_distance(*d, units.as_deref()).is_err() {
                    return false;
                }
            }
            is_fully_pushable(left, config, column_map)
                && is_fully_pushable(right, config, column_map)
        }
        Expr::Temporal { op, left, right } => {
            can_push_temporal(*op, left, right, config, column_map)
        }
        Expr::Array { left, right, .. } => {
            config.supports_arrays
                && is_fully_pushable(left, config, column_map)
                && is_fully_pushable(right, config, column_map)
        }
        Expr::Function { name, args } => {
            let lower = name.to_ascii_lowercase();
            config.pushable_functions.contains(&lower)
                && args.iter().all(|a| is_fully_pushable(a, config, column_map))
        }
    }
}

fn can_push_temporal(
    op: TemporalOp,
    left: &Expr,
    right: &Expr,
    config: &SqlCompilerConfig,
    column_map: &BTreeMap<String, String>,
) -> bool {
    if !is_fully_pushable(left, config, column_map) {
        return false;
    }
    match right {
        Expr::Literal(Literal::Timestamp(_) | Literal::Date(_)) => matches!(
            op,
            TemporalOp::TBefore
                | TemporalOp::TAfter
                | TemporalOp::TEquals
                | TemporalOp::TIntersects
                | TemporalOp::TDisjoint
        ),
        Expr::Literal(Literal::Interval { .. }) => matches!(
            op,
            TemporalOp::TBefore
                | TemporalOp::TAfter
                | TemporalOp::TDuring
                | TemporalOp::TIntersects
                | TemporalOp::TDisjoint
        ),
        _ => {
            is_fully_pushable(right, config, column_map)
                && matches!(
                    op,
                    TemporalOp::TBefore
                        | TemporalOp::TAfter
                        | TemporalOp::TEquals
                        | TemporalOp::TIntersects
                        | TemporalOp::TDisjoint
                )
        }
    }
}

// ---------------------------------------------------------------------------
// Parameterized SQL Compiler
// ---------------------------------------------------------------------------

struct SqlBuilder<'a> {
    config: &'a SqlCompilerConfig,
    column_map: &'a BTreeMap<String, String>,
    sql: String,
    params: Vec<Literal>,
}

impl<'a> SqlBuilder<'a> {
    fn new(config: &'a SqlCompilerConfig, column_map: &'a BTreeMap<String, String>) -> Self {
        Self {
            config,
            column_map,
            sql: String::new(),
            params: Vec::new(),
        }
    }

    fn push_param(&mut self, value: Literal) {
        self.params.push(value);
        let idx = self.params.len();
        match self.config.placeholder_style {
            PlaceholderStyle::DollarNumbered => {
                self.sql.push('$');
                self.sql.push_str(&idx.to_string());
            }
            PlaceholderStyle::QuestionNumbered => {
                self.sql.push('?');
                self.sql.push_str(&idx.to_string());
            }
            PlaceholderStyle::QuestionPositional => {
                self.sql.push('?');
            }
        }
    }

    fn emit_expr(&mut self, expr: &Expr) -> GsResult<()> {
        match expr {
            Expr::Literal(lit) => self.emit_literal(lit),
            Expr::Property(prop) => {
                let col = self.column_map.get(prop).ok_or_else(|| GsError::Filter {
                    message: format!("unmapped property '{prop}' rejected by SQL compiler"),
                })?;
                let quoted = quote_sql_identifier(col)?;
                self.sql.push_str(&quoted);
                Ok(())
            }
            Expr::ResourceId(ids) => {
                let col = self
                    .config
                    .resource_id_column
                    .as_deref()
                    .ok_or_else(|| GsError::Filter {
                        message: "resource_id_column not configured for ResourceId SQL pushdown"
                            .to_owned(),
                    })?;
                let quoted = quote_sql_identifier(col)?;
                if ids.is_empty() {
                    self.sql.push_str("1 = 0");
                    return Ok(());
                }
                self.sql.push_str(&quoted);
                self.sql.push_str(" IN (");
                for (i, id) in ids.iter().enumerate() {
                    if i > 0 {
                        self.sql.push_str(", ");
                    }
                    self.push_param(Literal::String(id.clone()));
                }
                self.sql.push(')');
                Ok(())
            }
            Expr::Not(inner) => {
                self.sql.push_str("(NOT ");
                self.emit_expr(inner)?;
                self.sql.push(')');
                Ok(())
            }
            Expr::Neg(inner) => {
                self.sql.push_str("(-");
                self.emit_expr(inner)?;
                self.sql.push(')');
                Ok(())
            }
            Expr::Binary { op, left, right } => {
                match op {
                    BinaryOp::Pow => {
                        self.sql.push_str("POWER(");
                        self.emit_expr(left)?;
                        self.sql.push_str(", ");
                        self.emit_expr(right)?;
                        self.sql.push(')');
                    }
                    BinaryOp::IntDiv => {
                        match self.config.dialect {
                            SqlDialect::PostGis => {
                                self.sql.push_str("DIV((");
                                self.emit_expr(left)?;
                                self.sql.push_str(")::numeric, (");
                                self.emit_expr(right)?;
                                self.sql.push_str(")::numeric)");
                            }
                            SqlDialect::SqliteGeoPackage => {
                                self.sql.push_str("CAST((");
                                self.emit_expr(left)?;
                                self.sql.push_str(" / ");
                                self.emit_expr(right)?;
                                self.sql.push_str(") AS INTEGER)");
                            }
                        }
                    }
                    _ => {
                        let sql_op = match op {
                            BinaryOp::And => " AND ",
                            BinaryOp::Or => " OR ",
                            BinaryOp::Eq => " = ",
                            BinaryOp::Neq => " <> ",
                            BinaryOp::Lt => " < ",
                            BinaryOp::Lte => " <= ",
                            BinaryOp::Gt => " > ",
                            BinaryOp::Gte => " >= ",
                            BinaryOp::Add => " + ",
                            BinaryOp::Sub => " - ",
                            BinaryOp::Mul => " * ",
                            BinaryOp::Div => " / ",
                            BinaryOp::Mod => " % ",
                            BinaryOp::IntDiv | BinaryOp::Pow => unreachable!(),
                        };
                        self.sql.push('(');
                        self.emit_expr(left)?;
                        self.sql.push_str(sql_op);
                        self.emit_expr(right)?;
                        self.sql.push(')');
                    }
                }
                Ok(())
            }
            Expr::Like {
                expr: target,
                pattern,
                case_insensitive,
                escape,
            } => {
                self.sql.push('(');
                match (self.config.dialect, *case_insensitive) {
                    (SqlDialect::PostGis, true) => {
                        self.emit_expr(target)?;
                        self.sql.push_str(" ILIKE ");
                        self.push_param(Literal::String(pattern.clone()));
                    }
                    (SqlDialect::SqliteGeoPackage, true) => {
                        self.sql.push_str("LOWER(");
                        self.emit_expr(target)?;
                        self.sql.push_str(") LIKE LOWER(");
                        self.push_param(Literal::String(pattern.clone()));
                        self.sql.push(')');
                    }
                    (_, false) => {
                        self.emit_expr(target)?;
                        self.sql.push_str(" LIKE ");
                        self.push_param(Literal::String(pattern.clone()));
                    }
                }
                if let Some(esc) = escape {
                    self.sql.push_str(" ESCAPE ");
                    self.push_param(Literal::String(esc.to_string()));
                }
                self.sql.push(')');
                Ok(())
            }
            Expr::Between {
                expr: target,
                low,
                high,
                negated,
            } => {
                self.sql.push('(');
                self.emit_expr(target)?;
                if *negated {
                    self.sql.push_str(" NOT BETWEEN ");
                } else {
                    self.sql.push_str(" BETWEEN ");
                }
                self.emit_expr(low)?;
                self.sql.push_str(" AND ");
                self.emit_expr(high)?;
                self.sql.push(')');
                Ok(())
            }
            Expr::InList {
                expr: target,
                items,
                negated,
            } => {
                if items.is_empty() {
                    self.sql.push_str(if *negated { "1 = 1" } else { "1 = 0" });
                    return Ok(());
                }
                self.sql.push('(');
                self.emit_expr(target)?;
                if *negated {
                    self.sql.push_str(" NOT IN (");
                } else {
                    self.sql.push_str(" IN (");
                }
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.sql.push_str(", ");
                    }
                    self.emit_expr(item)?;
                }
                self.sql.push_str("))");
                Ok(())
            }
            Expr::IsNull {
                expr: target,
                negated,
            } => {
                self.sql.push('(');
                self.emit_expr(target)?;
                if *negated {
                    self.sql.push_str(" IS NOT NULL)");
                } else {
                    self.sql.push_str(" IS NULL)");
                }
                Ok(())
            }
            Expr::Spatial {
                op,
                left,
                right,
                distance,
                units,
            } => self.emit_spatial(*op, left, right, *distance, units.as_deref()),
            Expr::Temporal { op, left, right } => self.emit_temporal(*op, left, right),
            Expr::Array { op, left, right } => self.emit_array(*op, left, right),
            Expr::Function { name, args } => self.emit_function(name, args),
        }
    }

    fn emit_literal(&mut self, lit: &Literal) -> GsResult<()> {
        match lit {
            Literal::Null => self.sql.push_str("NULL"),
            Literal::BBox(b) => {
                if self.config.dialect != SqlDialect::PostGis {
                    return Err(GsError::Filter {
                        message: "standalone BBOX literal SQL emission requires PostGIS".to_owned(),
                    });
                }
                self.sql.push_str("ST_MakeEnvelope(");
                self.push_param(Literal::Float(b.min_x));
                self.sql.push_str(", ");
                self.push_param(Literal::Float(b.min_y));
                self.sql.push_str(", ");
                self.push_param(Literal::Float(b.max_x));
                self.sql.push_str(", ");
                self.push_param(Literal::Float(b.max_y));
                if let Some(srid) = self.config.srid {
                    self.sql.push_str(", ");
                    self.push_param(Literal::Int(i64::from(srid)));
                }
                self.sql.push(')');
            }
            Literal::Geometry(g) => {
                if self.config.dialect != SqlDialect::PostGis {
                    return Err(GsError::Filter {
                        message: "Geometry literal SQL emission requires PostGIS".to_owned(),
                    });
                }
                let wkt = format_wkt(g);
                self.sql.push_str("ST_GeomFromText(");
                self.push_param(Literal::String(wkt));
                if let Some(srid) = self.config.srid {
                    self.sql.push_str(", ");
                    self.push_param(Literal::Int(i64::from(srid)));
                }
                self.sql.push(')');
            }
            other => self.push_param(other.clone()),
        }
        Ok(())
    }

    fn emit_spatial(
        &mut self,
        op: SpatialOp,
        left: &Expr,
        right: &Expr,
        distance: Option<f64>,
        units: Option<&str>,
    ) -> GsResult<()> {
        if self.config.dialect == SqlDialect::SqliteGeoPackage && !self.config.supports_spatial {
            let rtree = self
                .config
                .gpkg_rtree
                .as_ref()
                .ok_or_else(|| GsError::Filter {
                    message: "SQLite spatial pushdown requires gpkg_rtree config".to_owned(),
                })?;
            let bbox = extract_literal_bbox(right).ok_or_else(|| GsError::Filter {
                message: "SQLite R-tree pushdown requires literal BBOX/geometry".to_owned(),
            })?;
            let id_col = quote_sql_identifier(&rtree.id_column)?;
            let rtree_tbl = quote_sql_identifier(&rtree.rtree_table)?;
            self.sql.push('(');
            self.sql.push_str(&id_col);
            self.sql.push_str(" IN (SELECT id FROM ");
            self.sql.push_str(&rtree_tbl);
            self.sql.push_str(" WHERE maxx >= ");
            self.push_param(Literal::Float(bbox.min_x));
            self.sql.push_str(" AND minx <= ");
            self.push_param(Literal::Float(bbox.max_x));
            self.sql.push_str(" AND maxy >= ");
            self.push_param(Literal::Float(bbox.min_y));
            self.sql.push_str(" AND miny <= ");
            self.push_param(Literal::Float(bbox.max_y));
            self.sql.push_str("))");
            return Ok(());
        }

        // PostGIS spatial predicates
        match op {
            SpatialOp::BBox => {
                self.sql.push('(');
                self.emit_expr(left)?;
                self.sql.push_str(" && ");
                self.emit_expr(right)?;
                self.sql.push(')');
            }
            SpatialOp::DWithin => {
                let d = distance.ok_or_else(|| GsError::Filter {
                    message: "DWITHIN requires distance parameter".to_owned(),
                })?;
                let norm = normalize_distance(d, units)?;
                self.sql.push_str("ST_DWithin(");
                self.emit_expr(left)?;
                self.sql.push_str(", ");
                self.emit_expr(right)?;
                self.sql.push_str(", ");
                self.push_param(Literal::Float(norm));
                self.sql.push(')');
            }
            SpatialOp::Beyond => {
                let d = distance.ok_or_else(|| GsError::Filter {
                    message: "BEYOND requires distance parameter".to_owned(),
                })?;
                let norm = normalize_distance(d, units)?;
                self.sql.push_str("(NOT ST_DWithin(");
                self.emit_expr(left)?;
                self.sql.push_str(", ");
                self.emit_expr(right)?;
                self.sql.push_str(", ");
                self.push_param(Literal::Float(norm));
                self.sql.push_str("))");
            }
            _ => {
                let pg_fn = match op {
                    SpatialOp::Intersects => "ST_Intersects",
                    SpatialOp::Contains => "ST_Contains",
                    SpatialOp::Within => "ST_Within",
                    SpatialOp::Disjoint => "ST_Disjoint",
                    SpatialOp::Touches => "ST_Touches",
                    SpatialOp::Overlaps => "ST_Overlaps",
                    SpatialOp::Crosses => "ST_Crosses",
                    SpatialOp::Equals => "ST_Equals",
                    SpatialOp::BBox | SpatialOp::DWithin | SpatialOp::Beyond => unreachable!(),
                };
                self.sql.push_str(pg_fn);
                self.sql.push('(');
                self.emit_expr(left)?;
                self.sql.push_str(", ");
                self.emit_expr(right)?;
                self.sql.push(')');
            }
        }
        Ok(())
    }

    fn emit_temporal(&mut self, op: TemporalOp, left: &Expr, right: &Expr) -> GsResult<()> {
        if let Expr::Literal(Literal::Interval { start, end }) = right {
            match op {
                TemporalOp::TBefore => match start {
                    Some(s) => {
                        self.sql.push('(');
                        self.emit_expr(left)?;
                        self.sql.push_str(" < ");
                        self.push_param(Literal::Timestamp(*s));
                        self.sql.push(')');
                    }
                    None => self.sql.push_str("1 = 0"),
                },
                TemporalOp::TAfter => match end {
                    Some(e) => {
                        self.sql.push('(');
                        self.emit_expr(left)?;
                        self.sql.push_str(" > ");
                        self.push_param(Literal::Timestamp(*e));
                        self.sql.push(')');
                    }
                    None => self.sql.push_str("1 = 0"),
                },
                TemporalOp::TDuring => {
                    self.sql.push('(');
                    match (start, end) {
                        (Some(s), Some(e)) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" > ");
                            self.push_param(Literal::Timestamp(*s));
                            self.sql.push_str(" AND ");
                            self.emit_expr(left)?;
                            self.sql.push_str(" < ");
                            self.push_param(Literal::Timestamp(*e));
                        }
                        (Some(s), None) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" > ");
                            self.push_param(Literal::Timestamp(*s));
                        }
                        (None, Some(e)) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" < ");
                            self.push_param(Literal::Timestamp(*e));
                        }
                        (None, None) => self.sql.push_str("1 = 1"),
                    }
                    self.sql.push(')');
                }
                TemporalOp::TIntersects => {
                    self.sql.push('(');
                    match (start, end) {
                        (Some(s), Some(e)) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" >= ");
                            self.push_param(Literal::Timestamp(*s));
                            self.sql.push_str(" AND ");
                            self.emit_expr(left)?;
                            self.sql.push_str(" <= ");
                            self.push_param(Literal::Timestamp(*e));
                        }
                        (Some(s), None) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" >= ");
                            self.push_param(Literal::Timestamp(*s));
                        }
                        (None, Some(e)) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" <= ");
                            self.push_param(Literal::Timestamp(*e));
                        }
                        (None, None) => self.sql.push_str("1 = 1"),
                    }
                    self.sql.push(')');
                }
                TemporalOp::TDisjoint => {
                    self.sql.push('(');
                    match (start, end) {
                        (Some(s), Some(e)) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" < ");
                            self.push_param(Literal::Timestamp(*s));
                            self.sql.push_str(" OR ");
                            self.emit_expr(left)?;
                            self.sql.push_str(" > ");
                            self.push_param(Literal::Timestamp(*e));
                        }
                        (Some(s), None) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" < ");
                            self.push_param(Literal::Timestamp(*s));
                        }
                        (None, Some(e)) => {
                            self.emit_expr(left)?;
                            self.sql.push_str(" > ");
                            self.push_param(Literal::Timestamp(*e));
                        }
                        (None, None) => self.sql.push_str("1 = 0"),
                    }
                    self.sql.push(')');
                }
                other => {
                    return Err(GsError::Filter {
                        message: format!(
                            "temporal operator '{}' cannot be compiled directly to SQL",
                            other.cql2_name()
                        ),
                    });
                }
            }
            return Ok(());
        }

        let sql_op = match op {
            TemporalOp::TBefore => " < ",
            TemporalOp::TAfter => " > ",
            TemporalOp::TEquals | TemporalOp::TIntersects => " = ",
            TemporalOp::TDisjoint => " <> ",
            other => {
                return Err(GsError::Filter {
                    message: format!(
                        "temporal operator '{}' cannot be compiled directly to SQL",
                        other.cql2_name()
                    ),
                });
            }
        };
        self.sql.push('(');
        self.emit_expr(left)?;
        self.sql.push_str(sql_op);
        self.emit_expr(right)?;
        self.sql.push(')');
        Ok(())
    }

    fn emit_array(&mut self, op: ArrayOp, left: &Expr, right: &Expr) -> GsResult<()> {
        if !self.config.supports_arrays {
            return Err(GsError::Filter {
                message: "array predicates are not supported in target SQL dialect".to_owned(),
            });
        }
        match op {
            ArrayOp::AEquals => {
                self.sql.push_str("((");
                self.emit_expr(left)?;
                self.sql.push_str(" @> ");
                self.emit_expr(right)?;
                self.sql.push_str(") AND (");
                self.emit_expr(left)?;
                self.sql.push_str(" <@ ");
                self.emit_expr(right)?;
                self.sql.push_str("))");
            }
            ArrayOp::AContains => {
                self.sql.push('(');
                self.emit_expr(left)?;
                self.sql.push_str(" @> ");
                self.emit_expr(right)?;
                self.sql.push(')');
            }
            ArrayOp::AContainedBy => {
                self.sql.push('(');
                self.emit_expr(left)?;
                self.sql.push_str(" <@ ");
                self.emit_expr(right)?;
                self.sql.push(')');
            }
            ArrayOp::AOverlaps => {
                self.sql.push('(');
                self.emit_expr(left)?;
                self.sql.push_str(" && ");
                self.emit_expr(right)?;
                self.sql.push(')');
            }
        }
        Ok(())
    }

    fn emit_function(&mut self, name: &str, args: &[Expr]) -> GsResult<()> {
        let lower = name.to_ascii_lowercase();
        if !self.config.pushable_functions.contains(&lower) {
            return Err(GsError::Filter {
                message: format!("function '{name}' is not allowed for SQL pushdown"),
            });
        }
        let sql_name = match lower.as_str() {
            "lower" | "str_to_lower" | "casei" => "LOWER",
            "upper" | "str_to_upper" => "UPPER",
            "length" | "str_length" | "char_length" => "LENGTH",
            "trim" | "str_trim" => "TRIM",
            "ltrim" => "LTRIM",
            "rtrim" => "RTRIM",
            "replace" | "str_replace" => "REPLACE",
            "substring" | "substr" | "str_substring" => match self.config.dialect {
                SqlDialect::PostGis => "SUBSTRING",
                SqlDialect::SqliteGeoPackage => "SUBSTR",
            },
            "concat" | "str_concat" => "CONCAT",
            "abs" => "ABS",
            "ceil" => "CEIL",
            "floor" => "FLOOR",
            "round" => "ROUND",
            "sqrt" => "SQRT",
            "pow" | "power" => "POWER",
            "exp" => "EXP",
            "ln" => "LN",
            "log10" => "LOG",
            "sin" => "SIN",
            "cos" => "COS",
            "tan" => "TAN",
            "coalesce" => "COALESCE",
            "nullif" => "NULLIF",
            "area" => "ST_Area",
            "centroid" => "ST_Centroid",
            "distance" => "ST_Distance",
            "geometry_type" => "GeometryType",
            "num_points" => "ST_NPoints",
            "is_empty" => "ST_IsEmpty",
            "is_valid" => "ST_IsValid",
            _ => {
                return Err(GsError::Filter {
                    message: format!("no SQL mapping for function '{name}'"),
                });
            }
        };
        self.sql.push_str(sql_name);
        self.sql.push('(');
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                self.sql.push_str(", ");
            }
            self.emit_expr(arg)?;
        }
        self.sql.push(')');
        Ok(())
    }
}

/// Compile an [`Expr`] into a parameterized [`CompiledSql`] predicate for `dialect` (`EXP-15`).
///
/// Automatically runs [`split_pushdown`] so non-translatable predicates are safely returned
/// in `CompiledSql::residual` for in-memory evaluation (`EXP-19`).
pub fn compile_sql(
    dialect: SqlDialect,
    expr: &Expr,
    column_map: &BTreeMap<String, String>,
) -> GsResult<CompiledSql> {
    let config = SqlCompilerConfig::for_dialect(dialect);
    compile_sql_with_config(&config, expr, column_map)
}

/// Compile an [`Expr`] using explicit [`SqlCompilerConfig`] capabilities (`EXP-15`, `EXP-19`).
///
/// Validates all mapped column identifiers and rejects any property not present in `column_map`
/// if `strict_columns` is desired — note that `split_pushdown` routes unmapped properties to
/// residual ONLY if they are valid expressions, whereas direct SQL compilation always checks
/// `column_map` and `validate_sql_identifier`.
pub fn compile_sql_with_config(
    config: &SqlCompilerConfig,
    expr: &Expr,
    column_map: &BTreeMap<String, String>,
) -> GsResult<CompiledSql> {
    // Reject explicitly malicious physical column targets in column_map upfront
    for col in column_map.values() {
        validate_sql_identifier(col)?;
    }

    let plan = split_pushdown(expr, config, column_map);
    let Some(pushdown_expr) = plan.pushdown else {
        return Ok(CompiledSql {
            sql: "1 = 1".to_owned(),
            params: Vec::new(),
            residual: plan.residual,
        });
    };

    let mut builder = SqlBuilder::new(config, column_map);
    builder.emit_expr(&pushdown_expr)?;
    Ok(CompiledSql {
        sql: builder.sql,
        params: builder.params,
        residual: plan.residual,
    })
}
