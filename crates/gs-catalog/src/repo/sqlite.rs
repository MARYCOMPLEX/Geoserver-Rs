//! SQLite WAL implementation of [`CatalogRepository`] (`PER-02`, `PER-06`..`PER-11`, `R10`).
//!
//! Features:
//! - WAL journaling, `foreign_keys = ON`, configurable `busy_timeout`
//! - Network filesystem (SMB/UNC/NFS/CIFS) detection with warn or reject policy (`R10`)
//! - AES-256-GCM encryption at rest for store connection parameters (`PER-06`)
//! - Concurrent full-snapshot loading via `tokio::try_join!` (`PER-08`)
//! - Atomic multi-entity batch transactions writing `catalog_changelog` (`CAT-25`, `PER-07`)
//! - Database integrity & foreign key check (`PER-09`) and online `VACUUM INTO` backup (`PER-11`)

use crate::batch::CatalogMutation;
use crate::migrations::{run_sqlite_migrations, CATALOG_SCHEMA_TABLES, CURRENT_SCHEMA_VERSION};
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
    BBox2D, ChangeOp, GsError, GsResult, KeyRing, LayerGroupId, LayerId, MasterKey, RequestContext,
    ResourceId, RuleId, StoreId, StyleId, WorkspaceId,
};
use gs_security::{AccessMode, AclEffect, AclRule, CatalogMode, CompiledAclIndex};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Storage target for [`SqliteCatalogRepo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqliteLocation {
    /// Ephemeral in-memory SQLite database (ideal for unit tests).
    InMemory,
    /// Persistent on-disk SQLite WAL database file.
    File(PathBuf),
}

/// Action taken when SQLite is configured on a detected network filesystem (`PER-10`, `R10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkFsPolicy {
    /// Log a prominent warning but allow startup.
    #[default]
    Warn,
    /// Refuse to open SQLite on SMB/NFS/UNC paths (recommended for production).
    Reject,
    /// Skip warning/rejection checks.
    Allow,
}

/// Result of inspecting a SQLite database path for network filesystem hazards (`PER-10`, `R10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkFsCheckResult {
    pub is_network_fs: bool,
    pub detected_fs_type: Option<String>,
    pub warning_message: Option<String>,
}

/// Known network filesystem types where SQLite WAL locking is unsafe (`R10`).
const NETWORK_FS_TYPES: &[&str] = &[
    "nfs",
    "nfs4",
    "cifs",
    "smb",
    "smb2",
    "smb3",
    "smbfs",
    "sshfs",
    "fuse.sshfs",
    "glusterfs",
    "fuse.glusterfs",
    "ceph",
    "lustre",
    "afs",
    "davfs",
    "ncpfs",
    "9p",
];

/// Inspect a candidate SQLite file path for SMB/UNC/NFS network filesystem hazards (`PER-10`, `R10`).
#[must_use]
pub fn check_network_fs_path(path: &Path) -> NetworkFsCheckResult {
    let raw = path.to_string_lossy();
    // Cross-platform UNC / SMB share detection (`\\server\share`, `\\?\UNC\...`, `//server/share`)
    if raw.starts_with(r"\\?\UNC\")
        || raw.starts_with(r"\\.\UNC\")
        || (raw.starts_with(r"\\") && !raw.starts_with(r"\\?\") && !raw.starts_with(r"\\.\"))
        || raw.starts_with("//")
    {
        return NetworkFsCheckResult {
            is_network_fs: true,
            detected_fs_type: Some("unc_smb".to_owned()),
            warning_message: Some(format!(
                "SQLite WAL database path '{}' appears to reside on a UNC/SMB network share; SQLite WAL locks are unsafe on network filesystems — use a local disk or PostgreSQL instead",
                path.display()
            )),
        };
    }

    #[cfg(unix)]
    {
        if let Some(fs_type) = detect_unix_mount_fstype(path) {
            let lower = fs_type.to_ascii_lowercase();
            if NETWORK_FS_TYPES.contains(&lower.as_str()) {
                return NetworkFsCheckResult {
                    is_network_fs: true,
                    detected_fs_type: Some(fs_type.clone()),
                    warning_message: Some(format!(
                        "SQLite WAL database path '{}' is mounted on network filesystem '{}'; WAL mode risks database corruption — use a local filesystem or PostgreSQL instead",
                        path.display(),
                        fs_type
                    )),
                };
            }
            return NetworkFsCheckResult {
                is_network_fs: false,
                detected_fs_type: Some(fs_type),
                warning_message: None,
            };
        }
    }

    NetworkFsCheckResult {
        is_network_fs: false,
        detected_fs_type: None,
        warning_message: None,
    }
}

/// Evaluate whether an explicit filesystem type string is considered a network filesystem (`R10`).
#[must_use]
pub fn is_network_fstype_name(fs_type: &str) -> bool {
    let lower = fs_type.trim().to_ascii_lowercase();
    lower == "unc_smb" || NETWORK_FS_TYPES.contains(&lower.as_str())
}

#[cfg(unix)]
fn detect_unix_mount_fstype(path: &Path) -> Option<String> {
    let probe = if path.exists() {
        std::fs::canonicalize(path).ok()
    } else {
        path.parent().and_then(|p| std::fs::canonicalize(p).ok())
    }?;
    let probe_str = probe.to_string_lossy();
    let mounts = std::fs::read_to_string("/proc/mounts")
        .or_else(|_| std::fs::read_to_string("/etc/mtab"))
        .ok()?;
    let mut best_len = 0usize;
    let mut best_fs: Option<String> = None;
    for line in mounts.lines() {
        let mut parts = line.split_whitespace();
        let _dev = parts.next();
        let Some(mount_point) = parts.next() else {
            continue;
        };
        let Some(fs_type) = parts.next() else {
            continue;
        };
        if probe_str.starts_with(mount_point) && mount_point.len() >= best_len {
            best_len = mount_point.len();
            best_fs = Some(fs_type.to_owned());
        }
    }
    best_fs
}

/// Configuration for opening [`SqliteCatalogRepo`] (`PER-02`, `PER-10`).
#[derive(Debug, Clone)]
pub struct SqliteRepoConfig {
    pub location: SqliteLocation,
    pub busy_timeout_ms: u64,
    pub max_connections: u32,
    pub network_fs_policy: NetworkFsPolicy,
}

impl SqliteRepoConfig {
    /// Configuration for a persistent on-disk SQLite WAL catalog file.
    #[must_use]
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self {
            location: SqliteLocation::File(path.into()),
            busy_timeout_ms: 5_000,
            max_connections: 8,
            network_fs_policy: NetworkFsPolicy::Warn,
        }
    }

    /// Configuration for an isolated in-memory SQLite catalog.
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            location: SqliteLocation::InMemory,
            busy_timeout_ms: 5_000,
            max_connections: 1,
            network_fs_policy: NetworkFsPolicy::Allow,
        }
    }
}

/// Structured output of [`SqliteCatalogRepo::integrity_check`] (`PER-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityCheckReport {
    pub ok: bool,
    pub integrity_messages: Vec<String>,
    pub foreign_key_violations: usize,
    pub schema_version: i64,
    pub table_counts: BTreeMap<String, u64>,
}

/// SQLite WAL persistence repository implementing [`CatalogRepository`].
pub struct SqliteCatalogRepo {
    pool: SqlitePool,
    keyring: Arc<RwLock<KeyRing>>,
    location: SqliteLocation,
    network_fs_check: NetworkFsCheckResult,
}

impl std::fmt::Debug for SqliteCatalogRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteCatalogRepo")
            .field("location", &self.location)
            .field("network_fs_check", &self.network_fs_check)
            .finish()
    }
}

impl SqliteCatalogRepo {
    /// Open and migrate a SQLite WAL catalog database with the supplied [`KeyRing`].
    pub async fn open(config: SqliteRepoConfig, keyring: KeyRing) -> GsResult<Self> {
        let network_fs_check = match &config.location {
            SqliteLocation::InMemory => NetworkFsCheckResult {
                is_network_fs: false,
                detected_fs_type: Some("memory".to_owned()),
                warning_message: None,
            },
            SqliteLocation::File(path) => {
                let res = check_network_fs_path(path);
                if res.is_network_fs {
                    match config.network_fs_policy {
                        NetworkFsPolicy::Reject => {
                            return Err(GsError::Config {
                                message: res.warning_message.unwrap_or_else(|| {
                                    format!(
                                        "SQLite WAL path '{}' is on a network filesystem",
                                        path.display()
                                    )
                                }),
                            });
                        }
                        NetworkFsPolicy::Warn => {
                            if let Some(msg) = &res.warning_message {
                                tracing::warn!("{msg}");
                            }
                        }
                        NetworkFsPolicy::Allow => {}
                    }
                }
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() && !parent.exists() {
                        std::fs::create_dir_all(parent).map_err(|e| GsError::Store {
                            message: format!(
                                "failed to create SQLite parent directory '{}': {e}",
                                parent.display()
                            ),
                        })?;
                    }
                }
                res
            }
        };

        let (opts, max_conns) = match &config.location {
            SqliteLocation::InMemory => {
                let opts = SqliteConnectOptions::from_str("sqlite::memory:")
                    .map_err(|e| GsError::Store {
                        message: format!("invalid sqlite in-memory URL: {e}"),
                    })?
                    .foreign_keys(true)
                    .busy_timeout(Duration::from_millis(config.busy_timeout_ms));
                (opts, 1)
            }
            SqliteLocation::File(path) => {
                let opts = SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true)
                    .journal_mode(SqliteJournalMode::Wal)
                    .synchronous(SqliteSynchronous::Normal)
                    .foreign_keys(true)
                    .busy_timeout(Duration::from_millis(config.busy_timeout_ms));
                (opts, config.max_connections.max(1))
            }
        };

        let pool = SqlitePoolOptions::new()
            .max_connections(max_conns)
            .connect_with(opts)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed opening SQLite catalog pool: {e}"),
            })?;

        run_sqlite_migrations(&pool).await?;

        Ok(Self {
            pool,
            keyring: Arc::new(RwLock::new(keyring)),
            location: config.location,
            network_fs_check,
        })
    }

    /// Open an in-memory SQLite catalog with an explicit [`KeyRing`].
    pub async fn open_in_memory(keyring: KeyRing) -> GsResult<Self> {
        Self::open(SqliteRepoConfig::in_memory(), keyring).await
    }

    /// Open an in-memory SQLite catalog with an ephemeral AES-256-GCM master key (convenient for tests).
    pub async fn open_in_memory_ephemeral() -> GsResult<Self> {
        Self::open_in_memory(KeyRing::new(MasterKey::generate("ephemeral"))).await
    }

    /// Borrow the underlying [`SqlitePool`].
    #[must_use]
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Return the network filesystem check result captured at startup (`PER-10`).
    #[must_use]
    pub fn network_fs_check(&self) -> &NetworkFsCheckResult {
        &self.network_fs_check
    }

    /// Run `PRAGMA integrity_check`, `PRAGMA foreign_key_check`, and per-table counts (`PER-09`).
    pub async fn integrity_check(&self) -> GsResult<IntegrityCheckReport> {
        let integrity_rows = sqlx::query("PRAGMA integrity_check")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("SQLite integrity_check failed: {e}"),
            })?;
        let integrity_messages: Vec<String> = integrity_rows
            .into_iter()
            .filter_map(|r| r.try_get::<String, _>(0).ok())
            .collect();

        let fk_rows = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("SQLite foreign_key_check failed: {e}"),
            })?;
        let foreign_key_violations = fk_rows.len();

        let schema_version: i64 =
            sqlx::query("SELECT COALESCE(MAX(version), 0) AS v FROM schema_migrations")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| GsError::Store {
                    message: format!("failed reading schema_migrations version: {e}"),
                })?
                .try_get("v")
                .unwrap_or(0);

        let mut table_counts = BTreeMap::new();
        for &table in CATALOG_SCHEMA_TABLES {
            // `table` comes exclusively from the static compiled CATALOG_SCHEMA_TABLES constant.
            let sql = format!("SELECT COUNT(*) AS cnt FROM {table}");
            let cnt: i64 = sqlx::query(&sql)
                .fetch_one(&self.pool)
                .await
                .map_err(|e| GsError::Store {
                    message: format!("failed counting rows in table '{table}': {e}"),
                })?
                .try_get("cnt")
                .unwrap_or(0);
            table_counts.insert(table.to_owned(), u64::try_from(cnt).unwrap_or(0));
        }

        let ok = integrity_messages.len() == 1
            && integrity_messages[0].eq_ignore_ascii_case("ok")
            && foreign_key_violations == 0
            && schema_version == CURRENT_SCHEMA_VERSION;

        Ok(IntegrityCheckReport {
            ok,
            integrity_messages,
            foreign_key_violations,
            schema_version,
            table_counts,
        })
    }

    /// Perform an online transactional backup of this SQLite database to `destination` via
    /// SQLite's `VACUUM INTO ?` API (`PER-11`).
    ///
    /// Does not block concurrent WAL readers and binds `destination` strictly as a parameter.
    pub async fn backup_to(&self, destination: &Path) -> GsResult<()> {
        if let Some(parent) = destination.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent).map_err(|e| GsError::Store {
                    message: format!(
                        "failed creating backup directory '{}': {e}",
                        parent.display()
                    ),
                })?;
            }
        }
        if destination.exists() {
            std::fs::remove_file(destination).map_err(|e| GsError::Store {
                message: format!(
                    "failed replacing existing backup target '{}': {e}",
                    destination.display()
                ),
            })?;
        }
        let dest_str = destination.to_str().ok_or_else(|| GsError::Validation {
            message: "backup destination path must be valid UTF-8".to_owned(),
            locator: Some("destination".to_owned()),
        })?;
        sqlx::query("VACUUM INTO ?")
            .bind(dest_str)
            .execute(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("SQLite online backup (VACUUM INTO) failed: {e}"),
            })?;
        Ok(())
    }

    async fn load_workspaces(&self) -> GsResult<Vec<WorkspaceInfo>> {
        let rows = sqlx::query(
            "SELECT id, name, namespace_uri, is_default, isolated, settings_json, version, updated_at
             FROM workspaces",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed loading workspaces: {e}"),
        })?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_str: String = row.try_get("id").map_err(sqlx_err)?;
            let settings_str: String = row.try_get("settings_json").map_err(sqlx_err)?;
            let updated_str: String = row.try_get("updated_at").map_err(sqlx_err)?;
            out.push(WorkspaceInfo {
                id: WorkspaceId::parse_str(&id_str).map_err(uuid_err)?,
                name: row.try_get("name").map_err(sqlx_err)?,
                namespace_uri: row.try_get("namespace_uri").map_err(sqlx_err)?,
                is_default: row.try_get::<i64, _>("is_default").map_err(sqlx_err)? != 0,
                isolated: row.try_get::<i64, _>("isolated").map_err(sqlx_err)? != 0,
                settings: serde_json::from_str(&settings_str).map_err(json_err)?,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?)
                    .unwrap_or(1),
                updated_at: parse_ts(&updated_str)?,
            });
        }
        Ok(out)
    }

    async fn load_stores(&self) -> GsResult<Vec<StoreInfo>> {
        let rows = sqlx::query(
            "SELECT id, workspace_id, name, store_type, kind, enabled, conn_encrypted, description, version, updated_at
             FROM stores",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed loading stores: {e}"),
        })?;
        let ring = self.keyring.read().clone();
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_str: String = row.try_get("id").map_err(sqlx_err)?;
            let ws_str: String = row.try_get("workspace_id").map_err(sqlx_err)?;
            let kind_str: String = row.try_get("kind").map_err(sqlx_err)?;
            let conn_enc: String = row.try_get("conn_encrypted").map_err(sqlx_err)?;
            let updated_str: String = row.try_get("updated_at").map_err(sqlx_err)?;
            let connection_params = decrypt_connection_params(&ring, &conn_enc)?;
            out.push(StoreInfo {
                id: StoreId::parse_str(&id_str).map_err(uuid_err)?,
                workspace_id: WorkspaceId::parse_str(&ws_str).map_err(uuid_err)?,
                name: row.try_get("name").map_err(sqlx_err)?,
                store_type: row.try_get("store_type").map_err(sqlx_err)?,
                kind: parse_store_kind(&kind_str)?,
                enabled: row.try_get::<i64, _>("enabled").map_err(sqlx_err)? != 0,
                connection_params,
                description: row.try_get("description").map_err(sqlx_err)?,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?)
                    .unwrap_or(1),
                updated_at: parse_ts(&updated_str)?,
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
        .fetch_all(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed loading resources: {e}"),
        })?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_str: String = row.try_get("id").map_err(sqlx_err)?;
            let ws_str: String = row.try_get("workspace_id").map_err(sqlx_err)?;
            let st_str: String = row.try_get("store_id").map_err(sqlx_err)?;
            let kind_str: String = row.try_get("kind").map_err(sqlx_err)?;
            let native_srs: Option<String> = row.try_get("native_srs").map_err(sqlx_err)?;
            let declared_srs: String = row.try_get("declared_srs").map_err(sqlx_err)?;
            let policy_str: String = row.try_get("projection_policy").map_err(sqlx_err)?;
            let native_bbox_s: Option<String> =
                row.try_get("native_bbox_json").map_err(sqlx_err)?;
            let latlon_bbox_s: Option<String> =
                row.try_get("latlon_bbox_json").map_err(sqlx_err)?;
            let schema_ov_s: Option<String> =
                row.try_get("schema_override_json").map_err(sqlx_err)?;
            let dims_s: String = row.try_get("dimensions_json").map_err(sqlx_err)?;
            let sql_view_s: Option<String> = row.try_get("sql_view_json").map_err(sqlx_err)?;
            let meta_s: String = row.try_get("metadata_json").map_err(sqlx_err)?;
            let updated_str: String = row.try_get("updated_at").map_err(sqlx_err)?;

            let meta: ResourceMetadataBlob = serde_json::from_str(&meta_s).map_err(json_err)?;
            out.push(ResourceInfo {
                id: ResourceId::parse_str(&id_str).map_err(uuid_err)?,
                workspace_id: WorkspaceId::parse_str(&ws_str).map_err(uuid_err)?,
                store_id: StoreId::parse_str(&st_str).map_err(uuid_err)?,
                name: row.try_get("name").map_err(sqlx_err)?,
                native_name: row.try_get("native_name").map_err(sqlx_err)?,
                kind: ResourceKind::parse(&kind_str)?,
                native_crs: native_srs.as_deref().map(CrsRef::parse).transpose()?,
                declared_crs: CrsRef::parse(&declared_srs)?,
                projection_policy: ProjectionPolicy::parse(&policy_str)?,
                native_bbox: native_bbox_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                latlon_bbox: latlon_bbox_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                schema_override: schema_ov_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                dimensions: serde_json::from_str(&dims_s).map_err(json_err)?,
                sql_view: sql_view_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                title: meta.title,
                abstract_text: meta.abstract_text,
                keywords: meta.keywords,
                attribute_overrides: meta.attribute_overrides,
                dimension_configs: meta.dimension_configs,
                metadata_links: meta.metadata_links,
                data_links: meta.data_links,
                identifiers: meta.identifiers,
                authority_urls: meta.authority_urls,
                manual_bbox_override: meta.manual_bbox_override,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?)
                    .unwrap_or(1),
                updated_at: parse_ts(&updated_str)?,
            });
        }
        Ok(out)
    }

    async fn load_layers(&self) -> GsResult<Vec<LayerInfo>> {
        let (layer_rows, style_rows) = tokio::try_join!(
            sqlx::query(
                "SELECT id, workspace_id, resource_id, name, title, abstract_text,
                        localized_titles_json, localized_abstracts_json, keywords_json,
                        default_style_id, enabled, advertised, queryable, opaque,
                        tile_cache_config_json, attribution_json, metadata_json, version, updated_at
                 FROM layers"
            )
            .fetch_all(&self.pool),
            sqlx::query(
                "SELECT layer_id, style_id FROM layer_styles ORDER BY layer_id, sort_order ASC"
            )
            .fetch_all(&self.pool)
        )
        .map_err(|e| GsError::Store {
            message: format!("failed loading layers: {e}"),
        })?;

        let mut alt_styles: HashMap<LayerId, Vec<StyleId>> = HashMap::new();
        for sr in style_rows {
            let lid_s: String = sr.try_get("layer_id").map_err(sqlx_err)?;
            let sid_s: String = sr.try_get("style_id").map_err(sqlx_err)?;
            alt_styles
                .entry(LayerId::parse_str(&lid_s).map_err(uuid_err)?)
                .or_default()
                .push(StyleId::parse_str(&sid_s).map_err(uuid_err)?);
        }

        let mut out = Vec::with_capacity(layer_rows.len());
        for row in layer_rows {
            let id_str: String = row.try_get("id").map_err(sqlx_err)?;
            let id = LayerId::parse_str(&id_str).map_err(uuid_err)?;
            let ws_str: String = row.try_get("workspace_id").map_err(sqlx_err)?;
            let res_str: String = row.try_get("resource_id").map_err(sqlx_err)?;
            let loc_titles_s: String = row.try_get("localized_titles_json").map_err(sqlx_err)?;
            let loc_abs_s: String = row.try_get("localized_abstracts_json").map_err(sqlx_err)?;
            let kw_s: String = row.try_get("keywords_json").map_err(sqlx_err)?;
            let def_style_s: Option<String> = row.try_get("default_style_id").map_err(sqlx_err)?;
            let tc_s: Option<String> = row.try_get("tile_cache_config_json").map_err(sqlx_err)?;
            let attr_s: Option<String> = row.try_get("attribution_json").map_err(sqlx_err)?;
            let meta_s: String = row.try_get("metadata_json").map_err(sqlx_err)?;
            let updated_str: String = row.try_get("updated_at").map_err(sqlx_err)?;

            let meta: LayerMetadataBlob = serde_json::from_str(&meta_s).map_err(json_err)?;
            out.push(LayerInfo {
                id,
                workspace_id: WorkspaceId::parse_str(&ws_str).map_err(uuid_err)?,
                resource_id: ResourceId::parse_str(&res_str).map_err(uuid_err)?,
                name: row.try_get("name").map_err(sqlx_err)?,
                title: row.try_get("title").map_err(sqlx_err)?,
                abstract_text: row.try_get("abstract_text").map_err(sqlx_err)?,
                localized_titles: serde_json::from_str(&loc_titles_s).map_err(json_err)?,
                localized_abstracts: serde_json::from_str(&loc_abs_s).map_err(json_err)?,
                keywords: serde_json::from_str(&kw_s).map_err(json_err)?,
                default_style_id: def_style_s
                    .as_deref()
                    .map(StyleId::parse_str)
                    .transpose()
                    .map_err(uuid_err)?,
                alternate_style_ids: alt_styles.remove(&id).unwrap_or_default(),
                enabled: row.try_get::<i64, _>("enabled").map_err(sqlx_err)? != 0,
                advertised: row.try_get::<i64, _>("advertised").map_err(sqlx_err)? != 0,
                queryable: row.try_get::<i64, _>("queryable").map_err(sqlx_err)? != 0,
                opaque: row.try_get::<i64, _>("opaque").map_err(sqlx_err)? != 0,
                tile_cache_config: tc_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                attribution: attr_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                metadata_links: meta.metadata_links,
                data_links: meta.data_links,
                identifiers: meta.identifiers,
                authority_urls: meta.authority_urls,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?)
                    .unwrap_or(1),
                updated_at: parse_ts(&updated_str)?,
            });
        }
        Ok(out)
    }

    async fn load_layer_groups(&self) -> GsResult<Vec<LayerGroupInfo>> {
        let (group_rows, item_rows) = tokio::try_join!(
            sqlx::query(
                "SELECT id, workspace_id, name, title, abstract_text, mode, bounds_json,
                        bounds_crs, enabled, advertised, metadata_json, version, updated_at
                 FROM layer_groups"
            )
            .fetch_all(&self.pool),
            sqlx::query(
                "SELECT group_id, target_kind, target_id, override_style_id
                 FROM layer_group_items
                 ORDER BY group_id, sort_order ASC"
            )
            .fetch_all(&self.pool)
        )
        .map_err(|e| GsError::Store {
            message: format!("failed loading layer_groups: {e}"),
        })?;

        let mut items_by_group: HashMap<LayerGroupId, Vec<LayerGroupTarget>> = HashMap::new();
        for ir in item_rows {
            let gid_s: String = ir.try_get("group_id").map_err(sqlx_err)?;
            let kind_s: String = ir.try_get("target_kind").map_err(sqlx_err)?;
            let tid_s: String = ir.try_get("target_id").map_err(sqlx_err)?;
            let style_s: Option<String> = ir.try_get("override_style_id").map_err(sqlx_err)?;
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
            let id_s: String = row.try_get("id").map_err(sqlx_err)?;
            let id = LayerGroupId::parse_str(&id_s).map_err(uuid_err)?;
            let ws_s: Option<String> = row.try_get("workspace_id").map_err(sqlx_err)?;
            let mode_s: String = row.try_get("mode").map_err(sqlx_err)?;
            let bounds_s: Option<String> = row.try_get("bounds_json").map_err(sqlx_err)?;
            let bounds_crs_s: Option<String> = row.try_get("bounds_crs").map_err(sqlx_err)?;
            let meta_s: String = row.try_get("metadata_json").map_err(sqlx_err)?;
            let updated_str: String = row.try_get("updated_at").map_err(sqlx_err)?;
            let meta: LayerGroupMetadataBlob = serde_json::from_str(&meta_s).map_err(json_err)?;
            out.push(LayerGroupInfo {
                id,
                workspace_id: ws_s
                    .as_deref()
                    .map(WorkspaceId::parse_str)
                    .transpose()
                    .map_err(uuid_err)?,
                name: row.try_get("name").map_err(sqlx_err)?,
                title: row.try_get("title").map_err(sqlx_err)?,
                abstract_text: row.try_get("abstract_text").map_err(sqlx_err)?,
                mode: LayerGroupMode::parse(&mode_s)?,
                bounds: bounds_s
                    .as_deref()
                    .map(serde_json::from_str::<BBox2D>)
                    .transpose()
                    .map_err(json_err)?,
                bounds_crs: bounds_crs_s.as_deref().map(CrsRef::parse).transpose()?,
                items: items_by_group.remove(&id).unwrap_or_default(),
                enabled: row.try_get::<i64, _>("enabled").map_err(sqlx_err)? != 0,
                advertised: row.try_get::<i64, _>("advertised").map_err(sqlx_err)? != 0,
                localized_titles: meta.localized_titles,
                localized_abstracts: meta.localized_abstracts,
                keywords: meta.keywords,
                root_layer_id: meta.root_layer_id,
                root_layer_style_id: meta.root_layer_style_id,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?)
                    .unwrap_or(1),
                updated_at: parse_ts(&updated_str)?,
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
        .fetch_all(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed loading styles: {e}"),
        })?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(sqlx_err)?;
            let ws_s: Option<String> = row.try_get("workspace_id").map_err(sqlx_err)?;
            let fmt_s: String = row.try_get("source_format").map_err(sqlx_err)?;
            let ir_s: Option<String> = row.try_get("compiled_ir_json").map_err(sqlx_err)?;
            let legend_s: Option<String> = row.try_get("legend_config_json").map_err(sqlx_err)?;
            let updated_str: String = row.try_get("updated_at").map_err(sqlx_err)?;
            out.push(StyleInfo {
                id: StyleId::parse_str(&id_s).map_err(uuid_err)?,
                workspace_id: ws_s
                    .as_deref()
                    .map(WorkspaceId::parse_str)
                    .transpose()
                    .map_err(uuid_err)?,
                name: row.try_get("name").map_err(sqlx_err)?,
                format: parse_style_format(&fmt_s)?,
                raw_content: row.try_get("raw_content").map_err(sqlx_err)?,
                compiled_ir: ir_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                legend_config: legend_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                description: row.try_get("description").map_err(sqlx_err)?,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?)
                    .unwrap_or(1),
                updated_at: parse_ts(&updated_str)?,
            });
        }
        Ok(out)
    }

    async fn load_service_configs(&self) -> GsResult<Vec<ServiceConfig>> {
        let rows = sqlx::query(
            "SELECT id, workspace_id, service_type, enabled, config_json, version, updated_at
             FROM service_configs",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed loading service_configs: {e}"),
        })?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let cfg_s: String = row.try_get("config_json").map_err(sqlx_err)?;
            let mut cfg: ServiceConfig = serde_json::from_str(&cfg_s).map_err(json_err)?;
            let id_s: String = row.try_get("id").map_err(sqlx_err)?;
            let ws_s: Option<String> = row.try_get("workspace_id").map_err(sqlx_err)?;
            let st_s: String = row.try_get("service_type").map_err(sqlx_err)?;
            let updated_str: String = row.try_get("updated_at").map_err(sqlx_err)?;
            cfg.id = Uuid::parse_str(&id_s).map_err(uuid_err)?;
            cfg.workspace_id = ws_s
                .as_deref()
                .map(WorkspaceId::parse_str)
                .transpose()
                .map_err(uuid_err)?;
            cfg.service_type = ServiceType::parse(&st_s)?;
            cfg.enabled = row.try_get::<i64, _>("enabled").map_err(sqlx_err)? != 0;
            cfg.version =
                u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?).unwrap_or(1);
            cfg.updated_at = parse_ts(&updated_str)?;
            out.push(cfg);
        }
        Ok(out)
    }

    async fn load_global_settings(&self) -> GsResult<GlobalSettings> {
        let row = sqlx::query("SELECT value_json, version, updated_at FROM settings WHERE key = ?")
            .bind("global")
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed loading global settings: {e}"),
            })?;
        let Some(row) = row else {
            return Ok(GlobalSettings::default());
        };
        let val_s: String = row.try_get("value_json").map_err(sqlx_err)?;
        let mut settings: GlobalSettings = serde_json::from_str(&val_s).map_err(json_err)?;
        let updated_str: String = row.try_get("updated_at").map_err(sqlx_err)?;
        settings.version =
            u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?).unwrap_or(1);
        settings.updated_at = parse_ts(&updated_str)?;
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
        .fetch_all(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed loading acl_rules: {e}"),
        })?;
        let mut rules = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(sqlx_err)?;
            let eff_s: String = row.try_get("effect").map_err(sqlx_err)?;
            let mode_s: String = row.try_get("access_mode").map_err(sqlx_err)?;
            let cmode_s: String = row.try_get("catalog_mode").map_err(sqlx_err)?;
            let attrs_s: Option<String> =
                row.try_get("allowed_attributes_json").map_err(sqlx_err)?;
            let area_crs_s: Option<String> = row.try_get("allowed_area_crs").map_err(sqlx_err)?;
            let ip_s: Option<String> = row.try_get("ip_range").map_err(sqlx_err)?;
            rules.push(AclRule {
                id: RuleId::parse_str(&id_s).map_err(uuid_err)?,
                priority: row.try_get("priority").map_err(sqlx_err)?,
                effect: if eff_s.eq_ignore_ascii_case("ALLOW") {
                    AclEffect::Allow
                } else {
                    AclEffect::Deny
                },
                role_match: row.try_get("role_match").map_err(sqlx_err)?,
                user_match: row.try_get("user_match").map_err(sqlx_err)?,
                ip_range: ip_s.as_deref().and_then(|s| s.parse().ok()),
                workspace_match: row.try_get("workspace_match").map_err(sqlx_err)?,
                layer_match: row.try_get("layer_match").map_err(sqlx_err)?,
                service_match: row.try_get("service_match").map_err(sqlx_err)?,
                operation_match: row.try_get("operation_match").map_err(sqlx_err)?,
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
                cql2_filter: row.try_get("cql2_filter").map_err(sqlx_err)?,
                allowed_attributes: attrs_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                allowed_area: None,
                allowed_area_crs: area_crs_s.as_deref().map(CrsRef::parse).transpose()?,
            });
        }
        Ok(CompiledAclIndex::compile(rules, true, CatalogMode::Hide))
    }

    async fn exec_mutation_tx(
        tx: &mut Transaction<'_, Sqlite>,
        ring: &KeyRing,
        actor: &str,
        mutation: &CatalogMutation,
    ) -> GsResult<u64> {
        match mutation {
            CatalogMutation::UpsertWorkspace { workspace, .. } => {
                upsert_workspace_tx(tx, actor, workspace).await
            }
            CatalogMutation::DeleteWorkspace { id } => delete_workspace_tx(tx, actor, *id).await,
            CatalogMutation::UpsertStore { store, .. } => {
                upsert_store_tx(tx, ring, actor, store).await
            }
            CatalogMutation::DeleteStore { id } => delete_store_tx(tx, actor, *id).await,
            CatalogMutation::UpsertResource { resource, .. } => {
                upsert_resource_tx(tx, actor, resource).await
            }
            CatalogMutation::DeleteResource { id } => delete_resource_tx(tx, actor, *id).await,
            CatalogMutation::UpsertLayer { layer, .. } => upsert_layer_tx(tx, actor, layer).await,
            CatalogMutation::DeleteLayer { id } => delete_layer_tx(tx, actor, *id).await,
            CatalogMutation::UpsertLayerGroup { group, .. } => {
                upsert_layer_group_tx(tx, actor, group).await
            }
            CatalogMutation::DeleteLayerGroup { id } => delete_layer_group_tx(tx, actor, *id).await,
            CatalogMutation::UpsertStyle {
                style,
                version_comment,
                ..
            } => upsert_style_tx(tx, actor, style, version_comment.as_deref()).await,
            CatalogMutation::DeleteStyle { id } => delete_style_tx(tx, actor, *id).await,
            CatalogMutation::UpsertServiceConfig { config, .. } => {
                upsert_service_config_tx(tx, actor, config).await
            }
            CatalogMutation::DeleteServiceConfig {
                workspace_id,
                service_type,
            } => delete_service_config_tx(tx, actor, *workspace_id, *service_type).await,
            CatalogMutation::UpdateGlobalSettings { settings, .. } => {
                upsert_global_settings_tx(tx, actor, settings).await
            }
        }
    }
}

#[async_trait]
impl CatalogRepository for SqliteCatalogRepo {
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
            sqlx::query("SELECT COALESCE(MAX(revision), 0) AS rev FROM catalog_changelog")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| GsError::Store {
                    message: format!("failed querying current SQLite revision: {e}"),
                })?
                .try_get("rev")
                .unwrap_or(0);
        Ok(u64::try_from(rev).unwrap_or(0))
    }

    async fn upsert_workspace(&self, ctx: &RequestContext, ws: &WorkspaceInfo) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_workspace_tx(&mut tx, &ctx.principal.username, ws).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn delete_workspace(&self, ctx: &RequestContext, id: WorkspaceId) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = delete_workspace_tx(&mut tx, &ctx.principal.username, id).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_store(&self, ctx: &RequestContext, store: &StoreInfo) -> GsResult<u64> {
        let ring = self.keyring.read().clone();
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_store_tx(&mut tx, &ring, &ctx.principal.username, store).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn delete_store(&self, ctx: &RequestContext, id: StoreId) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = delete_store_tx(&mut tx, &ctx.principal.username, id).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_resource(&self, ctx: &RequestContext, res: &ResourceInfo) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_resource_tx(&mut tx, &ctx.principal.username, res).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn delete_resource(&self, ctx: &RequestContext, id: ResourceId) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = delete_resource_tx(&mut tx, &ctx.principal.username, id).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_layer(&self, ctx: &RequestContext, layer: &LayerInfo) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_layer_tx(&mut tx, &ctx.principal.username, layer).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn delete_layer(&self, ctx: &RequestContext, id: LayerId) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = delete_layer_tx(&mut tx, &ctx.principal.username, id).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_layer_group(
        &self,
        ctx: &RequestContext,
        group: &LayerGroupInfo,
    ) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_layer_group_tx(&mut tx, &ctx.principal.username, group).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn delete_layer_group(&self, ctx: &RequestContext, id: LayerGroupId) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = delete_layer_group_tx(&mut tx, &ctx.principal.username, id).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_style(&self, ctx: &RequestContext, style: &StyleInfo) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_style_tx(&mut tx, &ctx.principal.username, style, None).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn delete_style(&self, ctx: &RequestContext, id: StyleId) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = delete_style_tx(&mut tx, &ctx.principal.username, id).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn apply_batch(
        &self,
        ctx: &RequestContext,
        mutations: &[CatalogMutation],
        base_revision: Option<u64>,
    ) -> GsResult<u64> {
        let ring = self.keyring.read().clone();
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;

        let cur_rev: i64 =
            sqlx::query("SELECT COALESCE(MAX(revision), 0) AS rev FROM catalog_changelog")
                .fetch_one(&mut *tx)
                .await
                .map_err(sqlx_err)?
                .try_get("rev")
                .unwrap_or(0);
        let cur_rev_u64 = u64::try_from(cur_rev).unwrap_or(0);
        if let Some(expected) = base_revision {
            if cur_rev_u64 != expected {
                return Err(GsError::PreconditionFailed {
                    message: format!(
                        "SQLite catalog revision mismatch: expected {expected}, found {cur_rev_u64}"
                    ),
                });
            }
        }

        let mut last_rev = cur_rev_u64;
        for m in mutations {
            last_rev = Self::exec_mutation_tx(&mut tx, &ring, &ctx.principal.username, m).await?;
        }
        tx.commit().await.map_err(sqlx_err)?;
        Ok(last_rev)
    }

    async fn upsert_service_config(
        &self,
        ctx: &RequestContext,
        config: &ServiceConfig,
    ) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_service_config_tx(&mut tx, &ctx.principal.username, config).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn delete_service_config(
        &self,
        ctx: &RequestContext,
        workspace_id: Option<WorkspaceId>,
        service_type: ServiceType,
    ) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev =
            delete_service_config_tx(&mut tx, &ctx.principal.username, workspace_id, service_type)
                .await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_global_settings(
        &self,
        ctx: &RequestContext,
        settings: &GlobalSettings,
    ) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_global_settings_tx(&mut tx, &ctx.principal.username, settings).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_acl_rule(&self, ctx: &RequestContext, rule: &AclRule) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_acl_rule_tx(&mut tx, &ctx.principal.username, rule).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_security_role(
        &self,
        ctx: &RequestContext,
        role: &PersistedSecurityRole,
    ) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_security_role_tx(&mut tx, &ctx.principal.username, role).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn upsert_security_user(
        &self,
        ctx: &RequestContext,
        user: &PersistedSecurityUser,
    ) -> GsResult<u64> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rev = upsert_security_user_tx(&mut tx, &ctx.principal.username, user).await?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(rev)
    }

    async fn list_style_versions(&self, style_id: StyleId) -> GsResult<Vec<StyleVersionInfo>> {
        let rows = sqlx::query(
            "SELECT id, style_id, version, source_format, raw_content, compiled_ir_json, comment, author, created_at
             FROM style_versions
             WHERE style_id = ?
             ORDER BY version DESC",
        )
        .bind(style_id.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(sqlx_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id_s: String = row.try_get("id").map_err(sqlx_err)?;
            let sid_s: String = row.try_get("style_id").map_err(sqlx_err)?;
            let fmt_s: String = row.try_get("source_format").map_err(sqlx_err)?;
            let ir_s: Option<String> = row.try_get("compiled_ir_json").map_err(sqlx_err)?;
            let created_s: String = row.try_get("created_at").map_err(sqlx_err)?;
            out.push(StyleVersionInfo {
                id: Uuid::parse_str(&id_s).map_err(uuid_err)?,
                style_id: StyleId::parse_str(&sid_s).map_err(uuid_err)?,
                version: u64::try_from(row.try_get::<i64, _>("version").map_err(sqlx_err)?)
                    .unwrap_or(1),
                format: parse_style_format(&fmt_s)?,
                raw_content: row.try_get("raw_content").map_err(sqlx_err)?,
                compiled_ir: ir_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                comment: row.try_get("comment").map_err(sqlx_err)?,
                author: row.try_get("author").map_err(sqlx_err)?,
                created_at: parse_ts(&created_s)?,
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
             WHERE revision > ?
             ORDER BY revision ASC
             LIMIT ?",
        )
        .bind(i64::try_from(since_revision).unwrap_or(i64::MAX))
        .bind(i64::try_from(limit.min(10_000)).unwrap_or(1000))
        .fetch_all(&self.pool)
        .await
        .map_err(sqlx_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let rev: i64 = row.try_get("revision").map_err(sqlx_err)?;
            let op_s: String = row.try_get("op").map_err(sqlx_err)?;
            let payload_s: Option<String> = row.try_get("payload_json").map_err(sqlx_err)?;
            let ts_s: String = row.try_get("changed_at").map_err(sqlx_err)?;
            out.push(ChangelogEntry {
                revision: u64::try_from(rev).unwrap_or(0),
                entity_type: row.try_get("entity_type").map_err(sqlx_err)?,
                entity_id: row.try_get("entity_id").map_err(sqlx_err)?,
                op: parse_change_op(&op_s)?,
                actor: row.try_get("actor").map_err(sqlx_err)?,
                payload: payload_s
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(json_err)?,
                changed_at: parse_ts(&ts_s)?,
            });
        }
        Ok(out)
    }

    async fn upsert_cluster_node(&self, node: &ClusterNodeInfo) -> GsResult<()> {
        sqlx::query(
            "INSERT INTO cluster_nodes (node_id, hostname, address, app_version, schema_version, last_revision, status, started_at, last_heartbeat)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(node_id) DO UPDATE SET
                hostname = excluded.hostname,
                address = excluded.address,
                app_version = excluded.app_version,
                schema_version = excluded.schema_version,
                last_revision = excluded.last_revision,
                status = excluded.status,
                last_heartbeat = excluded.last_heartbeat",
        )
        .bind(&node.node_id)
        .bind(&node.hostname)
        .bind(&node.address)
        .bind(&node.app_version)
        .bind(node.schema_version)
        .bind(i64::try_from(node.last_revision).unwrap_or(0))
        .bind(&node.status)
        .bind(node.started_at.to_rfc3339())
        .bind(node.last_heartbeat.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(sqlx_err)?;
        Ok(())
    }

    async fn list_cluster_nodes(&self) -> GsResult<Vec<ClusterNodeInfo>> {
        let rows = sqlx::query(
            "SELECT node_id, hostname, address, app_version, schema_version, last_revision, status, started_at, last_heartbeat
             FROM cluster_nodes
             ORDER BY node_id ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(sqlx_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let started_s: String = row.try_get("started_at").map_err(sqlx_err)?;
            let hb_s: String = row.try_get("last_heartbeat").map_err(sqlx_err)?;
            out.push(ClusterNodeInfo {
                node_id: row.try_get("node_id").map_err(sqlx_err)?,
                hostname: row.try_get("hostname").map_err(sqlx_err)?,
                address: row.try_get("address").map_err(sqlx_err)?,
                app_version: row.try_get("app_version").map_err(sqlx_err)?,
                schema_version: row.try_get("schema_version").map_err(sqlx_err)?,
                last_revision: u64::try_from(
                    row.try_get::<i64, _>("last_revision").map_err(sqlx_err)?,
                )
                .unwrap_or(0),
                status: row.try_get("status").map_err(sqlx_err)?,
                started_at: parse_ts(&started_s)?,
                last_heartbeat: parse_ts(&hb_s)?,
            });
        }
        Ok(out)
    }

    async fn rotate_master_key(&self, ctx: &RequestContext, new_ring: &KeyRing) -> GsResult<usize> {
        let old_ring = self.keyring.read().clone();
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let rows = sqlx::query("SELECT id, conn_encrypted FROM stores")
            .fetch_all(&mut *tx)
            .await
            .map_err(sqlx_err)?;
        let mut rotated = 0usize;
        for row in rows {
            let id: String = row.try_get("id").map_err(sqlx_err)?;
            let enc: String = row.try_get("conn_encrypted").map_err(sqlx_err)?;
            let params = decrypt_connection_params(&old_ring, &enc)?;
            let re_enc = encrypt_connection_params(new_ring, &params)?;
            sqlx::query("UPDATE stores SET conn_encrypted = ?, updated_at = ? WHERE id = ?")
                .bind(&re_enc)
                .bind(Utc::now().to_rfc3339())
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(sqlx_err)?;
            rotated += 1;
        }
        append_changelog_tx(
            &mut tx,
            "system",
            "master_key",
            ChangeOp::Modified,
            &ctx.principal.username,
            Some(&serde_json::json!({ "rotated_stores": rotated })),
        )
        .await?;
        tx.commit().await.map_err(sqlx_err)?;
        *self.keyring.write() = new_ring.clone();
        Ok(rotated)
    }
}

// -----------------------------------------------------------------------------
// Parameterized transactional SQLite helpers (100% bind params, zero interpolation)
// -----------------------------------------------------------------------------

async fn append_changelog_tx(
    tx: &mut Transaction<'_, Sqlite>,
    entity_type: &str,
    entity_id: &str,
    op: ChangeOp,
    actor: &str,
    payload: Option<&Value>,
) -> GsResult<u64> {
    let payload_s = payload
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let row = sqlx::query(
        "INSERT INTO catalog_changelog (entity_type, entity_id, op, actor, payload_json, changed_at)
         VALUES (?, ?, ?, ?, ?, ?)
         RETURNING revision",
    )
    .bind(entity_type)
    .bind(entity_id)
    .bind(change_op_as_str(op))
    .bind(actor)
    .bind(payload_s)
    .bind(Utc::now().to_rfc3339())
    .fetch_one(&mut **tx)
    .await
    .map_err(sqlx_err)?;
    let rev: i64 = row.try_get("revision").map_err(sqlx_err)?;
    Ok(u64::try_from(rev).unwrap_or(0))
}

async fn upsert_workspace_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    ws: &WorkspaceInfo,
) -> GsResult<u64> {
    let id_s = ws.id.to_string();
    let exists: Option<i64> = sqlx::query("SELECT 1 FROM workspaces WHERE id = ?")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(sqlx_err)?
        .map(|_| 1);
    if ws.is_default {
        sqlx::query("UPDATE workspaces SET is_default = 0 WHERE id != ? AND is_default = 1")
            .bind(&id_s)
            .execute(&mut **tx)
            .await
            .map_err(sqlx_err)?;
    }
    let settings_s = serde_json::to_string(&ws.settings).map_err(json_err)?;
    sqlx::query(
        "INSERT INTO workspaces (id, name, namespace_uri, is_default, isolated, settings_json, version, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            namespace_uri = excluded.namespace_uri,
            is_default = excluded.is_default,
            isolated = excluded.isolated,
            settings_json = excluded.settings_json,
            version = excluded.version,
            updated_at = excluded.updated_at",
    )
    .bind(&id_s)
    .bind(&ws.name)
    .bind(&ws.namespace_uri)
    .bind(i64::from(ws.is_default))
    .bind(i64::from(ws.isolated))
    .bind(&settings_s)
    .bind(i64::try_from(ws.version).unwrap_or(1))
    .bind(ws.updated_at.to_rfc3339())
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    append_changelog_tx(tx, "workspace", &id_s, op, actor, None).await
}

async fn delete_workspace_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    id: WorkspaceId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM workspaces WHERE id = ?")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    append_changelog_tx(tx, "workspace", &id_s, ChangeOp::Removed, actor, None).await
}

async fn upsert_store_tx(
    tx: &mut Transaction<'_, Sqlite>,
    ring: &KeyRing,
    actor: &str,
    store: &StoreInfo,
) -> GsResult<u64> {
    let id_s = store.id.to_string();
    let exists: Option<i64> = sqlx::query("SELECT 1 FROM stores WHERE id = ?")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(sqlx_err)?
        .map(|_| 1);
    let conn_enc = encrypt_connection_params(ring, &store.connection_params)?;
    sqlx::query(
        "INSERT INTO stores (id, workspace_id, name, store_type, kind, enabled, conn_encrypted, description, version, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = excluded.workspace_id,
            name = excluded.name,
            store_type = excluded.store_type,
            kind = excluded.kind,
            enabled = excluded.enabled,
            conn_encrypted = excluded.conn_encrypted,
            description = excluded.description,
            version = excluded.version,
            updated_at = excluded.updated_at",
    )
    .bind(&id_s)
    .bind(store.workspace_id.to_string())
    .bind(&store.name)
    .bind(&store.store_type)
    .bind(store_kind_as_str(store.kind))
    .bind(i64::from(store.enabled))
    .bind(&conn_enc)
    .bind(&store.description)
    .bind(i64::try_from(store.version).unwrap_or(1))
    .bind(store.updated_at.to_rfc3339())
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    append_changelog_tx(tx, "store", &id_s, op, actor, None).await
}

async fn delete_store_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    id: StoreId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM stores WHERE id = ?")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    append_changelog_tx(tx, "store", &id_s, ChangeOp::Removed, actor, None).await
}

async fn upsert_resource_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    res: &ResourceInfo,
) -> GsResult<u64> {
    let id_s = res.id.to_string();
    let exists: Option<i64> = sqlx::query("SELECT 1 FROM resources WHERE id = ?")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(sqlx_err)?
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
    let native_bbox_s = res
        .native_bbox
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let latlon_bbox_s = res
        .latlon_bbox
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let schema_ov_s = res
        .schema_override
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let dims_s = serde_json::to_string(&res.dimensions).map_err(json_err)?;
    let sql_view_s = res
        .sql_view
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let meta_s = serde_json::to_string(&meta).map_err(json_err)?;

    sqlx::query(
        "INSERT INTO resources (
            id, workspace_id, store_id, name, native_name, kind, native_srs, declared_srs,
            projection_policy, native_bbox_json, latlon_bbox_json, schema_override_json,
            dimensions_json, sql_view_json, metadata_json, version, updated_at
         )
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = excluded.workspace_id,
            store_id = excluded.store_id,
            name = excluded.name,
            native_name = excluded.native_name,
            kind = excluded.kind,
            native_srs = excluded.native_srs,
            declared_srs = excluded.declared_srs,
            projection_policy = excluded.projection_policy,
            native_bbox_json = excluded.native_bbox_json,
            latlon_bbox_json = excluded.latlon_bbox_json,
            schema_override_json = excluded.schema_override_json,
            dimensions_json = excluded.dimensions_json,
            sql_view_json = excluded.sql_view_json,
            metadata_json = excluded.metadata_json,
            version = excluded.version,
            updated_at = excluded.updated_at",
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
    .bind(native_bbox_s)
    .bind(latlon_bbox_s)
    .bind(schema_ov_s)
    .bind(dims_s)
    .bind(sql_view_s)
    .bind(meta_s)
    .bind(i64::try_from(res.version).unwrap_or(1))
    .bind(res.updated_at.to_rfc3339())
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    append_changelog_tx(tx, "resource", &id_s, op, actor, None).await
}

async fn delete_resource_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    id: ResourceId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM resources WHERE id = ?")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    append_changelog_tx(tx, "resource", &id_s, ChangeOp::Removed, actor, None).await
}

async fn upsert_layer_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    layer: &LayerInfo,
) -> GsResult<u64> {
    let id_s = layer.id.to_string();
    let exists: Option<i64> = sqlx::query("SELECT 1 FROM layers WHERE id = ?")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(sqlx_err)?
        .map(|_| 1);

    let meta = LayerMetadataBlob {
        metadata_links: layer.metadata_links.clone(),
        data_links: layer.data_links.clone(),
        identifiers: layer.identifiers.clone(),
        authority_urls: layer.authority_urls.clone(),
    };
    let loc_titles_s = serde_json::to_string(&layer.localized_titles).map_err(json_err)?;
    let loc_abs_s = serde_json::to_string(&layer.localized_abstracts).map_err(json_err)?;
    let kw_s = serde_json::to_string(&layer.keywords).map_err(json_err)?;
    let tc_s = layer
        .tile_cache_config
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let attr_s = layer
        .attribution
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let meta_s = serde_json::to_string(&meta).map_err(json_err)?;

    sqlx::query(
        "INSERT INTO layers (
            id, workspace_id, resource_id, name, title, abstract_text,
            localized_titles_json, localized_abstracts_json, keywords_json,
            default_style_id, enabled, advertised, queryable, opaque,
            tile_cache_config_json, attribution_json, metadata_json, version, updated_at
         )
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = excluded.workspace_id,
            resource_id = excluded.resource_id,
            name = excluded.name,
            title = excluded.title,
            abstract_text = excluded.abstract_text,
            localized_titles_json = excluded.localized_titles_json,
            localized_abstracts_json = excluded.localized_abstracts_json,
            keywords_json = excluded.keywords_json,
            default_style_id = excluded.default_style_id,
            enabled = excluded.enabled,
            advertised = excluded.advertised,
            queryable = excluded.queryable,
            opaque = excluded.opaque,
            tile_cache_config_json = excluded.tile_cache_config_json,
            attribution_json = excluded.attribution_json,
            metadata_json = excluded.metadata_json,
            version = excluded.version,
            updated_at = excluded.updated_at",
    )
    .bind(&id_s)
    .bind(layer.workspace_id.to_string())
    .bind(layer.resource_id.to_string())
    .bind(&layer.name)
    .bind(&layer.title)
    .bind(&layer.abstract_text)
    .bind(loc_titles_s)
    .bind(loc_abs_s)
    .bind(kw_s)
    .bind(layer.default_style_id.map(|s| s.to_string()))
    .bind(i64::from(layer.enabled))
    .bind(i64::from(layer.advertised))
    .bind(i64::from(layer.queryable))
    .bind(i64::from(layer.opaque))
    .bind(tc_s)
    .bind(attr_s)
    .bind(meta_s)
    .bind(i64::try_from(layer.version).unwrap_or(1))
    .bind(layer.updated_at.to_rfc3339())
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    sqlx::query("DELETE FROM layer_styles WHERE layer_id = ?")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    for (idx, style_id) in layer.alternate_style_ids.iter().enumerate() {
        sqlx::query(
            "INSERT OR IGNORE INTO layer_styles (layer_id, style_id, sort_order) VALUES (?, ?, ?)",
        )
        .bind(&id_s)
        .bind(style_id.to_string())
        .bind(i64::try_from(idx).unwrap_or(0))
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    }

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    append_changelog_tx(tx, "layer", &id_s, op, actor, None).await
}

async fn delete_layer_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    id: LayerId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM layers WHERE id = ?")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    append_changelog_tx(tx, "layer", &id_s, ChangeOp::Removed, actor, None).await
}

async fn upsert_layer_group_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    group: &LayerGroupInfo,
) -> GsResult<u64> {
    let id_s = group.id.to_string();
    let exists: Option<i64> = sqlx::query("SELECT 1 FROM layer_groups WHERE id = ?")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(sqlx_err)?
        .map(|_| 1);

    let meta = LayerGroupMetadataBlob {
        localized_titles: group.localized_titles.clone(),
        localized_abstracts: group.localized_abstracts.clone(),
        keywords: group.keywords.clone(),
        root_layer_id: group.root_layer_id,
        root_layer_style_id: group.root_layer_style_id,
    };
    let bounds_s = group
        .bounds
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let meta_s = serde_json::to_string(&meta).map_err(json_err)?;

    sqlx::query(
        "INSERT INTO layer_groups (
            id, workspace_id, name, title, abstract_text, mode, bounds_json, bounds_crs,
            enabled, advertised, metadata_json, version, updated_at
         )
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = excluded.workspace_id,
            name = excluded.name,
            title = excluded.title,
            abstract_text = excluded.abstract_text,
            mode = excluded.mode,
            bounds_json = excluded.bounds_json,
            bounds_crs = excluded.bounds_crs,
            enabled = excluded.enabled,
            advertised = excluded.advertised,
            metadata_json = excluded.metadata_json,
            version = excluded.version,
            updated_at = excluded.updated_at",
    )
    .bind(&id_s)
    .bind(group.workspace_id.map(|w| w.to_string()))
    .bind(&group.name)
    .bind(&group.title)
    .bind(&group.abstract_text)
    .bind(group.mode.as_str())
    .bind(bounds_s)
    .bind(group.bounds_crs.as_ref().map(CrsRef::as_auth_code))
    .bind(i64::from(group.enabled))
    .bind(i64::from(group.advertised))
    .bind(meta_s)
    .bind(i64::try_from(group.version).unwrap_or(1))
    .bind(group.updated_at.to_rfc3339())
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    sqlx::query("DELETE FROM layer_group_items WHERE group_id = ?")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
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
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&id_s)
        .bind(i64::try_from(idx).unwrap_or(0))
        .bind(target_kind)
        .bind(target_id)
        .bind(override_style_id)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    }

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    append_changelog_tx(tx, "layer_group", &id_s, op, actor, None).await
}

async fn delete_layer_group_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    id: LayerGroupId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM layer_groups WHERE id = ?")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    append_changelog_tx(tx, "layer_group", &id_s, ChangeOp::Removed, actor, None).await
}

async fn upsert_style_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    style: &StyleInfo,
    comment: Option<&str>,
) -> GsResult<u64> {
    let id_s = style.id.to_string();
    let exists: Option<i64> = sqlx::query("SELECT 1 FROM styles WHERE id = ?")
        .bind(&id_s)
        .fetch_optional(&mut **tx)
        .await
        .map_err(sqlx_err)?
        .map(|_| 1);

    let ir_s = style
        .compiled_ir
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let legend_s = style
        .legend_config
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let fmt_s = style_format_as_str(style.format);
    let ts_s = style.updated_at.to_rfc3339();
    let ver_i = i64::try_from(style.version).unwrap_or(1);

    sqlx::query(
        "INSERT INTO styles (
            id, workspace_id, name, source_format, raw_content, compiled_ir_json,
            legend_config_json, description, version, updated_at
         )
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            workspace_id = excluded.workspace_id,
            name = excluded.name,
            source_format = excluded.source_format,
            raw_content = excluded.raw_content,
            compiled_ir_json = excluded.compiled_ir_json,
            legend_config_json = excluded.legend_config_json,
            description = excluded.description,
            version = excluded.version,
            updated_at = excluded.updated_at",
    )
    .bind(&id_s)
    .bind(style.workspace_id.map(|w| w.to_string()))
    .bind(&style.name)
    .bind(fmt_s)
    .bind(&style.raw_content)
    .bind(&ir_s)
    .bind(&legend_s)
    .bind(&style.description)
    .bind(ver_i)
    .bind(&ts_s)
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    // Record immutable style version history (`STY-13`)
    sqlx::query(
        "INSERT INTO style_versions (
            id, style_id, version, source_format, raw_content, compiled_ir_json, comment, author, created_at
         )
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(style_id, version) DO UPDATE SET
            source_format = excluded.source_format,
            raw_content = excluded.raw_content,
            compiled_ir_json = excluded.compiled_ir_json,
            comment = excluded.comment,
            author = excluded.author",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(&id_s)
    .bind(ver_i)
    .bind(fmt_s)
    .bind(&style.raw_content)
    .bind(&ir_s)
    .bind(comment)
    .bind(actor)
    .bind(&ts_s)
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    let op = if exists.is_some() {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    append_changelog_tx(tx, "style", &id_s, op, actor, None).await
}

async fn delete_style_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    id: StyleId,
) -> GsResult<u64> {
    let id_s = id.to_string();
    sqlx::query("DELETE FROM styles WHERE id = ?")
        .bind(&id_s)
        .execute(&mut **tx)
        .await
        .map_err(sqlx_err)?;
    append_changelog_tx(tx, "style", &id_s, ChangeOp::Removed, actor, None).await
}

async fn upsert_service_config_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    config: &ServiceConfig,
) -> GsResult<u64> {
    let ws_s = config.workspace_id.map(|w| w.to_string());
    let svc_s = config.service_type.as_str();
    let cfg_s = serde_json::to_string(config).map_err(json_err)?;

    // Cleanly replace any existing row for `(workspace_id, service_type)` (handles NULL workspace_id cleanly)
    let deleted = if let Some(ws) = &ws_s {
        sqlx::query("DELETE FROM service_configs WHERE workspace_id = ? AND service_type = ?")
            .bind(ws)
            .bind(svc_s)
            .execute(&mut **tx)
            .await
            .map_err(sqlx_err)?
            .rows_affected()
    } else {
        sqlx::query("DELETE FROM service_configs WHERE workspace_id IS NULL AND service_type = ?")
            .bind(svc_s)
            .execute(&mut **tx)
            .await
            .map_err(sqlx_err)?
            .rows_affected()
    };

    sqlx::query(
        "INSERT INTO service_configs (id, workspace_id, service_type, enabled, config_json, version, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(config.id.to_string())
    .bind(&ws_s)
    .bind(svc_s)
    .bind(i64::from(config.enabled))
    .bind(cfg_s)
    .bind(i64::try_from(config.version).unwrap_or(1))
    .bind(config.updated_at.to_rfc3339())
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    let op = if deleted > 0 {
        ChangeOp::Modified
    } else {
        ChangeOp::Added
    };
    append_changelog_tx(
        tx,
        "service_config",
        &config.id.to_string(),
        op,
        actor,
        None,
    )
    .await
}

async fn delete_service_config_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    workspace_id: Option<WorkspaceId>,
    service_type: ServiceType,
) -> GsResult<u64> {
    let svc_s = service_type.as_str();
    if let Some(ws) = workspace_id {
        sqlx::query("DELETE FROM service_configs WHERE workspace_id = ? AND service_type = ?")
            .bind(ws.to_string())
            .bind(svc_s)
            .execute(&mut **tx)
            .await
            .map_err(sqlx_err)?;
    } else {
        sqlx::query("DELETE FROM service_configs WHERE workspace_id IS NULL AND service_type = ?")
            .bind(svc_s)
            .execute(&mut **tx)
            .await
            .map_err(sqlx_err)?;
    }
    let key = format!(
        "{}:{}",
        workspace_id.map_or_else(|| "global".to_owned(), |w| w.to_string()),
        svc_s
    );
    append_changelog_tx(tx, "service_config", &key, ChangeOp::Removed, actor, None).await
}

async fn upsert_global_settings_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    settings: &GlobalSettings,
) -> GsResult<u64> {
    let val_s = serde_json::to_string(settings).map_err(json_err)?;
    sqlx::query(
        "INSERT INTO settings (key, value_json, version, updated_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(key) DO UPDATE SET
            value_json = excluded.value_json,
            version = excluded.version,
            updated_at = excluded.updated_at",
    )
    .bind("global")
    .bind(val_s)
    .bind(i64::try_from(settings.version).unwrap_or(1))
    .bind(settings.updated_at.to_rfc3339())
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;
    append_changelog_tx(
        tx,
        "global_settings",
        "global",
        ChangeOp::Modified,
        actor,
        None,
    )
    .await
}

async fn upsert_acl_rule_tx(
    tx: &mut Transaction<'_, Sqlite>,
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
    let attrs_s = rule
        .allowed_attributes
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(json_err)?;
    let area_crs_s = rule.allowed_area_crs.as_ref().map(ToString::to_string);
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        "INSERT INTO acl_rules (
            id, priority, effect, role_match, user_match, ip_range, workspace_match,
            layer_match, service_match, operation_match, access_mode, catalog_mode,
            cql2_filter, allowed_attributes_json, allowed_area_wkb, allowed_area_crs,
            created_at, updated_at
         )
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            priority = excluded.priority,
            effect = excluded.effect,
            role_match = excluded.role_match,
            user_match = excluded.user_match,
            ip_range = excluded.ip_range,
            workspace_match = excluded.workspace_match,
            layer_match = excluded.layer_match,
            service_match = excluded.service_match,
            operation_match = excluded.operation_match,
            access_mode = excluded.access_mode,
            catalog_mode = excluded.catalog_mode,
            cql2_filter = excluded.cql2_filter,
            allowed_attributes_json = excluded.allowed_attributes_json,
            allowed_area_wkb = excluded.allowed_area_wkb,
            allowed_area_crs = excluded.allowed_area_crs,
            updated_at = excluded.updated_at",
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
    .bind(&attrs_s)
    .bind(None::<Vec<u8>>)
    .bind(&area_crs_s)
    .bind(&now)
    .bind(&now)
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    append_changelog_tx(tx, "acl_rule", &id_s, ChangeOp::Added, actor, None).await
}

async fn upsert_security_role_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    role: &PersistedSecurityRole,
) -> GsResult<u64> {
    let parent_role_id: Option<String> = if let Some(ref pname) = role.parent_role_name {
        sqlx::query("SELECT id FROM security_roles WHERE name = ?")
            .bind(pname)
            .fetch_optional(&mut **tx)
            .await
            .map_err(sqlx_err)?
            .and_then(|r| r.try_get::<String, _>("id").ok())
    } else {
        None
    };

    let id_s = role.id.to_string();
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO security_roles (id, name, parent_role_id, description, created_at)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(name) DO UPDATE SET
            parent_role_id = COALESCE(excluded.parent_role_id, security_roles.parent_role_id),
            description = COALESCE(excluded.description, security_roles.description)",
    )
    .bind(&id_s)
    .bind(&role.name)
    .bind(&parent_role_id)
    .bind(&role.description)
    .bind(&now)
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    append_changelog_tx(
        tx,
        "security_role",
        &role.name,
        ChangeOp::Added,
        actor,
        None,
    )
    .await
}

async fn upsert_security_user_tx(
    tx: &mut Transaction<'_, Sqlite>,
    actor: &str,
    user: &PersistedSecurityUser,
) -> GsResult<u64> {
    let existing = sqlx::query(
        "SELECT id, password_hash, legacy_hash_format FROM security_users WHERE username = ?",
    )
    .bind(&user.username)
    .fetch_optional(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    let (effective_id, effective_hash, effective_legacy) = if let Some(row) = existing {
        let ex_id: String = row.try_get("id").map_err(sqlx_err)?;
        let ex_hash: String = row.try_get("password_hash").map_err(sqlx_err)?;
        let ex_legacy: Option<String> = row.try_get("legacy_hash_format").map_err(sqlx_err)?;
        // Never overwrite an already-bootstrapped Argon2id credential with a legacy digest/crypt hash.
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
    let attrs_s = serde_json::to_string(&attrs_val).map_err(json_err)?;
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        "INSERT INTO security_users (
            id, username, password_hash, legacy_hash_format, enabled,
            attributes_json, created_at, updated_at
         )
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(username) DO UPDATE SET
            password_hash = excluded.password_hash,
            legacy_hash_format = excluded.legacy_hash_format,
            enabled = excluded.enabled,
            attributes_json = excluded.attributes_json,
            updated_at = excluded.updated_at",
    )
    .bind(&effective_id)
    .bind(&user.username)
    .bind(&effective_hash)
    .bind(&effective_legacy)
    .bind(i64::from(user.enabled))
    .bind(&attrs_s)
    .bind(&now)
    .bind(&now)
    .execute(&mut **tx)
    .await
    .map_err(sqlx_err)?;

    for role_name in &user.roles {
        if let Some(role_row) = sqlx::query("SELECT id FROM security_roles WHERE name = ?")
            .bind(role_name)
            .fetch_optional(&mut **tx)
            .await
            .map_err(sqlx_err)?
        {
            if let Ok(role_id) = role_row.try_get::<String, _>("id") {
                sqlx::query(
                    "INSERT INTO role_members (role_id, member_kind, member_id)
                     VALUES (?, 'USER', ?)
                     ON CONFLICT DO NOTHING",
                )
                .bind(&role_id)
                .bind(&effective_id)
                .execute(&mut **tx)
                .await
                .map_err(sqlx_err)?;
            }
        }
    }

    append_changelog_tx(
        tx,
        "security_user",
        &user.username,
        ChangeOp::Added,
        actor,
        None,
    )
    .await
}

fn sqlx_err(e: sqlx::Error) -> GsError {
    GsError::Store {
        message: format!("SQLite error: {e}"),
    }
}

fn uuid_err(e: uuid::Error) -> GsError {
    GsError::Store {
        message: format!("invalid UUID in SQLite row: {e}"),
    }
}

fn json_err(e: serde_json::Error) -> GsError {
    GsError::Store {
        message: format!("invalid JSON in SQLite row: {e}"),
    }
}

fn parse_ts(raw: &str) -> GsResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| GsError::Store {
            message: format!("invalid RFC3339 timestamp '{raw}': {e}"),
        })
}
