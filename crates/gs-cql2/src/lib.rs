//! GeoServer-RS Filter & Expression Engine (`gs-cql2`).
//!
//! Clean-room implementation based on:
//! - OGC 21-065r2: OGC API - Features Part 3 / Common Query Language (CQL2-Text & CQL2-JSON)
//! - OGC 09-026r2: Filter Encoding 2.0 (FES)
//! - OGC 04-095 & OGC 02-059: Filter Encoding 1.1 & 1.0
//! - Public CQL / ECQL predicate conventions

pub mod ast;
pub mod eval;
pub mod functions;
pub mod geom;
pub mod parser;
pub mod serializer;
pub mod sql;
pub mod transform;

pub use ast::{
    ArrayOp, BinaryOp, CompiledSql, Expr, FilterDialect, FilterEngine, Literal, ParserLimits,
    SpatialOp, SqlDialect, TemporalOp,
};
pub use eval::{evaluate_expr, evaluate_predicate, like_match};
pub use functions::{
    EvalContext, FunctionHandler, FunctionMeta, FunctionRegistry, DEFAULT_GEOM_PROPERTIES,
};
pub use parser::json::{parse_cql2_json, parse_cql2_json_value};
pub use parser::parse_with_limits;
pub use serializer::{to_cql2_json, to_cql2_json_string, to_cql2_text, to_fes20_xml};
pub use sql::{
    compile_sql, compile_sql_with_config, split_pushdown, validate_sql_identifier, GpkgRtreeConfig,
    PlaceholderStyle, PushdownPlan, SqlCompilerConfig,
};
pub use transform::{simplify, simplify_with_registry, PropertyMapper};

use geo_types::Geometry;
use gs_kernel::GsResult;
use std::collections::BTreeMap;

/// Parse a filter string in any supported [`FilterDialect`] using default DoS [`ParserLimits`].
pub fn parse_filter(dialect: FilterDialect, input: &str) -> GsResult<Expr> {
    parse_with_limits(dialect, input, &ParserLimits::default())
}

/// Parse a CQL2-Text expression with default [`ParserLimits`].
pub fn parse_cql2_text(input: &str) -> GsResult<Expr> {
    parse_filter(FilterDialect::Cql2Text, input)
}

/// Parse a Classic CQL expression with default [`ParserLimits`].
pub fn parse_cql(input: &str) -> GsResult<Expr> {
    parse_filter(FilterDialect::Cql, input)
}

/// Parse an ECQL expression with default [`ParserLimits`].
pub fn parse_ecql(input: &str) -> GsResult<Expr> {
    parse_filter(FilterDialect::Ecql, input)
}

/// Parse an OGC Filter 1.0, Filter 1.1, or FES 2.0 XML expression with default [`ParserLimits`].
pub fn parse_fes_xml(dialect: FilterDialect, input: &str) -> GsResult<Expr> {
    parser::xml::parse_fes_xml(input, dialect, &ParserLimits::default())
}

/// Default production [`FilterEngine`] implementation combining multi-dialect parsing,
/// configurable DoS caps, extensible in-memory evaluation, and parameterized SQL compilation.
#[derive(Debug, Clone)]
pub struct DefaultFilterEngine {
    pub limits: ParserLimits,
    pub functions: FunctionRegistry,
}

impl Default for DefaultFilterEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DefaultFilterEngine {
    /// Create a filter engine with default DoS caps (`max_depth=32`, `max_nodes=512`)
    /// and all built-in functions.
    #[must_use]
    pub fn new() -> Self {
        Self {
            limits: ParserLimits::default(),
            functions: FunctionRegistry::with_builtins(),
        }
    }

    /// Override DoS complexity limits.
    #[must_use]
    pub const fn with_limits(mut self, limits: ParserLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Override or extend the function registry.
    #[must_use]
    pub fn with_functions(mut self, functions: FunctionRegistry) -> Self {
        self.functions = functions;
        self
    }

    /// Evaluate an expression with explicit runtime environment variables (`env()`) and feature ID.
    pub fn evaluate_with_env(
        &self,
        expr: &Expr,
        properties: &BTreeMap<String, Literal>,
        geometry: Option<&Geometry<f64>>,
        env: &BTreeMap<String, Literal>,
        feature_id: Option<&str>,
    ) -> GsResult<Literal> {
        let mut ctx = EvalContext::new(properties, geometry, env);
        if let Some(fid) = feature_id {
            ctx = ctx.with_feature_id(fid);
        }
        evaluate_expr(expr, &ctx, &self.functions)
    }

    /// Evaluate a boolean predicate with explicit runtime `env()` variables and feature ID.
    pub fn matches_with_env(
        &self,
        expr: &Expr,
        properties: &BTreeMap<String, Literal>,
        geometry: Option<&Geometry<f64>>,
        env: &BTreeMap<String, Literal>,
        feature_id: Option<&str>,
    ) -> GsResult<bool> {
        let mut ctx = EvalContext::new(properties, geometry, env);
        if let Some(fid) = feature_id {
            ctx = ctx.with_feature_id(fid);
        }
        evaluate_predicate(expr, &ctx, &self.functions)
    }

    /// Simplify and constant-fold an expression using this engine's function registry.
    #[must_use]
    pub fn simplify(&self, expr: &Expr) -> Expr {
        simplify_with_registry(expr, &self.functions)
    }
}

impl FilterEngine for DefaultFilterEngine {
    fn parse(&self, dialect: FilterDialect, input: &str) -> GsResult<Expr> {
        parse_with_limits(dialect, input, &self.limits)
    }

    fn evaluate(
        &self,
        expr: &Expr,
        properties: &BTreeMap<String, Literal>,
        geometry: Option<&Geometry<f64>>,
    ) -> GsResult<Literal> {
        let empty_env = BTreeMap::new();
        let ctx = EvalContext::new(properties, geometry, &empty_env);
        evaluate_expr(expr, &ctx, &self.functions)
    }

    fn compile_sql(
        &self,
        dialect: SqlDialect,
        expr: &Expr,
        column_map: &BTreeMap<String, String>,
    ) -> GsResult<CompiledSql> {
        compile_sql(dialect, expr, column_map)
    }
}
