//! GeoServer-RS Filter & Expression Engine (`gs-cql2`).
//!
//! Clean-room implementation based on OGC API - Features Part 3 (CQL2-Text & CQL2-JSON),
//! OGC Filter Encoding 1.0/1.1/2.0 (FES), and public CQL/ECQL syntax conventions.

use chrono::{DateTime, Utc};
use geo_types::Geometry;
use gs_kernel::{BBox2D, GsResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Filter encoding syntax dialect (`EXP-02`..`EXP-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterDialect {
    Cql,
    Ecql,
    Cql2Text,
    Cql2Json,
    Fes10Xml,
    Fes11Xml,
    Fes20Xml,
}

/// Target SQL compilation dialect (`EXP-15`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SqlDialect {
    PostGis,
    SqliteGeoPackage,
}

/// Literal scalar / spatial / temporal constant inside [`Expr`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Literal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Timestamp(DateTime<Utc>),
    BBox(BBox2D),
    Geometry(Geometry<f64>),
    Array(Vec<Literal>),
}

/// Binary comparison / logical / arithmetic operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinaryOp {
    And,
    Or,
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

/// OGC CQL2 / FES spatial relationship predicate (`EXP-08`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpatialOp {
    BBox,
    Intersects,
    Contains,
    Within,
    Disjoint,
    Touches,
    Overlaps,
    Crosses,
    Equals,
    DWithin,
    Beyond,
}

/// OGC CQL2 temporal predicate (`EXP-09`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemporalOp {
    TBefore,
    TAfter,
    TMeets,
    TMetBy,
    TOverlaps,
    TOverlappedBy,
    TBegins,
    TBegunBy,
    TDuring,
    TContains,
    TEnds,
    TEndedBy,
    TEquals,
    TIntersects,
    TDisjoint,
}

/// OGC CQL2 array predicate (`EXP-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrayOp {
    AEquals,
    AContains,
    AContainedBy,
    AOverlaps,
}

/// Unified Filter & Expression AST (`EXP-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Expr {
    Literal(Literal),
    Property(String),
    Not(Box<Expr>),
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Like {
        expr: Box<Expr>,
        pattern: String,
        case_insensitive: bool,
        escape: Option<char>,
    },
    Between {
        expr: Box<Expr>,
        low: Box<Expr>,
        high: Box<Expr>,
        negated: bool,
    },
    InList {
        expr: Box<Expr>,
        items: Vec<Expr>,
        negated: bool,
    },
    IsNull {
        expr: Box<Expr>,
        negated: bool,
    },
    Spatial {
        op: SpatialOp,
        left: Box<Expr>,
        right: Box<Expr>,
        distance: Option<f64>,
        units: Option<String>,
    },
    Temporal {
        op: TemporalOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Array {
        op: ArrayOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Function {
        name: String,
        args: Vec<Expr>,
    },
}

impl Expr {
    /// Combine two filter expressions with logical `AND`.
    #[must_use]
    pub fn and(self, rhs: Self) -> Self {
        Self::Binary {
            op: BinaryOp::And,
            left: Box::new(self),
            right: Box::new(rhs),
        }
    }

    /// Combine two filter expressions with logical `OR`.
    #[must_use]
    pub fn or(self, rhs: Self) -> Self {
        Self::Binary {
            op: BinaryOp::Or,
            left: Box::new(self),
            right: Box::new(rhs),
        }
    }

    /// Negate an expression with logical `NOT`.
    #[must_use]
    pub fn negate(self) -> Self {
        Self::Not(Box::new(self))
    }

    /// Count total AST nodes for DoS complexity checks (`EXP-20`).
    #[must_use]
    pub fn node_count(&self) -> usize {
        match self {
            Self::Literal(_) | Self::Property(_) => 1,
            Self::Not(e) | Self::Like { expr: e, .. } | Self::IsNull { expr: e, .. } => {
                1 + e.node_count()
            }
            Self::Binary { left, right, .. }
            | Self::Spatial { left, right, .. }
            | Self::Temporal { left, right, .. }
            | Self::Array { left, right, .. } => 1 + left.node_count() + right.node_count(),
            Self::Between {
                expr, low, high, ..
            } => 1 + expr.node_count() + low.node_count() + high.node_count(),
            Self::InList { expr, items, .. } => {
                1 + expr.node_count() + items.iter().map(Self::node_count).sum::<usize>()
            }
            Self::Function { args, .. } => 1 + args.iter().map(Self::node_count).sum::<usize>(),
        }
    }
}

/// Parameterized SQL clause produced by the SQL compiler (`EXP-15`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledSql {
    /// Parameterized SQL predicate using `$1..$n` (PostGIS) or `?1..?n` (SQLite).
    pub sql: String,
    /// Bound parameter values (never string-interpolated!).
    pub params: Vec<Literal>,
    /// Residual expression that could not be pushed down and must run in memory (`EXP-19`).
    pub residual: Option<Expr>,
}

/// Contract for parsing, evaluating, and compiling filter expressions.
pub trait FilterEngine: Send + Sync {
    fn parse(&self, dialect: FilterDialect, input: &str) -> GsResult<Expr>;
    fn evaluate(
        &self,
        expr: &Expr,
        properties: &BTreeMap<String, Literal>,
        geometry: Option<&Geometry<f64>>,
    ) -> GsResult<Literal>;
    fn compile_sql(
        &self,
        dialect: SqlDialect,
        expr: &Expr,
        column_map: &BTreeMap<String, String>,
    ) -> GsResult<CompiledSql>;
}
