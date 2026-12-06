//! OpenAPI 3.1 DTO definitions matching `ui/src/api/types.ts` 100%.
//!
//! All public types derive `Debug`, `Clone`, `Serialize`, `Deserialize`, and `utoipa::ToSchema`
//! so `/api/v1/openapi.json` stays completely synchronized with the wire contract.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use utoipa::ToSchema;
use uuid::Uuid;

/* -------------------------------------------------------------------------- */
/* Common Primitives & Error Model (RFC 7807 Problem Details)                 */
/* -------------------------------------------------------------------------- */

/// Validation issue entry inside RFC 7807 [`ProblemDetailsDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ProblemFieldError {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// RFC 7807 / RFC 9457 `application/problem+json` schema for OpenAPI documentation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ProblemDetailsDto {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub problem_type: Option<String>,
    pub title: String,
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<Vec<ProblemFieldError>>,
}

/// Standard paginated collection response envelope matching `ui/src/api/types.ts` (`PaginatedResponse<T>`)
/// while also exposing `offset`/`limit` for offset-based clients (`API-20`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PaginatedResponse<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub page: u64,
    pub page_size: u64,
    pub offset: u64,
    pub limit: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
}

/// 2D bounding box DTO matching `BoundingBox` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BoundingBoxDto {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crs: Option<String>,
}

impl From<gs_kernel::BBox2D> for BoundingBoxDto {
    fn from(b: gs_kernel::BBox2D) -> Self {
        Self {
            min_x: b.min_x,
            min_y: b.min_y,
            max_x: b.max_x,
            max_y: b.max_y,
            crs: None,
        }
    }
}

impl BoundingBoxDto {
    /// Convert into kernel `BBox2D` validating ordering and finiteness.
    #[must_use]
    pub fn to_bbox2d(&self) -> Option<gs_kernel::BBox2D> {
        gs_kernel::BBox2D::new(self.min_x, self.min_y, self.max_x, self.max_y)
    }

    /// Attach a CRS identifier string.
    #[must_use]
    pub fn with_crs(mut self, crs: impl Into<String>) -> Self {
        self.crs = Some(crs.into());
        self
    }
}

/// Metadata link attached to a layer (`CAT-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MetadataLinkDto {
    pub format: String,
    pub metadata_type: String,
    pub url: String,
}

/// Layer attribution metadata (`CAT-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AttributionInfoDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_height: Option<u32>,
}

/* -------------------------------------------------------------------------- */
/* Auth & Session                                                             */
/* -------------------------------------------------------------------------- */

/// Login credentials payload (`POST /api/v1/auth/login`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuthLoginRequest {
    pub username: String,
    pub password: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totp_code: Option<String>,
}

/// Compact user summary embedded inside [`AuthLoginResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuthLoginUserDto {
    pub id: String,
    pub username: String,
    pub roles: Vec<String>,
    pub auth_method: String,
}

/// Token response returned by `POST /api/v1/auth/login` and `/api/v1/auth/refresh`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuthLoginResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: u64,
    pub user: AuthLoginUserDto,
}

/// Authenticated principal descriptor returned by `GET /api/v1/auth/me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuthMeResponse {
    pub id: String,
    pub username: String,
    pub roles: Vec<String>,
    #[serde(default)]
    pub groups: Vec<String>,
    pub auth_method: String,
    pub is_admin: bool,
}

/* -------------------------------------------------------------------------- */
/* System, Health, Modules & Observability                                    */
/* -------------------------------------------------------------------------- */

/// Entity counts included in [`SystemStatusDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SystemCountsDto {
    pub workspaces: usize,
    pub stores: usize,
    pub layers: usize,
    pub layer_groups: usize,
    pub styles: usize,
    pub acl_rules: usize,
}

/// System overview returned by `GET /api/v1/system/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SystemStatusDto {
    pub product: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_time: Option<String>,
    pub mode: String,
    pub safe_mode: bool,
    pub catalog_backend: String,
    pub catalog_revision: u64,
    pub uptime_secs: u64,
    pub memory_rss_bytes: u64,
    pub active_requests: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal: Option<String>,
    pub enabled_features: Vec<String>,
    pub counts: SystemCountsDto,
}

/// Component health entry in `/healthz` and `/readyz`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ComponentHealthDto {
    pub name: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Health probe payload returned by `/healthz` and `/readyz`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HealthResponseDto {
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<ComponentHealthDto>,
}

/// Installed module descriptor matching `ModuleStatus` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ModuleStatusDto {
    pub id: String,
    pub name: String,
    pub category: String,
    pub enabled: bool,
    pub available: bool,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Runtime metrics summary returned by `GET /api/v1/system/metrics` and `/metrics-summary`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MetricsSummaryDto {
    pub timestamp: DateTime<Utc>,
    pub requests_per_sec: f64,
    pub error_rate: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub tile_l1_hit_ratio: f64,
    pub tile_l2_hit_ratio: f64,
    pub tile_cache_bytes: u64,
    pub active_db_connections: usize,
    pub memory_budget_used_bytes: u64,
    pub memory_budget_max_bytes: u64,
    pub protocol_qps: BTreeMap<String, f64>,
}

/// Response returned by `POST /api/v1/system/reload`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReloadResponseDto {
    pub revision: u64,
}

/// Request body for `PUT /api/v1/system/log-level`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SetLogLevelRequest {
    pub filter: String,
}

/// Request phase breakdown inside [`LiveRequestEventDto`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct RequestPhasesDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encode_ms: Option<f64>,
}

/// Live request waterfall SSE event (`GET /api/v1/observability/live-stream`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LiveRequestEventDto {
    pub request_id: String,
    pub timestamp: DateTime<Utc>,
    pub method: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    pub protocol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    pub status: u16,
    pub duration_ms: f64,
    pub response_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub principal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phases: Option<RequestPhasesDto>,
}

/// Live structured log SSE event (`GET /api/v1/observability/logs` / `/logs/stream`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LogEntryDto {
    pub timestamp: DateTime<Utc>,
    pub level: String,
    pub target: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<BTreeMap<String, Value>>,
}

/// Catalog mutation SSE event (`GET /api/v1/events/catalog`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CatalogSseEventDto {
    pub revision: u64,
    pub entity_type: String,
    pub entity_id: String,
    pub op: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    pub timestamp: DateTime<Utc>,
}

/* -------------------------------------------------------------------------- */
/* Catalog: Workspaces, Stores, Resources, Layers, LayerGroups                */
/* -------------------------------------------------------------------------- */

/// Workspace response DTO matching `Workspace` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WorkspaceDto {
    pub id: String,
    pub name: String,
    pub namespace_uri: String,
    pub is_default: bool,
    pub isolated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Workspace creation request (`POST /api/v1/workspaces`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateWorkspaceRequest {
    pub name: String,
    pub namespace_uri: String,
    #[serde(default)]
    pub is_default: Option<bool>,
    #[serde(default)]
    pub isolated: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub settings: Option<Value>,
}

/// Workspace partial update request (`PATCH /api/v1/workspaces/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateWorkspaceRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub namespace_uri: Option<String>,
    #[serde(default)]
    pub is_default: Option<bool>,
    #[serde(default)]
    pub isolated: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub settings: Option<Value>,
}

/// Store type descriptor with JSON Schema for UI dynamic forms (`GET /api/v1/stores/types`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct StoreTypeDescriptorDto {
    pub kind: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires_feature: Option<String>,
    pub supports_transactions: bool,
    pub supports_native_mvt: bool,
    pub json_schema: Value,
}

/// Store response DTO with write-only secrets redacted (`SEC-12`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct StoreDto {
    pub id: String,
    pub workspace_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    pub name: String,
    pub kind: String,
    pub category: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub connection_params: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Store creation payload (`POST /api/v1/stores`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateStoreRequest {
    pub workspace_id: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub connection_params: Value,
}

/// Store update payload (`PATCH /api/v1/stores/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateStoreRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub connection_params: Option<Value>,
}

/// Store connection test request (`POST /api/v1/stores/test-connection` or `/stores/test`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct TestStoreConnectionRequest {
    pub kind: String,
    #[serde(default)]
    pub connection_params: Value,
}

/// Store connection test response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConnectionTestResultDto {
    pub ok: bool,
    pub latency_ms: u64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_layers: Option<usize>,
}

/// Native layer metadata discovered in a store (`GET /api/v1/stores/{id}/native-layers`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct NativeLayerMetaDto {
    pub native_name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_srs: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_bbox: Option<BoundingBoxDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature_count_estimate: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub already_published: Option<bool>,
}

/// Feature field descriptor inside [`FeatureSchemaDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FieldDefDto {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    pub field_type: String,
    pub nullable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_primary_key: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub srid: Option<i32>,
}

/// Feature schema metadata attached to a [`ResourceDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FeatureSchemaDto {
    pub native_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry_column: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub srid: Option<i32>,
    pub fields: Vec<FieldDefDto>,
}

/// SQL View parameter validation rule (`CAT-30`, `SEC-10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SqlViewParamDto {
    pub name: String,
    pub default_value: String,
    pub validation_regex: String,
}

/// SQL View configuration (`CAT-30`, `SEC-10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SqlViewConfigDto {
    pub sql: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry_column: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub srid: Option<i32>,
    #[serde(default)]
    pub params: Vec<SqlViewParamDto>,
}

/// Temporal/elevation/custom dimension configuration (`CAT-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DimensionConfigDto {
    pub name: String,
    pub enabled: bool,
    pub attribute: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_attribute: Option<String>,
    pub presentation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    pub default_value_strategy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_default: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nearest_match_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_symbol: Option<String>,
}

/// Underlying resource DTO embedded in [`LayerDto`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ResourceDto {
    pub id: String,
    pub store_id: String,
    pub workspace_id: String,
    pub name: String,
    pub native_name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_srs: Option<String>,
    pub declared_srs: String,
    pub projection_policy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_bbox: Option<BoundingBoxDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latlon_bbox: Option<BoundingBoxDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<FeatureSchemaDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<Vec<DimensionConfigDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql_view: Option<SqlViewConfigDto>,
}

/// Published layer response DTO matching `Layer` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LayerDto {
    pub id: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub store_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store_name: Option<String>,
    pub resource_id: String,
    pub name: String,
    pub qualified_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstract_text: Option<String>,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_style_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_style_name: Option<String>,
    pub alternate_style_ids: Vec<String>,
    pub enabled: bool,
    pub advertised: bool,
    pub queryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opaque: Option<bool>,
    pub declared_srs: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_srs: Option<String>,
    pub projection_policy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_bbox: Option<BoundingBoxDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latlon_bbox: Option<BoundingBoxDto>,
    pub keywords: Vec<String>,
    pub metadata_links: Vec<MetadataLinkDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attribution: Option<AttributionInfoDto>,
    pub tile_cache_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<Vec<DimensionConfigDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One-step layer publish request (`POST /api/v1/layers`, `API-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PublishLayerRequest {
    pub workspace_id: String,
    pub store_id: String,
    pub native_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub abstract_text: Option<String>,
    #[serde(default)]
    pub declared_srs: Option<String>,
    #[serde(default)]
    pub projection_policy: Option<String>,
    #[serde(default)]
    pub default_style_id: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub advertised: Option<bool>,
    #[serde(default)]
    pub queryable: Option<bool>,
    #[serde(default)]
    pub tile_cache_enabled: Option<bool>,
    #[serde(default)]
    pub sql_view: Option<SqlViewConfigDto>,
}

/// Batch publish request (`POST /api/v1/stores/{id}/batch-publish`, `API-06`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BatchPublishRequest {
    pub layers: Vec<PublishLayerRequest>,
}

/// Batch publish response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BatchPublishResponse {
    pub published: Vec<LayerDto>,
}

/// Layer update payload (`PATCH /api/v1/layers/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateLayerRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub abstract_text: Option<String>,
    #[serde(default)]
    pub default_style_id: Option<String>,
    #[serde(default)]
    pub alternate_style_ids: Option<Vec<String>>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub advertised: Option<bool>,
    #[serde(default)]
    pub queryable: Option<bool>,
    #[serde(default)]
    pub opaque: Option<bool>,
    #[serde(default)]
    pub declared_srs: Option<String>,
    #[serde(default)]
    pub projection_policy: Option<String>,
    #[serde(default)]
    pub native_bbox: Option<BoundingBoxDto>,
    #[serde(default)]
    pub latlon_bbox: Option<BoundingBoxDto>,
    #[serde(default)]
    pub keywords: Option<Vec<String>>,
    #[serde(default)]
    pub metadata_links: Option<Vec<MetadataLinkDto>>,
    #[serde(default)]
    pub attribution: Option<AttributionInfoDto>,
    #[serde(default)]
    pub tile_cache_enabled: Option<bool>,
    #[serde(default)]
    pub dimensions: Option<Vec<DimensionConfigDto>>,
}

/// Numeric/categorical field statistics entry inside [`FeatureStatsResultDto`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct FieldStatsEntryDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mean: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stddev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distinct_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_values: Option<Vec<Value>>,
}

/// Layer statistics response (`GET /api/v1/layers/{id}/stats`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct FeatureStatsResultDto {
    pub feature_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBoxDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_stats: Option<BTreeMap<String, FieldStatsEntryDto>>,
}

/// Ordered entry inside a [`LayerGroupDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LayerGroupItemDto {
    pub target_kind: String,
    pub target_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_style_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_style_name: Option<String>,
    pub sort_order: i32,
}

/// Layer group response DTO matching `LayerGroup` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LayerGroupDto {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstract_text: Option<String>,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BoundingBoxDto>,
    pub enabled: bool,
    pub advertised: bool,
    pub items: Vec<LayerGroupItemDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Layer group creation payload (`POST /api/v1/layer-groups`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateLayerGroupRequest {
    #[serde(default)]
    pub workspace_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub abstract_text: Option<String>,
    pub mode: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub advertised: Option<bool>,
    #[serde(default)]
    pub bounds: Option<BoundingBoxDto>,
    #[serde(default)]
    pub items: Vec<LayerGroupItemDto>,
}

/// Layer group update payload (`PATCH /api/v1/layer-groups/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateLayerGroupRequest {
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub abstract_text: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub advertised: Option<bool>,
    #[serde(default)]
    pub bounds: Option<BoundingBoxDto>,
    #[serde(default)]
    pub items: Option<Vec<LayerGroupItemDto>>,
}

/* -------------------------------------------------------------------------- */
/* Styles, Validation, Lossy Conversion & Versioning                          */
/* -------------------------------------------------------------------------- */

/// Style response DTO matching `StyleInfo` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct StyleInfoDto {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    pub name: String,
    pub source_format: String,
    pub raw_content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compiled_ir_json: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legend_config_json: Option<Value>,
    pub version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Style creation payload (`POST /api/v1/styles`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateStyleRequest {
    #[serde(default)]
    pub workspace_id: Option<String>,
    pub name: String,
    pub source_format: String,
    pub raw_content: String,
}

/// Style update payload (`PATCH /api/v1/styles/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateStyleRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub source_format: Option<String>,
    #[serde(default)]
    pub raw_content: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
}

/// Style diagnostic line (`STY-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StyleDiagnosticDto {
    pub severity: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_column: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// Style validation request (`POST /api/v1/styles/validate`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ValidateStyleRequest {
    pub source_format: String,
    pub raw_content: String,
}

/// Style validation response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StyleValidationResultDto {
    pub valid: bool,
    pub diagnostics: Vec<StyleDiagnosticDto>,
}

/// Style conversion request (`POST /api/v1/styles/convert`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConvertStyleRequest {
    pub source_format: String,
    pub target_format: String,
    pub raw_content: String,
}

/// Single conversion lossiness issue (`B5`, `STY-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConversionIssueDto {
    pub severity: String,
    pub element: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// Lossy conversion report (`POST /api/v1/styles/convert`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StyleConversionReportDto {
    pub source_format: String,
    pub target_format: String,
    pub output_content: String,
    pub lossy: bool,
    pub issues: Vec<ConversionIssueDto>,
}

/// Style preview rendering request (`POST /api/v1/styles/preview`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StylePreviewRequest {
    #[serde(default)]
    pub source_format: Option<String>,
    #[serde(default)]
    pub raw_content: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

/// Historical style version snapshot (`GET /api/v1/styles/{id}/versions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StyleVersionDto {
    pub version: u64,
    pub source_format: String,
    pub raw_content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Style rollback request (`POST /api/v1/styles/{id}/rollback`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StyleRollbackRequest {
    pub version: u64,
}

/* -------------------------------------------------------------------------- */
/* Services & Global Settings                                                 */
/* -------------------------------------------------------------------------- */

/// OGC Service configuration (`GET/PUT /api/v1/services`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ServiceConfigDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    pub service_type: String,
    pub enabled: bool,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstract_text: Option<String>,
    pub cite_compliant: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_features: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_rendering_time_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_rendering_memory_mb: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub srs_allowlist: Option<Vec<String>>,
    #[serde(default)]
    pub settings: Value,
}

/// Partial update payload for service config.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateServiceConfigRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub abstract_text: Option<String>,
    #[serde(default)]
    pub cite_compliant: Option<bool>,
    #[serde(default)]
    pub max_features: Option<u64>,
    #[serde(default)]
    pub max_rendering_time_secs: Option<u64>,
    #[serde(default)]
    pub max_rendering_memory_mb: Option<u64>,
    #[serde(default)]
    pub srs_allowlist: Option<Vec<String>>,
    #[serde(default)]
    pub settings: Option<Value>,
}

/// Global server settings (`GET/PUT /api/v1/settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct GlobalSettingsDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_organization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_person: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_email: Option<String>,
    pub charset: String,
    pub num_decimals: u32,
    pub verbose_exceptions: bool,
    pub default_language: String,
    pub audit_retention_days: u32,
    pub rate_limit_enabled: bool,
    pub max_concurrent_renders: usize,
}

impl Default for GlobalSettingsDto {
    fn default() -> Self {
        Self {
            proxy_base_url: None,
            contact_organization: Some("GeoServer-RS".to_owned()),
            contact_person: None,
            contact_email: None,
            charset: "UTF-8".to_owned(),
            num_decimals: 8,
            verbose_exceptions: false,
            default_language: "en-US".to_owned(),
            audit_retention_days: 90,
            rate_limit_enabled: true,
            max_concurrent_renders: 16,
        }
    }
}

/// Partial update for global settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateGlobalSettingsRequest {
    #[serde(default)]
    pub proxy_base_url: Option<String>,
    #[serde(default)]
    pub contact_organization: Option<String>,
    #[serde(default)]
    pub contact_person: Option<String>,
    #[serde(default)]
    pub contact_email: Option<String>,
    #[serde(default)]
    pub charset: Option<String>,
    #[serde(default)]
    pub num_decimals: Option<u32>,
    #[serde(default)]
    pub verbose_exceptions: Option<bool>,
    #[serde(default)]
    pub default_language: Option<String>,
    #[serde(default)]
    pub audit_retention_days: Option<u32>,
    #[serde(default)]
    pub rate_limit_enabled: Option<bool>,
    #[serde(default)]
    pub max_concurrent_renders: Option<usize>,
}

/* -------------------------------------------------------------------------- */
/* Security: Users, Roles, Groups, API Keys, Providers, ACL & Audit           */
/* -------------------------------------------------------------------------- */

/// Security user DTO (passwords never returned, `SEC-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UserInfoDto {
    pub id: String,
    pub username: String,
    pub enabled: bool,
    pub roles: Vec<String>,
    pub groups: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totp_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Create user request (`POST /api/v1/security/users`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub groups: Option<Vec<String>>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Update user request (`PATCH /api/v1/security/users/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateUserRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub roles: Option<Vec<String>>,
    #[serde(default)]
    pub groups: Option<Vec<String>>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub totp_enabled: Option<bool>,
}

/// Role descriptor (`GET/POST /api/v1/security/roles`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RoleInfoDto {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub system_role: bool,
}

/// Create role request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateRoleRequest {
    pub name: String,
    #[serde(default)]
    pub parent_role: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// User group descriptor (`GET/POST /api/v1/security/groups`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct GroupInfoDto {
    pub id: String,
    pub name: String,
    pub roles: Vec<String>,
    pub members: Vec<String>,
}

/// Create user group request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateGroupRequest {
    pub name: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub members: Vec<String>,
}

/// API key metadata DTO; `plaintext_key` is populated ONCE on creation only (`SEC-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ApiKeyInfoDto {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<String>,
    pub allow_url_param: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plaintext_key: Option<String>,
}

/// Create API key request (`POST /api/v1/security/api-keys`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateApiKeyRequest {
    pub name: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub allow_url_param: Option<bool>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

/// Authentication provider configuration (`GET/PUT /api/v1/security/providers`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AuthProviderConfigDto {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    pub priority: i32,
    pub config: Value,
}

/// Partial update for auth provider config.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateAuthProviderRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub config: Option<Value>,
}

/// Spatial ACL rule DTO matching `AclRule` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AclRuleDto {
    pub id: String,
    pub priority: i32,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role_match: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_match: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip_cidr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_match: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_match: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_match: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer_match: Option<String>,
    /// `ALLOW` | `DENY` | `LIMIT`
    pub access_mode: String,
    /// `HIDE` | `MIXED` | `CHALLENGE`
    pub catalog_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cql2_filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_cql2_filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_attributes: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_area_wkt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_area_crs: Option<String>,
}

/// Create ACL rule payload (`POST /api/v1/security/acl` or `/acl-rules`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateAclRuleRequest {
    pub priority: i32,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub role_match: Option<String>,
    #[serde(default)]
    pub user_match: Option<String>,
    #[serde(default)]
    pub ip_cidr: Option<String>,
    #[serde(default)]
    pub service_match: Option<String>,
    #[serde(default)]
    pub operation_match: Option<String>,
    #[serde(default)]
    pub workspace_match: Option<String>,
    #[serde(default)]
    pub layer_match: Option<String>,
    pub access_mode: String,
    #[serde(default = "default_catalog_mode")]
    pub catalog_mode: String,
    #[serde(default)]
    pub cql2_filter: Option<String>,
    #[serde(default)]
    pub write_cql2_filter: Option<String>,
    #[serde(default)]
    pub allowed_attributes: Option<Vec<String>>,
    #[serde(default)]
    pub allowed_area_wkt: Option<String>,
    #[serde(default)]
    pub allowed_area_crs: Option<String>,
}

const fn default_true() -> bool {
    true
}

fn default_catalog_mode() -> String {
    "HIDE".to_owned()
}

/// Update ACL rule payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateAclRuleRequest {
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub role_match: Option<String>,
    #[serde(default)]
    pub user_match: Option<String>,
    #[serde(default)]
    pub ip_cidr: Option<String>,
    #[serde(default)]
    pub service_match: Option<String>,
    #[serde(default)]
    pub operation_match: Option<String>,
    #[serde(default)]
    pub workspace_match: Option<String>,
    #[serde(default)]
    pub layer_match: Option<String>,
    #[serde(default)]
    pub access_mode: Option<String>,
    #[serde(default)]
    pub catalog_mode: Option<String>,
    #[serde(default)]
    pub cql2_filter: Option<String>,
    #[serde(default)]
    pub write_cql2_filter: Option<String>,
    #[serde(default)]
    pub allowed_attributes: Option<Vec<String>>,
    #[serde(default)]
    pub allowed_area_wkt: Option<String>,
    #[serde(default)]
    pub allowed_area_crs: Option<String>,
}

/// Reorder ACL rules request (`POST /api/v1/security/acl/reorder`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReorderAclRulesRequest {
    pub ordered_ids: Vec<String>,
}

/// ACL simulation request (`POST /api/v1/security/acl/test` or `/acl-test`, `API-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AclTestRequest {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub client_ip: Option<String>,
    pub service: String,
    pub operation: String,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub layer: Option<String>,
}

/// ACL simulation response with matched rule explanation (`API-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AclTestResultDto {
    pub decision: String,
    pub catalog_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_rule_id: Option<String>,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_cql2_filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_attributes: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_area_wkt: Option<String>,
}

/// Full audit log DTO matching `AuditLogEntry` in `ui/src/api/types.ts` plus `before`/`after`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AuditRecordDto {
    pub id: Uuid,
    pub timestamp: DateTime<Utc>,
    pub actor: String,
    pub action: String,
    pub entity_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_json: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Value>,
}

/* -------------------------------------------------------------------------- */
/* Tile Cache, GridSets & Background Tasks                                    */
/* -------------------------------------------------------------------------- */

/// GridSet summary DTO (`GET/POST /api/v1/tile-cache/gridsets`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct GridSetInfoDto {
    pub name: String,
    pub crs: String,
    pub tile_width: u32,
    pub tile_height: u32,
    pub extent: BoundingBoxDto,
    pub levels: u8,
    pub built_in: bool,
}

/// Create custom GridSet request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateGridSetRequest {
    pub name: String,
    pub crs: String,
    pub tile_width: u32,
    pub tile_height: u32,
    pub extent: BoundingBoxDto,
    pub levels: u8,
}

/// Per-layer tile cache configuration DTO (`GET/PUT /api/v1/tile-cache/layers`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct TileLayerConfigDto {
    pub layer_id: String,
    pub layer_name: String,
    pub enabled: bool,
    pub gridsets: Vec<String>,
    pub formats: Vec<String>,
    pub meta_tiling_x: u32,
    pub meta_tiling_y: u32,
    pub gutter_px: u32,
    pub expire_cache_secs: u64,
    pub expire_client_secs: u64,
    pub parameter_filters: Vec<String>,
    pub disk_usage_bytes: u64,
}

/// Partial update for per-layer tile cache config.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateTileLayerConfigRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub gridsets: Option<Vec<String>>,
    #[serde(default)]
    pub formats: Option<Vec<String>>,
    #[serde(default)]
    pub meta_tiling_x: Option<u32>,
    #[serde(default)]
    pub meta_tiling_y: Option<u32>,
    #[serde(default)]
    pub gutter_px: Option<u32>,
    #[serde(default)]
    pub expire_cache_secs: Option<u64>,
    #[serde(default)]
    pub expire_client_secs: Option<u64>,
    #[serde(default)]
    pub parameter_filters: Option<Vec<String>>,
}

/// Tile cache statistics (`GET /api/v1/tile-cache/stats`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct TileCacheStatsDto {
    pub l1_entries: u64,
    pub l1_bytes: u64,
    pub l1_hit_ratio: f64,
    pub l2_backend: String,
    pub l2_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub l2_quota_bytes: Option<u64>,
    pub l2_hit_ratio: f64,
}

/// Tile seed/reseed/truncate task request (`POST /api/v1/tile-cache/{tasks,seed,truncate}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SeedTaskRequest {
    pub layer_id: String,
    #[serde(default = "default_seed_operation")]
    pub operation: String,
    #[serde(default = "default_gridset")]
    pub gridset: String,
    #[serde(default = "default_tile_format")]
    pub format: String,
    #[serde(default)]
    pub zoom_start: u8,
    #[serde(default = "default_zoom_stop")]
    pub zoom_stop: u8,
    #[serde(default)]
    pub bounds: Option<BoundingBoxDto>,
    #[serde(default)]
    pub concurrency: Option<usize>,
    #[serde(default)]
    pub parameters: Option<BTreeMap<String, String>>,
}

fn default_seed_operation() -> String {
    "SEED".to_owned()
}

fn default_gridset() -> String {
    "WebMercatorQuad".to_owned()
}

fn default_tile_format() -> String {
    "image/png".to_owned()
}

const fn default_zoom_stop() -> u8 {
    4
}

/// Background task DTO matching `BackgroundTask` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct BackgroundTaskDto {
    pub id: String,
    pub kind: String,
    pub title: String,
    /// `PENDING` | `RUNNING` | `SUCCEEDED` | `FAILED` | `CANCELLED`
    pub status: String,
    /// Progress percentage `0..=100`.
    pub progress: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/* -------------------------------------------------------------------------- */
/* CRS & Managed Resources                                                    */
/* -------------------------------------------------------------------------- */

/// CRS definition DTO matching `CrsInfo` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CrsInfoDto {
    pub code: String,
    pub name: String,
    pub axis_order: String,
    pub unit: String,
    pub is_geographic: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area_bbox: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proj4: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wkt2: Option<String>,
}

/// Managed resource file DTO (`GET/PUT /api/v1/resources`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ManagedResourceFileDto {
    pub path: String,
    pub category: String,
    pub size_bytes: u64,
    pub mime_type: String,
    pub updated_at: DateTime<Utc>,
}

/* -------------------------------------------------------------------------- */
/* Import & Chunked Resumable Uploads (`IMP-01`..`IMP-11`)                    */
/* -------------------------------------------------------------------------- */

/// Local zero-copy path registration request (`IMP-01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LocalZeroCopyRegisterRequest {
    pub paths: Vec<String>,
    pub workspace_id: String,
    #[serde(default)]
    pub auto_publish: Option<bool>,
    #[serde(default)]
    pub auto_style: Option<bool>,
    #[serde(default)]
    pub declared_srs: Option<String>,
}

/// Chunked upload initialization request (`IMP-02`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UploadInitRequest {
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub chunk_size_bytes: Option<u64>,
    pub workspace_id: String,
}

/// Chunked upload initialization response (`IMP-02`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UploadInitResponse {
    pub upload_id: String,
    pub chunk_size_bytes: u64,
    pub uploaded_chunks: Vec<usize>,
}

/// Chunk upload acknowledgement response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UploadChunkResponse {
    pub received: usize,
    pub chunk_index: usize,
    pub uploaded_chunks: Vec<usize>,
}

/// Upload completion wizard commit options (`IMP-06`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UploadCompleteRequest {
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub auto_publish: Option<bool>,
    #[serde(default)]
    pub auto_style: Option<bool>,
    #[serde(default)]
    pub declared_srs: Option<String>,
    #[serde(default)]
    pub encoding: Option<String>,
    #[serde(default)]
    pub store_name: Option<String>,
}

/// Import summary report (`IMP-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportReportDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub imported_stores: Vec<String>,
    pub published_layers: Vec<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

/* -------------------------------------------------------------------------- */
/* Local-to-Remote Atomic Sync Protocol (`SYNC-01`..`SYNC-14`, `R15`)         */
/* -------------------------------------------------------------------------- */

/// Entity fingerprint submitted to `POST /api/v1/sync/diff`.
/// Accepts both `fingerprint` (UI) and `sha256` (`lib.rs`) field names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncDiffEntityInput {
    pub entity_type: String,
    pub qualified_name: String,
    #[serde(alias = "sha256")]
    pub fingerprint: String,
    #[serde(default)]
    pub requires_data_upload: Option<bool>,
}

/// Diff request payload (`POST /api/v1/sync/diff`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncDiffRequest {
    #[serde(default)]
    pub source_snapshot_hash: Option<String>,
    #[serde(default)]
    pub workspace_ids: Option<Vec<String>>,
    #[serde(default)]
    pub layer_ids: Option<Vec<String>>,
    #[serde(default)]
    pub style_ids: Option<Vec<String>>,
    #[serde(default)]
    pub entities: Vec<SyncDiffEntityInput>,
}

/// Single diff classification item matching `SyncDiffItem` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncDiffItemDto {
    pub entity_type: String,
    pub qualified_name: String,
    /// `ADD` | `MODIFY` | `DELETE` | `CONFLICT` | `UNCHANGED`
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires_data_upload: Option<bool>,
    pub dependencies: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// Diff response (`POST /api/v1/sync/diff`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncDiffResponse {
    pub remote_revision: u64,
    pub items: Vec<SyncDiffItemDto>,
}

/// Staging upload init / status response (`POST /api/v1/sync/staging/upload`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncStagingUploadResponse {
    pub upload_id: Uuid,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub chunk_index: usize,
    pub total_chunks: usize,
    pub completed: bool,
    pub uploaded_chunks: Vec<usize>,
}

/// Unified sync commit / apply request (`POST /api/v1/sync/commit` & `/sync/apply`, `R15`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SyncApplyRequest {
    pub base_revision: u64,
    #[serde(default)]
    pub selected_items: Vec<String>,
    #[serde(default)]
    pub store_mappings: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub staged_uploads: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub staging_upload_ids: Vec<Uuid>,
    #[serde(default)]
    pub snapshot_payload: Option<Value>,
    /// `ABORT` | `OVERWRITE` | `SKIP` (defaults to `ABORT` for strict optimistic concurrency)
    #[serde(default = "default_conflict_policy")]
    pub conflict_policy: String,
    #[serde(default)]
    pub target_instance: Option<String>,
}

fn default_conflict_policy() -> String {
    "ABORT".to_owned()
}

/// Sync commit / apply response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncApplyResponse {
    pub new_revision: u64,
    pub applied_count: usize,
    pub skipped_count: usize,
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub promoted_uploads: Vec<Uuid>,
}

/// Orphan staging GC request (`POST /api/v1/sync/gc`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncGcRequest {
    /// Remove unpromoted staging uploads older than this many seconds (default 3600).
    #[serde(default)]
    pub max_age_secs: Option<u64>,
}

/// Orphan staging GC response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncGcResponse {
    pub removed_uploads: Vec<Uuid>,
    pub reclaimed_bytes: u64,
}

/// Offline bundle export request (`POST /api/v1/sync/export-bundle` / `/offline-bundle/export`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ExportBundleRequest {
    #[serde(default)]
    pub workspace_ids: Option<Vec<String>>,
}

/// Sync execution audit entry (`GET /api/v1/sync/history`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SyncHistoryEntryDto {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub target_instance: String,
    pub direction: String,
    pub base_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_revision: Option<u64>,
    pub item_count: usize,
    pub status: String,
    pub actor: String,
}

/* -------------------------------------------------------------------------- */
/* Snapshots & Legacy GeoServer Migration                                     */
/* -------------------------------------------------------------------------- */

/// Snapshot import report (`POST /api/v1/snapshots/import`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SnapshotImportReportDto {
    pub dry_run: bool,
    pub added: usize,
    pub updated: usize,
    pub conflicts: Vec<String>,
    pub warnings: Vec<String>,
}

/// Legacy GeoServer migration request (`POST /api/v1/migration/{geoserver,legacy-geoserver}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MigrationRequestDto {
    pub source_data_dir: String,
    #[serde(default)]
    pub master_password: Option<String>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
    #[serde(default)]
    pub path_remappings: Option<BTreeMap<String, String>>,
}

/// Warning/error item inside [`MigrationReportDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MigrationMessageItem {
    pub item: String,
    pub message: String,
}

/// Unsupported feature item inside [`MigrationReportDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MigrationUnsupportedItem {
    pub item: String,
    pub reason: String,
}

/// Migration report DTO matching `MigrationReport` in `ui/src/api/types.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MigrationReportDto {
    pub dry_run: bool,
    pub migrated_counts: BTreeMap<String, usize>,
    pub warnings: Vec<MigrationMessageItem>,
    pub unsupported: Vec<MigrationUnsupportedItem>,
    pub errors: Vec<MigrationMessageItem>,
}
