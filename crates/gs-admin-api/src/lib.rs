//! GeoServer-RS Control Plane REST API (`/api/v1/*`, `gs-admin-api`).
//!
//! Clean-room management API (Decision D-02: fresh OpenAPI 3.1 contract, not 1:1
//! compatible with legacy `/geoserver/rest/*`). Covers catalog CRUD, zero-copy local
//! path registration (`IMP-01`), resumable chunked uploads (`IMP-02`), local-to-remote
//! workspace sync (`SYNC-01`..`SYNC-14`), audit logs, and SSE live observability streams.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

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
