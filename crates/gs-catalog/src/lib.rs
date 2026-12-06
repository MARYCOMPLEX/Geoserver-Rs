//! GeoServer-RS Catalog Domain Model, Lock-Free RCU Engine, Persistence & ResourcePool (`gs-catalog`).
//!
//! Clean-room implementation (`Apache-2.0 OR MIT`, Decision D-11) covering:
//! - Complete geospatial domain model (`WorkspaceInfo`, `NamespaceInfo`, `StoreInfo`,
//!   `ResourceInfo`, `LayerInfo`, `LayerGroupInfo`, `StyleInfo`, `StyleVersionInfo`,
//!   `ServiceConfig`, `GlobalSettings`, `InternationalString`, `SqlViewDef`) (`CAT-01`..`CAT-30`)
//! - Persistent `imbl::HashMap` [`CatalogSnapshot`] inside `ArcSwap` (`O(log n)` structural sharing),
//!   [`ReverseRefIndex`], cascade delete/rename reports, optimistic concurrency ETags, and atomic
//!   multi-entity [`CatalogBatch`] transactions (`B6`, `CAT-20`..`CAT-29`)
//! - Dual-dialect [`CatalogRepository`] for SQLite WAL (all 25 schema tables, AES-256-GCM credential
//!   encryption, network-FS hazard detection, integrity checks, online backups) and PostgreSQL
//!   (revision-only `pg_notify('gs_catalog_events', rev)`, read replicas, advisory locks,
//!   `FOR UPDATE SKIP LOCKED` task claiming) (`PER-01`..`PER-17`, `CLU-01`..`CLU-12`)
//! - Declarative YAML/JSON snapshot export/import with `${ENV}` secret placeholders (`PER-13`, `PER-14`)
//! - `object_store`-backed [`ResourceStore`] with path-traversal protection (`PER-15`, `PER-16`)
//! - [`ResourcePool`] with normalized connection-string pool sharing, global connection caps,
//!   Singleflight cold-load coalescing, event-driven invalidation, and circuit breakers (`POOL-01`..`POOL-13`, `R8`).

pub mod batch;
pub mod cluster;
pub mod declarative;
pub mod migrations;
pub mod model;
pub mod pool;
pub mod repo;
pub mod resources;
pub mod snapshot;
pub mod validation;

// Preserved & extended core public exports at crate root
pub use batch::{BatchCommitResult, CatalogBatch, CatalogEngine, CatalogMutation};
pub use cluster::{
    parse_revision_notification, CatchUpSummary, ClusterReconciler, ClusterSyncConfig,
    PgClusterSync, LOCK_SCHEDULED_CLEANUP, LOCK_SCHEMA_MIGRATION, LOCK_TILE_SEED_COORDINATOR,
};
pub use declarative::{
    expand_env_placeholders, export_snapshot, import_snapshot, import_snapshot_with_env,
    parse_declarative_snapshot, ConflictMode, DeclarativeSnapshot, ExportOptions, ExportResult,
    ImportAction, ImportDiffEntry, ImportOptions, ImportReport, SnapshotFormat,
    DECLARATIVE_SCHEMA_VERSION,
};
pub use migrations::{
    run_postgres_migrations, run_sqlite_migrations, SchemaMigration, CATALOG_SCHEMA_TABLES,
    CURRENT_SCHEMA_VERSION, MIGRATIONS,
};
pub use model::{
    apply_attribute_overrides, change_op_as_str, compute_etag, parse_change_op, parse_store_kind,
    parse_style_format, store_kind_as_str, style_format_as_str, AttributeOverride, AuthorityUrl,
    CatalogEntityKind, ChangelogEntry, ClusterNodeInfo, ContactInfo, DataLink, DimensionConfig,
    DimensionDefaultStrategy, DimensionPresentation, ExpectedVersion, GlobalSettings,
    InternationalString, LayerAttribution, LayerGroupInfo, LayerGroupMode, LayerGroupTarget,
    LayerIdentifier, LayerInfo, MetadataLink, NamespaceInfo, PersistedSecurityRole,
    PersistedSecurityUser, ProjectionPolicy, PublishedRef, ResourceInfo, ResourceKind,
    ServiceConfig, ServiceType, SqlParamStyle, SqlViewDef, SqlViewParam, StoreInfo, StyleInfo,
    StyleVersionInfo, WorkspaceInfo,
};
pub use pool::{
    normalize_connection_key, CachedCapabilities, CircuitBreakerConfig, CircuitState, ResourcePool,
    ResourcePoolConfig, ResourcePoolStats, SharedPoolKey, StoreHealthStatus,
};
pub use repo::postgres::{
    advisory_lock_key_for, postgres_backup_restore_guidance, ClaimedTask, PgBackupGuidance,
    PostgresCatalogRepo, PostgresRepoConfig, PG_CATALOG_NOTIFY_CHANNEL,
};
pub use repo::sqlite::{
    check_network_fs_path, is_network_fstype_name, IntegrityCheckReport, NetworkFsCheckResult,
    NetworkFsPolicy, SqliteCatalogRepo, SqliteLocation, SqliteRepoConfig,
};
pub use repo::{
    migrate_catalog_repository, migrate_sqlite_to_postgres, CatalogRepository, DbMigrationReport,
};
pub use resources::ResourceStore;
pub use snapshot::{
    CascadeDeleteReport, CatalogPage, CatalogQuery, CatalogSearchHit, CatalogSnapshot,
    CatalogSortField, ClonedWorkspaceBundle, RenameCascadeReport, ReverseRefIndex,
};
pub use validation::{
    decrypt_connection_params, detect_layer_group_cycle, encrypt_connection_params,
    expand_layer_group, is_secret_param_key, validate_layer, validate_layer_group,
    validate_resource, validate_service_config, validate_store, validate_style, validate_workspace,
    ResolvedGroupLayer, MAX_LAYER_GROUP_DEPTH,
};
