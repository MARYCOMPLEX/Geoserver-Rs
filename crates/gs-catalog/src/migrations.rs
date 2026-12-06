//! Dual-dialect (SQLite WAL & PostgreSQL) schema migrations covering all 25 catalog,
//! security, tile-cache, background-task, audit, sync, and cluster tables (`PER-04`, `PER-05`, `CLU-11`).

use chrono::Utc;
use gs_kernel::{GsError, GsResult};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, SqlitePool};

/// Current catalog database schema version expected by this binary (`CLU-11`).
///
/// Nodes running an older binary against a database whose applied version is greater
/// than `CURRENT_SCHEMA_VERSION` refuse to start to protect rolling upgrades.
pub const CURRENT_SCHEMA_VERSION: i64 = 1;

/// Canonical list of all 25 application domain tables created by migration v1 (`PER-05`).
pub const CATALOG_SCHEMA_TABLES: &[&str] = &[
    "workspaces",
    "stores",
    "resources",
    "layers",
    "layer_styles",
    "layer_groups",
    "layer_group_items",
    "styles",
    "style_versions",
    "service_configs",
    "settings",
    "security_users",
    "security_roles",
    "role_members",
    "security_groups",
    "group_members",
    "api_keys",
    "acl_rules",
    "catalog_changelog",
    "tasks",
    "tile_layers",
    "gridsets",
    "audit_log",
    "sync_staging",
    "cluster_nodes",
];

/// Migration descriptor pairing SQLite and PostgreSQL DDL statements.
#[derive(Debug, Clone, Copy)]
pub struct SchemaMigration {
    pub version: i64,
    pub name: &'static str,
    pub sqlite_statements: &'static [&'static str],
    pub postgres_statements: &'static [&'static str],
}

/// Ordered list of all schema migrations.
pub const MIGRATIONS: &[SchemaMigration] = &[SchemaMigration {
    version: 1,
    name: "initial_25_table_catalog_schema",
    sqlite_statements: SQLITE_V1_STATEMENTS,
    postgres_statements: POSTGRES_V1_STATEMENTS,
}];

fn migration_checksum(name: &str, statements: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(name.as_bytes());
    for stmt in statements {
        hasher.update(b"\n--STMT--\n");
        hasher.update(stmt.as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// Run all pending SQLite schema migrations and verify schema compatibility (`PER-04`, `CLU-11`).
pub async fn run_sqlite_migrations(pool: &SqlitePool) -> GsResult<i64> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            checksum TEXT NOT NULL,
            applied_at TEXT NOT NULL
        )",
    )
    .execute(pool)
    .await
    .map_err(|e| GsError::Store {
        message: format!("failed to create SQLite schema_migrations table: {e}"),
    })?;

    let db_max: Option<i64> = sqlx::query("SELECT MAX(version) AS v FROM schema_migrations")
        .fetch_one(pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed to query SQLite schema version: {e}"),
        })?
        .try_get("v")
        .unwrap_or(None);

    if let Some(applied_max) = db_max {
        if applied_max > CURRENT_SCHEMA_VERSION {
            return Err(GsError::Config {
                message: format!(
                    "database schema version {applied_max} is newer than supported version {CURRENT_SCHEMA_VERSION}; upgrade GeoServer-RS binary"
                ),
            });
        }
    }

    for mig in MIGRATIONS {
        let existing: Option<String> =
            sqlx::query("SELECT checksum FROM schema_migrations WHERE version = ?")
                .bind(mig.version)
                .fetch_optional(pool)
                .await
                .map_err(|e| GsError::Store {
                    message: format!("failed checking SQLite migration {}: {e}", mig.version),
                })?
                .and_then(|r| r.try_get("checksum").ok());

        let expected = migration_checksum(mig.name, mig.sqlite_statements);
        if let Some(found) = existing {
            if found != expected {
                return Err(GsError::Config {
                    message: format!(
                        "SQLite schema migration v{} ({}) checksum mismatch",
                        mig.version, mig.name
                    ),
                });
            }
            continue;
        }

        let mut tx = pool.begin().await.map_err(|e| GsError::Store {
            message: format!("failed to begin SQLite migration tx: {e}"),
        })?;
        for stmt in mig.sqlite_statements {
            sqlx::query(stmt)
                .execute(&mut *tx)
                .await
                .map_err(|e| GsError::Store {
                    message: format!(
                        "SQLite migration v{} failed on statement '{}': {e}",
                        mig.version,
                        stmt.lines().next().unwrap_or(stmt).trim()
                    ),
                })?;
        }
        sqlx::query(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?, ?, ?, ?)",
        )
        .bind(mig.version)
        .bind(mig.name)
        .bind(&expected)
        .bind(Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed recording SQLite migration v{}: {e}", mig.version),
        })?;

        tx.commit().await.map_err(|e| GsError::Store {
            message: format!("failed committing SQLite migration v{}: {e}", mig.version),
        })?;
    }

    Ok(CURRENT_SCHEMA_VERSION)
}

/// Run all pending PostgreSQL schema migrations under a PostgreSQL advisory lock (`PER-04`, `CLU-08`, `CLU-11`).
pub async fn run_postgres_migrations(pool: &PgPool) -> GsResult<i64> {
    const MIGRATION_ADVISORY_LOCK_KEY: i64 = 0x4753_5253_4D49_4701_i64; // "GSRSMIG\x01"

    let mut conn = pool.acquire().await.map_err(|e| GsError::Store {
        message: format!("failed to acquire PostgreSQL connection for migrations: {e}"),
    })?;

    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_ADVISORY_LOCK_KEY)
        .execute(&mut *conn)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed acquiring PostgreSQL migration advisory lock: {e}"),
        })?;

    let result = apply_postgres_migrations_locked(pool).await;

    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(MIGRATION_ADVISORY_LOCK_KEY)
        .execute(&mut *conn)
        .await;

    result
}

async fn apply_postgres_migrations_locked(pool: &PgPool) -> GsResult<i64> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version BIGINT PRIMARY KEY,
            name TEXT NOT NULL,
            checksum TEXT NOT NULL,
            applied_at TIMESTAMPTZ NOT NULL
        )",
    )
    .execute(pool)
    .await
    .map_err(|e| GsError::Store {
        message: format!("failed creating PostgreSQL schema_migrations table: {e}"),
    })?;

    let db_max: Option<i64> = sqlx::query("SELECT MAX(version) AS v FROM schema_migrations")
        .fetch_one(pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed querying PostgreSQL schema version: {e}"),
        })?
        .try_get("v")
        .unwrap_or(None);

    if let Some(applied_max) = db_max {
        if applied_max > CURRENT_SCHEMA_VERSION {
            return Err(GsError::Config {
                message: format!(
                    "PostgreSQL schema version {applied_max} is newer than supported version {CURRENT_SCHEMA_VERSION}; upgrade GeoServer-RS binary"
                ),
            });
        }
    }

    for mig in MIGRATIONS {
        let existing: Option<String> =
            sqlx::query("SELECT checksum FROM schema_migrations WHERE version = $1")
                .bind(mig.version)
                .fetch_optional(pool)
                .await
                .map_err(|e| GsError::Store {
                    message: format!("failed checking PostgreSQL migration {}: {e}", mig.version),
                })?
                .and_then(|r| r.try_get("checksum").ok());

        let expected = migration_checksum(mig.name, mig.postgres_statements);
        if let Some(found) = existing {
            if found != expected {
                return Err(GsError::Config {
                    message: format!(
                        "PostgreSQL schema migration v{} ({}) checksum mismatch",
                        mig.version, mig.name
                    ),
                });
            }
            continue;
        }

        let mut tx = pool.begin().await.map_err(|e| GsError::Store {
            message: format!("failed starting PostgreSQL migration tx: {e}"),
        })?;
        for stmt in mig.postgres_statements {
            sqlx::query(stmt)
                .execute(&mut *tx)
                .await
                .map_err(|e| GsError::Store {
                    message: format!(
                        "PostgreSQL migration v{} failed on statement '{}': {e}",
                        mig.version,
                        stmt.lines().next().unwrap_or(stmt).trim()
                    ),
                })?;
        }
        sqlx::query(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES ($1, $2, $3, $4)",
        )
        .bind(mig.version)
        .bind(mig.name)
        .bind(&expected)
        .bind(Utc::now())
        .execute(&mut *tx)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed recording PostgreSQL migration v{}: {e}", mig.version),
        })?;

        tx.commit().await.map_err(|e| GsError::Store {
            message: format!(
                "failed committing PostgreSQL migration v{}: {e}",
                mig.version
            ),
        })?;
    }

    Ok(CURRENT_SCHEMA_VERSION)
}

const SQLITE_V1_STATEMENTS: &[&str] = &[
    // 1. workspaces
    "CREATE TABLE IF NOT EXISTS workspaces (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        namespace_uri TEXT NOT NULL,
        is_default INTEGER NOT NULL DEFAULT 0,
        isolated INTEGER NOT NULL DEFAULT 0,
        settings_json TEXT NOT NULL DEFAULT '{}',
        version INTEGER NOT NULL DEFAULT 1,
        updated_at TEXT NOT NULL
    )",
    // 2. stores
    "CREATE TABLE IF NOT EXISTS stores (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        store_type TEXT NOT NULL,
        kind TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        conn_encrypted TEXT NOT NULL,
        description TEXT,
        version INTEGER NOT NULL DEFAULT 1,
        updated_at TEXT NOT NULL,
        UNIQUE(workspace_id, name)
    )",
    "CREATE INDEX IF NOT EXISTS idx_stores_workspace ON stores(workspace_id)",
    // 3. resources
    "CREATE TABLE IF NOT EXISTS resources (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        store_id TEXT NOT NULL REFERENCES stores(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        native_name TEXT NOT NULL,
        kind TEXT NOT NULL,
        native_srs TEXT,
        declared_srs TEXT NOT NULL,
        projection_policy TEXT NOT NULL DEFAULT 'FORCE_DECLARED',
        native_bbox_json TEXT,
        latlon_bbox_json TEXT,
        schema_override_json TEXT,
        dimensions_json TEXT NOT NULL DEFAULT '[]',
        sql_view_json TEXT,
        metadata_json TEXT NOT NULL DEFAULT '{}',
        version INTEGER NOT NULL DEFAULT 1,
        updated_at TEXT NOT NULL,
        UNIQUE(store_id, name)
    )",
    "CREATE INDEX IF NOT EXISTS idx_resources_workspace ON resources(workspace_id)",
    "CREATE INDEX IF NOT EXISTS idx_resources_store ON resources(store_id)",
    // 4. styles (created before layers due to FK reference)
    "CREATE TABLE IF NOT EXISTS styles (
        id TEXT PRIMARY KEY,
        workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        source_format TEXT NOT NULL,
        raw_content TEXT NOT NULL,
        compiled_ir_json TEXT,
        legend_config_json TEXT,
        description TEXT,
        version INTEGER NOT NULL DEFAULT 1,
        updated_at TEXT NOT NULL
    )",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_styles_ws_name ON styles(workspace_id, name) WHERE workspace_id IS NOT NULL",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_styles_global_name ON styles(name) WHERE workspace_id IS NULL",
    // 5. style_versions
    "CREATE TABLE IF NOT EXISTS style_versions (
        id TEXT PRIMARY KEY,
        style_id TEXT NOT NULL REFERENCES styles(id) ON DELETE CASCADE,
        version INTEGER NOT NULL,
        source_format TEXT NOT NULL,
        raw_content TEXT NOT NULL,
        compiled_ir_json TEXT,
        comment TEXT,
        author TEXT NOT NULL,
        created_at TEXT NOT NULL,
        UNIQUE(style_id, version)
    )",
    "CREATE INDEX IF NOT EXISTS idx_style_versions_style ON style_versions(style_id, version DESC)",
    // 6. layers
    "CREATE TABLE IF NOT EXISTS layers (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        resource_id TEXT NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        title TEXT,
        abstract_text TEXT,
        localized_titles_json TEXT NOT NULL DEFAULT '{}',
        localized_abstracts_json TEXT NOT NULL DEFAULT '{}',
        keywords_json TEXT NOT NULL DEFAULT '[]',
        default_style_id TEXT REFERENCES styles(id) ON DELETE SET NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        advertised INTEGER NOT NULL DEFAULT 1,
        queryable INTEGER NOT NULL DEFAULT 1,
        opaque INTEGER NOT NULL DEFAULT 0,
        tile_cache_config_json TEXT,
        attribution_json TEXT,
        metadata_json TEXT NOT NULL DEFAULT '{}',
        version INTEGER NOT NULL DEFAULT 1,
        updated_at TEXT NOT NULL,
        UNIQUE(workspace_id, name)
    )",
    "CREATE INDEX IF NOT EXISTS idx_layers_workspace ON layers(workspace_id)",
    "CREATE INDEX IF NOT EXISTS idx_layers_resource ON layers(resource_id)",
    // 7. layer_styles
    "CREATE TABLE IF NOT EXISTS layer_styles (
        layer_id TEXT NOT NULL REFERENCES layers(id) ON DELETE CASCADE,
        style_id TEXT NOT NULL REFERENCES styles(id) ON DELETE CASCADE,
        sort_order INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (layer_id, style_id)
    )",
    // 8. layer_groups
    "CREATE TABLE IF NOT EXISTS layer_groups (
        id TEXT PRIMARY KEY,
        workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        title TEXT,
        abstract_text TEXT,
        mode TEXT NOT NULL DEFAULT 'SINGLE',
        bounds_json TEXT,
        bounds_crs TEXT,
        enabled INTEGER NOT NULL DEFAULT 1,
        advertised INTEGER NOT NULL DEFAULT 1,
        metadata_json TEXT NOT NULL DEFAULT '{}',
        version INTEGER NOT NULL DEFAULT 1,
        updated_at TEXT NOT NULL
    )",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_layer_groups_ws_name ON layer_groups(workspace_id, name) WHERE workspace_id IS NOT NULL",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_layer_groups_global_name ON layer_groups(name) WHERE workspace_id IS NULL",
    // 9. layer_group_items
    "CREATE TABLE IF NOT EXISTS layer_group_items (
        group_id TEXT NOT NULL REFERENCES layer_groups(id) ON DELETE CASCADE,
        sort_order INTEGER NOT NULL,
        target_kind TEXT NOT NULL,
        target_id TEXT NOT NULL,
        override_style_id TEXT REFERENCES styles(id) ON DELETE SET NULL,
        PRIMARY KEY (group_id, sort_order)
    )",
    // 10. service_configs
    "CREATE TABLE IF NOT EXISTS service_configs (
        id TEXT PRIMARY KEY,
        workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
        service_type TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        config_json TEXT NOT NULL DEFAULT '{}',
        version INTEGER NOT NULL DEFAULT 1,
        updated_at TEXT NOT NULL
    )",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_service_configs_ws_type ON service_configs(workspace_id, service_type) WHERE workspace_id IS NOT NULL",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_service_configs_global_type ON service_configs(service_type) WHERE workspace_id IS NULL",
    // 11. settings
    "CREATE TABLE IF NOT EXISTS settings (
        key TEXT PRIMARY KEY,
        value_json TEXT NOT NULL,
        version INTEGER NOT NULL DEFAULT 1,
        updated_at TEXT NOT NULL
    )",
    // 12. security_users
    "CREATE TABLE IF NOT EXISTS security_users (
        id TEXT PRIMARY KEY,
        username TEXT NOT NULL UNIQUE,
        password_hash TEXT NOT NULL,
        legacy_hash_format TEXT,
        enabled INTEGER NOT NULL DEFAULT 1,
        locked_until TEXT,
        failed_attempts INTEGER NOT NULL DEFAULT 0,
        attributes_json TEXT NOT NULL DEFAULT '{}',
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    )",
    // 13. security_roles
    "CREATE TABLE IF NOT EXISTS security_roles (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        parent_role_id TEXT REFERENCES security_roles(id) ON DELETE SET NULL,
        description TEXT,
        created_at TEXT NOT NULL
    )",
    // 14. role_members
    "CREATE TABLE IF NOT EXISTS role_members (
        role_id TEXT NOT NULL REFERENCES security_roles(id) ON DELETE CASCADE,
        member_kind TEXT NOT NULL,
        member_id TEXT NOT NULL,
        PRIMARY KEY (role_id, member_kind, member_id)
    )",
    // 15. security_groups
    "CREATE TABLE IF NOT EXISTS security_groups (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        enabled INTEGER NOT NULL DEFAULT 1,
        description TEXT,
        created_at TEXT NOT NULL
    )",
    // 16. group_members
    "CREATE TABLE IF NOT EXISTS group_members (
        group_id TEXT NOT NULL REFERENCES security_groups(id) ON DELETE CASCADE,
        user_id TEXT NOT NULL REFERENCES security_users(id) ON DELETE CASCADE,
        PRIMARY KEY (group_id, user_id)
    )",
    // 17. api_keys
    "CREATE TABLE IF NOT EXISTS api_keys (
        id TEXT PRIMARY KEY,
        user_id TEXT REFERENCES security_users(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        key_prefix TEXT NOT NULL,
        key_hash TEXT NOT NULL UNIQUE,
        scopes_json TEXT NOT NULL DEFAULT '[]',
        allow_query_param INTEGER NOT NULL DEFAULT 0,
        enabled INTEGER NOT NULL DEFAULT 1,
        expires_at TEXT,
        last_used_at TEXT,
        created_at TEXT NOT NULL
    )",
    // 18. acl_rules
    "CREATE TABLE IF NOT EXISTS acl_rules (
        id TEXT PRIMARY KEY,
        priority INTEGER NOT NULL DEFAULT 100,
        effect TEXT NOT NULL,
        role_match TEXT,
        user_match TEXT,
        ip_range TEXT,
        workspace_match TEXT,
        layer_match TEXT,
        service_match TEXT,
        operation_match TEXT,
        access_mode TEXT NOT NULL,
        catalog_mode TEXT NOT NULL DEFAULT 'HIDE',
        cql2_filter TEXT,
        allowed_attributes_json TEXT,
        allowed_area_wkb BLOB,
        allowed_area_crs TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_acl_rules_priority ON acl_rules(priority)",
    // 19. catalog_changelog
    "CREATE TABLE IF NOT EXISTS catalog_changelog (
        revision INTEGER PRIMARY KEY AUTOINCREMENT,
        entity_type TEXT NOT NULL,
        entity_id TEXT NOT NULL,
        op TEXT NOT NULL,
        actor TEXT NOT NULL,
        payload_json TEXT,
        changed_at TEXT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_changelog_entity ON catalog_changelog(entity_type, entity_id)",
    // 20. tasks
    "CREATE TABLE IF NOT EXISTS tasks (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        status TEXT NOT NULL,
        title TEXT NOT NULL,
        progress_pct REAL NOT NULL DEFAULT 0.0,
        payload_json TEXT NOT NULL DEFAULT '{}',
        result_json TEXT,
        error_message TEXT,
        claimed_by TEXT,
        created_by TEXT NOT NULL,
        created_at TEXT NOT NULL,
        started_at TEXT,
        finished_at TEXT,
        updated_at TEXT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_tasks_status_created ON tasks(status, created_at)",
    // 21. gridsets
    "CREATE TABLE IF NOT EXISTS gridsets (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        crs TEXT NOT NULL,
        extent_json TEXT NOT NULL,
        tile_width INTEGER NOT NULL DEFAULT 256,
        tile_height INTEGER NOT NULL DEFAULT 256,
        matrices_json TEXT NOT NULL,
        builtin INTEGER NOT NULL DEFAULT 0,
        updated_at TEXT NOT NULL
    )",
    // 22. tile_layers
    "CREATE TABLE IF NOT EXISTS tile_layers (
        layer_id TEXT PRIMARY KEY REFERENCES layers(id) ON DELETE CASCADE,
        enabled INTEGER NOT NULL DEFAULT 1,
        gridsets_json TEXT NOT NULL DEFAULT '[]',
        formats_json TEXT NOT NULL DEFAULT '[]',
        meta_tile_width INTEGER NOT NULL DEFAULT 3,
        meta_tile_height INTEGER NOT NULL DEFAULT 3,
        gutter_px INTEGER NOT NULL DEFAULT 0,
        ttl_seconds INTEGER,
        parameter_filters_json TEXT NOT NULL DEFAULT '{}',
        disk_quota_bytes INTEGER,
        updated_at TEXT NOT NULL
    )",
    // 23. audit_log
    "CREATE TABLE IF NOT EXISTS audit_log (
        id TEXT PRIMARY KEY,
        timestamp TEXT NOT NULL,
        actor TEXT NOT NULL,
        client_ip TEXT,
        action TEXT NOT NULL,
        entity_type TEXT NOT NULL,
        entity_id TEXT,
        before_json TEXT,
        after_json TEXT,
        request_id TEXT
    )",
    "CREATE INDEX IF NOT EXISTS idx_audit_log_ts ON audit_log(timestamp DESC)",
    // 24. sync_staging
    "CREATE TABLE IF NOT EXISTS sync_staging (
        id TEXT PRIMARY KEY,
        upload_key TEXT NOT NULL UNIQUE,
        filename TEXT NOT NULL,
        sha256 TEXT NOT NULL,
        total_bytes INTEGER NOT NULL,
        received_bytes INTEGER NOT NULL DEFAULT 0,
        status TEXT NOT NULL,
        storage_path TEXT NOT NULL,
        created_by TEXT NOT NULL,
        expires_at TEXT NOT NULL,
        created_at TEXT NOT NULL
    )",
    // 25. cluster_nodes
    "CREATE TABLE IF NOT EXISTS cluster_nodes (
        node_id TEXT PRIMARY KEY,
        hostname TEXT NOT NULL,
        address TEXT NOT NULL,
        app_version TEXT NOT NULL,
        schema_version INTEGER NOT NULL,
        last_revision INTEGER NOT NULL DEFAULT 0,
        status TEXT NOT NULL DEFAULT 'ONLINE',
        started_at TEXT NOT NULL,
        last_heartbeat TEXT NOT NULL
    )",
];

const POSTGRES_V1_STATEMENTS: &[&str] = &[
    // 1. workspaces
    "CREATE TABLE IF NOT EXISTS workspaces (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        namespace_uri TEXT NOT NULL,
        is_default BOOLEAN NOT NULL DEFAULT FALSE,
        isolated BOOLEAN NOT NULL DEFAULT FALSE,
        settings_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        version BIGINT NOT NULL DEFAULT 1,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    // 2. stores
    "CREATE TABLE IF NOT EXISTS stores (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        store_type TEXT NOT NULL,
        kind TEXT NOT NULL,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        conn_encrypted TEXT NOT NULL,
        description TEXT,
        version BIGINT NOT NULL DEFAULT 1,
        updated_at TIMESTAMPTZ NOT NULL,
        UNIQUE(workspace_id, name)
    )",
    "CREATE INDEX IF NOT EXISTS idx_stores_workspace ON stores(workspace_id)",
    // 3. resources
    "CREATE TABLE IF NOT EXISTS resources (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        store_id TEXT NOT NULL REFERENCES stores(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        native_name TEXT NOT NULL,
        kind TEXT NOT NULL,
        native_srs TEXT,
        declared_srs TEXT NOT NULL,
        projection_policy TEXT NOT NULL DEFAULT 'FORCE_DECLARED',
        native_bbox_json JSONB,
        latlon_bbox_json JSONB,
        schema_override_json JSONB,
        dimensions_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        sql_view_json JSONB,
        metadata_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        version BIGINT NOT NULL DEFAULT 1,
        updated_at TIMESTAMPTZ NOT NULL,
        UNIQUE(store_id, name)
    )",
    "CREATE INDEX IF NOT EXISTS idx_resources_workspace ON resources(workspace_id)",
    "CREATE INDEX IF NOT EXISTS idx_resources_store ON resources(store_id)",
    // 4. styles
    "CREATE TABLE IF NOT EXISTS styles (
        id TEXT PRIMARY KEY,
        workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        source_format TEXT NOT NULL,
        raw_content TEXT NOT NULL,
        compiled_ir_json JSONB,
        legend_config_json JSONB,
        description TEXT,
        version BIGINT NOT NULL DEFAULT 1,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_styles_ws_name ON styles(workspace_id, name) WHERE workspace_id IS NOT NULL",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_styles_global_name ON styles(name) WHERE workspace_id IS NULL",
    // 5. style_versions
    "CREATE TABLE IF NOT EXISTS style_versions (
        id TEXT PRIMARY KEY,
        style_id TEXT NOT NULL REFERENCES styles(id) ON DELETE CASCADE,
        version BIGINT NOT NULL,
        source_format TEXT NOT NULL,
        raw_content TEXT NOT NULL,
        compiled_ir_json JSONB,
        comment TEXT,
        author TEXT NOT NULL,
        created_at TIMESTAMPTZ NOT NULL,
        UNIQUE(style_id, version)
    )",
    "CREATE INDEX IF NOT EXISTS idx_style_versions_style ON style_versions(style_id, version DESC)",
    // 6. layers
    "CREATE TABLE IF NOT EXISTS layers (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        resource_id TEXT NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        title TEXT,
        abstract_text TEXT,
        localized_titles_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        localized_abstracts_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        keywords_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        default_style_id TEXT REFERENCES styles(id) ON DELETE SET NULL,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        advertised BOOLEAN NOT NULL DEFAULT TRUE,
        queryable BOOLEAN NOT NULL DEFAULT TRUE,
        opaque BOOLEAN NOT NULL DEFAULT FALSE,
        tile_cache_config_json JSONB,
        attribution_json JSONB,
        metadata_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        version BIGINT NOT NULL DEFAULT 1,
        updated_at TIMESTAMPTZ NOT NULL,
        UNIQUE(workspace_id, name)
    )",
    "CREATE INDEX IF NOT EXISTS idx_layers_workspace ON layers(workspace_id)",
    "CREATE INDEX IF NOT EXISTS idx_layers_resource ON layers(resource_id)",
    // 7. layer_styles
    "CREATE TABLE IF NOT EXISTS layer_styles (
        layer_id TEXT NOT NULL REFERENCES layers(id) ON DELETE CASCADE,
        style_id TEXT NOT NULL REFERENCES styles(id) ON DELETE CASCADE,
        sort_order INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (layer_id, style_id)
    )",
    // 8. layer_groups
    "CREATE TABLE IF NOT EXISTS layer_groups (
        id TEXT PRIMARY KEY,
        workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        title TEXT,
        abstract_text TEXT,
        mode TEXT NOT NULL DEFAULT 'SINGLE',
        bounds_json JSONB,
        bounds_crs TEXT,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        advertised BOOLEAN NOT NULL DEFAULT TRUE,
        metadata_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        version BIGINT NOT NULL DEFAULT 1,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_layer_groups_ws_name ON layer_groups(workspace_id, name) WHERE workspace_id IS NOT NULL",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_layer_groups_global_name ON layer_groups(name) WHERE workspace_id IS NULL",
    // 9. layer_group_items
    "CREATE TABLE IF NOT EXISTS layer_group_items (
        group_id TEXT NOT NULL REFERENCES layer_groups(id) ON DELETE CASCADE,
        sort_order INTEGER NOT NULL,
        target_kind TEXT NOT NULL,
        target_id TEXT NOT NULL,
        override_style_id TEXT REFERENCES styles(id) ON DELETE SET NULL,
        PRIMARY KEY (group_id, sort_order)
    )",
    // 10. service_configs
    "CREATE TABLE IF NOT EXISTS service_configs (
        id TEXT PRIMARY KEY,
        workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
        service_type TEXT NOT NULL,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        config_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        version BIGINT NOT NULL DEFAULT 1,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_service_configs_ws_type ON service_configs(workspace_id, service_type) WHERE workspace_id IS NOT NULL",
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_service_configs_global_type ON service_configs(service_type) WHERE workspace_id IS NULL",
    // 11. settings
    "CREATE TABLE IF NOT EXISTS settings (
        key TEXT PRIMARY KEY,
        value_json JSONB NOT NULL,
        version BIGINT NOT NULL DEFAULT 1,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    // 12. security_users
    "CREATE TABLE IF NOT EXISTS security_users (
        id TEXT PRIMARY KEY,
        username TEXT NOT NULL UNIQUE,
        password_hash TEXT NOT NULL,
        legacy_hash_format TEXT,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        locked_until TIMESTAMPTZ,
        failed_attempts INTEGER NOT NULL DEFAULT 0,
        attributes_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        created_at TIMESTAMPTZ NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    // 13. security_roles
    "CREATE TABLE IF NOT EXISTS security_roles (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        parent_role_id TEXT REFERENCES security_roles(id) ON DELETE SET NULL,
        description TEXT,
        created_at TIMESTAMPTZ NOT NULL
    )",
    // 14. role_members
    "CREATE TABLE IF NOT EXISTS role_members (
        role_id TEXT NOT NULL REFERENCES security_roles(id) ON DELETE CASCADE,
        member_kind TEXT NOT NULL,
        member_id TEXT NOT NULL,
        PRIMARY KEY (role_id, member_kind, member_id)
    )",
    // 15. security_groups
    "CREATE TABLE IF NOT EXISTS security_groups (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        description TEXT,
        created_at TIMESTAMPTZ NOT NULL
    )",
    // 16. group_members
    "CREATE TABLE IF NOT EXISTS group_members (
        group_id TEXT NOT NULL REFERENCES security_groups(id) ON DELETE CASCADE,
        user_id TEXT NOT NULL REFERENCES security_users(id) ON DELETE CASCADE,
        PRIMARY KEY (group_id, user_id)
    )",
    // 17. api_keys
    "CREATE TABLE IF NOT EXISTS api_keys (
        id TEXT PRIMARY KEY,
        user_id TEXT REFERENCES security_users(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        key_prefix TEXT NOT NULL,
        key_hash TEXT NOT NULL UNIQUE,
        scopes_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        allow_query_param BOOLEAN NOT NULL DEFAULT FALSE,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        expires_at TIMESTAMPTZ,
        last_used_at TIMESTAMPTZ,
        created_at TIMESTAMPTZ NOT NULL
    )",
    // 18. acl_rules
    "CREATE TABLE IF NOT EXISTS acl_rules (
        id TEXT PRIMARY KEY,
        priority INTEGER NOT NULL DEFAULT 100,
        effect TEXT NOT NULL,
        role_match TEXT,
        user_match TEXT,
        ip_range TEXT,
        workspace_match TEXT,
        layer_match TEXT,
        service_match TEXT,
        operation_match TEXT,
        access_mode TEXT NOT NULL,
        catalog_mode TEXT NOT NULL DEFAULT 'HIDE',
        cql2_filter TEXT,
        allowed_attributes_json JSONB,
        allowed_area_wkb BYTEA,
        allowed_area_crs TEXT,
        created_at TIMESTAMPTZ NOT NULL,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_acl_rules_priority ON acl_rules(priority)",
    // 19. catalog_changelog
    "CREATE TABLE IF NOT EXISTS catalog_changelog (
        revision BIGSERIAL PRIMARY KEY,
        entity_type TEXT NOT NULL,
        entity_id TEXT NOT NULL,
        op TEXT NOT NULL,
        actor TEXT NOT NULL,
        payload_json JSONB,
        changed_at TIMESTAMPTZ NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_changelog_entity ON catalog_changelog(entity_type, entity_id)",
    // 20. tasks
    "CREATE TABLE IF NOT EXISTS tasks (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        status TEXT NOT NULL,
        title TEXT NOT NULL,
        progress_pct DOUBLE PRECISION NOT NULL DEFAULT 0.0,
        payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        result_json JSONB,
        error_message TEXT,
        claimed_by TEXT,
        created_by TEXT NOT NULL,
        created_at TIMESTAMPTZ NOT NULL,
        started_at TIMESTAMPTZ,
        finished_at TIMESTAMPTZ,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_tasks_status_created ON tasks(status, created_at)",
    // 21. gridsets
    "CREATE TABLE IF NOT EXISTS gridsets (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        crs TEXT NOT NULL,
        extent_json JSONB NOT NULL,
        tile_width INTEGER NOT NULL DEFAULT 256,
        tile_height INTEGER NOT NULL DEFAULT 256,
        matrices_json JSONB NOT NULL,
        builtin BOOLEAN NOT NULL DEFAULT FALSE,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    // 22. tile_layers
    "CREATE TABLE IF NOT EXISTS tile_layers (
        layer_id TEXT PRIMARY KEY REFERENCES layers(id) ON DELETE CASCADE,
        enabled BOOLEAN NOT NULL DEFAULT TRUE,
        gridsets_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        formats_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        meta_tile_width INTEGER NOT NULL DEFAULT 3,
        meta_tile_height INTEGER NOT NULL DEFAULT 3,
        gutter_px INTEGER NOT NULL DEFAULT 0,
        ttl_seconds BIGINT,
        parameter_filters_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        disk_quota_bytes BIGINT,
        updated_at TIMESTAMPTZ NOT NULL
    )",
    // 23. audit_log
    "CREATE TABLE IF NOT EXISTS audit_log (
        id TEXT PRIMARY KEY,
        timestamp TIMESTAMPTZ NOT NULL,
        actor TEXT NOT NULL,
        client_ip TEXT,
        action TEXT NOT NULL,
        entity_type TEXT NOT NULL,
        entity_id TEXT,
        before_json JSONB,
        after_json JSONB,
        request_id TEXT
    )",
    "CREATE INDEX IF NOT EXISTS idx_audit_log_ts ON audit_log(timestamp DESC)",
    // 24. sync_staging
    "CREATE TABLE IF NOT EXISTS sync_staging (
        id TEXT PRIMARY KEY,
        upload_key TEXT NOT NULL UNIQUE,
        filename TEXT NOT NULL,
        sha256 TEXT NOT NULL,
        total_bytes BIGINT NOT NULL,
        received_bytes BIGINT NOT NULL DEFAULT 0,
        status TEXT NOT NULL,
        storage_path TEXT NOT NULL,
        created_by TEXT NOT NULL,
        expires_at TIMESTAMPTZ NOT NULL,
        created_at TIMESTAMPTZ NOT NULL
    )",
    // 25. cluster_nodes
    "CREATE TABLE IF NOT EXISTS cluster_nodes (
        node_id TEXT PRIMARY KEY,
        hostname TEXT NOT NULL,
        address TEXT NOT NULL,
        app_version TEXT NOT NULL,
        schema_version BIGINT NOT NULL,
        last_revision BIGINT NOT NULL DEFAULT 0,
        status TEXT NOT NULL DEFAULT 'ONLINE',
        started_at TIMESTAMPTZ NOT NULL,
        last_heartbeat TIMESTAMPTZ NOT NULL
    )",
];
