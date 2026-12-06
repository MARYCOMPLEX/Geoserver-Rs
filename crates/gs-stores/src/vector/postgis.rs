//! PostgreSQL / PostGIS vector store (`VEC-01`..`VEC-11`, `R8`, `R16`).
//!
//! Features:
//! - Normalized shared connection pool manager (`PostGisPoolManager`, `R8`) with TLS (`ssl_mode`).
//! - Discovery of tables, views, and materialized views across configured schemas (`geometry_columns` + `geography_columns`).
//! - Primary key discovery (`pg_index.indisprimary`) with `ctid` fallback for keyless tables (`VEC-09`).
//! - Parameterized CQL2 filter, BBOX, `ST_SimplifyPreserveTopology`, `ST_Transform`, sort, limit, offset pushdown (`VEC-04`, `VEC-07`).
//! - Native `ST_AsMVT` / `ST_AsMVTGeom` fast path (`VEC-06`).
//! - Atomic WFS-T `Insert` / `Update` / `Replace` / `Delete` transactions (`VEC-08`).
//! - Parameterized SQL Views (`VEC-10`, `R16`) with **strict regex validation** and **$1..$n bind parameters** (zero string interpolation!).

use crate::common::query_eval::{apply_query_pipeline, compile_sql_filter, features_to_stream};
use crate::common::wkb::{decode_wkb, encode_ewkb};
use crate::common::{quote_sql_ident, validate_sql_ident};
use crate::store_types;
use async_trait::async_trait;
use bytes::Bytes;
use dashmap::DashMap;
use gs_cql2::{Literal, SqlDialect};
use gs_crs::CrsRef;
use gs_geo::{geometry_bbox, GeometryType};
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureSchema, FeatureStream, FieldDef, FieldStats, FieldType,
    JsonSchemaParamBuilder, NativeLayerMeta, NativeMvtRequest, ParamFieldDescriptor, PropertyValue,
    SortDirection, StoreCapabilities, StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind,
    TransactionOp, TransactionResult, VectorQuery, VectorStore, VectorTransactionalStore,
};
use parking_lot::RwLock;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgRow, PgSslMode};
use sqlx::{Column, PgPool, Row, TypeInfo, ValueRef};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Shared global PostGIS connection pool cache keyed by normalized connection key (`R8`).
#[derive(Debug, Default)]
pub struct PostGisPoolManager {
    pools: DashMap<String, PgPool>,
}

impl PostGisPoolManager {
    #[must_use]
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<PostGisPoolManager> = OnceLock::new();
        INSTANCE.get_or_init(Self::default)
    }

    /// Normalize connection parameters into a canonical pool sharing key.
    #[must_use]
    pub fn normalized_key(cfg: &PostGisConfig) -> String {
        format!(
            "postgres://{}@{}:{}/{}?sslmode={}&schema={}",
            cfg.username,
            cfg.host.to_ascii_lowercase(),
            cfg.port,
            cfg.database,
            cfg.ssl_mode.to_ascii_lowercase(),
            cfg.schema.to_ascii_lowercase()
        )
    }

    /// Get or lazily create a shared [`PgPool`] for `cfg`.
    pub async fn get_or_connect(&self, cfg: &PostGisConfig) -> GsResult<PgPool> {
        let key = Self::normalized_key(cfg);
        if let Some(existing) = self.pools.get(&key) {
            if !existing.is_closed() {
                return Ok(existing.value().clone());
            }
        }
        let opts = cfg.to_connect_options()?;
        let pool = PgPoolOptions::new()
            .max_connections(cfg.max_connections.clamp(1, 64))
            .idle_timeout(Some(Duration::from_secs(cfg.idle_timeout_secs.max(10))))
            .acquire_timeout(Duration::from_secs(cfg.connect_timeout_secs.max(1)))
            .connect_lazy_with(opts);
        self.pools.insert(key, pool.clone());
        Ok(pool)
    }
}

/// Connection configuration for [`PostGisStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostGisConfig {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    pub password: String,
    pub schema: String,
    pub ssl_mode: String,
    pub max_connections: u32,
    pub connect_timeout_secs: u64,
    pub idle_timeout_secs: u64,
    #[serde(default)]
    pub sql_views: Vec<SqlViewDefinition>,
}

impl Default for PostGisConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_owned(),
            port: 5432,
            database: "gis".to_owned(),
            username: "postgres".to_owned(),
            password: String::new(),
            schema: "public".to_owned(),
            ssl_mode: "prefer".to_owned(),
            max_connections: 10,
            connect_timeout_secs: 10,
            idle_timeout_secs: 300,
            sql_views: Vec::new(),
        }
    }
}

impl PostGisConfig {
    /// Parse [`PostGisConfig`] from JSON store parameters.
    pub fn from_params(params: &Value) -> GsResult<Self> {
        let host = params
            .get("host")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("host", "PostGIS 'host' is required"))?
            .to_owned();
        let port = params.get("port").and_then(Value::as_u64).unwrap_or(5432);
        let port = u16::try_from(port)
            .map_err(|_| GsError::invalid_param("port", format!("invalid TCP port {port}")))?;
        let database = params
            .get("database")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("database", "PostGIS 'database' is required"))?
            .to_owned();
        let username = params
            .get("username")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("username", "PostGIS 'username' is required"))?
            .to_owned();
        let password = params
            .get("password")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let schema = params
            .get("schema")
            .and_then(Value::as_str)
            .unwrap_or("public")
            .to_owned();
        validate_sql_ident(&schema)?;
        let ssl_mode = params
            .get("ssl_mode")
            .and_then(Value::as_str)
            .unwrap_or("prefer")
            .to_owned();
        let max_connections = params
            .get("max_connections")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(10);
        let sql_views: Vec<SqlViewDefinition> = params
            .get("sql_views")
            .map(|v| {
                serde_json::from_value(v.clone()).map_err(|e| {
                    GsError::invalid_param("sql_views", format!("invalid sql_views config: {e}"))
                })
            })
            .transpose()?
            .unwrap_or_default();

        Ok(Self {
            host,
            port,
            database,
            username,
            password,
            schema,
            ssl_mode,
            max_connections,
            connect_timeout_secs: 10,
            idle_timeout_secs: 300,
            sql_views,
        })
    }

    pub fn to_connect_options(&self) -> GsResult<PgConnectOptions> {
        let ssl_mode = match self.ssl_mode.to_ascii_lowercase().as_str() {
            "disable" => PgSslMode::Disable,
            "allow" => PgSslMode::Allow,
            "prefer" | "" => PgSslMode::Prefer,
            "require" => PgSslMode::Require,
            "verify-ca" => PgSslMode::VerifyCa,
            "verify-full" => PgSslMode::VerifyFull,
            other => {
                return Err(GsError::invalid_param(
                    "ssl_mode",
                    format!("unsupported PostGIS ssl_mode '{other}'"),
                ))
            }
        };
        Ok(PgConnectOptions::new()
            .host(&self.host)
            .port(self.port)
            .database(&self.database)
            .username(&self.username)
            .password(&self.password)
            .ssl_mode(ssl_mode))
    }
}

/// Bind parameter value type for a SQL View parameter (`R16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SqlViewParamType {
    #[default]
    Text,
    Int64,
    Float64,
    Boolean,
}

/// Declared parameter specification for a parameterized PostGIS SQL View (`VEC-10`, `R16`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlViewParamSpec {
    pub name: String,
    pub default_value: String,
    /// Mandatory regex pattern enforced on every incoming `viewparams` value before binding.
    pub validation_regex: String,
    #[serde(default)]
    pub param_type: SqlViewParamType,
}

/// Parameterized SQL View definition (`VEC-10`, `R16`).
///
/// Placeholders inside `sql` use `%param_name%` syntax and are compiled strictly into
/// PostgreSQL `$1..$n` positional bind parameters — NEVER string-concatenated!
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlViewDefinition {
    pub name: String,
    pub sql: String,
    pub geometry_column: String,
    pub geometry_type: GeometryType,
    pub srid: i32,
    pub pk_column: Option<String>,
    #[serde(default)]
    pub params: Vec<SqlViewParamSpec>,
}

/// Bound parameter value emitted by [`compile_sql_view`].
#[derive(Debug, Clone, PartialEq)]
pub enum BoundSqlParam {
    Text(String),
    Int64(i64),
    Float64(f64),
    Boolean(bool),
}

/// Compiled parameterized SQL View query ready for safe execution with `sqlx`.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledSqlView {
    pub sql: String,
    pub params: Vec<BoundSqlParam>,
}

/// Validate all SQL View parameter values against their mandatory regexes (`R16`) and rewrite
/// `%param%` placeholders strictly into `$start_idx..` PostgreSQL bind parameters.
///
/// Rejects:
/// - SQL statements containing `;` (prevents statement stacking)
/// - Empty or invalid regex definitions
/// - Undeclared `%foo%` placeholders
/// - Values that fail their parameter's `validation_regex` (full-string anchored match)
/// - Values that cannot parse into the declared `param_type`
pub fn compile_sql_view(
    view: &SqlViewDefinition,
    view_params: &BTreeMap<String, String>,
    start_param_idx: usize,
) -> GsResult<CompiledSqlView> {
    validate_sql_ident(&view.name)?;
    validate_sql_ident(&view.geometry_column)?;
    if let Some(pk) = &view.pk_column {
        validate_sql_ident(pk)?;
    }

    let trimmed = view.sql.trim();
    if trimmed.is_empty() {
        return Err(GsError::Validation {
            message: format!("SQL view '{}' has empty SQL body", view.name),
            locator: Some("sql".to_owned()),
        });
    }
    if trimmed.contains(';') {
        return Err(GsError::Validation {
            message: format!(
                "SQL view '{}' must be a single SELECT statement without semicolons",
                view.name
            ),
            locator: Some("sql".to_owned()),
        });
    }

    // Build validated parameter map
    let mut spec_map: HashMap<&str, (&SqlViewParamSpec, BoundSqlParam)> = HashMap::new();
    for spec in &view.params {
        validate_sql_ident(&spec.name)?;
        if spec.validation_regex.trim().is_empty() {
            return Err(GsError::Validation {
                message: format!(
                    "SQL view parameter '{}' must define a non-empty validation_regex (R16)",
                    spec.name
                ),
                locator: Some(spec.name.clone()),
            });
        }
        let anchored = format!("^(?:{})$", spec.validation_regex);
        let re = Regex::new(&anchored).map_err(|e| GsError::Validation {
            message: format!(
                "invalid validation_regex '{}' for SQL view param '{}': {e}",
                spec.validation_regex, spec.name
            ),
            locator: Some(spec.name.clone()),
        })?;

        let raw_val = view_params
            .get(&spec.name)
            .map(String::as_str)
            .unwrap_or(spec.default_value.as_str());

        if !re.is_match(raw_val) {
            return Err(GsError::Validation {
                message: format!(
                    "SQL view parameter '{}' value '{}' failed validation regex '{}'",
                    spec.name, raw_val, spec.validation_regex
                ),
                locator: Some(spec.name.clone()),
            });
        }

        let bound = match spec.param_type {
            SqlViewParamType::Text => BoundSqlParam::Text(raw_val.to_owned()),
            SqlViewParamType::Int64 => {
                let v = raw_val.parse::<i64>().map_err(|_| GsError::Validation {
                    message: format!("SQL view parameter '{}' expected integer", spec.name),
                    locator: Some(spec.name.clone()),
                })?;
                BoundSqlParam::Int64(v)
            }
            SqlViewParamType::Float64 => {
                let v = raw_val.parse::<f64>().map_err(|_| GsError::Validation {
                    message: format!("SQL view parameter '{}' expected float", spec.name),
                    locator: Some(spec.name.clone()),
                })?;
                if !v.is_finite() {
                    return Err(GsError::Validation {
                        message: format!("SQL view parameter '{}' must be finite", spec.name),
                        locator: Some(spec.name.clone()),
                    });
                }
                BoundSqlParam::Float64(v)
            }
            SqlViewParamType::Boolean => {
                let v = raw_val.parse::<bool>().map_err(|_| GsError::Validation {
                    message: format!("SQL view parameter '{}' expected boolean", spec.name),
                    locator: Some(spec.name.clone()),
                })?;
                BoundSqlParam::Boolean(v)
            }
        };
        spec_map.insert(spec.name.as_str(), (spec, bound));
    }

    // Rewrite %param% placeholders strictly to $1, $2, ... bind variables
    let placeholder_re = Regex::new(r"%([A-Za-z_][A-Za-z0-9_]*)%")
        .map_err(|e| GsError::internal(format!("placeholder regex compile failed: {e}")))?;

    let mut compiled_sql = String::with_capacity(trimmed.len() + 32);
    let mut params = Vec::new();
    let mut next_idx = start_param_idx.max(1);
    let mut last_end = 0usize;

    for caps in placeholder_re.captures_iter(trimmed) {
        let Some(full) = caps.get(0) else {
            continue;
        };
        let Some(name_m) = caps.get(1) else {
            continue;
        };
        let pname = name_m.as_str();
        let (_, bound_val) = spec_map.get(pname).ok_or_else(|| GsError::Validation {
            message: format!(
                "undeclared placeholder '%{pname}%' in SQL view '{}'",
                view.name
            ),
            locator: Some(pname.to_owned()),
        })?;
        compiled_sql.push_str(&trimmed[last_end..full.start()]);
        compiled_sql.push_str(&format!("${next_idx}"));
        params.push(bound_val.clone());
        next_idx += 1;
        last_end = full.end();
    }
    compiled_sql.push_str(&trimmed[last_end..]);

    Ok(CompiledSqlView {
        sql: compiled_sql,
        params,
    })
}

/// Generated parameterized PostGIS query SQL + bind values (testable offline without PostgreSQL!).
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltPostGisQuery {
    pub sql: String,
    pub view_params: Vec<BoundSqlParam>,
    pub filter_params: Vec<Literal>,
    pub residual_filter: Option<gs_cql2::Expr>,
}

/// Build a parameterized PostGIS SELECT query with optional SQL View, BBOX pushdown,
/// CQL2 filter pushdown, `ST_SimplifyPreserveTopology`, `ST_Transform`, ORDER BY, LIMIT, OFFSET.
pub fn build_postgis_select_sql(
    schema_name: &str,
    table_schema: &FeatureSchema,
    is_geography: bool,
    sql_view: Option<&SqlViewDefinition>,
    query: &VectorQuery,
) -> GsResult<BuiltPostGisQuery> {
    validate_sql_ident(schema_name)?;
    validate_sql_ident(&table_schema.native_name)?;

    let mut view_params = Vec::new();
    let mut next_param = 1usize;

    let from_expr = if let Some(view) = sql_view {
        let compiled_view = compile_sql_view(view, &query.view_params, next_param)?;
        next_param += compiled_view.params.len();
        view_params = compiled_view.params;
        format!("({}) AS _v", compiled_view.sql)
    } else {
        format!(
            "{}.{}",
            quote_sql_ident(schema_name),
            quote_sql_ident(&table_schema.native_name)
        )
    };

    let geom_col = table_schema.geometry_column.as_deref();
    let native_srid = table_schema
        .geometry_field()
        .and_then(|f| f.srid)
        .unwrap_or(4326);

    let mut select_cols = Vec::new();
    if let Some(pk) = &table_schema.primary_key {
        validate_sql_ident(pk)?;
        select_cols.push(format!("{}::text AS \"__gs_fid\"", quote_sql_ident(pk)));
    } else if sql_view.is_none() {
        select_cols.push("ctid::text AS \"__gs_fid\"".to_owned());
    } else {
        select_cols.push("row_number() OVER ()::text AS \"__gs_fid\"".to_owned());
    }

    for f in &table_schema.fields {
        if Some(f.name.as_str()) == geom_col {
            continue;
        }
        if let Some(allowed) = &query.properties {
            if !allowed.iter().any(|p| p == &f.name) {
                continue;
            }
        }
        validate_sql_ident(&f.name)?;
        select_cols.push(quote_sql_ident(&f.name));
    }

    let mut filter_params = Vec::new();

    if query.include_geometry {
        if let Some(gcol) = geom_col {
            validate_sql_ident(gcol)?;
            let mut geom_expr = if is_geography {
                format!("{}::geometry", quote_sql_ident(gcol))
            } else {
                quote_sql_ident(gcol)
            };
            if let Some(target_crs) = &query.target_crs {
                if let Some(target_srid) = target_crs.epsg_code() {
                    if i32::try_from(target_srid).ok() != Some(native_srid) {
                        geom_expr = format!("ST_Transform({geom_expr}, {target_srid})");
                    }
                }
            }
            if let Some(tol) = query.simplify_tolerance {
                if tol > 0.0 && tol.is_finite() {
                    let p = next_param;
                    next_param += 1;
                    filter_params.push(Literal::Float(tol));
                    geom_expr = format!("ST_SimplifyPreserveTopology({geom_expr}, ${p})");
                }
            }
            select_cols.push(format!("ST_AsEWKB({geom_expr}) AS \"__gs_geom_ewkb\""));
        }
    }

    let mut where_parts = Vec::new();

    // Spatial BBOX pushdown (`VEC-04`)
    if let (Some(bb), Some(gcol)) = (query.bbox, geom_col) {
        validate_sql_ident(gcol)?;
        let gexpr = if is_geography {
            format!("{}::geometry", quote_sql_ident(gcol))
        } else {
            quote_sql_ident(gcol)
        };
        let p1 = next_param;
        let p2 = next_param + 1;
        let p3 = next_param + 2;
        let p4 = next_param + 3;
        next_param += 4;
        filter_params.push(Literal::Float(bb.min_x));
        filter_params.push(Literal::Float(bb.min_y));
        filter_params.push(Literal::Float(bb.max_x));
        filter_params.push(Literal::Float(bb.max_y));
        let bbox_srid = query
            .bbox_crs
            .as_ref()
            .and_then(CrsRef::epsg_code)
            .and_then(|c| i32::try_from(c).ok())
            .unwrap_or(native_srid);
        let env_expr = if bbox_srid != native_srid {
            format!("ST_Transform(ST_MakeEnvelope(${p1}, ${p2}, ${p3}, ${p4}, {bbox_srid}), {native_srid})")
        } else {
            format!("ST_MakeEnvelope(${p1}, ${p2}, ${p3}, ${p4}, {native_srid})")
        };
        where_parts.push(format!(
            "({gexpr} && {env_expr} AND ST_Intersects({gexpr}, {env_expr}))"
        ));
    }

    // CQL2 filter pushdown (`VEC-04`)
    let mut residual_filter = None;
    if let Some(expr) = &query.filter {
        let compiled = compile_sql_filter(SqlDialect::PostGis, expr, table_schema, next_param)?;
        if compiled.sql != "1 = 1" {
            where_parts.push(compiled.sql);
            next_param += compiled.params.len();
            filter_params.extend(compiled.params);
        }
        residual_filter = compiled.residual;
    }

    let mut sql = format!("SELECT {} FROM {from_expr}", select_cols.join(", "));
    if !where_parts.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&where_parts.join(" AND "));
    }

    // Sort pushdown (`VEC-04`)
    if !query.sort_by.is_empty() {
        let mut order_items = Vec::new();
        for s in &query.sort_by {
            if table_schema.field(&s.field).is_some() {
                validate_sql_ident(&s.field)?;
                let dir = match s.direction {
                    SortDirection::Asc => "ASC",
                    SortDirection::Desc => "DESC",
                };
                order_items.push(format!("{} {dir}", quote_sql_ident(&s.field)));
            }
        }
        if !order_items.is_empty() {
            sql.push_str(" ORDER BY ");
            sql.push_str(&order_items.join(", "));
        }
    }

    // Pagination pushdown only when no residual in-memory filter exists
    if residual_filter.is_none() && query.clip_geometry.is_none() && query.dimensions.is_empty() {
        if let Some(limit) = query.limit {
            let p = next_param;
            next_param += 1;
            filter_params.push(Literal::Int(i64::try_from(limit).unwrap_or(i64::MAX)));
            sql.push_str(&format!(" LIMIT ${p}"));
        }
        if let Some(offset) = query.offset {
            let p = next_param;
            filter_params.push(Literal::Int(i64::try_from(offset).unwrap_or(i64::MAX)));
            sql.push_str(&format!(" OFFSET ${p}"));
        }
    }

    Ok(BuiltPostGisQuery {
        sql,
        view_params,
        filter_params,
        residual_filter,
    })
}

/// Build a parameterized PostGIS `ST_AsMVT` / `ST_AsMVTGeom` fast-path SQL query (`VEC-06`).
pub fn build_postgis_mvt_sql(
    schema_name: &str,
    table_schema: &FeatureSchema,
    is_geography: bool,
    req: &NativeMvtRequest,
) -> GsResult<(String, Vec<Literal>)> {
    validate_sql_ident(schema_name)?;
    validate_sql_ident(&table_schema.native_name)?;
    let geom_col = table_schema
        .geometry_column
        .as_deref()
        .ok_or_else(|| GsError::Query {
            message: format!(
                "layer '{}' has no geometry column for ST_AsMVT",
                table_schema.native_name
            ),
        })?;
    validate_sql_ident(geom_col)?;

    let native_srid = table_schema
        .geometry_field()
        .and_then(|f| f.srid)
        .unwrap_or(4326);
    let tile_srid = req
        .tile_crs
        .epsg_code()
        .and_then(|c| i32::try_from(c).ok())
        .unwrap_or(3857);

    let gexpr = if is_geography {
        format!("{}::geometry", quote_sql_ident(geom_col))
    } else {
        quote_sql_ident(geom_col)
    };
    let transformed = if native_srid != tile_srid {
        format!("ST_Transform({gexpr}, {tile_srid})")
    } else {
        gexpr.clone()
    };

    let mut params: Vec<Literal> = vec![
        Literal::Float(req.tile_bbox.min_x),
        Literal::Float(req.tile_bbox.min_y),
        Literal::Float(req.tile_bbox.max_x),
        Literal::Float(req.tile_bbox.max_y),
        Literal::Int(i64::from(req.extent)),
        Literal::Int(i64::from(req.buffer)),
        Literal::String(req.layer_name.clone()),
    ];
    let mut next_param = 8usize;

    let mut prop_cols = Vec::new();
    for f in &table_schema.fields {
        if f.name == geom_col {
            continue;
        }
        if let Some(allowed) = &req.properties {
            if !allowed.iter().any(|p| p == &f.name) {
                continue;
            }
        }
        validate_sql_ident(&f.name)?;
        prop_cols.push(quote_sql_ident(&f.name));
    }

    let extra_select = if prop_cols.is_empty() {
        String::new()
    } else {
        format!(", {}", prop_cols.join(", "))
    };

    let envelope_in_native = if native_srid != tile_srid {
        format!("ST_Transform(ST_MakeEnvelope($1, $2, $3, $4, {tile_srid}), {native_srid})")
    } else {
        format!("ST_MakeEnvelope($1, $2, $3, $4, {tile_srid})")
    };

    let mut where_parts = vec![format!("({gexpr} && {envelope_in_native})")];
    if let Some(expr) = &req.filter {
        let compiled = compile_sql_filter(SqlDialect::PostGis, expr, table_schema, next_param)?;
        if compiled.sql != "1 = 1" {
            where_parts.push(compiled.sql);
            next_param += compiled.params.len();
            params.extend(compiled.params);
        }
    }
    if let Some(clip) = &req.clip_geometry {
        let wkt = gs_geo::to_wkt(clip);
        params.push(Literal::String(wkt));
        where_parts.push(format!(
            "ST_Intersects({gexpr}, ST_GeomFromText(${next_param}, {native_srid}))"
        ));
    }

    let sql = format!(
        "WITH mvtgeom AS (\
            SELECT ST_AsMVTGeom({transformed}, ST_MakeEnvelope($1, $2, $3, $4, {tile_srid}), $5::int4, $6::int4, true) AS geom{extra_select} \
            FROM {}.{} \
            WHERE {}\
         ) \
         SELECT COALESCE(ST_AsMVT(mvtgeom.*, $7, $5::int4, 'geom'), ''::bytea) AS tile FROM mvtgeom WHERE geom IS NOT NULL",
        quote_sql_ident(schema_name),
        quote_sql_ident(&table_schema.native_name),
        where_parts.join(" AND ")
    );

    Ok((sql, params))
}

#[derive(Debug, Clone)]
struct PostGisLayerCache {
    schema: Arc<FeatureSchema>,
    is_geography: bool,
    is_view: bool,
}

/// PostgreSQL / PostGIS vector store implementing [`VectorStore`] and [`VectorTransactionalStore`].
#[derive(Debug)]
pub struct PostGisStore {
    config: PostGisConfig,
    pool: PgPool,
    sql_views: BTreeMap<String, SqlViewDefinition>,
    schema_cache: RwLock<HashMap<String, PostGisLayerCache>>,
}

impl PostGisStore {
    /// Connect (lazily via [`PostGisPoolManager`]) using the provided [`PostGisConfig`].
    pub async fn connect(config: PostGisConfig) -> GsResult<Self> {
        validate_sql_ident(&config.schema)?;
        let pool = PostGisPoolManager::global().get_or_connect(&config).await?;
        let mut sql_views = BTreeMap::new();
        for view in &config.sql_views {
            sql_views.insert(view.name.clone(), view.clone());
        }
        Ok(Self {
            config,
            pool,
            sql_views,
            schema_cache: RwLock::new(HashMap::new()),
        })
    }

    /// Register or update a parameterized SQL View on this store (`VEC-10`).
    pub fn register_sql_view(&self, view: SqlViewDefinition) -> GsResult<()> {
        validate_sql_ident(&view.name)?;
        validate_sql_ident(&view.geometry_column)?;
        let mut fields = Vec::new();
        if let Some(pk) = &view.pk_column {
            validate_sql_ident(pk)?;
            fields.push(FieldDef::new(pk.clone(), FieldType::String).not_null());
        }
        fields.push(FieldDef::geometry(
            view.geometry_column.clone(),
            view.geometry_type,
            Some(view.srid),
        ));
        let mut schema = FeatureSchema::new(view.name.clone(), fields);
        schema.primary_key = view.pk_column.clone();
        self.schema_cache.write().insert(
            view.name,
            PostGisLayerCache {
                schema: Arc::new(schema),
                is_geography: false,
                is_view: true,
            },
        );
        Ok(())
    }

    async fn resolve_layer(&self, native_name: &str) -> GsResult<PostGisLayerCache> {
        validate_sql_ident(native_name)?;
        if let Some(cached) = self.schema_cache.read().get(native_name) {
            return Ok(cached.clone());
        }
        if let Some(view) = self.sql_views.get(native_name) {
            let mut fields = Vec::new();
            if let Some(pk) = &view.pk_column {
                fields.push(FieldDef::new(pk.clone(), FieldType::String).not_null());
            }
            fields.push(FieldDef::geometry(
                view.geometry_column.clone(),
                view.geometry_type,
                Some(view.srid),
            ));
            let mut schema = FeatureSchema::new(view.name.clone(), fields);
            schema.primary_key = view.pk_column.clone();
            let entry = PostGisLayerCache {
                schema: Arc::new(schema),
                is_geography: false,
                is_view: true,
            };
            self.schema_cache
                .write()
                .insert(native_name.to_owned(), entry.clone());
            return Ok(entry);
        }

        // Introspect geometry_columns & geography_columns (`VEC-03`)
        let geom_row = sqlx::query(
            "SELECT f_geometry_column AS gcol, srid, type AS gtype, false AS is_geog \
             FROM geometry_columns \
             WHERE f_table_schema = $1 AND f_table_name = $2 \
             UNION ALL \
             SELECT f_geography_column AS gcol, srid, type AS gtype, true AS is_geog \
             FROM geography_columns \
             WHERE f_table_schema = $1 AND f_table_name = $2 \
             LIMIT 1",
        )
        .bind(&self.config.schema)
        .bind(native_name)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_pg_err)?;

        let (geom_col, srid, gtype, is_geography) = match geom_row {
            Some(row) => (
                Some(row.try_get::<String, _>("gcol").map_err(map_pg_err)?),
                row.try_get::<i32, _>("srid").unwrap_or(4326),
                parse_pg_geom_type(&row.try_get::<String, _>("gtype").unwrap_or_default()),
                row.try_get::<bool, _>("is_geog").unwrap_or(false),
            ),
            None => (None, 4326, GeometryType::Geometry, false),
        };

        // Introspect columns (`information_schema.columns`)
        let col_rows = sqlx::query(
            "SELECT column_name, data_type, udt_name, is_nullable, character_maximum_length \
             FROM information_schema.columns \
             WHERE table_schema = $1 AND table_name = $2 \
             ORDER BY ordinal_position",
        )
        .bind(&self.config.schema)
        .bind(native_name)
        .fetch_all(&self.pool)
        .await
        .map_err(map_pg_err)?;

        if col_rows.is_empty() {
            return Err(GsError::not_found("postgis_layer", native_name));
        }

        // Discover primary key column (`VEC-09`)
        let pk_col: Option<String> = sqlx::query_scalar(
            "SELECT a.attname \
             FROM pg_index i \
             JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey) \
             JOIN pg_class c ON c.oid = i.indrelid \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE i.indisprimary AND n.nspname = $1 AND c.relname = $2 \
             LIMIT 1",
        )
        .bind(&self.config.schema)
        .bind(native_name)
        .fetch_optional(&self.pool)
        .await
        .unwrap_or(None);

        // Check whether relation is a view / materialized view (`VEC-02`)
        let relkind: Option<String> = sqlx::query_scalar(
            "SELECT c.relkind::text FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = $1 AND c.relname = $2",
        )
        .bind(&self.config.schema)
        .bind(native_name)
        .fetch_optional(&self.pool)
        .await
        .unwrap_or(None);
        let is_view = matches!(relkind.as_deref(), Some("v" | "m"));

        let mut fields = Vec::with_capacity(col_rows.len());
        for crow in col_rows {
            let cname: String = crow.try_get("column_name").map_err(map_pg_err)?;
            let dtype: String = crow.try_get("data_type").unwrap_or_default();
            let udt: String = crow.try_get("udt_name").unwrap_or_default();
            let nullable: bool = crow
                .try_get::<String, _>("is_nullable")
                .map(|s| s.eq_ignore_ascii_case("YES"))
                .unwrap_or(true);
            let max_len: Option<i32> = crow.try_get("character_maximum_length").ok().flatten();

            if geom_col.as_deref() == Some(cname.as_str())
                || udt.eq_ignore_ascii_case("geometry")
                || udt.eq_ignore_ascii_case("geography")
            {
                let mut gd = FieldDef::geometry(cname, gtype, Some(srid));
                gd.nullable = nullable;
                fields.push(gd);
            } else {
                let mut fd = FieldDef::new(cname, map_pg_type(&dtype, &udt));
                fd.nullable = nullable;
                fd.max_length = max_len.and_then(|v| usize::try_from(v).ok());
                fields.push(fd);
            }
        }

        let mut schema = FeatureSchema::new(native_name, fields);
        schema.primary_key = pk_col;
        let entry = PostGisLayerCache {
            schema: Arc::new(schema),
            is_geography,
            is_view,
        };
        self.schema_cache
            .write()
            .insert(native_name.to_owned(), entry.clone());
        Ok(entry)
    }
}

fn map_pg_err(e: sqlx::Error) -> GsError {
    GsError::Store {
        message: format!("PostGIS error: {e}"),
    }
}

fn parse_pg_geom_type(raw: &str) -> GeometryType {
    match raw.trim().to_ascii_uppercase().as_str() {
        "POINT" | "POINTZ" | "POINTM" | "POINTZM" => GeometryType::Point,
        "LINESTRING" | "LINESTRINGZ" | "LINESTRINGM" | "LINESTRINGZM" => GeometryType::LineString,
        "POLYGON" | "POLYGONZ" | "POLYGONM" | "POLYGONZM" => GeometryType::Polygon,
        "MULTIPOINT" | "MULTIPOINTZ" => GeometryType::MultiPoint,
        "MULTILINESTRING" | "MULTILINESTRINGZ" => GeometryType::MultiLineString,
        "MULTIPOLYGON" | "MULTIPOLYGONZ" => GeometryType::MultiPolygon,
        "GEOMETRYCOLLECTION" => GeometryType::GeometryCollection,
        _ => GeometryType::Geometry,
    }
}

fn map_pg_type(data_type: &str, udt: &str) -> FieldType {
    let dt = data_type.to_ascii_lowercase();
    let u = udt.to_ascii_lowercase();
    if dt == "boolean" || u == "bool" {
        FieldType::Boolean
    } else if dt == "smallint" || dt == "integer" || u == "int2" || u == "int4" {
        FieldType::Int32
    } else if dt == "bigint" || u == "int8" {
        FieldType::Int64
    } else if dt == "real" || u == "float4" {
        FieldType::Float32
    } else if dt == "double precision" || u == "float8" {
        FieldType::Float64
    } else if dt == "numeric" || dt == "decimal" {
        FieldType::Decimal
    } else if dt == "bytea" {
        FieldType::Binary
    } else if dt == "date" {
        FieldType::Date
    } else if dt.starts_with("timestamp") {
        FieldType::DateTime
    } else if dt == "uuid" {
        FieldType::Uuid
    } else if dt == "json" || dt == "jsonb" {
        FieldType::Json
    } else {
        FieldType::String
    }
}

fn bind_pg_view_param<'q>(
    q: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    p: &'q BoundSqlParam,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match p {
        BoundSqlParam::Text(s) => q.bind(s.as_str()),
        BoundSqlParam::Int64(i) => q.bind(*i),
        BoundSqlParam::Float64(f) => q.bind(*f),
        BoundSqlParam::Boolean(b) => q.bind(*b),
    }
}

fn bind_pg_literal<'q>(
    q: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    lit: &'q Literal,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match lit {
        Literal::Null => q.bind(Option::<String>::None),
        Literal::Bool(b) => q.bind(*b),
        Literal::Int(i) => q.bind(*i),
        Literal::Float(f) => q.bind(*f),
        Literal::String(s) => q.bind(s.as_str()),
        Literal::Date(d) => q.bind(*d),
        Literal::Timestamp(dt) => q.bind(*dt),
        other => q.bind(format!("{other:?}")),
    }
}

fn bind_pg_property<'q>(
    q: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    val: &'q PropertyValue,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match val {
        PropertyValue::Null => q.bind(Option::<String>::None),
        PropertyValue::Bool(b) => q.bind(*b),
        PropertyValue::Int(i) => q.bind(*i),
        PropertyValue::Float(f) => q.bind(*f),
        PropertyValue::String(s) => q.bind(s.as_str()),
        PropertyValue::Bytes(b) => q.bind(b.as_slice()),
        PropertyValue::Date(d) => q.bind(*d),
        PropertyValue::DateTime(dt) => q.bind(*dt),
        PropertyValue::Uuid(u) => q.bind(*u),
        PropertyValue::Json(v) => q.bind(v.clone()),
        PropertyValue::Array(_) => q.bind(val.to_json_value()),
    }
}

fn pg_row_to_feature(row: &PgRow) -> GsResult<Feature> {
    let mut fid = String::new();
    let mut geometry = None;
    let mut properties = BTreeMap::new();

    for (idx, col) in row.columns().iter().enumerate() {
        let name = col.name();
        let raw = row.try_get_raw(idx).map_err(map_pg_err)?;
        if name == "__gs_fid" {
            if !raw.is_null() {
                fid = row.try_get::<String, _>(idx).unwrap_or_default();
            }
            continue;
        }
        if name == "__gs_geom_ewkb" {
            if !raw.is_null() {
                let bytes: Vec<u8> = row.try_get(idx).map_err(map_pg_err)?;
                let (g, _) = decode_wkb(&bytes)?;
                geometry = Some(g);
            }
            continue;
        }

        let prop = if raw.is_null() {
            PropertyValue::Null
        } else {
            let tname = raw.type_info().name().to_ascii_uppercase();
            match tname.as_str() {
                "BOOL" => PropertyValue::Bool(row.try_get(idx).map_err(map_pg_err)?),
                "INT2" => {
                    PropertyValue::Int(i64::from(row.try_get::<i16, _>(idx).map_err(map_pg_err)?))
                }
                "INT4" => {
                    PropertyValue::Int(i64::from(row.try_get::<i32, _>(idx).map_err(map_pg_err)?))
                }
                "INT8" => PropertyValue::Int(row.try_get(idx).map_err(map_pg_err)?),
                "FLOAT4" => {
                    PropertyValue::Float(f64::from(row.try_get::<f32, _>(idx).map_err(map_pg_err)?))
                }
                "FLOAT8" => PropertyValue::Float(row.try_get(idx).map_err(map_pg_err)?),
                "BYTEA" => PropertyValue::Bytes(row.try_get(idx).map_err(map_pg_err)?),
                "DATE" => PropertyValue::Date(row.try_get(idx).map_err(map_pg_err)?),
                "TIMESTAMPTZ" => PropertyValue::DateTime(row.try_get(idx).map_err(map_pg_err)?),
                "UUID" => PropertyValue::Uuid(row.try_get(idx).map_err(map_pg_err)?),
                "JSON" | "JSONB" => PropertyValue::Json(row.try_get(idx).map_err(map_pg_err)?),
                _ => row
                    .try_get::<String, _>(idx)
                    .map(PropertyValue::String)
                    .unwrap_or(PropertyValue::Null),
            }
        };
        properties.insert(name.to_owned(), prop);
    }

    Ok(Feature {
        id: fid,
        geometry,
        properties,
    })
}

#[async_trait]
impl VectorStore for PostGisStore {
    fn store_type(&self) -> &'static str {
        store_types::POSTGIS
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            filter_pushdown: true,
            spatial_filter_pushdown: true,
            sort_pushdown: true,
            pagination_pushdown: true,
            fast_count: true,
            simplify_pushdown: true,
            native_mvt: true,
            transactions: true,
            sql_views: true,
            raster_overviews: false,
            dimensions: true,
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let start = Instant::now();
        let ver: String = sqlx::query_scalar("SELECT PostGIS_Full_Version()")
            .fetch_one(&self.pool)
            .await
            .map_err(map_pg_err)?;
        let layers = self.list_native_layers(ctx).await?;
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some(ver),
            message: format!(
                "Connected to PostGIS {}:{}/{} (schema '{}')",
                self.config.host, self.config.port, self.config.database, self.config.schema
            ),
            native_layer_count: Some(layers.len()),
        })
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        ctx.check_cancelled()?;
        let rows = sqlx::query(
            "SELECT gc.f_table_name AS tname, gc.type AS gtype, gc.srid, c.relkind::text AS relkind, \
                    GREATEST(c.reltuples::bigint, 0) AS est_rows \
             FROM ( \
                 SELECT f_table_schema, f_table_name, type, srid FROM geometry_columns \
                 UNION ALL \
                 SELECT f_table_schema, f_table_name, type, srid FROM geography_columns \
             ) gc \
             JOIN pg_namespace n ON n.nspname = gc.f_table_schema \
             JOIN pg_class c ON c.relnamespace = n.oid AND c.relname = gc.f_table_name \
             WHERE gc.f_table_schema = $1 AND c.relkind IN ('r', 'p', 'v', 'm') \
             ORDER BY gc.f_table_name",
        )
        .bind(&self.config.schema)
        .fetch_all(&self.pool)
        .await
        .map_err(map_pg_err)?;

        let mut out = Vec::with_capacity(rows.len() + self.sql_views.len());
        for row in rows {
            let tname: String = row.try_get("tname").map_err(map_pg_err)?;
            let gtype: String = row.try_get("gtype").unwrap_or_default();
            let srid: i32 = row.try_get("srid").unwrap_or(0);
            let relkind: String = row.try_get("relkind").unwrap_or_default();
            let est: i64 = row.try_get("est_rows").unwrap_or(0);
            out.push(NativeLayerMeta {
                native_name: tname.clone(),
                title: Some(tname),
                geometry_type: Some(parse_pg_geom_type(&gtype)),
                native_crs: u32::try_from(srid)
                    .ok()
                    .filter(|&c| c > 0)
                    .map(CrsRef::epsg),
                native_bbox: None,
                estimated_feature_count: u64::try_from(est).ok(),
                is_view: relkind == "v" || relkind == "m",
            });
        }
        for view in self.sql_views.values() {
            out.push(NativeLayerMeta {
                native_name: view.name.clone(),
                title: Some(view.name.clone()),
                geometry_type: Some(view.geometry_type),
                native_crs: u32::try_from(view.srid)
                    .ok()
                    .filter(|&c| c > 0)
                    .map(CrsRef::epsg),
                native_bbox: None,
                estimated_feature_count: None,
                is_view: true,
            });
        }
        Ok(out)
    }

    async fn schema(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        ctx.check_cancelled()?;
        Ok(self.resolve_layer(native_name).await?.schema)
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        ctx.check_cancelled()?;
        let layer = self.resolve_layer(&query.native_name).await?;
        let view_def = self.sql_views.get(&query.native_name);
        let built = build_postgis_select_sql(
            &self.config.schema,
            &layer.schema,
            layer.is_geography,
            view_def,
            query,
        )?;

        let mut q = sqlx::query(&built.sql);
        for vp in &built.view_params {
            q = bind_pg_view_param(q, vp);
        }
        for fp in &built.filter_params {
            q = bind_pg_literal(q, fp);
        }

        let rows = q.fetch_all(&self.pool).await.map_err(map_pg_err)?;
        let mut features = Vec::with_capacity(rows.len());
        for (idx, row) in rows.iter().enumerate() {
            if idx % 128 == 0 {
                ctx.check_cancelled()?;
            }
            features.push(pg_row_to_feature(row)?);
        }

        // Apply only any remaining client-side predicates (residual filter / clip_geometry / dimensions)
        let mut residual_query = query.clone();
        residual_query.bbox = None; // already pushed down
        residual_query.simplify_tolerance = None; // already pushed down
        residual_query.filter = built.residual_filter;
        if residual_query.filter.is_none()
            && residual_query.clip_geometry.is_none()
            && residual_query.dimensions.is_empty()
        {
            residual_query.offset = None;
            residual_query.limit = None;
        }
        let (out_schema, final_feats) =
            apply_query_pipeline(ctx, &layer.schema, features, &residual_query)?;
        Ok(features_to_stream(
            out_schema,
            final_feats,
            query.hints.batch_size,
        ))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        ctx.check_cancelled()?;
        let layer = self.resolve_layer(&query.native_name).await?;
        let view_def = self.sql_views.get(&query.native_name);

        // Fast estimated count via pg_class.reltuples when exact_count == false (`VEC-05`)
        if !query.hints.exact_count
            && view_def.is_none()
            && !layer.is_view
            && query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            let est: Option<i64> = sqlx::query_scalar(
                "SELECT GREATEST(c.reltuples::bigint, 0) FROM pg_class c \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = $1 AND c.relname = $2",
            )
            .bind(&self.config.schema)
            .bind(&query.native_name)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_pg_err)?;
            if let Some(v) = est {
                if v > 0 {
                    return Ok(v as u64);
                }
            }
        }

        let mut q_no_page = query.clone();
        q_no_page.offset = None;
        q_no_page.limit = None;
        q_no_page.sort_by.clear();
        let built = build_postgis_select_sql(
            &self.config.schema,
            &layer.schema,
            layer.is_geography,
            view_def,
            &q_no_page,
        )?;
        if built.residual_filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            let count_sql = format!("SELECT COUNT(*) FROM ({}) AS _cnt", built.sql);
            let mut q = sqlx::query_scalar::<_, i64>(&count_sql);
            for vp in &built.view_params {
                q = match vp {
                    BoundSqlParam::Text(s) => q.bind(s.as_str()),
                    BoundSqlParam::Int64(i) => q.bind(*i),
                    BoundSqlParam::Float64(f) => q.bind(*f),
                    BoundSqlParam::Boolean(b) => q.bind(*b),
                };
            }
            for fp in &built.filter_params {
                q = match fp {
                    Literal::Null => q.bind(Option::<String>::None),
                    Literal::Bool(b) => q.bind(*b),
                    Literal::Int(i) => q.bind(*i),
                    Literal::Float(f) => q.bind(*f),
                    Literal::String(s) => q.bind(s.as_str()),
                    Literal::Date(d) => q.bind(*d),
                    Literal::Timestamp(dt) => q.bind(*dt),
                    other => q.bind(format!("{other:?}")),
                };
            }
            let cnt = q.fetch_one(&self.pool).await.map_err(map_pg_err)?;
            return Ok(u64::try_from(cnt).unwrap_or(0));
        }

        use futures::TryStreamExt;
        let batches: Vec<_> = self
            .query_features(ctx, &q_no_page)
            .await?
            .try_collect()
            .await?;
        Ok(batches.iter().map(|b| b.len() as u64).sum())
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        ctx.check_cancelled()?;
        let layer = self.resolve_layer(&query.native_name).await?;
        let Some(geom_col) = layer.schema.geometry_column.as_deref() else {
            return Ok(None);
        };
        validate_sql_ident(geom_col)?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && !self.sql_views.contains_key(&query.native_name)
        {
            let gexpr = if layer.is_geography {
                format!("{}::geometry", quote_sql_ident(geom_col))
            } else {
                quote_sql_ident(geom_col)
            };
            let sql = format!(
                "SELECT ST_XMin(ext), ST_YMin(ext), ST_XMax(ext), ST_YMax(ext) \
                 FROM (SELECT ST_Extent({gexpr}) AS ext FROM {}.{}) s",
                quote_sql_ident(&self.config.schema),
                quote_sql_ident(&query.native_name)
            );
            let row = sqlx::query(&sql)
                .fetch_one(&self.pool)
                .await
                .map_err(map_pg_err)?;
            let min_x: Option<f64> = row.try_get(0).ok().flatten();
            let min_y: Option<f64> = row.try_get(1).ok().flatten();
            let max_x: Option<f64> = row.try_get(2).ok().flatten();
            let max_y: Option<f64> = row.try_get(3).ok().flatten();
            return Ok(match (min_x, min_y, max_x, max_y) {
                (Some(x0), Some(y0), Some(x1), Some(y1)) => BBox2D::new(x0, y0, x1, y1),
                _ => None,
            });
        }
        use futures::TryStreamExt;
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        let batches: Vec<_> = self.query_features(ctx, &q).await?.try_collect().await?;
        Ok(batches
            .iter()
            .flat_map(|b| b.features.iter())
            .filter_map(Feature::bbox)
            .reduce(|acc, b| acc.union(&b)))
    }

    async fn field_stats(
        &self,
        ctx: &RequestContext,
        native_name: &str,
        field: &str,
    ) -> GsResult<Option<FieldStats>> {
        ctx.check_cancelled()?;
        let layer = self.resolve_layer(native_name).await?;
        let fdef = layer
            .schema
            .field(field)
            .ok_or_else(|| GsError::not_found("field", field))?;
        validate_sql_ident(field)?;
        let qcol = quote_sql_ident(field);
        let tbl = format!(
            "{}.{}",
            quote_sql_ident(&self.config.schema),
            quote_sql_ident(native_name)
        );
        let row = if fdef.field_type.is_numeric() {
            sqlx::query(&format!(
                "SELECT COUNT(*)::bigint, COUNT(*) FILTER (WHERE {qcol} IS NULL)::bigint, \
                        MIN({qcol}::double precision), MAX({qcol}::double precision), \
                        AVG({qcol}::double precision), STDDEV_POP({qcol}::double precision) \
                 FROM {tbl}"
            ))
            .fetch_one(&self.pool)
            .await
            .map_err(map_pg_err)?
        } else {
            sqlx::query(&format!(
                "SELECT COUNT(*)::bigint, COUNT(*) FILTER (WHERE {qcol} IS NULL)::bigint, \
                        NULL::double precision, NULL::double precision, \
                        NULL::double precision, NULL::double precision \
                 FROM {tbl}"
            ))
            .fetch_one(&self.pool)
            .await
            .map_err(map_pg_err)?
        };
        let count: i64 = row.try_get(0).unwrap_or(0);
        let null_count: i64 = row.try_get(1).unwrap_or(0);
        let min: Option<f64> = row.try_get(2).ok().flatten();
        let max: Option<f64> = row.try_get(3).ok().flatten();
        let mean: Option<f64> = row.try_get(4).ok().flatten();
        let stddev: Option<f64> = row.try_get(5).ok().flatten();

        let distinct_rows: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT DISTINCT {qcol}::text FROM {tbl} WHERE {qcol} IS NOT NULL ORDER BY 1 LIMIT 256"
        ))
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        Ok(Some(FieldStats {
            field_name: field.to_owned(),
            count: u64::try_from(count).unwrap_or(0),
            null_count: u64::try_from(null_count).unwrap_or(0),
            min,
            max,
            mean,
            stddev,
            distinct_values: distinct_rows.into_iter().map(Value::String).collect(),
        }))
    }

    async fn native_mvt_tile(
        &self,
        ctx: &RequestContext,
        req: &NativeMvtRequest,
    ) -> GsResult<Option<Bytes>> {
        ctx.check_cancelled()?;
        let layer = self.resolve_layer(&req.native_name).await?;
        let (sql, params) =
            build_postgis_mvt_sql(&self.config.schema, &layer.schema, layer.is_geography, req)?;
        let mut q = sqlx::query_scalar::<_, Vec<u8>>(&sql);
        for p in &params {
            q = match p {
                Literal::Null => q.bind(Option::<String>::None),
                Literal::Bool(b) => q.bind(*b),
                Literal::Int(i) => q.bind(*i),
                Literal::Float(f) => q.bind(*f),
                Literal::String(s) => q.bind(s.as_str()),
                Literal::Date(d) => q.bind(*d),
                Literal::Timestamp(dt) => q.bind(*dt),
                other => q.bind(format!("{other:?}")),
            };
        }
        let tile = q.fetch_one(&self.pool).await.map_err(map_pg_err)?;
        Ok(Some(Bytes::from(tile)))
    }

    fn transaction_cap(&self) -> Option<&dyn VectorTransactionalStore> {
        Some(self)
    }
}

#[async_trait]
impl VectorTransactionalStore for PostGisStore {
    async fn execute_transaction(
        &self,
        ctx: &RequestContext,
        ops: Vec<TransactionOp>,
    ) -> GsResult<TransactionResult> {
        ctx.check_cancelled()?;
        let mut tx = self.pool.begin().await.map_err(map_pg_err)?;
        let mut result = TransactionResult::default();
        let mut affected: Option<BBox2D> = None;

        let mut expand_bbox = |bb: Option<BBox2D>| {
            if let Some(b) = bb {
                affected = Some(match affected {
                    Some(prev) => prev.union(&b),
                    None => b,
                });
            }
        };

        for op in ops {
            ctx.check_cancelled()?;
            match op {
                TransactionOp::Insert {
                    native_name,
                    features,
                } => {
                    let layer = self.resolve_layer(&native_name).await?;
                    let geom_col = layer.schema.geometry_column.as_deref();
                    let srid = layer.schema.geometry_field().and_then(|f| f.srid);
                    let pk_col = layer.schema.primary_key.as_deref();
                    let tbl = format!(
                        "{}.{}",
                        quote_sql_ident(&self.config.schema),
                        quote_sql_ident(&native_name)
                    );

                    for feat in features {
                        expand_bbox(feat.bbox());
                        let mut cols = Vec::new();
                        let mut placeholders = Vec::new();
                        let mut prop_vals = Vec::new();
                        let mut ewkb_opt = None;
                        let mut idx = 1usize;

                        if let Some(gcol) = geom_col {
                            validate_sql_ident(gcol)?;
                            cols.push(quote_sql_ident(gcol));
                            if let Some(g) = &feat.geometry {
                                ewkb_opt = Some(encode_ewkb(g, srid));
                                placeholders.push(format!("ST_GeomFromEWKB(${idx})"));
                                idx += 1;
                            } else {
                                placeholders.push("NULL".to_owned());
                            }
                        }
                        for (k, v) in &feat.properties {
                            if Some(k.as_str()) == geom_col || Some(k.as_str()) == pk_col {
                                continue;
                            }
                            if layer.schema.field(k).is_none() {
                                return Err(GsError::invalid_param(
                                    k,
                                    format!(
                                        "unknown column '{k}' in PostGIS table '{native_name}'"
                                    ),
                                ));
                            }
                            validate_sql_ident(k)?;
                            cols.push(quote_sql_ident(k));
                            placeholders.push(format!("${idx}"));
                            prop_vals.push(v.clone());
                            idx += 1;
                        }
                        let returning = pk_col
                            .map(|p| format!(" RETURNING {}::text", quote_sql_ident(p)))
                            .unwrap_or_else(|| " RETURNING ctid::text".to_owned());
                        let sql = format!(
                            "INSERT INTO {tbl} ({}) VALUES ({}){returning}",
                            cols.join(", "),
                            placeholders.join(", ")
                        );
                        let mut q = sqlx::query(&sql);
                        if let Some(ewkb) = &ewkb_opt {
                            q = q.bind(ewkb.as_slice());
                        }
                        for val in &prop_vals {
                            q = bind_pg_property(q, val);
                        }
                        let row = q.fetch_one(&mut *tx).await.map_err(map_pg_err)?;
                        let fid: String = row.try_get(0).unwrap_or_default();
                        result.inserted_fids.push(fid);
                    }
                }
                TransactionOp::Update {
                    native_name,
                    filter,
                    properties,
                    geometry,
                } => {
                    let layer = self.resolve_layer(&native_name).await?;
                    let geom_col = layer.schema.geometry_column.as_deref();
                    let srid = layer.schema.geometry_field().and_then(|f| f.srid);
                    let tbl = format!(
                        "{}.{}",
                        quote_sql_ident(&self.config.schema),
                        quote_sql_ident(&native_name)
                    );

                    let mut set_parts = Vec::new();
                    let mut idx = 1usize;
                    let ewkb_opt = geometry.as_ref().map(|g| encode_ewkb(g, srid));
                    if let (Some(_), Some(gcol)) = (&ewkb_opt, geom_col) {
                        validate_sql_ident(gcol)?;
                        set_parts.push(format!(
                            "{} = ST_GeomFromEWKB(${idx})",
                            quote_sql_ident(gcol)
                        ));
                        idx += 1;
                        if let Some(g) = &geometry {
                            expand_bbox(geometry_bbox(g));
                        }
                    }
                    let mut prop_vals = Vec::new();
                    for (k, v) in &properties {
                        if Some(k.as_str()) == geom_col {
                            continue;
                        }
                        if layer.schema.field(k).is_none() {
                            return Err(GsError::invalid_param(
                                k,
                                format!("unknown column '{k}' in PostGIS table '{native_name}'"),
                            ));
                        }
                        validate_sql_ident(k)?;
                        set_parts.push(format!("{} = ${idx}", quote_sql_ident(k)));
                        prop_vals.push(v.clone());
                        idx += 1;
                    }
                    if set_parts.is_empty() {
                        continue;
                    }

                    let mut filter_params = Vec::new();
                    let where_sql = if let Some(expr) = &filter {
                        let compiled =
                            compile_sql_filter(SqlDialect::PostGis, expr, &layer.schema, idx)?;
                        if compiled.residual.is_some() {
                            return Err(GsError::Filter {
                                message: "PostGIS WFS-T Update filter contains non-SQL-pushable expression".to_owned(),
                            });
                        }
                        filter_params = compiled.params;
                        format!(" WHERE {}", compiled.sql)
                    } else {
                        String::new()
                    };

                    let sql = format!("UPDATE {tbl} SET {}{where_sql}", set_parts.join(", "));
                    let mut q = sqlx::query(&sql);
                    if let Some(ewkb) = &ewkb_opt {
                        q = q.bind(ewkb.as_slice());
                    }
                    for v in &prop_vals {
                        q = bind_pg_property(q, v);
                    }
                    for fp in &filter_params {
                        q = bind_pg_literal(q, fp);
                    }
                    let done = q.execute(&mut *tx).await.map_err(map_pg_err)?;
                    result.updated_count += done.rows_affected();
                }
                TransactionOp::Replace {
                    native_name,
                    fid,
                    feature,
                } => {
                    let layer = self.resolve_layer(&native_name).await?;
                    let pk_col = layer.schema.primary_key.as_deref().ok_or_else(|| {
                        GsError::UnsupportedOperation {
                            operation: "replace".to_owned(),
                            message: format!(
                                "PostGIS table '{native_name}' has no primary key for Replace"
                            ),
                        }
                    })?;
                    validate_sql_ident(pk_col)?;
                    let geom_col = layer.schema.geometry_column.as_deref();
                    let srid = layer.schema.geometry_field().and_then(|f| f.srid);
                    let tbl = format!(
                        "{}.{}",
                        quote_sql_ident(&self.config.schema),
                        quote_sql_ident(&native_name)
                    );
                    expand_bbox(feature.bbox());

                    let mut set_parts = Vec::new();
                    let mut prop_vals = Vec::new();
                    let mut idx = 1usize;
                    let ewkb_opt = feature.geometry.as_ref().map(|g| encode_ewkb(g, srid));
                    if let Some(gcol) = geom_col {
                        validate_sql_ident(gcol)?;
                        if ewkb_opt.is_some() {
                            set_parts.push(format!(
                                "{} = ST_GeomFromEWKB(${idx})",
                                quote_sql_ident(gcol)
                            ));
                            idx += 1;
                        } else {
                            set_parts.push(format!("{} = NULL", quote_sql_ident(gcol)));
                        }
                    }
                    for fdef in &layer.schema.fields {
                        if Some(fdef.name.as_str()) == geom_col || fdef.name == pk_col {
                            continue;
                        }
                        validate_sql_ident(&fdef.name)?;
                        set_parts.push(format!("{} = ${idx}", quote_sql_ident(&fdef.name)));
                        prop_vals.push(
                            feature
                                .properties
                                .get(&fdef.name)
                                .cloned()
                                .unwrap_or(PropertyValue::Null),
                        );
                        idx += 1;
                    }
                    let sql = format!(
                        "UPDATE {tbl} SET {} WHERE {}::text = ${idx}",
                        set_parts.join(", "),
                        quote_sql_ident(pk_col)
                    );
                    let mut q = sqlx::query(&sql);
                    if let Some(ewkb) = &ewkb_opt {
                        q = q.bind(ewkb.as_slice());
                    }
                    for v in &prop_vals {
                        q = bind_pg_property(q, v);
                    }
                    q = q.bind(fid.as_str());
                    let done = q.execute(&mut *tx).await.map_err(map_pg_err)?;
                    if done.rows_affected() == 0 {
                        return Err(GsError::not_found("feature", &fid));
                    }
                    result.replaced_count += done.rows_affected();
                }
                TransactionOp::Delete {
                    native_name,
                    filter,
                    fids,
                } => {
                    let layer = self.resolve_layer(&native_name).await?;
                    let pk_col = layer.schema.primary_key.as_deref();
                    let tbl = format!(
                        "{}.{}",
                        quote_sql_ident(&self.config.schema),
                        quote_sql_ident(&native_name)
                    );
                    let mut where_parts = Vec::new();
                    let mut params = Vec::new();
                    let mut idx = 1usize;

                    if !fids.is_empty() {
                        let id_col = pk_col.unwrap_or("ctid");
                        if pk_col.is_some() {
                            validate_sql_ident(id_col)?;
                        }
                        let mut phs = Vec::with_capacity(fids.len());
                        for f in &fids {
                            phs.push(format!("${idx}"));
                            params.push(Literal::String(f.clone()));
                            idx += 1;
                        }
                        let lhs = if pk_col.is_some() {
                            format!("{}::text", quote_sql_ident(id_col))
                        } else {
                            "ctid::text".to_owned()
                        };
                        where_parts.push(format!("({lhs} IN ({}))", phs.join(", ")));
                    }

                    if let Some(expr) = &filter {
                        let compiled =
                            compile_sql_filter(SqlDialect::PostGis, expr, &layer.schema, idx)?;
                        if compiled.residual.is_some() {
                            return Err(GsError::Filter {
                                message: "PostGIS WFS-T Delete filter contains non-SQL-pushable expression".to_owned(),
                            });
                        }
                        where_parts.push(compiled.sql);
                        params.extend(compiled.params);
                    }

                    let sql = if where_parts.is_empty() {
                        format!("DELETE FROM {tbl}")
                    } else {
                        format!("DELETE FROM {tbl} WHERE {}", where_parts.join(" OR "))
                    };
                    let mut q = sqlx::query(&sql);
                    for p in &params {
                        q = bind_pg_literal(q, p);
                    }
                    let done = q.execute(&mut *tx).await.map_err(map_pg_err)?;
                    result.deleted_count += done.rows_affected();
                }
            }
        }

        tx.commit().await.map_err(map_pg_err)?;
        result.affected_bbox = affected;
        Ok(result)
    }
}

/// Factory for [`PostGisStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct PostGisStoreFactory;

#[async_trait]
impl StoreFactory for PostGisStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("PostGIS Spatial Database")
            .field(ParamFieldDescriptor {
                name: "host".to_owned(),
                title: "Host".to_owned(),
                description: "PostgreSQL server hostname or IP address".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: Some(Value::String("127.0.0.1".to_owned())),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "port".to_owned(),
                title: "Port".to_owned(),
                description: "PostgreSQL TCP port".to_owned(),
                json_type: "integer".to_owned(),
                required: false,
                secret: false,
                default_value: Some(serde_json::json!(5432)),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "database".to_owned(),
                title: "Database".to_owned(),
                description: "Target PostGIS database name".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "schema".to_owned(),
                title: "Schema".to_owned(),
                description: "Database schema to expose (default 'public')".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("public".to_owned())),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "username".to_owned(),
                title: "Username".to_owned(),
                description: "Database role username".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: Some(Value::String("postgres".to_owned())),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "password".to_owned(),
                title: "Password".to_owned(),
                description: "Database password (encrypted at rest, redacted on read)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: true,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "ssl_mode".to_owned(),
                title: "TLS / SSL Mode".to_owned(),
                description: "PostgreSQL TLS negotiation mode".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("prefer".to_owned())),
                enum_values: vec![
                    Value::String("disable".to_owned()),
                    Value::String("allow".to_owned()),
                    Value::String("prefer".to_owned()),
                    Value::String("require".to_owned()),
                    Value::String("verify-ca".to_owned()),
                    Value::String("verify-full".to_owned()),
                ],
            })
            .field(ParamFieldDescriptor {
                name: "max_connections".to_owned(),
                title: "Max Pool Connections".to_owned(),
                description: "Maximum pooled connections shared per normalized endpoint".to_owned(),
                json_type: "integer".to_owned(),
                required: false,
                secret: false,
                default_value: Some(serde_json::json!(10)),
                enum_values: Vec::new(),
            })
            .build();

        StoreFactoryDescriptor {
            type_id: store_types::POSTGIS.to_owned(),
            display_name: "PostGIS".to_owned(),
            description: "PostgreSQL/PostGIS spatial database driver with ST_AsMVT fast path, WFS-T transactions, and regex-validated parameterized SQL Views".to_owned(),
            kind: StoreKind::Vector,
            capabilities: StoreCapabilities {
                filter_pushdown: true,
                spatial_filter_pushdown: true,
                sort_pushdown: true,
                pagination_pushdown: true,
                fast_count: true,
                simplify_pushdown: true,
                native_mvt: true,
                transactions: true,
                sql_views: true,
                raster_overviews: false,
                dimensions: true,
            },
            param_schema,
            secret_fields,
            file_extensions: Vec::new(),
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let cfg = PostGisConfig::from_params(params)?;
        let _ = cfg.to_connect_options()?;
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        let cfg = PostGisConfig::from_params(params)?;
        let store = PostGisStore::connect(cfg).await?;
        Ok(StoreHandle::Vector(Arc::new(store)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        let cfg = PostGisConfig::from_params(params)?;
        let store = PostGisStore::connect(cfg).await?;
        store.test_connection(ctx).await
    }
}
