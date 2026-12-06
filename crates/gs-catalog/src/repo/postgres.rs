//! PostgreSQL implementation of [`CatalogRepository`] (`PER-03`, `PER-06`..`PER-08`, `PER-12`,
//! `CLU-01`, `CLU-08`, `CLU-09`, `CLU-10`, `B6`).
//!
//! Features:
//! - Revision-only `pg_notify('gs_catalog_events', '<revision>')` on every write transaction (`B6`)
//! - Optional read-replica pool for snapshot/read paths while writes strictly hit primary (`CLU-10`)
//! - `pg_try_advisory_lock` / `pg_advisory_unlock` coordination for singleton jobs (`CLU-08`)
//! - Cross-node background task claiming via `FOR UPDATE SKIP LOCKED` (`CLU-09`)
//! - AES-256-GCM encryption at rest for store connection parameters (`PER-06`)

use crate::batch::CatalogMutation;
use crate::migrations::run_postgres_migrations;
use crate::model::{
    change_op_as_str, parse_change_op, parse_store_kind, parse_style_format, store_kind_as_str,
    style_format_as_str, ChangelogEntry, ClusterNodeInfo, GlobalSettings, LayerGroupInfo,
    LayerGroupMode, LayerGroupTarget, LayerInfo, PersistedSecurityRole, PersistedSecurityUser,
    ProjectionPolicy, ResourceInfo, ResourceKind, ServiceConfig, ServiceType, StoreInfo, StyleInfo,
    StyleVersionInfo, WorkspaceInfo,
};
use crate::repo::{
    CatalogRepository, LayerGroupMetadataBlob, LayerMetadataBlob, ResourceMetadataBlob,
};
use crate::snapshot::CatalogSnapshot;
use crate::validation::{decrypt_connection_params, encrypt_connection_params};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use gs_crs::CrsRef;
use gs_kernel::{
    BBox2D, ChangeOp, GsError, GsResult, KeyRing, LayerGroupId, LayerId, RequestContext,
    ResourceId, RuleId, StoreId, StyleId, TaskId, WorkspaceId,
};
use gs_security::{AccessMode, AclEffect, AclRule, CatalogMode, CompiledAclIndex};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::postgres::PgPoolOptions;
use sqlx::types::Json;
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// PostgreSQL `LISTEN`/`NOTIFY` channel name carrying ONLY integer revisions (`B6`, `CLU-01`).
pub const PG_CATALOG_NOTIFY_CHANNEL: &str = "gs_catalog_events";

/// Configuration for connecting [`PostgresCatalogRepo`].
#[derive(Debug, Clone)]
pub struct PostgresRepoConfig {
    /// Primary read-write PostgreSQL connection URL.
    pub primary_url: String,
    /// Optional read-only replica URL for snapshot reads & changelog queries (`CLU-10`).
    pub read_replica_url: Option<String>,
    pub max_connections: u32,
    pub acquire_timeout_ms: u64,
    pub run_migrations: bool,
}

impl PostgresRepoConfig {
    #[must_use]
    pub fn new(primary_url: impl Into<String>) -> Self {
        Self {
            primary_url: primary_url.into(),
            read_replica_url: None,
            max_connections: 16,
            acquire_timeout_ms: 10_000,
            run_migrations: true,
        }
    }
}

/// Claimed background task returned by `FOR UPDATE SKIP LOCKED` (`CLU-09`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClaimedTask {
    pub id: TaskId,
    pub kind: String,
    pub title: String,
    pub payload: Value,
    pub claimed_by: String,
}

/// Structured PostgreSQL backup & point-in-time recovery operational guidance (`PER-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgBackupGuidance {
    pub logical_backup_command: String,
    pub logical_restore_command: String,
    pub physical_basebackup_command: String,
    pub notes: Vec<String>,
}

/// Return clean operational backup/restore guidance for PostgreSQL deployments (`PER-12`).
#[must_use]
pub fn postgres_backup_restore_guidance() -> PgBackupGuidance {
    PgBackupGuidance {
        logical_backup_command:
            "pg_dump --format=custom --no-owner --no-privileges --file=geoserver_catalog.dump \"$DATABASE_URL\""
                .to_owned(),
        logical_restore_command:
            "pg_restore --clean --if-exists --no-owner --dbname=\"$DATABASE_URL\" geoserver_catalog.dump"
                .to_owned(),
        physical_basebackup_command:
            "pg_basebackup -D /var/backups/geoserver_pg_base -Ft -z -P --wal-method=stream"
                .to_owned(),
        notes: vec![
            "Back up the AES-256-GCM master key (or KMS reference) separately from the PostgreSQL dump; store connection_params remain encrypted inside stores.conn_encrypted.".to_owned(),
            "For multi-node HA clusters, enable WAL archiving (archive_mode=on) for Point-In-Time Recovery (PITR).".to_owned(),
            "Test restores into a staging database and verify `schema_migrations` version matches the GeoServer-RS binary.".to_owned(),
        ],
    }
}

/// Compute a deterministic 64-bit PostgreSQL advisory lock key from a logical task name (`CLU-08`).
#[must_use]
pub fn advisory_lock_key_for(name: &str) -> i64 {
    let mut hasher = Sha256::new();
    hasher.update(b"geoserver-rs:advisory-lock:v1:");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let bytes: [u8; 8] = [
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ];
    i64::from_be_bytes(bytes)
}

/// PostgreSQL persistence repository implementing [`CatalogRepository`] with cluster notify
/// (`PER-03`, `CLU-01`, `CLU-08`..`CLU-10`).
pub struct PostgresCatalogRepo {
    primary_pool: PgPool,
    read_pool: Option<PgPool>,
    keyring: Arc<RwLock<KeyRing>>,
}

impl std::fmt::Debug for PostgresCatalogRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PostgresCatalogRepo")
            .field("has_read_replica", &self.read_pool.is_some())
            .finish()
    }
}

impl PostgresCatalogRepo {
    /// Connect to primary (and optional read replica) PostgreSQL pools and optionally run migrations.
    pub async fn connect(config: PostgresRepoConfig, keyring: KeyRing) -> GsResult<Self> {
        let primary_pool = PgPoolOptions::new()
            .max_connections(config.max_connections.max(1))
            .acquire_timeout(Duration::from_millis(config.acquire_timeout_ms))
            .connect(&config.primary_url)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed connecting to PostgreSQL primary pool: {e}"),
            })?;

        if config.run_migrations {
            run_postgres_migrations(&primary_pool).await?;
        }

        let read_pool = if let Some(replica_url) = &config.read_replica_url {
            let pool = PgPoolOptions::new()
                .max_connections(config.max_connections.max(1))
                .acquire_timeout(Duration::from_millis(config.acquire_timeout_ms))
                .connect(replica_url)
                .await
                .map_err(|e| GsError::Store {
                    message: format!("failed connecting to PostgreSQL read replica: {e}"),
                })?;
            Some(pool)
        } else {
            None
        };

        Ok(Self {
            primary_pool,
            read_pool,
            keyring: Arc::new(RwLock::new(keyring)),
        })
    }

    /// Construct directly from existing `PgPool`s (useful when pool lifecycle is externally owned).
    #[must_use]
    pub fn from_pools(primary_pool: PgPool, read_pool: Option<PgPool>, keyring: KeyRing) -> Self {
        Self {
            primary_pool,
            read_pool,
            keyring: Arc::new(RwLock::new(keyring)),
        }
    }

    /// Borrow the primary read-write pool.
    #[must_use]
    pub fn primary_pool(&self) -> &PgPool {
        &self.primary_pool
    }

    /// Borrow the preferred read pool (replica if configured, else primary) (`CLU-10`).
    #[must_use]
    pub fn read_pool(&self) -> &PgPool {
        self.read_pool.as_ref().unwrap_or(&self.primary_pool)
    }

    /// Try to acquire a non-blocking session-level PostgreSQL advisory lock (`CLU-08`).
    pub async fn try_advisory_lock(&self, lock_name: &str) -> GsResult<bool> {
        let key = advisory_lock_key_for(lock_name);
        let acquired: bool = sqlx::query("SELECT pg_try_advisory_lock($1) AS locked")
            .bind(key)
            .fetch_one(&self.primary_pool)
            .await
            .map_err(pg_err)?
            .try_get("locked")
            .map_err(pg_err)?;
        Ok(acquired)
    }

    /// Release a session-level PostgreSQL advisory lock (`CLU-08`).
    pub async fn release_advisory_lock(&self, lock_name: &str) -> GsResult<bool> {
        let key = advisory_lock_key_for(lock_name);
        let released: bool = sqlx::query("SELECT pg_advisory_unlock($1) AS unlocked")
            .bind(key)
            .fetch_one(&self.primary_pool)
            .await
            .map_err(pg_err)?
            .try_get("unlocked")
            .map_err(pg_err)?;
        Ok(released)
    }

    /// Run a closure only if this node acquires a transaction-scoped advisory lock (`CLU-08`).
    pub async fn try_with_advisory_xact_lock<F, Fut, T>(
        &self,
        lock_name: &str,
        f: F,
    ) -> GsResult<Option<T>>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = GsResult<T>>,
    {
        let key = advisory_lock_key_for(lock_name);
        let mut conn = self.primary_pool.acquire().await.map_err(pg_err)?;
        let locked: bool = sqlx::query("SELECT pg_try_advisory_lock($1) AS locked")
            .bind(key)
            .fetch_one(&mut *conn)
            .await
            .map_err(pg_err)?
            .try_get("locked")
            .map_err(pg_err)?;
        if !locked {
            return Ok(None);
        }
        let outcome = f().await;
        let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(key)
            .execute(&mut *conn)
            .await;
        outcome.map(Some)
    }

    /// Claim the next queued background task across cluster nodes using `FOR UPDATE SKIP LOCKED` (`CLU-09`).
    pub async fn claim_next_task(&self, worker_node_id: &str) -> GsResult<Option<ClaimedTask>> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let row = sqlx::query(
            "SELECT id, kind, title, payload_json
             FROM tasks
             WHERE status = 'queued'
             ORDER BY created_at ASC
             FOR UPDATE SKIP LOCKED
             LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(pg_err)?;

        let Some(row) = row else {
            tx.commit().await.map_err(pg_err)?;
            return Ok(None);
        };

        let id_s: String = row.try_get("id").map_err(pg_err)?;
        let kind: String = row.try_get("kind").map_err(pg_err)?;
        let title: String = row.try_get("title").map_err(pg_err)?;
        let payload: Json<Value> = row.try_get("payload_json").map_err(pg_err)?;
        let now = Utc::now();

        sqlx::query(
            "UPDATE tasks
             SET status = 'running', claimed_by = $1, started_at = $2, updated_at = $2
             WHERE id = $3",
        )
        .bind(worker_node_id)
        .bind(now)
        .bind(&id_s)
        .execute(&mut *tx)
        .await
        .map_err(pg_err)?;

        tx.commit().await.map_err(pg_err)?;

        Ok(Some(ClaimedTask {
            id: TaskId::parse_str(&id_s).map_err(uuid_err)?,
            kind,
            title,
            payload: payload.0,
            claimed_by: worker_node_id.to_owned(),
        }))
    }

    async fn load_workspaces(&self) -> GsResult<Vec<WorkspaceInfo>> {
        let rows = sqlx::query(
            "SELECT id, name, namespace_uri, is_default, isolated, settings_json, version, updated_at
             FROM workspaces",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let settings: Json<Value> = row.try_get("settings_json").map_err(pg_err)?;
            out.push(WorkspaceInfo {
                id: WorkspaceId::parse_str(&id_s).map_err(uuid_err)?,
                name: row.try_get("name").map_err(pg_err)?,
                namespace_uri: row.try_get("namespace_uri").map_err(pg_err)?,
                is_default: row.try_get("is_default").map_err(pg_err)?,
                isolated: row.try_get("isolated").map_err(pg_err)?,
                settings: settings.0,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?)
                    .unwrap_or(1),
                updated_at: row
                    .try_get::<DateTime<Utc>, _>("updated_at")
                    .map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn load_stores(&self) -> GsResult<Vec<StoreInfo>> {
        let rows = sqlx::query(
            "SELECT id, workspace_id, name, store_type, kind, enabled, conn_encrypted, description, version, updated_at
             FROM stores",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let ring = self.keyring.read().clone();
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let ws_s: String = row.try_get("workspace_id").map_err(pg_err)?;
            let kind_s: String = row.try_get("kind").map_err(pg_err)?;
            let conn_enc: String = row.try_get("conn_encrypted").map_err(pg_err)?;
            let connection_params = decrypt_connection_params(&ring, &conn_enc)?;
            out.push(StoreInfo {
                id: StoreId::parse_str(&id_s).map_err(uuid_err)?,
                workspace_id: WorkspaceId::parse_str(&ws_s).map_err(uuid_err)?,
                name: row.try_get("name").map_err(pg_err)?,
                store_type: row.try_get("store_type").map_err(pg_err)?,
                kind: parse_store_kind(&kind_s)?,
                enabled: row.try_get("enabled").map_err(pg_err)?,
                connection_params,
                description: row.try_get("description").map_err(pg_err)?,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?)
                    .unwrap_or(1),
                updated_at: row
                    .try_get::<DateTime<Utc>, _>("updated_at")
                    .map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn load_resources(&self) -> GsResult<Vec<ResourceInfo>> {
        let rows = sqlx::query(
            "SELECT id, workspace_id, store_id, name, native_name, kind, native_srs, declared_srs,
                    projection_policy, native_bbox_json, latlon_bbox_json, schema_override_json,
                    dimensions_json, sql_view_json, metadata_json, version, updated_at
             FROM resources",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let ws_s: String = row.try_get("workspace_id").map_err(pg_err)?;
            let st_s: String = row.try_get("store_id").map_err(pg_err)?;
            let kind_s: String = row.try_get("kind").map_err(pg_err)?;
            let native_srs: Option<String> = row.try_get("native_srs").map_err(pg_err)?;
            let declared_srs: String = row.try_get("declared_srs").map_err(pg_err)?;
            let policy_s: String = row.try_get("projection_policy").map_err(pg_err)?;
            let native_bbox: Option<Json<BBox2D>> =
                row.try_get("native_bbox_json").map_err(pg_err)?;
            let latlon_bbox: Option<Json<BBox2D>> =
                row.try_get("latlon_bbox_json").map_err(pg_err)?;
            let schema_override: Option<Json<Value>> =
                row.try_get("schema_override_json").map_err(pg_err)?;
            let dims: Json<Vec<gs_store_api::DimensionDomain>> =
                row.try_get("dimensions_json").map_err(pg_err)?;
            let sql_view: Option<Json<crate::model::SqlViewDef>> =
                row.try_get("sql_view_json").map_err(pg_err)?;
            let meta: Json<ResourceMetadataBlob> = row.try_get("metadata_json").map_err(pg_err)?;
            out.push(ResourceInfo {
                id: ResourceId::parse_str(&id_s).map_err(uuid_err)?,
                workspace_id: WorkspaceId::parse_str(&ws_s).map_err(uuid_err)?,
                store_id: StoreId::parse_str(&st_s).map_err(uuid_err)?,
                name: row.try_get("name").map_err(pg_err)?,
                native_name: row.try_get("native_name").map_err(pg_err)?,
                kind: ResourceKind::parse(&kind_s)?,
                native_crs: native_srs.as_deref().map(CrsRef::parse).transpose()?,
                declared_crs: CrsRef::parse(&declared_srs)?,
                projection_policy: ProjectionPolicy::parse(&policy_s)?,
                native_bbox: native_bbox.map(|j| j.0),
                latlon_bbox: latlon_bbox.map(|j| j.0),
                schema_override: schema_override.map(|j| j.0),
                dimensions: dims.0,
                sql_view: sql_view.map(|j| j.0),
                title: meta.0.title,
                abstract_text: meta.0.abstract_text,
                keywords: meta.0.keywords,
                attribute_overrides: meta.0.attribute_overrides,
                dimension_configs: meta.0.dimension_configs,
                metadata_links: meta.0.metadata_links,
                data_links: meta.0.data_links,
                identifiers: meta.0.identifiers,
                authority_urls: meta.0.authority_urls,
                manual_bbox_override: meta.0.manual_bbox_override,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?)
                    .unwrap_or(1),
                updated_at: row
                    .try_get::<DateTime<Utc>, _>("updated_at")
                    .map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn load_layers(&self) -> GsResult<Vec<LayerInfo>> {
        let pool = self.read_pool();
        let (layer_rows, style_rows) = tokio::try_join!(
            sqlx::query(
                "SELECT id, workspace_id, resource_id, name, title, abstract_text,
                        localized_titles_json, localized_abstracts_json, keywords_json,
                        default_style_id, enabled, advertised, queryable, opaque,
                        tile_cache_config_json, attribution_json, metadata_json, version, updated_at
                 FROM layers"
            )
            .fetch_all(pool),
            sqlx::query(
                "SELECT layer_id, style_id FROM layer_styles ORDER BY layer_id, sort_order ASC"
            )
            .fetch_all(pool)
        )
        .map_err(pg_err)?;

        let mut alt_styles: HashMap<LayerId, Vec<StyleId>> = HashMap::new();
        for sr in style_rows {
            let lid_s: String = sr.try_get("layer_id").map_err(pg_err)?;
            let sid_s: String = sr.try_get("style_id").map_err(pg_err)?;
            alt_styles
                .entry(LayerId::parse_str(&lid_s).map_err(uuid_err)?)
                .or_default()
                .push(StyleId::parse_str(&sid_s).map_err(uuid_err)?);
        }

        let mut out = Vec::with_capacity(layer_rows.len());
        for row in layer_rows {
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let id = LayerId::parse_str(&id_s).map_err(uuid_err)?;
            let ws_s: String = row.try_get("workspace_id").map_err(pg_err)?;
            let res_s: String = row.try_get("resource_id").map_err(pg_err)?;
            let loc_titles: Json<std::collections::BTreeMap<String, String>> =
                row.try_get("localized_titles_json").map_err(pg_err)?;
            let loc_abs: Json<std::collections::BTreeMap<String, String>> =
                row.try_get("localized_abstracts_json").map_err(pg_err)?;
            let kw: Json<Vec<String>> = row.try_get("keywords_json").map_err(pg_err)?;
            let def_s: Option<String> = row.try_get("default_style_id").map_err(pg_err)?;
            let tc: Option<Json<Value>> = row.try_get("tile_cache_config_json").map_err(pg_err)?;
            let attr: Option<Json<Value>> = row.try_get("attribution_json").map_err(pg_err)?;
            let meta: Json<LayerMetadataBlob> = row.try_get("metadata_json").map_err(pg_err)?;
            out.push(LayerInfo {
                id,
                workspace_id: WorkspaceId::parse_str(&ws_s).map_err(uuid_err)?,
                resource_id: ResourceId::parse_str(&res_s).map_err(uuid_err)?,
                name: row.try_get("name").map_err(pg_err)?,
                title: row.try_get("title").map_err(pg_err)?,
                abstract_text: row.try_get("abstract_text").map_err(pg_err)?,
                localized_titles: loc_titles.0,
                localized_abstracts: loc_abs.0,
                keywords: kw.0,
                default_style_id: def_s
                    .as_deref()
                    .map(StyleId::parse_str)
                    .transpose()
                    .map_err(uuid_err)?,
                alternate_style_ids: alt_styles.remove(&id).unwrap_or_default(),
                enabled: row.try_get("enabled").map_err(pg_err)?,
                advertised: row.try_get("advertised").map_err(pg_err)?,
                queryable: row.try_get("queryable").map_err(pg_err)?,
                opaque: row.try_get("opaque").map_err(pg_err)?,
                tile_cache_config: tc.map(|j| j.0),
                attribution: attr.map(|j| j.0),
                metadata_links: meta.0.metadata_links,
                data_links: meta.0.data_links,
                identifiers: meta.0.identifiers,
                authority_urls: meta.0.authority_urls,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?)
                    .unwrap_or(1),
                updated_at: row
                    .try_get::<DateTime<Utc>, _>("updated_at")
                    .map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn load_layer_groups(&self) -> GsResult<Vec<LayerGroupInfo>> {
        let pool = self.read_pool();
        let (group_rows, item_rows) = tokio::try_join!(
            sqlx::query(
                "SELECT id, workspace_id, name, title, abstract_text, mode, bounds_json,
                        bounds_crs, enabled, advertised, metadata_json, version, updated_at
                 FROM layer_groups"
            )
            .fetch_all(pool),
            sqlx::query(
                "SELECT group_id, target_kind, target_id, override_style_id
                 FROM layer_group_items
                 ORDER BY group_id, sort_order ASC"
            )
            .fetch_all(pool)
        )
        .map_err(pg_err)?;

        let mut items_by_group: HashMap<LayerGroupId, Vec<LayerGroupTarget>> = HashMap::new();
        for ir in item_rows {
            let gid_s: String = ir.try_get("group_id").map_err(pg_err)?;
            let kind_s: String = ir.try_get("target_kind").map_err(pg_err)?;
            let tid_s: String = ir.try_get("target_id").map_err(pg_err)?;
            let style_s: Option<String> = ir.try_get("override_style_id").map_err(pg_err)?;
            let target = match kind_s.as_str() {
                "LAYER" | "layer" => LayerGroupTarget::Layer {
                    layer_id: LayerId::parse_str(&tid_s).map_err(uuid_err)?,
                    override_style_id: style_s
                        .as_deref()
                        .map(StyleId::parse_str)
                        .transpose()
                        .map_err(uuid_err)?,
                },
                "GROUP" | "group" => LayerGroupTarget::Group {
                    group_id: LayerGroupId::parse_str(&tid_s).map_err(uuid_err)?,
                },
                other => {
                    return Err(GsError::Store {
                        message: format!("unknown layer_group_item target_kind '{other}'"),
                    });
                }
            };
            items_by_group
                .entry(LayerGroupId::parse_str(&gid_s).map_err(uuid_err)?)
                .or_default()
                .push(target);
        }

        let mut out = Vec::with_capacity(group_rows.len());
        for row in group_rows {
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let id = LayerGroupId::parse_str(&id_s).map_err(uuid_err)?;
            let ws_s: Option<String> = row.try_get("workspace_id").map_err(pg_err)?;
            let mode_s: String = row.try_get("mode").map_err(pg_err)?;
            let bounds: Option<Json<BBox2D>> = row.try_get("bounds_json").map_err(pg_err)?;
            let bounds_crs_s: Option<String> = row.try_get("bounds_crs").map_err(pg_err)?;
            let meta: Json<LayerGroupMetadataBlob> =
                row.try_get("metadata_json").map_err(pg_err)?;
            out.push(LayerGroupInfo {
                id,
                workspace_id: ws_s
                    .as_deref()
                    .map(WorkspaceId::parse_str)
                    .transpose()
                    .map_err(uuid_err)?,
                name: row.try_get("name").map_err(pg_err)?,
                title: row.try_get("title").map_err(pg_err)?,
                abstract_text: row.try_get("abstract_text").map_err(pg_err)?,
                mode: LayerGroupMode::parse(&mode_s)?,
                bounds: bounds.map(|j| j.0),
                bounds_crs: bounds_crs_s.as_deref().map(CrsRef::parse).transpose()?,
                items: items_by_group.remove(&id).unwrap_or_default(),
                enabled: row.try_get("enabled").map_err(pg_err)?,
                advertised: row.try_get("advertised").map_err(pg_err)?,
                localized_titles: meta.0.localized_titles,
                localized_abstracts: meta.0.localized_abstracts,
                keywords: meta.0.keywords,
                root_layer_id: meta.0.root_layer_id,
                root_layer_style_id: meta.0.root_layer_style_id,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?)
                    .unwrap_or(1),
                updated_at: row
                    .try_get::<DateTime<Utc>, _>("updated_at")
                    .map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn load_styles(&self) -> GsResult<Vec<StyleInfo>> {
        let rows = sqlx::query(
            "SELECT id, workspace_id, name, source_format, raw_content, compiled_ir_json,
                    legend_config_json, description, version, updated_at
             FROM styles",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let ws_s: Option<String> = row.try_get("workspace_id").map_err(pg_err)?;
            let fmt_s: String = row.try_get("source_format").map_err(pg_err)?;
            let ir: Option<Json<gs_style::StyleIR>> =
                row.try_get("compiled_ir_json").map_err(pg_err)?;
            let legend: Option<Json<Value>> = row.try_get("legend_config_json").map_err(pg_err)?;
            out.push(StyleInfo {
                id: StyleId::parse_str(&id_s).map_err(uuid_err)?,
                workspace_id: ws_s
                    .as_deref()
                    .map(WorkspaceId::parse_str)
                    .transpose()
                    .map_err(uuid_err)?,
                name: row.try_get("name").map_err(pg_err)?,
                format: parse_style_format(&fmt_s)?,
                raw_content: row.try_get("raw_content").map_err(pg_err)?,
                compiled_ir: ir.map(|j| j.0),
                legend_config: legend.map(|j| j.0),
                description: row.try_get("description").map_err(pg_err)?,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?)
                    .unwrap_or(1),
                updated_at: row
                    .try_get::<DateTime<Utc>, _>("updated_at")
                    .map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn load_service_configs(&self) -> GsResult<Vec<ServiceConfig>> {
        let rows = sqlx::query(
            "SELECT id, workspace_id, service_type, enabled, config_json, version, updated_at
             FROM service_configs",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let cfg_json: Json<ServiceConfig> = row.try_get("config_json").map_err(pg_err)?;
            let mut cfg = cfg_json.0;
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let ws_s: Option<String> = row.try_get("workspace_id").map_err(pg_err)?;
            let st_s: String = row.try_get("service_type").map_err(pg_err)?;
            cfg.id = Uuid::parse_str(&id_s).map_err(uuid_err)?;
            cfg.workspace_id = ws_s
                .as_deref()
                .map(WorkspaceId::parse_str)
                .transpose()
                .map_err(uuid_err)?;
            cfg.service_type = ServiceType::parse(&st_s)?;
            cfg.enabled = row.try_get("enabled").map_err(pg_err)?;
            cfg.version =
                u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?).unwrap_or(1);
            cfg.updated_at = row
                .try_get::<DateTime<Utc>, _>("updated_at")
                .map_err(pg_err)?;
            out.push(cfg);
        }
        Ok(out)
    }

    async fn load_global_settings(&self) -> GsResult<GlobalSettings> {
        let row =
            sqlx::query("SELECT value_json, version, updated_at FROM settings WHERE key = $1")
                .bind("global")
                .fetch_optional(self.read_pool())
                .await
                .map_err(pg_err)?;
        let Some(row) = row else {
            return Ok(GlobalSettings::default());
        };
        let val: Json<GlobalSettings> = row.try_get("value_json").map_err(pg_err)?;
        let mut settings = val.0;
        settings.version =
            u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?).unwrap_or(1);
        settings.updated_at = row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(pg_err)?;
        Ok(settings)
    }

    async fn load_acl_index(&self) -> GsResult<CompiledAclIndex> {
        let rows = sqlx::query(
            "SELECT id, priority, effect, role_match, user_match, ip_range, workspace_match,
                    layer_match, service_match, operation_match, access_mode, catalog_mode,
                    cql2_filter, allowed_attributes_json, allowed_area_crs
             FROM acl_rules
             ORDER BY priority ASC",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let mut rules = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let eff_s: String = row.try_get("effect").map_err(pg_err)?;
            let mode_s: String = row.try_get("access_mode").map_err(pg_err)?;
            let cmode_s: String = row.try_get("catalog_mode").map_err(pg_err)?;
            let attrs: Option<Json<Vec<String>>> =
                row.try_get("allowed_attributes_json").map_err(pg_err)?;
            let area_crs_s: Option<String> = row.try_get("allowed_area_crs").map_err(pg_err)?;
            let ip_s: Option<String> = row.try_get("ip_range").map_err(pg_err)?;
            rules.push(AclRule {
                id: RuleId::parse_str(&id_s).map_err(uuid_err)?,
                priority: row.try_get("priority").map_err(pg_err)?,
                effect: if eff_s.eq_ignore_ascii_case("ALLOW") {
                    AclEffect::Allow
                } else {
                    AclEffect::Deny
                },
                role_match: row.try_get("role_match").map_err(pg_err)?,
                user_match: row.try_get("user_match").map_err(pg_err)?,
                ip_range: ip_s.as_deref().and_then(|s| s.parse().ok()),
                workspace_match: row.try_get("workspace_match").map_err(pg_err)?,
                layer_match: row.try_get("layer_match").map_err(pg_err)?,
                service_match: row.try_get("service_match").map_err(pg_err)?,
                operation_match: row.try_get("operation_match").map_err(pg_err)?,
                access_mode: match mode_s.to_ascii_lowercase().as_str() {
                    "write" => AccessMode::Write,
                    "admin" => AccessMode::Admin,
                    _ => AccessMode::Read,
                },
                catalog_mode: match cmode_s.to_ascii_uppercase().as_str() {
                    "MIXED" => CatalogMode::Mixed,
                    "CHALLENGE" => CatalogMode::Challenge,
                    _ => CatalogMode::Hide,
                },
                cql2_filter: row.try_get("cql2_filter").map_err(pg_err)?,
                allowed_attributes: attrs.map(|j| j.0),
                allowed_area: None,
                allowed_area_crs: area_crs_s.as_deref().map(CrsRef::parse).transpose()?,
            });
        }
        Ok(CompiledAclIndex::compile(rules, true, CatalogMode::Hide))
    }

    async fn exec_mutation_tx(
        tx: &mut Transaction<'_, Postgres>,
        ring: &KeyRing,
        actor: &str,
        mutation: &CatalogMutation,
    ) -> GsResult<u64> {
        match mutation {
            CatalogMutation::UpsertWorkspace { workspace, .. } => {
                pg_upsert_workspace_tx(tx, actor, workspace).await
            }
            CatalogMutation::DeleteWorkspace { id } => pg_delete_workspace_tx(tx, actor, *id).await,
            CatalogMutation::UpsertStore { store, .. } => {
                pg_upsert_store_tx(tx, ring, actor, store).await
            }
            CatalogMutation::DeleteStore { id } => pg_delete_store_tx(tx, actor, *id).await,
            CatalogMutation::UpsertResource { resource, .. } => {
                pg_upsert_resource_tx(tx, actor, resource).await
            }
            CatalogMutation::DeleteResource { id } => pg_delete_resource_tx(tx, actor, *id).await,
            CatalogMutation::UpsertLayer { layer, .. } => {
                pg_upsert_layer_tx(tx, actor, layer).await
            }
            CatalogMutation::DeleteLayer { id } => pg_delete_layer_tx(tx, actor, *id).await,
            CatalogMutation::UpsertLayerGroup { group, .. } => {
                pg_upsert_layer_group_tx(tx, actor, group).await
            }
            CatalogMutation::DeleteLayerGroup { id } => {
                pg_delete_layer_group_tx(tx, actor, *id).await
            }
            CatalogMutation::UpsertStyle {
                style,
                version_comment,
                ..
            } => pg_upsert_style_tx(tx, actor, style, version_comment.as_deref()).await,
            CatalogMutation::DeleteStyle { id } => pg_delete_style_tx(tx, actor, *id).await,
            CatalogMutation::UpsertServiceConfig { config, .. } => {
                pg_upsert_service_config_tx(tx, actor, config).await
            }
            CatalogMutation::DeleteServiceConfig {
                workspace_id,
                service_type,
            } => pg_delete_service_config_tx(tx, actor, *workspace_id, *service_type).await,
            CatalogMutation::UpdateGlobalSettings { settings, .. } => {
                pg_upsert_global_settings_tx(tx, actor, settings).await
            }
        }
    }
}

#[async_trait]
impl CatalogRepository for PostgresCatalogRepo {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot> {
        let (
            revision,
            workspaces,
            stores,
            resources,
            layers,
            groups,
            styles,
            service_configs,
            global_settings,
            acl_index,
        ) = tokio::try_join!(
            self.current_revision(),
            self.load_workspaces(),
            self.load_stores(),
            self.load_resources(),
            self.load_layers(),
            self.load_layer_groups(),
            self.load_styles(),
            self.load_service_configs(),
            self.load_global_settings(),
            self.load_acl_index(),
        )?;

        let mut snap = CatalogSnapshot {
            revision,
            ..CatalogSnapshot::default()
        };
        for ws in workspaces {
            snap.apply_workspace(ws);
        }
        for st in stores {
            snap.apply_store(st);
        }
        for sy in styles {
            snap.apply_style(sy);
        }
        for res in resources {
            snap.apply_resource(res);
        }
        for lay in layers {
            snap.apply_layer(lay);
        }
        for grp in groups {
            snap.apply_layer_group(grp);
        }
        for cfg in service_configs {
            snap.apply_service_config(cfg);
        }
        snap.apply_global_settings(global_settings);
        snap.set_acl_index(acl_index);
        Ok(snap)
    }

    async fn current_revision(&self) -> GsResult<u64> {
        let rev: i64 =
            sqlx::query("SELECT COALESCE(MAX(revision), 0)::BIGINT AS rev FROM catalog_changelog")
                .fetch_one(self.read_pool())
                .await
                .map_err(pg_err)?
                .try_get("rev")
                .unwrap_or(0);
        Ok(u64::try_from(rev).unwrap_or(0))
    }

    async fn upsert_workspace(&self, ctx: &RequestContext, ws: &WorkspaceInfo) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_workspace_tx(&mut tx, &ctx.principal.username, ws).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn delete_workspace(&self, ctx: &RequestContext, id: WorkspaceId) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_delete_workspace_tx(&mut tx, &ctx.principal.username, id).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_store(&self, ctx: &RequestContext, store: &StoreInfo) -> GsResult<u64> {
        let ring = self.keyring.read().clone();
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_store_tx(&mut tx, &ring, &ctx.principal.username, store).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn delete_store(&self, ctx: &RequestContext, id: StoreId) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_delete_store_tx(&mut tx, &ctx.principal.username, id).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_resource(&self, ctx: &RequestContext, res: &ResourceInfo) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_resource_tx(&mut tx, &ctx.principal.username, res).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn delete_resource(&self, ctx: &RequestContext, id: ResourceId) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_delete_resource_tx(&mut tx, &ctx.principal.username, id).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_layer(&self, ctx: &RequestContext, layer: &LayerInfo) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_layer_tx(&mut tx, &ctx.principal.username, layer).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn delete_layer(&self, ctx: &RequestContext, id: LayerId) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_delete_layer_tx(&mut tx, &ctx.principal.username, id).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_layer_group(
        &self,
        ctx: &RequestContext,
        group: &LayerGroupInfo,
    ) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_layer_group_tx(&mut tx, &ctx.principal.username, group).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn delete_layer_group(&self, ctx: &RequestContext, id: LayerGroupId) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_delete_layer_group_tx(&mut tx, &ctx.principal.username, id).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_style(&self, ctx: &RequestContext, style: &StyleInfo) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_style_tx(&mut tx, &ctx.principal.username, style, None).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn delete_style(&self, ctx: &RequestContext, id: StyleId) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_delete_style_tx(&mut tx, &ctx.principal.username, id).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn apply_batch(
        &self,
        ctx: &RequestContext,
        mutations: &[CatalogMutation],
        base_revision: Option<u64>,
    ) -> GsResult<u64> {
        let ring = self.keyring.read().clone();
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;

        let cur_rev: i64 =
            sqlx::query("SELECT COALESCE(MAX(revision), 0)::BIGINT AS rev FROM catalog_changelog")
                .fetch_one(&mut *tx)
                .await
                .map_err(pg_err)?
                .try_get("rev")
                .unwrap_or(0);
        let cur_rev_u64 = u64::try_from(cur_rev).unwrap_or(0);
        if let Some(expected) = base_revision {
            if cur_rev_u64 != expected {
                return Err(GsError::PreconditionFailed {
                    message: format!(
                        "PostgreSQL catalog revision mismatch: expected {expected}, found {cur_rev_u64}"
                    ),
                });
            }
        }

        let mut last_rev = cur_rev_u64;
        for m in mutations {
            last_rev = Self::exec_mutation_tx(&mut tx, &ring, &ctx.principal.username, m).await?;
        }
        if !mutations.is_empty() {
            // Single revision-only pg_notify for the entire committed batch (`B6`, `CLU-01`)
            pg_notify_revision_tx(&mut tx, last_rev).await?;
        }
        tx.commit().await.map_err(pg_err)?;
        Ok(last_rev)
    }

    async fn upsert_service_config(
        &self,
        ctx: &RequestContext,
        config: &ServiceConfig,
    ) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_service_config_tx(&mut tx, &ctx.principal.username, config).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn delete_service_config(
        &self,
        ctx: &RequestContext,
        workspace_id: Option<WorkspaceId>,
        service_type: ServiceType,
    ) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_delete_service_config_tx(
            &mut tx,
            &ctx.principal.username,
            workspace_id,
            service_type,
        )
        .await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_global_settings(
        &self,
        ctx: &RequestContext,
        settings: &GlobalSettings,
    ) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_global_settings_tx(&mut tx, &ctx.principal.username, settings).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_acl_rule(&self, ctx: &RequestContext, rule: &AclRule) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_acl_rule_tx(&mut tx, &ctx.principal.username, rule).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_security_role(
        &self,
        ctx: &RequestContext,
        role: &PersistedSecurityRole,
    ) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_security_role_tx(&mut tx, &ctx.principal.username, role).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn upsert_security_user(
        &self,
        ctx: &RequestContext,
        user: &PersistedSecurityUser,
    ) -> GsResult<u64> {
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rev = pg_upsert_security_user_tx(&mut tx, &ctx.principal.username, user).await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        Ok(rev)
    }

    async fn list_style_versions(&self, style_id: StyleId) -> GsResult<Vec<StyleVersionInfo>> {
        let rows = sqlx::query(
            "SELECT id, style_id, version, source_format, raw_content, compiled_ir_json, comment, author, created_at
             FROM style_versions
             WHERE style_id = $1
             ORDER BY version DESC",
        )
        .bind(style_id.to_string())
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(pg_err)?;
            let sid_s: String = row.try_get("style_id").map_err(pg_err)?;
            let fmt_s: String = row.try_get("source_format").map_err(pg_err)?;
            let ir: Option<Json<gs_style::StyleIR>> =
                row.try_get("compiled_ir_json").map_err(pg_err)?;
            out.push(StyleVersionInfo {
                id: Uuid::parse_str(&id_s).map_err(uuid_err)?,
                style_id: StyleId::parse_str(&sid_s).map_err(uuid_err)?,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(pg_err)?)
                    .unwrap_or(1),
                format: parse_style_format(&fmt_s)?,
                raw_content: row.try_get("raw_content").map_err(pg_err)?,
                compiled_ir: ir.map(|j| j.0),
                comment: row.try_get("comment").map_err(pg_err)?,
                author: row.try_get("author").map_err(pg_err)?,
                created_at: row
                    .try_get::<DateTime<Utc>, _>("created_at")
                    .map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn fetch_changelog_since(
        &self,
        since_revision: u64,
        limit: u64,
    ) -> GsResult<Vec<ChangelogEntry>> {
        let rows = sqlx::query(
            "SELECT revision, entity_type, entity_id, op, actor, payload_json, changed_at
             FROM catalog_changelog
             WHERE revision > $1
             ORDER BY revision ASC
             LIMIT $2",
        )
        .bind(i64::try_from(since_revision).unwrap_or(i64::MAX))
        .bind(i64::try_from(limit.min(10_000)).unwrap_or(1000))
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let rev: i64 = row.try_get("revision").map_err(pg_err)?;
            let op_s: String = row.try_get("op").map_err(pg_err)?;
            let payload: Option<Json<Value>> = row.try_get("payload_json").map_err(pg_err)?;
            out.push(ChangelogEntry {
                revision: u64::try_from(rev).unwrap_or(0),
                entity_type: row.try_get("entity_type").map_err(pg_err)?,
                entity_id: row.try_get("entity_id").map_err(pg_err)?,
                op: parse_change_op(&op_s)?,
                actor: row.try_get("actor").map_err(pg_err)?,
                payload: payload.map(|j| j.0),
                changed_at: row
                    .try_get::<DateTime<Utc>, _>("changed_at")
                    .map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn upsert_cluster_node(&self, node: &ClusterNodeInfo) -> GsResult<()> {
        sqlx::query(
            "INSERT INTO cluster_nodes (node_id, hostname, address, app_version, schema_version, last_revision, status, started_at, last_heartbeat)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT(node_id) DO UPDATE SET
                hostname = EXCLUDED.hostname,
                address = EXCLUDED.address,
                app_version = EXCLUDED.app_version,
                schema_version = EXCLUDED.schema_version,
                last_revision = EXCLUDED.last_revision,
                status = EXCLUDED.status,
                last_heartbeat = EXCLUDED.last_heartbeat",
        )
        .bind(&node.node_id)
        .bind(&node.hostname)
        .bind(&node.address)
        .bind(&node.app_version)
        .bind(node.schema_version)
        .bind(i64::try_from(node.last_revision).unwrap_or(0))
        .bind(&node.status)
        .bind(node.started_at)
        .bind(node.last_heartbeat)
        .execute(&self.primary_pool)
        .await
        .map_err(pg_err)?;
        Ok(())
    }

    async fn list_cluster_nodes(&self) -> GsResult<Vec<ClusterNodeInfo>> {
        let rows = sqlx::query(
            "SELECT node_id, hostname, address, app_version, schema_version, last_revision, status, started_at, last_heartbeat
             FROM cluster_nodes
             ORDER BY node_id ASC",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(ClusterNodeInfo {
                node_id: row.try_get("node_id").map_err(pg_err)?,
                hostname: row.try_get("hostname").map_err(pg_err)?,
                address: row.try_get("address").map_err(pg_err)?,
                app_version: row.try_get("app_version").map_err(pg_err)?,
                schema_version: row.try_get("schema_version").map_err(pg_err)?,
                last_revision: u64::try_from(
                    row.try_get::<i64, _>("last_revision").map_err(pg_err)?,
                )
                .unwrap_or(0),
                status: row.try_get("status").map_err(pg_err)?,
                started_at: row.try_get("started_at").map_err(pg_err)?,
                last_heartbeat: row.try_get("last_heartbeat").map_err(pg_err)?,
            });
        }
        Ok(out)
    }

    async fn rotate_master_key(&self, ctx: &RequestContext, new_ring: &KeyRing) -> GsResult<usize> {
        let old_ring = self.keyring.read().clone();
        let mut tx = self.primary_pool.begin().await.map_err(pg_err)?;
        let rows = sqlx::query("SELECT id, conn_encrypted FROM stores FOR UPDATE")
            .fetch_all(&mut *tx)
            .await
            .map_err(pg_err)?;
        let mut rotated = 0usize;
        for row in rows {
            let id: String = row.try_get("id").map_err(pg_err)?;
            let enc: String = row.try_get("conn_encrypted").map_err(pg_err)?;
            let params = decrypt_connection_params(&old_ring, &enc)?;
            let re_enc = encrypt_connection_params(new_ring, &params)?;
            sqlx::query("UPDATE stores SET conn_encrypted = $1, updated_at = $2 WHERE id = $3")
                .bind(&re_enc)
                .bind(Utc::now())
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(pg_err)?;
            rotated += 1;
        }
        let rev = pg_append_changelog_tx(
            &mut tx,
            "system",
            "master_key",
            ChangeOp::Modified,
            &ctx.principal.username,
            Some(&serde_json::json!({ "rotated_stores": rotated })),
        )
        .await?;
        pg_notify_revision_tx(&mut tx, rev).await?;
        tx.commit().await.map_err(pg_err)?;
        *self.keyring.write() = new_ring.clone();
        Ok(rotated)
    }
}

// -----------------------------------------------------------------------------
// Parameterized PostgreSQL transactional helpers (zero SQL interpolation, revision-only NOTIFY)
// -----------------------------------------------------------------------------

async fn pg_notify_revision_tx(tx: &mut Transaction<'_, Postgres>, revision: u64) -> GsResult<()> {
    // Strictly revision-only payload (`B6`, `CLU-01`) — avoids 8000-byte NOTIFY cap.
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(PG_CATALOG_NOTIFY_CHANNEL)
        .bind(revision.to_string())
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    Ok(())
}

async fn pg_append_changelog_tx(
    tx: &mut Transaction<'_, Postgres>,
    entity_type: &str,
    entity_id: &str,
    op: ChangeOp,
    actor: &str,
    payload: Option<&Value>,
) -> GsResult<u64> {
    let row = sqlx::query(
        "INSERT INTO catalog_changelog (entity_type, entity_id, op, actor, payload_json, changed_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING revision",
    )
    .bind(entity_type)
    .bind(entity_id)
    .bind(change_op_as_str(op))
    .bind(actor)
    .bind(payload.cloned().map(Json))
    .bind(Utc::now())
    .fetch_one(&mut **tx)
    .await
    .map_err(pg_err)?;
    let rev: i64 = row.try_get("revision").map_err(pg_err)?;
    Ok(u64::try_from(rev).unwrap_or(0))
}

async fn pg_upsert_workspace_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    ws: &WorkspaceInfo,
) -> GsResult<u64> {
    let id_s = ws.id.to_string();
    let exists: Option<i32> = sqlx::query("SELECT 1 FROM workspaces WHERE id = $1")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(pg_err)?
        .map(|_| 1);
    if ws.is_default {
        sqlx::query(
            "UPDATE workspaces SET is_default = FALSE WHERE id != $1 AND is_default = TRUE",
        )
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    }
    sqlx::query(
        "INSERT INTO workspaces (id, name, namespace_uri, is_default, isolated, settings_json, version, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT(id) DO UPDATE SET
            name = EXCLUDED.name,
            namespace_uri = EXCLUDED.namespace_uri,
            is_default = EXCLUDED.is_default,
            isolated = EXCLUDED.isolated,
            settings_json = EXCLUDED.settings_json,
            version = EXCLUDED.version,
            updated_at = EXCLUDED.updated_at",
    )
    .bind(&id_s)
    .bind(&ws.name)
    .bind(&ws.namespace_uri)
    .bind(ws.is_default)
    .bind(ws.isolated)
    .bind(Json(&ws.settings))
    .bind(i64::try_from(ws.version).unwrap_or(1))
    .bind(ws.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    pg_append_changelog_tx(tx, "workspace", &id_s, op, actor, None).await
}

async fn pg_delete_workspace_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    id: WorkspaceId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM workspaces WHERE id = $1")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    pg_append_changelog_tx(tx, "workspace", &id_s, ChangeOp::Removed, actor, None).await
}

async fn pg_upsert_store_tx(
    tx: &mut Transaction<'_, Postgres>,
    ring: &KeyRing,
    actor: &str,
    store: &StoreInfo,
) -> GsResult<u64> {
    let id_s = store.id.to_string();
    let exists: Option<i32> = sqlx::query("SELECT 1 FROM stores WHERE id = $1")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(pg_err)?
        .map(|_| 1);
    let conn_enc = encrypt_connection_params(ring, &store.connection_params)?;
    sqlx::query(
        "INSERT INTO stores (id, workspace_id, name, store_type, kind, enabled, conn_encrypted, description, version, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = EXCLUDED.workspace_id,
            name = EXCLUDED.name,
            store_type = EXCLUDED.store_type,
            kind = EXCLUDED.kind,
            enabled = EXCLUDED.enabled,
            conn_encrypted = EXCLUDED.conn_encrypted,
            description = EXCLUDED.description,
            version = EXCLUDED.version,
            updated_at = EXCLUDED.updated_at",
    )
    .bind(&id_s)
    .bind(store.workspace_id.to_string())
    .bind(&store.name)
    .bind(&store.store_type)
    .bind(store_kind_as_str(store.kind))
    .bind(store.enabled)
    .bind(&conn_enc)
    .bind(&store.description)
    .bind(i64::try_from(store.version).unwrap_or(1))
    .bind(store.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    pg_append_changelog_tx(tx, "store", &id_s, op, actor, None).await
}

async fn pg_delete_store_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    id: StoreId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM stores WHERE id = $1")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    pg_append_changelog_tx(tx, "store", &id_s, ChangeOp::Removed, actor, None).await
}

async fn pg_upsert_resource_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    res: &ResourceInfo,
) -> GsResult<u64> {
    let id_s = res.id.to_string();
    let exists: Option<i32> = sqlx::query("SELECT 1 FROM resources WHERE id = $1")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(pg_err)?
        .map(|_| 1);

    let meta = ResourceMetadataBlob {
        title: res.title.clone(),
        abstract_text: res.abstract_text.clone(),
        keywords: res.keywords.clone(),
        attribute_overrides: res.attribute_overrides.clone(),
        dimension_configs: res.dimension_configs.clone(),
        metadata_links: res.metadata_links.clone(),
        data_links: res.data_links.clone(),
        identifiers: res.identifiers.clone(),
        authority_urls: res.authority_urls.clone(),
        manual_bbox_override: res.manual_bbox_override,
    };

    sqlx::query(
        "INSERT INTO resources (
            id, workspace_id, store_id, name, native_name, kind, native_srs, declared_srs,
            projection_policy, native_bbox_json, latlon_bbox_json, schema_override_json,
            dimensions_json, sql_view_json, metadata_json, version, updated_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = EXCLUDED.workspace_id,
            store_id = EXCLUDED.store_id,
            name = EXCLUDED.name,
            native_name = EXCLUDED.native_name,
            kind = EXCLUDED.kind,
            native_srs = EXCLUDED.native_srs,
            declared_srs = EXCLUDED.declared_srs,
            projection_policy = EXCLUDED.projection_policy,
            native_bbox_json = EXCLUDED.native_bbox_json,
            latlon_bbox_json = EXCLUDED.latlon_bbox_json,
            schema_override_json = EXCLUDED.schema_override_json,
            dimensions_json = EXCLUDED.dimensions_json,
            sql_view_json = EXCLUDED.sql_view_json,
            metadata_json = EXCLUDED.metadata_json,
            version = EXCLUDED.version,
            updated_at = EXCLUDED.updated_at",
    )
    .bind(&id_s)
    .bind(res.workspace_id.to_string())
    .bind(res.store_id.to_string())
    .bind(&res.name)
    .bind(&res.native_name)
    .bind(res.kind.as_str())
    .bind(res.native_crs.as_ref().map(CrsRef::as_auth_code))
    .bind(res.declared_crs.as_auth_code())
    .bind(res.projection_policy.as_str())
    .bind(res.native_bbox.map(Json))
    .bind(res.latlon_bbox.map(Json))
    .bind(res.schema_override.as_ref().map(Json))
    .bind(Json(&res.dimensions))
    .bind(res.sql_view.as_ref().map(Json))
    .bind(Json(&meta))
    .bind(i64::try_from(res.version).unwrap_or(1))
    .bind(res.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    pg_append_changelog_tx(tx, "resource", &id_s, op, actor, None).await
}

async fn pg_delete_resource_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    id: ResourceId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM resources WHERE id = $1")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    pg_append_changelog_tx(tx, "resource", &id_s, ChangeOp::Removed, actor, None).await
}

async fn pg_upsert_layer_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    layer: &LayerInfo,
) -> GsResult<u64> {
    let id_s = layer.id.to_string();
    let exists: Option<i32> = sqlx::query("SELECT 1 FROM layers WHERE id = $1")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(pg_err)?
        .map(|_| 1);

    let meta = LayerMetadataBlob {
        metadata_links: layer.metadata_links.clone(),
        data_links: layer.data_links.clone(),
        identifiers: layer.identifiers.clone(),
        authority_urls: layer.authority_urls.clone(),
    };

    sqlx::query(
        "INSERT INTO layers (
            id, workspace_id, resource_id, name, title, abstract_text,
            localized_titles_json, localized_abstracts_json, keywords_json,
            default_style_id, enabled, advertised, queryable, opaque,
            tile_cache_config_json, attribution_json, metadata_json, version, updated_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = EXCLUDED.workspace_id,
            resource_id = EXCLUDED.resource_id,
            name = EXCLUDED.name,
            title = EXCLUDED.title,
            abstract_text = EXCLUDED.abstract_text,
            localized_titles_json = EXCLUDED.localized_titles_json,
            localized_abstracts_json = EXCLUDED.localized_abstracts_json,
            keywords_json = EXCLUDED.keywords_json,
            default_style_id = EXCLUDED.default_style_id,
            enabled = EXCLUDED.enabled,
            advertised = EXCLUDED.advertised,
            queryable = EXCLUDED.queryable,
            opaque = EXCLUDED.opaque,
            tile_cache_config_json = EXCLUDED.tile_cache_config_json,
            attribution_json = EXCLUDED.attribution_json,
            metadata_json = EXCLUDED.metadata_json,
            version = EXCLUDED.version,
            updated_at = EXCLUDED.updated_at",
    )
    .bind(&id_s)
    .bind(layer.workspace_id.to_string())
    .bind(layer.resource_id.to_string())
    .bind(&layer.name)
    .bind(&layer.title)
    .bind(&layer.abstract_text)
    .bind(Json(&layer.localized_titles))
    .bind(Json(&layer.localized_abstracts))
    .bind(Json(&layer.keywords))
    .bind(layer.default_style_id.map(|s| s.to_string()))
    .bind(layer.enabled)
    .bind(layer.advertised)
    .bind(layer.queryable)
    .bind(layer.opaque)
    .bind(layer.tile_cache_config.as_ref().map(Json))
    .bind(layer.attribution.as_ref().map(Json))
    .bind(Json(&meta))
    .bind(i64::try_from(layer.version).unwrap_or(1))
    .bind(layer.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    sqlx::query("DELETE FROM layer_styles WHERE layer_id = $1")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    for (idx, style_id) in layer.alternate_style_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO layer_styles (layer_id, style_id, sort_order) VALUES ($1, $2, $3)
             ON CONFLICT (layer_id, style_id) DO NOTHING",
        )
        .bind(&id_s)
        .bind(style_id.to_string())
        .bind(i32::try_from(idx).unwrap_or(0))
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    }

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    pg_append_changelog_tx(tx, "layer", &id_s, op, actor, None).await
}

async fn pg_delete_layer_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    id: LayerId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM layers WHERE id = $1")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    pg_append_changelog_tx(tx, "layer", &id_s, ChangeOp::Removed, actor, None).await
}

async fn pg_upsert_layer_group_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    group: &LayerGroupInfo,
) -> GsResult<u64> {
    let id_s = group.id.to_string();
    let exists: Option<i32> = sqlx::query("SELECT 1 FROM layer_groups WHERE id = $1")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(pg_err)?
        .map(|_| 1);

    let meta = LayerGroupMetadataBlob {
        localized_titles: group.localized_titles.clone(),
        localized_abstracts: group.localized_abstracts.clone(),
        keywords: group.keywords.clone(),
        root_layer_id: group.root_layer_id,
        root_layer_style_id: group.root_layer_style_id,
    };

    sqlx::query(
        "INSERT INTO layer_groups (
            id, workspace_id, name, title, abstract_text, mode, bounds_json, bounds_crs,
            enabled, advertised, metadata_json, version, updated_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = EXCLUDED.workspace_id,
            name = EXCLUDED.name,
            title = EXCLUDED.title,
            abstract_text = EXCLUDED.abstract_text,
            mode = EXCLUDED.mode,
            bounds_json = EXCLUDED.bounds_json,
            bounds_crs = EXCLUDED.bounds_crs,
            enabled = EXCLUDED.enabled,
            advertised = EXCLUDED.advertised,
            metadata_json = EXCLUDED.metadata_json,
            version = EXCLUDED.version,
            updated_at = EXCLUDED.updated_at",
    )
    .bind(&id_s)
    .bind(group.workspace_id.map(|w| w.to_string()))
    .bind(&group.name)
    .bind(&group.title)
    .bind(&group.abstract_text)
    .bind(group.mode.as_str())
    .bind(group.bounds.map(Json))
    .bind(group.bounds_crs.as_ref().map(CrsRef::as_auth_code))
    .bind(group.enabled)
    .bind(group.advertised)
    .bind(Json(&meta))
    .bind(i64::try_from(group.version).unwrap_or(1))
    .bind(group.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    sqlx::query("DELETE FROM layer_group_items WHERE group_id = $1")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    for (idx, item) in group.items.iter().enumerate() {
        let (target_kind, target_id, override_style_id) = match item {
            LayerGroupTarget::Layer {
                layer_id,
                override_style_id,
            } => (
                "LAYER",
                layer_id.to_string(),
                override_style_id.map(|s| s.to_string()),
            ),
            LayerGroupTarget::Group { group_id } => ("GROUP", group_id.to_string(), None),
        };
        sqlx::query(
            "INSERT INTO layer_group_items (group_id, sort_order, target_kind, target_id, override_style_id)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&id_s)
        .bind(i32::try_from(idx).unwrap_or(0))
        .bind(target_kind)
        .bind(target_id)
        .bind(override_style_id)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    }

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    pg_append_changelog_tx(tx, "layer_group", &id_s, op, actor, None).await
}

async fn pg_delete_layer_group_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    id: LayerGroupId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM layer_groups WHERE id = $1")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    pg_append_changelog_tx(tx, "layer_group", &id_s, ChangeOp::Removed, actor, None).await
}

async fn pg_upsert_style_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    style: &StyleInfo,
    comment: Option<&str>,
) -> GsResult<u64> {
    let id_s = style.id.to_string();
    let exists: Option<i32> = sqlx::query("SELECT 1 FROM styles WHERE id = $1")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(pg_err)?
        .map(|_| 1);
    let fmt_s = style_format_as_str(style.format);
    let ver_i = i64::try_from(style.version).unwrap_or(1);

    sqlx::query(
        "INSERT INTO styles (
            id, workspace_id, name, source_format, raw_content, compiled_ir_json,
            legend_config_json, description, version, updated_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = EXCLUDED.workspace_id,
            name = EXCLUDED.name,
            source_format = EXCLUDED.source_format,
            raw_content = EXCLUDED.raw_content,
            compiled_ir_json = EXCLUDED.compiled_ir_json,
            legend_config_json = EXCLUDED.legend_config_json,
            description = EXCLUDED.description,
            version = EXCLUDED.version,
            updated_at = EXCLUDED.updated_at",
    )
    .bind(&id_s)
    .bind(style.workspace_id.map(|w| w.to_string()))
    .bind(&style.name)
    .bind(fmt_s)
    .bind(&style.raw_content)
    .bind(style.compiled_ir.as_ref().map(Json))
    .bind(style.legend_config.as_ref().map(Json))
    .bind(&style.description)
    .bind(ver_i)
    .bind(style.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    sqlx::query(
        "INSERT INTO style_versions (
            id, style_id, version, source_format, raw_content, compiled_ir_json, comment, author, created_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT(style_id, version) DO UPDATE SET
            source_format = EXCLUDED.source_format,
            raw_content = EXCLUDED.raw_content,
            compiled_ir_json = EXCLUDED.compiled_ir_json,
            comment = EXCLUDED.comment,
            author = EXCLUDED.author",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(&id_s)
    .bind(ver_i)
    .bind(fmt_s)
    .bind(&style.raw_content)
    .bind(style.compiled_ir.as_ref().map(Json))
    .bind(comment)
    .bind(actor)
    .bind(style.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    pg_append_changelog_tx(tx, "style", &id_s, op, actor, None).await
}

async fn pg_delete_style_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    id: StyleId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM styles WHERE id = $1")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(pg_err)?;
    pg_append_changelog_tx(tx, "style", &id_s, ChangeOp::Removed, actor, None).await
}

async fn pg_upsert_service_config_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    config: &ServiceConfig,
) -> GsResult<u64> {
    let ws_s = config.workspace_id.map(|w| w.to_string());
    let svc_s = config.service_type.as_str();
    let deleted = if let Some(ws) = &ws_s {
        sqlx::query("DELETE FROM service_configs WHERE workspace_id = $1 AND service_type = $2")
            .bind(ws)
            .bind(svc_s)
            .execute(&mut **tx)
            .await
            .map_err(pg_err)?
            .rows_affected()
    } else {
        sqlx::query("DELETE FROM service_configs WHERE workspace_id IS NULL AND service_type = $1")
            .bind(svc_s)
            .execute(&mut **tx)
            .await
            .map_err(pg_err)?
            .rows_affected()
    };

    sqlx::query(
        "INSERT INTO service_configs (id, workspace_id, service_type, enabled, config_json, version, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(config.id.to_string())
    .bind(&ws_s)
    .bind(svc_s)
    .bind(config.enabled)
    .bind(Json(config))
    .bind(i64::try_from(config.version).unwrap_or(1))
    .bind(config.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    let op = if deleted > 0 {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    pg_append_changelog_tx(
        tx,
        "service_config",
        &config.id.to_string(),
        op,
        actor,
        None,
    )
    .await
}

async fn pg_delete_service_config_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    workspace_id: Option<WorkspaceId>,
    service_type: ServiceType,
) -> GsResult<u64> {
    let svc_s = service_type.as_str();
    if let Some(ws) = workspace_id {
        sqlx::query("DELETE FROM service_configs WHERE workspace_id = $1 AND service_type = $2")
            .bind(ws.to_string())
            .bind(svc_s)
            .execute(&mut **tx)
            .await
            .map_err(pg_err)?;
    } else {
        sqlx::query("DELETE FROM service_configs WHERE workspace_id IS NULL AND service_type = $1")
            .bind(svc_s)
            .execute(&mut **tx)
            .await
            .map_err(pg_err)?;
    }
    let key = format!(
        "{}:{}",
        workspace_id.map_or_else(|| "global".to_owned(), |w| w.to_string()),
        svc_s
    );
    pg_append_changelog_tx(tx, "service_config", &key, ChangeOp::Removed, actor, None).await
}

async fn pg_upsert_global_settings_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    settings: &GlobalSettings,
) -> GsResult<u64> {
    sqlx::query(
        "INSERT INTO settings (key, value_json, version, updated_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT(key) DO UPDATE SET
            value_json = EXCLUDED.value_json,
            version = EXCLUDED.version,
            updated_at = EXCLUDED.updated_at",
    )
    .bind("global")
    .bind(Json(settings))
    .bind(i64::try_from(settings.version).unwrap_or(1))
    .bind(settings.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;
    pg_append_changelog_tx(
        tx,
        "global_settings",
        "global",
        ChangeOp::Modified,
        actor,
        None,
    )
    .await
}

async fn pg_upsert_acl_rule_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    rule: &AclRule,
) -> GsResult<u64> {
    let id_s = rule.id.to_string();
    let effect_s = match rule.effect {
        AclEffect::Allow => "ALLOW",
        AclEffect::Deny => "DENY",
    };
    let mode_s = match rule.access_mode {
        AccessMode::Read => "read",
        AccessMode::Write => "write",
        AccessMode::Admin => "admin",
    };
    let cmode_s = match rule.catalog_mode {
        CatalogMode::Hide => "HIDE",
        CatalogMode::Mixed => "MIXED",
        CatalogMode::Challenge => "CHALLENGE",
    };
    let ip_s = rule.ip_range.map(|ip| ip.to_string());
    let attrs_json = rule.allowed_attributes.as_ref().map(Json);
    let area_crs_s = rule.allowed_area_crs.as_ref().map(ToString::to_string);
    let now = Utc::now();

    sqlx::query(
        "INSERT INTO acl_rules (
            id, priority, effect, role_match, user_match, ip_range, workspace_match,
            layer_match, service_match, operation_match, access_mode, catalog_mode,
            cql2_filter, allowed_attributes_json, allowed_area_wkb, allowed_area_crs,
            created_at, updated_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)
         ON CONFLICT(id) DO UPDATE SET
            priority = EXCLUDED.priority,
            effect = EXCLUDED.effect,
            role_match = EXCLUDED.role_match,
            user_match = EXCLUDED.user_match,
            ip_range = EXCLUDED.ip_range,
            workspace_match = EXCLUDED.workspace_match,
            layer_match = EXCLUDED.layer_match,
            service_match = EXCLUDED.service_match,
            operation_match = EXCLUDED.operation_match,
            access_mode = EXCLUDED.access_mode,
            catalog_mode = EXCLUDED.catalog_mode,
            cql2_filter = EXCLUDED.cql2_filter,
            allowed_attributes_json = EXCLUDED.allowed_attributes_json,
            allowed_area_wkb = EXCLUDED.allowed_area_wkb,
            allowed_area_crs = EXCLUDED.allowed_area_crs,
            updated_at = EXCLUDED.updated_at",
    )
    .bind(&id_s)
    .bind(rule.priority)
    .bind(effect_s)
    .bind(&rule.role_match)
    .bind(&rule.user_match)
    .bind(&ip_s)
    .bind(&rule.workspace_match)
    .bind(&rule.layer_match)
    .bind(&rule.service_match)
    .bind(&rule.operation_match)
    .bind(mode_s)
    .bind(cmode_s)
    .bind(&rule.cql2_filter)
    .bind(attrs_json)
    .bind(None::<Vec<u8>>)
    .bind(&area_crs_s)
    .bind(now)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    pg_append_changelog_tx(tx, "acl_rule", &id_s, ChangeOp::Added, actor, None).await
}

async fn pg_upsert_security_role_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    role: &PersistedSecurityRole,
) -> GsResult<u64> {
    let parent_role_id: Option<String> = if let Some(ref pname) = role.parent_role_name {
        sqlx::query("SELECT id FROM security_roles WHERE name = $1")
            .bind(pname)
            .fetch_optional(&mut **tx)
            .await
            .map_err(pg_err)?
            .and_then(|r| r.try_get::<String, _>("id").ok())
    } else {
        None
    };

    let id_s = role.id.to_string();
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO security_roles (id, name, parent_role_id, description, created_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT(name) DO UPDATE SET
            parent_role_id = COALESCE(EXCLUDED.parent_role_id, security_roles.parent_role_id),
            description = COALESCE(EXCLUDED.description, security_roles.description)",
    )
    .bind(&id_s)
    .bind(&role.name)
    .bind(&parent_role_id)
    .bind(&role.description)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    pg_append_changelog_tx(
        tx,
        "security_role",
        &role.name,
        ChangeOp::Added,
        actor,
        None,
    )
    .await
}

async fn pg_upsert_security_user_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    user: &PersistedSecurityUser,
) -> GsResult<u64> {
    let existing = sqlx::query(
        "SELECT id, password_hash, legacy_hash_format FROM security_users WHERE username = $1",
    )
    .bind(&user.username)
    .fetch_optional(&mut **tx)
    .await
    .map_err(pg_err)?;

    let (effective_id, effective_hash, effective_legacy) = if let Some(row) = existing {
        let ex_id: String = row.try_get("id").map_err(pg_err)?;
        let ex_hash: String = row.try_get("password_hash").map_err(pg_err)?;
        let ex_legacy: Option<String> = row.try_get("legacy_hash_format").map_err(pg_err)?;
        if ex_hash.starts_with("$argon2") && user.legacy_hash_format.is_some() {
            (ex_id, ex_hash, ex_legacy)
        } else {
            (
                ex_id,
                user.password_hash.clone(),
                user.legacy_hash_format.clone(),
            )
        }
    } else {
        (
            user.id.to_string(),
            user.password_hash.clone(),
            user.legacy_hash_format.clone(),
        )
    };

    let attrs_val = serde_json::json!({
        "roles": user.roles,
        "groups": user.groups,
        "properties": user.properties,
    });
    let now = Utc::now();

    sqlx::query(
        "INSERT INTO security_users (
            id, username, password_hash, legacy_hash_format, enabled,
            attributes_json, created_at, updated_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT(username) DO UPDATE SET
            password_hash = EXCLUDED.password_hash,
            legacy_hash_format = EXCLUDED.legacy_hash_format,
            enabled = EXCLUDED.enabled,
            attributes_json = EXCLUDED.attributes_json,
            updated_at = EXCLUDED.updated_at",
    )
    .bind(&effective_id)
    .bind(&user.username)
    .bind(&effective_hash)
    .bind(&effective_legacy)
    .bind(user.enabled)
    .bind(Json(attrs_val))
    .bind(now)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(pg_err)?;

    for role_name in &user.roles {
        if let Some(role_row) = sqlx::query("SELECT id FROM security_roles WHERE name = $1")
            .bind(role_name)
            .fetch_optional(&mut **tx)
            .await
            .map_err(pg_err)?
        {
            if let Ok(role_id) = role_row.try_get::<String, _>("id") {
                sqlx::query(
                    "INSERT INTO role_members (role_id, member_kind, member_id)
                     VALUES ($1, 'USER', $2)
                     ON CONFLICT DO NOTHING",
                )
                .bind(&role_id)
                .bind(&effective_id)
                .execute(&mut **tx)
                .await
                .map_err(pg_err)?;
            }
        }
    }

    pg_append_changelog_tx(
        tx,
        "security_user",
        &user.username,
        ChangeOp::Added,
        actor,
        None,
    )
    .await
}

fn pg_err(e: sqlx::Error) -> GsError {
    GsError::Store {
        message: format!("PostgreSQL error: {e}"),
    }
}

fn uuid_err(e: uuid::Error) -> GsError {
    GsError::Store {
        message: format!("invalid UUID in PostgreSQL row: {e}"),
    }
}
