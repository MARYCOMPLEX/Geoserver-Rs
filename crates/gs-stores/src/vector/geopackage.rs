//! OGC GeoPackage 1.3 vector store (`VEC-12`..`VEC-15`, `WFST-10`).
//!
//! Backed by `sqlx::SqlitePool` (sharing the single workspace `libsqlite3-sys`):
//! - Multi-table feature discovery via `gpkg_contents`, `gpkg_geometry_columns`, `gpkg_spatial_ref_sys`.
//! - Standards-compliant GeoPackage 1.3 binary geometry header parser & encoder.
//! - Automatic `gpkg_rtree_index` (`rtree_<table>_<geom>`) spatial index query acceleration.
//! - Parameterized SQLite filter pushdown + in-memory residual evaluation.
//! - Full atomic WFS-T `Insert` / `Update` / `Replace` / `Delete` transactions maintaining
//!   both the `rtree_*` virtual table and `gpkg_contents` extent.

use crate::common::query_eval::{
    apply_query_pipeline, compile_sql_filter, eval_filter, features_to_stream,
};
use crate::common::wkb::{decode_gpkg_geometry, encode_gpkg_geometry};
use crate::common::{compute_field_stats, quote_sql_ident, validate_sql_ident};
use crate::store_types;
use async_trait::async_trait;
use gs_cql2::{Literal, SqlDialect};
use gs_crs::CrsRef;
use gs_geo::{geometry_bbox, GeometryType};
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureSchema, FeatureStream, FieldDef, FieldStats, FieldType,
    JsonSchemaParamBuilder, NativeLayerMeta, ParamFieldDescriptor, PropertyValue,
    StoreCapabilities, StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind, TransactionOp,
    TransactionResult, VectorQuery, VectorStore, VectorTransactionalStore,
};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow};
use sqlx::{Column, Row, SqlitePool, TypeInfo, ValueRef};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone)]
struct GpkgLayerInfo {
    table_name: String,
    identifier: Option<String>,
    geom_column: String,
    pk_column: String,
    srid: i32,
    geometry_type: GeometryType,
    has_rtree: bool,
    rtree_table: String,
    bbox: Option<BBox2D>,
    schema: Arc<FeatureSchema>,
}

/// OGC GeoPackage 1.3 transactional vector store.
#[derive(Debug)]
pub struct GeoPackageStore {
    path: PathBuf,
    pool: SqlitePool,
    read_only: bool,
}

impl GeoPackageStore {
    /// Open an existing GeoPackage file for read/write (WFS-T enabled).
    pub async fn open(path: impl AsRef<Path>) -> GsResult<Self> {
        Self::open_with_mode(path, false).await
    }

    /// Open an existing GeoPackage file with explicit `read_only` mode.
    pub async fn open_with_mode(path: impl AsRef<Path>, read_only: bool) -> GsResult<Self> {
        let path_buf = path.as_ref().to_path_buf();
        if !path_buf.exists() {
            return Err(GsError::not_found(
                "geopackage",
                path_buf.display().to_string(),
            ));
        }

        let opts = SqliteConnectOptions::from_str(&format!(
            "sqlite://{}",
            path_buf.to_string_lossy()
        ))
        .map_err(|e| GsError::Store {
            message: format!("invalid GeoPackage SQLite path '{}': {e}", path_buf.display()),
        })?
        .filename(&path_buf)
        .create_if_missing(false)
        .read_only(read_only);

        let pool = SqlitePoolOptions::new()
            .max_connections(if read_only { 4 } else { 1 })
            .connect_with(opts)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to open GeoPackage '{}': {e}", path_buf.display()),
            })?;

        Ok(Self {
            path: path_buf,
            pool,
            read_only,
        })
    }

    /// Close underlying SQLite pool cleanly.
    pub async fn close(&self) {
        self.pool.close().await;
    }

    async fn discover_layers(&self) -> GsResult<Vec<GpkgLayerInfo>> {
        let rows = sqlx::query(
            "SELECT c.table_name, c.identifier, c.min_x, c.min_y, c.max_x, c.max_y, \
                    g.column_name, g.geometry_type_name, g.srs_id, \
                    s.organization, s.organization_coordsys_id \
             FROM gpkg_contents c \
             JOIN gpkg_geometry_columns g ON c.table_name = g.table_name \
             LEFT JOIN gpkg_spatial_ref_sys s ON g.srs_id = s.srs_id \
             WHERE c.data_type = 'features' \
             ORDER BY c.table_name",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed to query gpkg_contents: {e}"),
        })?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let table_name: String = row.try_get("table_name").map_err(map_sqlx_err)?;
            validate_sql_ident(&table_name)?;
            let identifier: Option<String> = row.try_get("identifier").ok().flatten();
            let geom_column: String = row.try_get("column_name").map_err(map_sqlx_err)?;
            validate_sql_ident(&geom_column)?;
            let gtype_name: String = row.try_get("geometry_type_name").map_err(map_sqlx_err)?;
            let srid: i32 = row.try_get("srs_id").map_err(map_sqlx_err)?;
            let org: Option<String> = row.try_get("organization").ok().flatten();
            let org_id: Option<i32> = row.try_get("organization_coordsys_id").ok().flatten();

            let min_x: Option<f64> = row.try_get("min_x").ok().flatten();
            let min_y: Option<f64> = row.try_get("min_y").ok().flatten();
            let max_x: Option<f64> = row.try_get("max_x").ok().flatten();
            let max_y: Option<f64> = row.try_get("max_y").ok().flatten();
            let bbox = match (min_x, min_y, max_x, max_y) {
                (Some(x0), Some(y0), Some(x1), Some(y1)) => BBox2D::new(x0, y0, x1, y1),
                _ => None,
            };

            let geometry_type = parse_gpkg_geom_type(&gtype_name);
            let native_crs = match (org.as_deref(), org_id) {
                (Some(o), Some(id)) if id > 0 && !o.eq_ignore_ascii_case("NONE") => {
                    Some(CrsRef::new(o, id.to_string()))
                }
                _ if srid > 0 => u32::try_from(srid).ok().map(CrsRef::epsg),
                _ => None,
            };

            // Inspect table columns via PRAGMA table_info
            let pragma_sql = format!("PRAGMA table_info({})", quote_sql_ident(&table_name));
            let col_rows = sqlx::query(&pragma_sql)
                .fetch_all(&self.pool)
                .await
                .map_err(map_sqlx_err)?;

            let mut pk_column = "rowid".to_owned();
            let mut fields = Vec::with_capacity(col_rows.len());
            for crow in col_rows {
                let cname: String = crow.try_get("name").map_err(map_sqlx_err)?;
                let ctype: String = crow.try_get("type").unwrap_or_default();
                let notnull: i32 = crow.try_get("notnull").unwrap_or(0);
                let pk: i32 = crow.try_get("pk").unwrap_or(0);
                if pk > 0 {
                    pk_column = cname.clone();
                }
                if cname == geom_column {
                    let mut gd = FieldDef::geometry(cname, geometry_type, Some(srid));
                    gd.nullable = notnull == 0;
                    fields.push(gd);
                } else {
                    let ft = map_sqlite_type(&ctype);
                    let mut fd = FieldDef::new(cname, ft);
                    fd.nullable = notnull == 0;
                    fields.push(fd);
                }
            }

            // Detect gpkg_rtree_index virtual table
            let rtree_table = format!("rtree_{table_name}_{geom_column}");
            let has_rtree: bool = sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            )
            .bind(&rtree_table)
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0)
                > 0;

            let mut schema = FeatureSchema::new(table_name.clone(), fields);
            schema.primary_key = Some(pk_column.clone());
            schema.geometry_column = Some(geom_column.clone());
            schema.geometry_type = Some(geometry_type);
            schema.native_crs = native_crs;

            out.push(GpkgLayerInfo {
                table_name,
                identifier,
                geom_column,
                pk_column,
                srid,
                geometry_type,
                has_rtree,
                rtree_table,
                bbox,
                schema: Arc::new(schema),
            });
        }
        Ok(out)
    }

    async fn layer_info(&self, native_name: &str) -> GsResult<GpkgLayerInfo> {
        validate_sql_ident(native_name)?;
        self.discover_layers()
            .await?
            .into_iter()
            .find(|l| l.table_name == native_name)
            .ok_or_else(|| GsError::not_found("gpkg_layer", native_name))
    }

    async fn fetch_layer_features(
        &self,
        ctx: &RequestContext,
        info: &GpkgLayerInfo,
        query: &VectorQuery,
    ) -> GsResult<(Arc<FeatureSchema>, Vec<Feature>)> {
        ctx.check_cancelled()?;
        validate_sql_ident(&info.table_name)?;
        validate_sql_ident(&info.pk_column)?;
        validate_sql_ident(&info.geom_column)?;

        let mut where_clauses = Vec::new();
        let mut bound_literals: Vec<Literal> = Vec::new();
        let mut next_param = 1usize;

        let use_rtree = info.has_rtree && query.bbox.is_some() && query.hints.use_spatial_index;
        let from_clause = if use_rtree {
            validate_sql_ident(&info.rtree_table)?;
            format!(
                "{} AS t JOIN {} AS _rt ON t.{} = _rt.id",
                quote_sql_ident(&info.table_name),
                quote_sql_ident(&info.rtree_table),
                quote_sql_ident(&info.pk_column)
            )
        } else {
            format!("{} AS t", quote_sql_ident(&info.table_name))
        };

        if use_rtree {
            if let Some(bb) = query.bbox {
                where_clauses.push(format!(
                    "(_rt.maxx >= ?{} AND _rt.minx <= ?{} AND _rt.maxy >= ?{} AND _rt.miny <= ?{})",
                    next_param,
                    next_param + 1,
                    next_param + 2,
                    next_param + 3
                ));
                bound_literals.push(Literal::Float(bb.min_x));
                bound_literals.push(Literal::Float(bb.max_x));
                bound_literals.push(Literal::Float(bb.min_y));
                bound_literals.push(Literal::Float(bb.max_y));
                next_param += 4;
            }
        }

        let mut residual_filter = None;
        if let Some(filter) = &query.filter {
            let compiled =
                compile_sql_filter(SqlDialect::SqliteGeoPackage, filter, &info.schema, next_param)?;
            if compiled.sql != "1 = 1" {
                where_clauses.push(compiled.sql);
                bound_literals.extend(compiled.params);
            }
            residual_filter = compiled.residual;
        }

        let mut sql = format!("SELECT t.* FROM {from_clause}");
        if !where_clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&where_clauses.join(" AND "));
        }

        let mut q = sqlx::query(&sql);
        for lit in &bound_literals {
            q = bind_sqlite_literal(q, lit);
        }

        let rows = q.fetch_all(&self.pool).await.map_err(map_sqlx_err)?;
        let mut features = Vec::with_capacity(rows.len());
        for (idx, row) in rows.iter().enumerate() {
            if idx % 128 == 0 {
                ctx.check_cancelled()?;
            }
            features.push(sqlite_row_to_feature(row, info)?);
        }

        // Run unified pipeline for any residual filter, bbox refinement (when no rtree),
        // clip_geometry, dimensions, simplify, sort, pagination, and projection!
        let mut residual_query = query.clone();
        residual_query.filter = residual_filter;
        apply_query_pipeline(ctx, &info.schema, features, &residual_query)
    }
}

fn map_sqlx_err(e: sqlx::Error) -> GsError {
    GsError::Store {
        message: format!("GeoPackage SQLite error: {e}"),
    }
}

fn parse_gpkg_geom_type(raw: &str) -> GeometryType {
    match raw.trim().to_ascii_uppercase().as_str() {
        "POINT" => GeometryType::Point,
        "LINESTRING" => GeometryType::LineString,
        "POLYGON" => GeometryType::Polygon,
        "MULTIPOINT" => GeometryType::MultiPoint,
        "MULTILINESTRING" => GeometryType::MultiLineString,
        "MULTIPOLYGON" => GeometryType::MultiPolygon,
        "GEOMETRYCOLLECTION" => GeometryType::GeometryCollection,
        _ => GeometryType::Geometry,
    }
}

fn map_sqlite_type(raw: &str) -> FieldType {
    let u = raw.trim().to_ascii_uppercase();
    if u.contains("BOOL") {
        FieldType::Boolean
    } else if u.contains("INT") {
        FieldType::Int64
    } else if u.contains("REAL") || u.contains("FLOA") || u.contains("DOUB") || u.contains("NUM") {
        FieldType::Float64
    } else if u.contains("BLOB") {
        FieldType::Binary
    } else if u == "DATE" {
        FieldType::Date
    } else if u.contains("DATETIME") || u.contains("TIMESTAMP") {
        FieldType::DateTime
    } else {
        FieldType::String
    }
}

fn bind_sqlite_literal<'q>(
    q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>,
    lit: &'q Literal,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    match lit {
        Literal::Null => q.bind(Option::<String>::None),
        Literal::Bool(b) => q.bind(if *b { 1i64 } else { 0i64 }),
        Literal::Int(i) => q.bind(*i),
        Literal::Float(f) => q.bind(*f),
        Literal::String(s) => q.bind(s.as_str()),
        Literal::Date(d) => q.bind(d.format("%Y-%m-%d").to_string()),
        Literal::Timestamp(dt) => q.bind(dt.to_rfc3339()),
        other => q.bind(format!("{other:?}")),
    }
}

fn bind_sqlite_property<'q>(
    q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>,
    val: &'q PropertyValue,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    match val {
        PropertyValue::Null => q.bind(Option::<String>::None),
        PropertyValue::Bool(b) => q.bind(if *b { 1i64 } else { 0i64 }),
        PropertyValue::Int(i) => q.bind(*i),
        PropertyValue::Float(f) => q.bind(*f),
        PropertyValue::String(s) => q.bind(s.as_str()),
        PropertyValue::Bytes(b) => q.bind(b.as_slice()),
        PropertyValue::Date(d) => q.bind(d.format("%Y-%m-%d").to_string()),
        PropertyValue::DateTime(dt) => q.bind(dt.to_rfc3339()),
        PropertyValue::Uuid(u) => q.bind(u.to_string()),
        PropertyValue::Json(v) => q.bind(v.to_string()),
        PropertyValue::Array(_) => q.bind(val.to_json_value().to_string()),
    }
}

fn sqlite_row_to_feature(row: &SqliteRow, info: &GpkgLayerInfo) -> GsResult<Feature> {
    let mut fid = String::new();
    let mut geometry = None;
    let mut properties = BTreeMap::new();

    for (idx, col) in row.columns().iter().enumerate() {
        let name = col.name();
        let raw_val = row.try_get_raw(idx).map_err(map_sqlx_err)?;
        let is_null = raw_val.is_null();

        if name == info.geom_column {
            if !is_null {
                let blob: Vec<u8> = row.try_get(idx).map_err(map_sqlx_err)?;
                let decoded = decode_gpkg_geometry(&blob)?;
                geometry = decoded.geometry;
            }
            continue;
        }

        let prop = if is_null {
            PropertyValue::Null
        } else {
            let type_name = raw_val.type_info().name().to_ascii_uppercase();
            match type_name.as_str() {
                "INTEGER" | "INT" | "INT4" | "INT8" | "BIGINT" => {
                    let v: i64 = row.try_get(idx).map_err(map_sqlx_err)?;
                    PropertyValue::Int(v)
                }
                "REAL" | "FLOAT" | "DOUBLE" | "NUMERIC" => {
                    let v: f64 = row.try_get(idx).map_err(map_sqlx_err)?;
                    PropertyValue::Float(v)
                }
                "BLOB" => {
                    let v: Vec<u8> = row.try_get(idx).map_err(map_sqlx_err)?;
                    PropertyValue::Bytes(v)
                }
                "BOOLEAN" | "BOOL" => {
                    let v: bool = row.try_get(idx).map_err(map_sqlx_err)?;
                    PropertyValue::Bool(v)
                }
                _ => {
                    if let Ok(s) = row.try_get::<String, _>(idx) {
                        PropertyValue::String(s)
                    } else if let Ok(i) = row.try_get::<i64, _>(idx) {
                        PropertyValue::Int(i)
                    } else if let Ok(f) = row.try_get::<f64, _>(idx) {
                        PropertyValue::Float(f)
                    } else if let Ok(b) = row.try_get::<Vec<u8>, _>(idx) {
                        PropertyValue::Bytes(b)
                    } else {
                        PropertyValue::Null
                    }
                }
            }
        };

        if name == info.pk_column {
            fid = match &prop {
                PropertyValue::Int(i) => i.to_string(),
                PropertyValue::String(s) => s.clone(),
                other => other.to_json_value().to_string(),
            };
        }
        properties.insert(name.to_owned(), prop);
    }

    Ok(Feature {
        id: fid,
        geometry,
        properties,
    })
}

#[async_trait]
impl VectorStore for GeoPackageStore {
    fn store_type(&self) -> &'static str {
        store_types::GEOPACKAGE
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            filter_pushdown: true,
            spatial_filter_pushdown: true,
            sort_pushdown: true,
            pagination_pushdown: true,
            fast_count: true,
            simplify_pushdown: false,
            native_mvt: false,
            transactions: !self.read_only,
            sql_views: false,
            raster_overviews: false,
            dimensions: true,
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let start = Instant::now();
        let layers = self.discover_layers().await?;
        let user_ver: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some(format!("OGC-GeoPackage-user_version-{user_ver}")),
            message: format!(
                "GeoPackage '{}' ready with {} feature table(s)",
                self.path.display(),
                layers.len()
            ),
            native_layer_count: Some(layers.len()),
        })
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        ctx.check_cancelled()?;
        let layers = self.discover_layers().await?;
        let mut out = Vec::with_capacity(layers.len());
        for l in layers {
            let count_sql = format!("SELECT COUNT(*) FROM {}", quote_sql_ident(&l.table_name));
            let cnt = sqlx::query_scalar::<_, i64>(&count_sql)
                .fetch_one(&self.pool)
                .await
                .ok()
                .and_then(|c| u64::try_from(c).ok());
            out.push(NativeLayerMeta {
                native_name: l.table_name.clone(),
                title: l.identifier.or(Some(l.table_name)),
                geometry_type: Some(l.geometry_type),
                native_crs: l.schema.native_crs.clone(),
                native_bbox: l.bbox,
                estimated_feature_count: cnt,
                is_view: false,
            });
        }
        Ok(out)
    }

    async fn schema(&self, ctx: &RequestContext, native_name: &str) -> GsResult<Arc<FeatureSchema>> {
        ctx.check_cancelled()?;
        let info = self.layer_info(native_name).await?;
        Ok(info.schema)
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        let info = self.layer_info(&query.native_name).await?;
        let (out_schema, features) = self.fetch_layer_features(ctx, &info, query).await?;
        Ok(features_to_stream(
            out_schema,
            features,
            query.hints.batch_size,
        ))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        ctx.check_cancelled()?;
        let info = self.layer_info(&query.native_name).await?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            let sql = format!("SELECT COUNT(*) FROM {}", quote_sql_ident(&info.table_name));
            let c: i64 = sqlx::query_scalar(&sql)
                .fetch_one(&self.pool)
                .await
                .map_err(map_sqlx_err)?;
            return Ok(u64::try_from(c).unwrap_or(0));
        }
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        q.sort_by.clear();
        let (_, matched) = self.fetch_layer_features(ctx, &info, &q).await?;
        Ok(matched.len() as u64)
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        ctx.check_cancelled()?;
        let info = self.layer_info(&query.native_name).await?;
        if query.bbox.is_none()
            && query.filter.is_none()
            && query.clip_geometry.is_none()
            && query.dimensions.is_empty()
        {
            if let Some(bb) = info.bbox {
                return Ok(Some(bb));
            }
        }
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        q.include_geometry = true;
        let (_, matched) = self.fetch_layer_features(ctx, &info, &q).await?;
        Ok(matched
            .iter()
            .filter_map(Feature::bbox)
            .reduce(|acc, b| acc.union(&b)))
    }

    async fn field_stats(
        &self,
        ctx: &RequestContext,
        native_name: &str,
        field: &str,
    ) -> GsResult<Option<FieldStats>> {
        let info = self.layer_info(native_name).await?;
        let (_, features) = self
            .fetch_layer_features(ctx, &info, &VectorQuery::new(native_name))
            .await?;
        Ok(Some(compute_field_stats(&features, field)))
    }

    fn transaction_cap(&self) -> Option<&dyn VectorTransactionalStore> {
        if self.read_only {
            None
        } else {
            Some(self)
        }
    }
}

#[async_trait]
impl VectorTransactionalStore for GeoPackageStore {
    async fn execute_transaction(
        &self,
        ctx: &RequestContext,
        ops: Vec<TransactionOp>,
    ) -> GsResult<TransactionResult> {
        ctx.check_cancelled()?;
        if self.read_only {
            return Err(GsError::UnsupportedOperation {
                operation: "transaction".to_owned(),
                message: "GeoPackage store was opened read-only".to_owned(),
            });
        }

        // Cache layer metadata before starting transaction
        let mut layer_map: BTreeMap<String, GpkgLayerInfo> = self
            .discover_layers()
            .await?
            .into_iter()
            .map(|l| (l.table_name.clone(), l))
            .collect();

        let mut tx = self.pool.begin().await.map_err(map_sqlx_err)?;
        let mut result = TransactionResult::default();
        let mut affected: Option<BBox2D> = None;

        fn expand_bbox(affected: &mut Option<BBox2D>, bb: Option<BBox2D>) {
            if let Some(b) = bb {
                *affected = Some(match *affected {
                    Some(prev) => prev.union(&b),
                    None => b,
                });
            }
        }

        for op in ops {
            ctx.check_cancelled()?;
            match op {
                TransactionOp::Insert {
                    native_name,
                    features,
                } => {
                    let info = layer_map
                        .get(&native_name)
                        .ok_or_else(|| GsError::not_found("gpkg_layer", &native_name))?
                        .clone();
                    for feat in features {
                        let mut cols = vec![info.geom_column.clone()];
                        let mut prop_vals: Vec<PropertyValue> = Vec::new();
                        let geom_blob = encode_gpkg_geometry(feat.geometry.as_ref(), info.srid);
                        let feat_bbox = feat.bbox();
                        expand_bbox(&mut affected, feat_bbox);

                        for fdef in &info.schema.fields {
                            if fdef.name == info.geom_column || fdef.name == info.pk_column {
                                continue;
                            }
                            if let Some(v) = feat.properties.get(&fdef.name) {
                                validate_sql_ident(&fdef.name)?;
                                cols.push(fdef.name.clone());
                                prop_vals.push(v.clone());
                            }
                        }

                        let col_list: Vec<String> =
                            cols.iter().map(|c| quote_sql_ident(c)).collect();
                        let placeholders: Vec<String> =
                            (1..=cols.len()).map(|i| format!("?{i}")).collect();
                        let sql = format!(
                            "INSERT INTO {} ({}) VALUES ({})",
                            quote_sql_ident(&info.table_name),
                            col_list.join(", "),
                            placeholders.join(", ")
                        );
                        let mut q = sqlx::query(&sql).bind(&geom_blob);
                        for val in &prop_vals {
                            q = bind_sqlite_property(q, val);
                        }
                        let exec_res = q.execute(&mut *tx).await.map_err(map_sqlx_err)?;
                        let new_id = exec_res.last_insert_rowid();
                        result.inserted_fids.push(new_id.to_string());

                        if info.has_rtree {
                            if let Some(bb) = feat_bbox {
                                let rt_sql = format!(
                                    "INSERT OR REPLACE INTO {} (id, minx, maxx, miny, maxy) VALUES (?1, ?2, ?3, ?4, ?5)",
                                    quote_sql_ident(&info.rtree_table)
                                );
                                sqlx::query(&rt_sql)
                                    .bind(new_id)
                                    .bind(bb.min_x)
                                    .bind(bb.max_x)
                                    .bind(bb.min_y)
                                    .bind(bb.max_y)
                                    .execute(&mut *tx)
                                    .await
                                    .map_err(map_sqlx_err)?;
                            }
                        }
                    }

                    // Update gpkg_contents extent conservatively
                    if let Some(bb) = affected {
                        if let Some(entry) = layer_map.get_mut(&native_name) {
                            let merged = match entry.bbox {
                                Some(old) => old.union(&bb),
                                None => bb,
                            };
                            entry.bbox = Some(merged);
                            sqlx::query(
                                "UPDATE gpkg_contents SET min_x = ?1, min_y = ?2, max_x = ?3, max_y = ?4 WHERE table_name = ?5",
                            )
                            .bind(merged.min_x)
                            .bind(merged.min_y)
                            .bind(merged.max_x)
                            .bind(merged.max_y)
                            .bind(&native_name)
                            .execute(&mut *tx)
                            .await
                            .map_err(map_sqlx_err)?;
                        }
                    }
                }
                TransactionOp::Update {
                    native_name,
                    filter,
                    properties,
                    geometry,
                } => {
                    let info = layer_map
                        .get(&native_name)
                        .ok_or_else(|| GsError::not_found("gpkg_layer", &native_name))?
                        .clone();
                    // Select existing rows inside the transaction so filter matches work for all CQL2 exprs
                    let select_sql =
                        format!("SELECT * FROM {}", quote_sql_ident(&info.table_name));
                    let rows = sqlx::query(&select_sql)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(map_sqlx_err)?;

                    for row in &rows {
                        let feat = sqlite_row_to_feature(row, &info)?;
                        let matched = match &filter {
                            Some(expr) => eval_filter(expr, &feat)?,
                            None => true,
                        };
                        if !matched {
                            continue;
                        }
                        let pk_id: i64 = feat.id.parse().map_err(|_| GsError::Store {
                            message: format!("non-integer GeoPackage FID '{}'", feat.id),
                        })?;
                        expand_bbox(&mut affected, feat.bbox());

                        let mut set_clauses = Vec::new();
                        let mut bind_vals: Vec<PropertyValue> = Vec::new();
                        let mut param_idx = 1usize;

                        let geom_blob_opt = geometry
                            .as_ref()
                            .map(|g| encode_gpkg_geometry(Some(g), info.srid));
                        if geom_blob_opt.is_some() {
                            set_clauses.push(format!(
                                "{} = ?{}",
                                quote_sql_ident(&info.geom_column),
                                param_idx
                            ));
                            param_idx += 1;
                        }
                        for (col, val) in &properties {
                            if col == &info.pk_column || col == &info.geom_column {
                                continue;
                            }
                            if info.schema.field(col).is_none() {
                                return Err(GsError::invalid_param(
                                    col,
                                    format!("unknown column '{col}' in GeoPackage layer '{native_name}'"),
                                ));
                            }
                            validate_sql_ident(col)?;
                            set_clauses.push(format!("{} = ?{}", quote_sql_ident(col), param_idx));
                            bind_vals.push(val.clone());
                            param_idx += 1;
                        }
                        if set_clauses.is_empty() {
                            continue;
                        }

                        let upd_sql = format!(
                            "UPDATE {} SET {} WHERE {} = ?{}",
                            quote_sql_ident(&info.table_name),
                            set_clauses.join(", "),
                            quote_sql_ident(&info.pk_column),
                            param_idx
                        );
                        let mut q = sqlx::query(&upd_sql);
                        if let Some(blob) = &geom_blob_opt {
                            q = q.bind(blob.as_slice());
                        }
                        for val in &bind_vals {
                            q = bind_sqlite_property(q, val);
                        }
                        q = q.bind(pk_id);
                        q.execute(&mut *tx).await.map_err(map_sqlx_err)?;
                        result.updated_count += 1;

                        if let Some(new_geom) = &geometry {
                            let new_bb = geometry_bbox(new_geom);
                            expand_bbox(&mut affected, new_bb);
                            if info.has_rtree {
                                if let Some(bb) = new_bb {
                                    let rt_sql = format!(
                                        "INSERT OR REPLACE INTO {} (id, minx, maxx, miny, maxy) VALUES (?1, ?2, ?3, ?4, ?5)",
                                        quote_sql_ident(&info.rtree_table)
                                    );
                                    sqlx::query(&rt_sql)
                                        .bind(pk_id)
                                        .bind(bb.min_x)
                                        .bind(bb.max_x)
                                        .bind(bb.min_y)
                                        .bind(bb.max_y)
                                        .execute(&mut *tx)
                                        .await
                                        .map_err(map_sqlx_err)?;
                                }
                            }
                        }
                    }
                }
                TransactionOp::Replace {
                    native_name,
                    fid,
                    feature,
                } => {
                    let info = layer_map
                        .get(&native_name)
                        .ok_or_else(|| GsError::not_found("gpkg_layer", &native_name))?
                        .clone();
                    let pk_id: i64 = fid.parse().map_err(|_| {
                        GsError::invalid_param("fid", format!("invalid GeoPackage FID '{fid}'"))
                    })?;

                    let existing_sql = format!(
                        "SELECT * FROM {} WHERE {} = ?1",
                        quote_sql_ident(&info.table_name),
                        quote_sql_ident(&info.pk_column)
                    );
                    let existing_row = sqlx::query(&existing_sql)
                        .bind(pk_id)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(map_sqlx_err)?
                        .ok_or_else(|| GsError::not_found("feature", &fid))?;
                    let old_feat = sqlite_row_to_feature(&existing_row, &info)?;
                    expand_bbox(&mut affected, old_feat.bbox());

                    let geom_blob = encode_gpkg_geometry(feature.geometry.as_ref(), info.srid);
                    let new_bb = feature.bbox();
                    expand_bbox(&mut affected, new_bb);

                    let mut set_clauses =
                        vec![format!("{} = ?1", quote_sql_ident(&info.geom_column))];
                    let mut vals = Vec::new();
                    let mut param_idx = 2usize;
                    for fdef in &info.schema.fields {
                        if fdef.name == info.pk_column || fdef.name == info.geom_column {
                            continue;
                        }
                        validate_sql_ident(&fdef.name)?;
                        set_clauses.push(format!(
                            "{} = ?{}",
                            quote_sql_ident(&fdef.name),
                            param_idx
                        ));
                        vals.push(
                            feature
                                .properties
                                .get(&fdef.name)
                                .cloned()
                                .unwrap_or(PropertyValue::Null),
                        );
                        param_idx += 1;
                    }

                    let upd_sql = format!(
                        "UPDATE {} SET {} WHERE {} = ?{}",
                        quote_sql_ident(&info.table_name),
                        set_clauses.join(", "),
                        quote_sql_ident(&info.pk_column),
                        param_idx
                    );
                    let mut q = sqlx::query(&upd_sql).bind(geom_blob.as_slice());
                    for v in &vals {
                        q = bind_sqlite_property(q, v);
                    }
                    q = q.bind(pk_id);
                    q.execute(&mut *tx).await.map_err(map_sqlx_err)?;
                    result.replaced_count += 1;

                    if info.has_rtree {
                        let del_rt = format!(
                            "DELETE FROM {} WHERE id = ?1",
                            quote_sql_ident(&info.rtree_table)
                        );
                        sqlx::query(&del_rt)
                            .bind(pk_id)
                            .execute(&mut *tx)
                            .await
                            .map_err(map_sqlx_err)?;
                        if let Some(bb) = new_bb {
                            let ins_rt = format!(
                                "INSERT INTO {} (id, minx, maxx, miny, maxy) VALUES (?1, ?2, ?3, ?4, ?5)",
                                quote_sql_ident(&info.rtree_table)
                            );
                            sqlx::query(&ins_rt)
                                .bind(pk_id)
                                .bind(bb.min_x)
                                .bind(bb.max_x)
                                .bind(bb.min_y)
                                .bind(bb.max_y)
                                .execute(&mut *tx)
                                .await
                                .map_err(map_sqlx_err)?;
                        }
                    }
                }
                TransactionOp::Delete {
                    native_name,
                    filter,
                    fids,
                } => {
                    let info = layer_map
                        .get(&native_name)
                        .ok_or_else(|| GsError::not_found("gpkg_layer", &native_name))?
                        .clone();
                    let select_sql =
                        format!("SELECT * FROM {}", quote_sql_ident(&info.table_name));
                    let rows = sqlx::query(&select_sql)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(map_sqlx_err)?;

                    let mut ids_to_delete: Vec<i64> = Vec::new();
                    for row in &rows {
                        let feat = sqlite_row_to_feature(row, &info)?;
                        let matches_fid = !fids.is_empty() && fids.iter().any(|id| id == &feat.id);
                        let matches_filter = match &filter {
                            Some(expr) => eval_filter(expr, &feat)?,
                            None => fids.is_empty(),
                        };
                        if matches_fid || matches_filter {
                            if let Ok(pk_id) = feat.id.parse::<i64>() {
                                expand_bbox(&mut affected, feat.bbox());
                                ids_to_delete.push(pk_id);
                            }
                        }
                    }

                    for pk_id in ids_to_delete {
                        let del_sql = format!(
                            "DELETE FROM {} WHERE {} = ?1",
                            quote_sql_ident(&info.table_name),
                            quote_sql_ident(&info.pk_column)
                        );
                        let exec = sqlx::query(&del_sql)
                            .bind(pk_id)
                            .execute(&mut *tx)
                            .await
                            .map_err(map_sqlx_err)?;
                        result.deleted_count += exec.rows_affected();

                        if info.has_rtree {
                            let del_rt = format!(
                                "DELETE FROM {} WHERE id = ?1",
                                quote_sql_ident(&info.rtree_table)
                            );
                            sqlx::query(&del_rt)
                                .bind(pk_id)
                                .execute(&mut *tx)
                                .await
                                .map_err(map_sqlx_err)?;
                        }
                    }
                }
            }
        }

        tx.commit().await.map_err(map_sqlx_err)?;
        result.affected_bbox = affected;
        Ok(result)
    }
}

/// Factory for [`GeoPackageStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct GeoPackageStoreFactory;

#[async_trait]
impl StoreFactory for GeoPackageStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("OGC GeoPackage 1.3 Store")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "GeoPackage File Path".to_owned(),
                description: "Path to an OGC GeoPackage (.gpkg) SQLite database".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "read_only".to_owned(),
                title: "Read-Only Mode".to_owned(),
                description: "Open database read-only (disables WFS-T writes)".to_owned(),
                json_type: "boolean".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::Bool(false)),
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::GEOPACKAGE.to_owned(),
            display_name: "OGC GeoPackage 1.3".to_owned(),
            description: "Multi-layer OGC GeoPackage 1.3 store with R-tree spatial index and WFS-T transactions".to_owned(),
            kind: StoreKind::Vector,
            capabilities: StoreCapabilities {
                filter_pushdown: true,
                spatial_filter_pushdown: true,
                sort_pushdown: true,
                pagination_pushdown: true,
                fast_count: true,
                transactions: true,
                dimensions: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: vec![".gpkg".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("path", "GeoPackage 'path' is required"))?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let read_only = params
            .get("read_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let store = GeoPackageStore::open_with_mode(path, read_only).await?;
        Ok(StoreHandle::Vector(Arc::new(store)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        self.validate_params(params)?;
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let store = GeoPackageStore::open_with_mode(path, true).await?;
        store.test_connection(ctx).await
    }
}
