//! Unified Filter & Expression AST and complexity limits (`EXP-01`, `EXP-20`).
//!
//! Standards referenced:
//! - OGC 21-065r2: Common Query Language (CQL2)
//! - OGC 09-026r2: Filter Encoding 2.0 (FES)
//! - OGC 04-095: Filter Encoding 1.1

use chrono::{DateTime, NaiveDate, Utc};
use geo_types::Geometry;
use gs_kernel::{BBox2D, GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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

/// Configurable parser & AST DoS complexity limits (`EXP-20`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParserLimits {
    /// Maximum AST recursion/nesting depth (default: 32).
    pub max_depth: usize,
    /// Maximum total AST nodes (default: 512).
    pub max_nodes: usize,
    /// Maximum raw input byte length (default: 256 KiB).
    pub max_input_bytes: usize,
    /// Maximum length for LIKE/regex pattern strings (default: 1024).
    pub max_pattern_len: usize,
}

impl Default for ParserLimits {
    fn default() -> Self {
        Self {
            max_depth: 32,
            max_nodes: 512,
            max_input_bytes: 256 * 1024,
            max_pattern_len: 1024,
        }
    }
}

impl ParserLimits {
    /// Validate that raw input size does not exceed `max_input_bytes`.
    pub fn check_input_size(&self, input: &str) -> GsResult<()> {
        if input.len() > self.max_input_bytes {
            return Err(GsError::Filter {
                message: format!(
                    "filter input size {} bytes exceeds maximum allowed {} bytes",
                    input.len(),
                    self.max_input_bytes
                ),
            });
        }
        Ok(())
    }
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
    Date(NaiveDate),
    Timestamp(DateTime<Utc>),
    Interval {
        start: Option<DateTime<Utc>>,
        end: Option<DateTime<Utc>>,
    },
    BBox(BBox2D),
    Geometry(Geometry<f64>),
    Array(Vec<Literal>),
}

impl Literal {
    /// Returns `true` if this literal is `Literal::Null`.
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Try to extract a numeric `f64` representation for `Int` or `Float`.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(i) => Some(*i as f64),
            Self::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// Try to extract a boolean value.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Try to extract a string slice.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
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
    IntDiv,
    Mod,
    Pow,
}

impl BinaryOp {
    /// Returns `true` if this operator is logical (`AND`, `OR`).
    #[must_use]
    pub const fn is_logical(self) -> bool {
        matches!(self, Self::And | Self::Or)
    }

    /// Returns `true` if this operator is a comparison (`=`, `<>`, `<`, `<=`, `>`, `>=`).
    #[must_use]
    pub const fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Eq | Self::Neq | Self::Lt | Self::Lte | Self::Gt | Self::Gte
        )
    }

    /// Returns `true` if this operator is arithmetic (`+`, `-`, `*`, `/`, `div`, `%`, `^`).
    #[must_use]
    pub const fn is_arithmetic(self) -> bool {
        matches!(
            self,
            Self::Add
                | Self::Sub
                | Self::Mul
                | Self::Div
                | Self::IntDiv
                | Self::Mod
                | Self::Pow
        )
    }

    /// Canonical CQL2-Text / CQL2-JSON symbol.
    #[must_use]
    pub const fn as_symbol(self) -> &'static str {
        match self {
            Self::And => "AND",
            Self::Or => "OR",
            Self::Eq => "=",
            Self::Neq => "<>",
            Self::Lt => "<",
            Self::Lte => "<=",
            Self::Gt => ">",
            Self::Gte => ">=",
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::IntDiv => "div",
            Self::Mod => "%",
            Self::Pow => "^",
        }
    }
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

impl SpatialOp {
    /// Canonical CQL2 operator identifier.
    #[must_use]
    pub const fn cql2_name(self) -> &'static str {
        match self {
            Self::BBox => "s_bbox",
            Self::Intersects => "s_intersects",
            Self::Contains => "s_contains",
            Self::Within => "s_within",
            Self::Disjoint => "s_disjoint",
            Self::Touches => "s_touches",
            Self::Overlaps => "s_overlaps",
            Self::Crosses => "s_crosses",
            Self::Equals => "s_equals",
            Self::DWithin => "s_dwithin",
            Self::Beyond => "s_beyond",
        }
    }

    /// Canonical FES 2.0 XML local element name.
    #[must_use]
    pub const fn fes_name(self) -> &'static str {
        match self {
            Self::BBox => "BBOX",
            Self::Intersects => "Intersects",
            Self::Contains => "Contains",
            Self::Within => "Within",
            Self::Disjoint => "Disjoint",
            Self::Touches => "Touches",
            Self::Overlaps => "Overlaps",
            Self::Crosses => "Crosses",
            Self::Equals => "Equals",
            Self::DWithin => "DWithin",
            Self::Beyond => "Beyond",
        }
    }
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

impl TemporalOp {
    /// Canonical CQL2 operator name.
    #[must_use]
    pub const fn cql2_name(self) -> &'static str {
        match self {
            Self::TBefore => "t_before",
            Self::TAfter => "t_after",
            Self::TMeets => "t_meets",
            Self::TMetBy => "t_metby",
            Self::TOverlaps => "t_overlaps",
            Self::TOverlappedBy => "t_overlappedby",
            Self::TBegins => "t_begins",
            Self::TBegunBy => "t_begunby",
            Self::TDuring => "t_during",
            Self::TContains => "t_contains",
            Self::TEnds => "t_ends",
            Self::TEndedBy => "t_endedby",
            Self::TEquals => "t_equals",
            Self::TIntersects => "t_intersects",
            Self::TDisjoint => "t_disjoint",
        }
    }

    /// Parse a CQL2 temporal operator name (case-insensitive).
    #[must_use]
    pub fn from_cql2_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "t_before" => Some(Self::TBefore),
            "t_after" => Some(Self::TAfter),
            "t_meets" => Some(Self::TMeets),
            "t_metby" => Some(Self::TMetBy),
            "t_overlaps" => Some(Self::TOverlaps),
            "t_overlappedby" => Some(Self::TOverlappedBy),
            "t_begins" => Some(Self::TBegins),
            "t_begunby" => Some(Self::TBegunBy),
            "t_during" => Some(Self::TDuring),
            "t_contains" => Some(Self::TContains),
            "t_ends" => Some(Self::TEnds),
            "t_endedby" => Some(Self::TEndedBy),
            "t_equals" => Some(Self::TEquals),
            "t_intersects" => Some(Self::TIntersects),
            "t_disjoint" => Some(Self::TDisjoint),
            _ => None,
        }
    }

    /// Canonical FES 2.0 XML local element name.
    #[must_use]
    pub const fn fes_name(self) -> &'static str {
        match self {
            Self::TBefore => "Before",
            Self::TAfter => "After",
            Self::TMeets => "Meets",
            Self::TMetBy => "MetBy",
            Self::TOverlaps => "TOverlaps",
            Self::TOverlappedBy => "OverlappedBy",
            Self::TBegins => "Begins",
            Self::TBegunBy => "BegunBy",
            Self::TDuring => "During",
            Self::TContains => "TContains",
            Self::TEnds => "Ends",
            Self::TEndedBy => "EndedBy",
            Self::TEquals => "TEquals",
            Self::TIntersects => "AnyInteracts",
            Self::TDisjoint => "TDisjoint",
        }
    }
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

impl ArrayOp {
    /// Canonical CQL2 operator name.
    #[must_use]
    pub const fn cql2_name(self) -> &'static str {
        match self {
            Self::AEquals => "a_equals",
            Self::AContains => "a_contains",
            Self::AContainedBy => "a_containedby",
            Self::AOverlaps => "a_overlaps",
        }
    }

    /// Parse a CQL2 array operator name (case-insensitive).
    #[must_use]
    pub fn from_cql2_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "a_equals" => Some(Self::AEquals),
            "a_contains" => Some(Self::AContains),
            "a_containedby" => Some(Self::AContainedBy),
            "a_overlaps" => Some(Self::AOverlaps),
            _ => None,
        }
    }
}

/// Unified Filter & Expression AST (`EXP-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Expr {
    Literal(Literal),
    Property(String),
    Not(Box<Expr>),
    Neg(Box<Expr>),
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
    ResourceId(Vec<String>),
}

impl Expr {
    /// Construct a property reference.
    #[must_use]
    pub fn property(name: impl Into<String>) -> Self {
        Self::Property(name.into())
    }

    /// Construct a literal node.
    #[must_use]
    pub fn literal(lit: Literal) -> Self {
        Self::Literal(lit)
    }

    /// Construct a binary expression.
    #[must_use]
    pub fn binary(op: BinaryOp, left: Self, right: Self) -> Self {
        Self::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
        }
    }

    /// Construct a function call node.
    #[must_use]
    pub fn function(name: impl Into<String>, args: Vec<Self>) -> Self {
        Self::Function {
            name: name.into(),
            args,
        }
    }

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
            Self::Literal(_) | Self::Property(_) | Self::ResourceId(_) => 1,
            Self::Not(e)
            | Self::Neg(e)
            | Self::Like { expr: e, .. }
            | Self::IsNull { expr: e, .. } => 1 + e.node_count(),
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

    /// Compute maximum AST nesting depth (`EXP-20`). A leaf node has depth `1`.
    #[must_use]
    pub fn depth(&self) -> usize {
        match self {
            Self::Literal(_) | Self::Property(_) | Self::ResourceId(_) => 1,
            Self::Not(e)
            | Self::Neg(e)
            | Self::Like { expr: e, .. }
            | Self::IsNull { expr: e, .. } => 1 + e.depth(),
            Self::Binary { left, right, .. }
            | Self::Spatial { left, right, .. }
            | Self::Temporal { left, right, .. }
            | Self::Array { left, right, .. } => 1 + left.depth().max(right.depth()),
            Self::Between {
                expr, low, high, ..
            } => 1 + expr.depth().max(low.depth()).max(high.depth()),
            Self::InList { expr, items, .. } => {
                let child_max = items
                    .iter()
                    .map(Self::depth)
                    .max()
                    .unwrap_or(0)
                    .max(expr.depth());
                1 + child_max
            }
            Self::Function { args, .. } => {
                1 + args.iter().map(Self::depth).max().unwrap_or(0)
            }
        }
    }

    /// Enforce configurable depth and node count caps (`EXP-20`).
    pub fn validate_limits(&self, limits: &ParserLimits) -> GsResult<()> {
        let depth = self.depth();
        if depth > limits.max_depth {
            return Err(GsError::Filter {
                message: format!(
                    "filter AST depth {depth} exceeds maximum allowed depth {}",
                    limits.max_depth
                ),
            });
        }
        let nodes = self.node_count();
        if nodes > limits.max_nodes {
            return Err(GsError::Filter {
                message: format!(
                    "filter AST node count {nodes} exceeds maximum allowed nodes {}",
                    limits.max_nodes
                ),
            });
        }
        Ok(())
    }

    /// Collect all referenced property names in sorted order.
    #[must_use]
    pub fn referenced_properties(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.collect_properties(&mut out);
        out
    }

    fn collect_properties(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::Literal(_) | Self::ResourceId(_) => {}
            Self::Property(name) => {
                out.insert(name.clone());
            }
            Self::Not(e)
            | Self::Neg(e)
            | Self::Like { expr: e, .. }
            | Self::IsNull { expr: e, .. } => e.collect_properties(out),
            Self::Binary { left, right, .. }
            | Self::Spatial { left, right, .. }
            | Self::Temporal { left, right, .. }
            | Self::Array { left, right, .. } => {
                left.collect_properties(out);
                right.collect_properties(out);
            }
            Self::Between {
                expr, low, high, ..
            } => {
                expr.collect_properties(out);
                low.collect_properties(out);
                high.collect_properties(out);
            }
            Self::InList { expr, items, .. } => {
                expr.collect_properties(out);
                for item in items {
                    item.collect_properties(out);
                }
            }
            Self::Function { args, .. } => {
                for arg in args {
                    arg.collect_properties(out);
                }
            }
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
