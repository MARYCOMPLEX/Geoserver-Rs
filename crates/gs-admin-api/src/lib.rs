//! GeoServer-RS Control Plane REST API (`/api/v1/*`, `gs-admin-api`).
//!
//! Clean-room management API (Decision D-02: fresh OpenAPI 3.1 contract, not 1:1
//! compatible with legacy `/geoserver/rest/*`). Covers catalog CRUD, zero-copy local
//! path registration (`IMP-01`), resumable chunked uploads (`IMP-02`), local-to-remote
//! atomic workspace sync (`SYNC-01`..`SYNC-14`, `R15`), spatial ACL management & live
//! rule tester, audit logs, OpenAPI 3.1 + offline docs, and SSE live observability streams.

pub mod dto;
pub mod error;
pub mod handlers;
pub mod openapi;
pub mod pagination;
pub mod security;
pub mod state;

#[cfg(test)]
mod tests;

use axum::middleware;
use axum::routing::{delete, get, patch, post, put};
use axum::Router;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

pub use error::{ApiError, ApiResult};
pub use openapi::{openapi_document, AdminApiDoc};
pub use security::{admin_security_middleware, issue_jwt, verify_jwt, AdminCaller, AdminJwtClaims};
pub use state::{AdminConfig, AdminState, InMemoryCatalogRepository};

/* -------------------------------------------------------------------------- */
/* Preserved Core Public Contract Types                                       */
/* -------------------------------------------------------------------------- */

/// Standard pagination query parameters (`API-20`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageParams {
    #[serde(default = "default_page_offset")]
    pub offset: u64,
    #[serde(default = "default_page_limit")]
    pub limit: u64,
}

const fn default_page_offset() -> u64 {
    0
}

const fn default_page_limit() -> u64 {
    50
}

impl Default for PageParams {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: 50,
        }
    }
}

/// Paginated API collection envelope (`API-20`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageResponse<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub offset: u64,
    pub limit: u64,
}

/// Entity fingerprint submitted during `POST /api/v1/sync/diff` (`SYNC-02`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncEntityFingerprint {
    pub entity_type: String,
    pub qualified_name: String,
    pub sha256: String,
}

/// Difference classification returned by `POST /api/v1/sync/diff` (`SYNC-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncChangeKind {
    Added,
    Modified,
    Deleted,
    Conflict,
    Unchanged,
}

/// Single diff item between local workstation and remote GeoServer-RS instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDiffItem {
    pub entity_type: String,
    pub qualified_name: String,
    pub change: SyncChangeKind,
    pub local_sha256: Option<String>,
    pub remote_sha256: Option<String>,
}

/// Optimistic atomic sync commit payload carrying `base_revision` (`SYNC-09`, `R15`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncCommitRequest {
    pub base_revision: u64,
    pub staging_upload_ids: Vec<Uuid>,
    pub snapshot_payload: Value,
}

/// Audit log record emitted for every management mutation (`API-23`, `AUD-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub id: Uuid,
    pub timestamp: DateTime<Utc>,
    pub actor: String,
    pub action: String,
    pub entity_type: String,
    pub entity_id: Option<String>,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

/* -------------------------------------------------------------------------- */
/* Axum Router Builders                                                       */
/* -------------------------------------------------------------------------- */

/// Build the complete GeoServer-RS control-plane router containing:
/// - Root health & Prometheus probes: `/healthz`, `/readyz`, `/metrics`
/// - Strictly authenticated, zero-CORS `/api/v1/*` management routes + OpenAPI 3.1 & offline docs.
pub fn build_admin_router(state: Arc<AdminState>) -> Router {
    let probes = Router::new()
        .route("/healthz", get(handlers::system::healthz))
        .route("/readyz", get(handlers::system::readyz))
        .route("/metrics", get(handlers::system::prometheus_metrics))
        .with_state(Arc::clone(&state));

    probes.merge(build_api_v1_router(state))
}

/// Build the strictly authenticated, zero-CORS `/api/v1/*` router (`B3`, `SEC-01`..`SEC-04`).
pub fn build_api_v1_router(state: Arc<AdminState>) -> Router {
    Router::new()
        // OpenAPI 3.1 & 100% offline docs (API-02, OFF-10)
        .route("/api/v1/openapi.json", get(openapi::serve_openapi_json))
        .route("/api/v1/docs", get(openapi::serve_offline_docs_html))
        .route("/api/v1/docs/", get(openapi::serve_offline_docs_html))
        // Auth & Session
        .route("/api/v1/auth/login", post(handlers::auth::login))
        .route("/api/v1/auth/logout", post(handlers::auth::logout))
        .route("/api/v1/auth/me", get(handlers::auth::me))
        .route("/api/v1/auth/refresh", post(handlers::auth::refresh))
        // System & Probes
        .route("/api/v1/system/status", get(handlers::system::system_status))
        .route("/api/v1/system/modules", get(handlers::system::system_modules))
        .route("/api/v1/system/metrics", get(handlers::system::system_metrics))
        .route(
            "/api/v1/system/metrics-summary",
            get(handlers::system::system_metrics),
        )
        .route("/api/v1/system/reload", post(handlers::system::system_reload))
        .route(
            "/api/v1/system/reset",
            post(handlers::system::system_reset_caches),
        )
        .route(
            "/api/v1/system/reset-caches",
            post(handlers::system::system_reset_caches),
        )
        .route("/api/v1/system/log-level", put(handlers::system::set_log_level))
        // Workspaces CRUD
        .route(
            "/api/v1/workspaces",
            get(handlers::catalog::list_workspaces).post(handlers::catalog::create_workspace),
        )
        .route(
            "/api/v1/workspaces/{id}",
            get(handlers::catalog::get_workspace)
                .patch(handlers::catalog::update_workspace)
                .put(handlers::catalog::update_workspace)
                .delete(handlers::catalog::delete_workspace),
        )
        // Stores CRUD + Types + Test + Native Layers + Batch Publish
        .route(
            "/api/v1/stores/types",
            get(handlers::catalog::list_store_types),
        )
        .route(
            "/api/v1/stores/test-connection",
            post(handlers::catalog::test_store_connection),
        )
        .route(
            "/api/v1/stores/test",
            post(handlers::catalog::test_store_connection),
        )
        .route(
            "/api/v1/stores",
            get(handlers::catalog::list_stores).post(handlers::catalog::create_store),
        )
        .route(
            "/api/v1/stores/{id}",
            get(handlers::catalog::get_store)
                .patch(handlers::catalog::update_store)
                .put(handlers::catalog::update_store)
                .delete(handlers::catalog::delete_store),
        )
        .route(
            "/api/v1/stores/{id}/test",
            post(handlers::catalog::test_existing_store),
        )
        .route(
            "/api/v1/stores/{id}/native-layers",
            get(handlers::catalog::list_store_native_layers),
        )
        .route(
            "/api/v1/stores/{id}/batch-publish",
            post(handlers::catalog::batch_publish_store_layers),
        )
        // Layers CRUD + One-Step Publish + Batch Publish + Bounds + Stats
        .route(
            "/api/v1/layers/batch-publish",
            post(handlers::catalog::batch_publish_layers),
        )
        .route(
            "/api/v1/layers",
            get(handlers::catalog::list_layers).post(handlers::catalog::publish_layer),
        )
        .route(
            "/api/v1/layers/{id}",
            get(handlers::catalog::get_layer)
                .patch(handlers::catalog::update_layer)
                .put(handlers::catalog::update_layer)
                .delete(handlers::catalog::delete_layer),
        )
        .route(
            "/api/v1/layers/{id}/compute-bounds",
            post(handlers::catalog::compute_layer_bounds),
        )
        .route(
            "/api/v1/layers/{id}/stats",
            get(handlers::catalog::get_layer_stats),
        )
        // Layer Groups CRUD
        .route(
            "/api/v1/layer-groups",
            get(handlers::catalog::list_layer_groups).post(handlers::catalog::create_layer_group),
        )
        .route(
            "/api/v1/layer-groups/{id}",
            get(handlers::catalog::get_layer_group)
                .patch(handlers::catalog::update_layer_group)
                .put(handlers::catalog::update_layer_group)
                .delete(handlers::catalog::delete_layer_group),
        )
        // Styles CRUD + Validate + Convert + Preview + Versions + Rollback
        .route(
            "/api/v1/styles/validate",
            post(handlers::styles::validate_style),
        )
        .route(
            "/api/v1/styles/convert",
            post(handlers::styles::convert_style),
        )
        .route(
            "/api/v1/styles/preview",
            post(handlers::styles::preview_style_inline),
        )
        .route(
            "/api/v1/styles",
            get(handlers::styles::list_styles).post(handlers::styles::create_style),
        )
        .route(
            "/api/v1/styles/{id}",
            get(handlers::styles::get_style)
                .patch(handlers::styles::update_style)
                .put(handlers::styles::update_style)
                .delete(handlers::styles::delete_style),
        )
        .route(
            "/api/v1/styles/{id}/preview",
            get(handlers::styles::preview_saved_style),
        )
        .route(
            "/api/v1/styles/{id}/versions",
            get(handlers::styles::list_style_versions),
        )
        .route(
            "/api/v1/styles/{id}/rollback",
            post(handlers::styles::rollback_style),
        )
        // Services & Settings
        .route("/api/v1/services", get(handlers::catalog::list_services))
        .route(
            "/api/v1/services/{service_type}",
            get(handlers::catalog::get_service)
                .put(handlers::catalog::update_service)
                .patch(handlers::catalog::update_service),
        )
        .route(
            "/api/v1/settings",
            get(handlers::catalog::get_settings)
                .put(handlers::catalog::update_settings)
                .patch(handlers::catalog::update_settings),
        )
        // CRS & Managed Resources
        .route("/api/v1/crs", get(handlers::crs_resources::search_crs))
        .route("/api/v1/crs/{code}", get(handlers::crs_resources::get_crs))
        .route(
            "/api/v1/resources",
            get(handlers::crs_resources::list_resources)
                .delete(handlers::crs_resources::delete_resource),
        )
        .route(
            "/api/v1/resources/upload",
            put(handlers::crs_resources::upload_resource)
                .post(handlers::crs_resources::upload_resource),
        )
        .route(
            "/api/v1/resources/download",
            get(handlers::crs_resources::download_resource_query),
        )
        .route(
            "/api/v1/resources/{*path}",
            get(handlers::crs_resources::download_resource_path),
        )
        // Security & Spatial ACL (supports both UI /acl/* and brief /acl-rules & /acl-test)
        .route(
            "/api/v1/security/users",
            get(handlers::security_mgmt::list_users).post(handlers::security_mgmt::create_user),
        )
        .route(
            "/api/v1/security/users/{id}",
            patch(handlers::security_mgmt::update_user)
                .put(handlers::security_mgmt::update_user)
                .delete(handlers::security_mgmt::delete_user),
        )
        .route(
            "/api/v1/security/roles",
            get(handlers::security_mgmt::list_roles).post(handlers::security_mgmt::create_role),
        )
        .route(
            "/api/v1/security/roles/{id}",
            delete(handlers::security_mgmt::delete_role),
        )
        .route(
            "/api/v1/security/groups",
            get(handlers::security_mgmt::list_groups).post(handlers::security_mgmt::create_group),
        )
        .route(
            "/api/v1/security/api-keys",
            get(handlers::security_mgmt::list_api_keys)
                .post(handlers::security_mgmt::create_api_key),
        )
        .route(
            "/api/v1/security/api-keys/{id}",
            delete(handlers::security_mgmt::revoke_api_key),
        )
        .route(
            "/api/v1/security/providers",
            get(handlers::security_mgmt::list_auth_providers),
        )
        .route(
            "/api/v1/security/providers/{id}",
            put(handlers::security_mgmt::update_auth_provider),
        )
        .route(
            "/api/v1/security/acl/reorder",
            post(handlers::security_mgmt::reorder_acl_rules),
        )
        .route(
            "/api/v1/security/acl/test",
            post(handlers::security_mgmt::test_acl_rules),
        )
        .route(
            "/api/v1/security/acl-test",
            post(handlers::security_mgmt::test_acl_rules),
        )
        .route(
            "/api/v1/security/acl",
            get(handlers::security_mgmt::list_acl_rules)
                .post(handlers::security_mgmt::create_acl_rule),
        )
        .route(
            "/api/v1/security/acl/{id}",
            patch(handlers::security_mgmt::update_acl_rule)
                .put(handlers::security_mgmt::update_acl_rule)
                .delete(handlers::security_mgmt::delete_acl_rule),
        )
        .route(
            "/api/v1/security/acl-rules/reorder",
            post(handlers::security_mgmt::reorder_acl_rules),
        )
        .route(
            "/api/v1/security/acl-rules",
            get(handlers::security_mgmt::list_acl_rules)
                .post(handlers::security_mgmt::create_acl_rule),
        )
        .route(
            "/api/v1/security/acl-rules/{id}",
            patch(handlers::security_mgmt::update_acl_rule)
                .put(handlers::security_mgmt::update_acl_rule)
                .delete(handlers::security_mgmt::delete_acl_rule),
        )
        // Audit Log
        .route("/api/v1/audit", get(handlers::security_mgmt::list_audit_logs))
        .route(
            "/api/v1/audit/export",
            get(handlers::security_mgmt::export_audit_logs),
        )
        // TileCache & Background Tasks
        .route(
            "/api/v1/tile-cache/stats",
            get(handlers::tilecache_tasks::tile_cache_stats),
        )
        .route(
            "/api/v1/tile-cache/layers",
            get(handlers::tilecache_tasks::list_tile_layers),
        )
        .route(
            "/api/v1/tile-cache/layers/{layer_id}",
            put(handlers::tilecache_tasks::update_tile_layer),
        )
        .route(
            "/api/v1/tile-cache/gridsets",
            get(handlers::tilecache_tasks::list_gridsets)
                .post(handlers::tilecache_tasks::create_gridset),
        )
        .route(
            "/api/v1/tile-cache/tasks",
            post(handlers::tilecache_tasks::submit_tile_task),
        )
        .route(
            "/api/v1/tile-cache/seed",
            post(handlers::tilecache_tasks::seed_tiles),
        )
        .route(
            "/api/v1/tile-cache/truncate",
            post(handlers::tilecache_tasks::truncate_tiles),
        )
        .route("/api/v1/tasks", get(handlers::tilecache_tasks::list_tasks))
        .route("/api/v1/tasks/{id}", get(handlers::tilecache_tasks::get_task))
        .route(
            "/api/v1/tasks/{id}/cancel",
            post(handlers::tilecache_tasks::cancel_task),
        )
        .route(
            "/api/v1/tasks/{id}/logs",
            get(handlers::tilecache_tasks::get_task_logs),
        )
        // Import & Zero-Copy Local Registration + Chunked Resumable Uploads
        .route(
            "/api/v1/import/local-register",
            post(handlers::import::register_local_paths),
        )
        .route(
            "/api/v1/import/register-local",
            post(handlers::import::register_local_paths),
        )
        .route("/api/v1/import/uploads", post(handlers::import::init_upload))
        .route("/api/v1/import/upload", post(handlers::import::init_upload))
        .route(
            "/api/v1/import/uploads/{upload_id}/chunks/{chunk_index}",
            put(handlers::import::upload_chunk),
        )
        .route(
            "/api/v1/import/upload/{upload_id}/chunks/{chunk_index}",
            put(handlers::import::upload_chunk),
        )
        .route(
            "/api/v1/import/uploads/{upload_id}/complete",
            post(handlers::import::complete_upload),
        )
        .route(
            "/api/v1/import/upload/{upload_id}/complete",
            post(handlers::import::complete_upload),
        )
        // Local-to-Remote Atomic Sync Protocol (R15)
        .route("/api/v1/sync/diff", post(handlers::sync::sync_diff))
        .route(
            "/api/v1/sync/staging/upload",
            post(handlers::sync::sync_staging_upload),
        )
        .route(
            "/api/v1/sync/staging/upload/{upload_id}/chunks/{chunk_index}",
            put(handlers::sync::sync_staging_upload_chunk),
        )
        .route("/api/v1/sync/commit", post(handlers::sync::sync_commit))
        .route("/api/v1/sync/apply", post(handlers::sync::sync_commit))
        .route("/api/v1/sync/gc", post(handlers::sync::sync_gc))
        .route(
            "/api/v1/sync/export-bundle",
            post(handlers::sync::sync_export_bundle),
        )
        .route(
            "/api/v1/sync/offline-bundle/export",
            post(handlers::sync::sync_export_bundle),
        )
        .route(
            "/api/v1/sync/import-bundle",
            post(handlers::sync::sync_import_bundle),
        )
        .route(
            "/api/v1/sync/offline-bundle/import",
            post(handlers::sync::sync_import_bundle),
        )
        .route("/api/v1/sync/history", get(handlers::sync::list_sync_history))
        // Snapshots & Legacy Migration
        .route(
            "/api/v1/snapshots/export",
            get(handlers::sync::export_snapshot),
        )
        .route(
            "/api/v1/snapshots/import",
            post(handlers::sync::import_snapshot),
        )
        .route(
            "/api/v1/migration/geoserver",
            post(handlers::sync::run_legacy_migration),
        )
        .route(
            "/api/v1/migration/legacy-geoserver",
            post(handlers::sync::run_legacy_migration),
        )
        // SSE Live Observability Streams
        .route(
            "/api/v1/events/catalog",
            get(handlers::sse::catalog_events_sse),
        )
        .route(
            "/api/v1/observability/live-stream",
            get(handlers::sse::live_request_stream_sse),
        )
        .route(
            "/api/v1/observability/logs",
            get(handlers::sse::observability_logs),
        )
        .route(
            "/api/v1/observability/logs/stream",
            get(handlers::sse::observability_logs_stream),
        )
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            security::admin_security_middleware,
        ))
        .with_state(state)
}
