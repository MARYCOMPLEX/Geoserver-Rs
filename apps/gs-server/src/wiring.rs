//! Full cross-crate runtime wiring for GeoServer-RS (`apps/gs-server`).
//!
//! Assembles every concrete subsystem into one integrated live server:
//! - Persistence: `gs-catalog::SqliteCatalogRepo` (25-table SQLite WAL + AES-256-GCM) with
//!   optional read-only wrapper in `--safe-mode`, or `gs-admin-api::InMemoryCatalogRepository`
//! - Resource pooling: `gs-catalog::ResourcePool` + event-driven precision invalidation
//! - Data drivers: `gs-stores` built-ins + optional `gs-store-gdal`
//! - CRS: `gs-crs::OfflineCrsRegistry` (357 embedded CRSs + `<data_dir>/user_projections`)
//! - Filters: `gs-cql2::DefaultFilterEngine`
//! - Styling: `gs-style::UnifiedStyleCompiler` (SLD 1.0 / SE 1.1 / MapLibre v8)
//! - Rendering: `gs-render::DefaultMapRenderer` + `FontRegistry` (`<data_dir>/fonts`) + `IconCache`
//! - Tile Cache: `gs-tilecache::DefaultTileCacheEngine` (L1 moka + L2 local-fs/in-memory) + event invalidation
//! - Security: `gs-security::DefaultAclEngine` + `DefaultOutboundUrlGuard` + OGC auth principal extraction
//! - Migrator: `gs-migrator::DataDirMigrator`
//! - Protocols: `gs-admin-api::AdminState`, `gs-ows::OwsAppState`, `gs-ogcapi::OgcApiAppState`

use crate::config::ServerConfig;
use crate::router::{register_workspace_modules, ExtensionHooks};
use crate::security::verify_bearer_token;
use argon2::{Argon2, PasswordHash, PasswordVerifier};
use async_trait::async_trait;
use axum::extract::{Request, State};
use axum::http::header;
use axum::middleware::Next;
use axum::response::Response;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::{DateTime, Utc};
use gs_admin_api::dto::{AclRuleDto, RoleInfoDto, ServiceConfigDto};
use gs_admin_api::state::StoredUser;
use gs_admin_api::{AdminConfig, AdminState, InMemoryCatalogRepository};
use gs_catalog::{
    CatalogBatch, CatalogEngine, CatalogMutation, CatalogRepository, CatalogSnapshot,
    GlobalSettings, LayerGroupInfo, LayerInfo, PersistedSecurityRole, PersistedSecurityUser,
    ResourceInfo, ResourcePool, ServiceConfig, ServiceType, SqliteCatalogRepo, SqliteRepoConfig,
    StoreInfo, StyleInfo, WorkspaceInfo,
};
use gs_cql2::{DefaultFilterEngine, FilterEngine};
use gs_crs::{CrsRegistry, OfflineCrsRegistry};
use gs_kernel::{
    AuthMethod, BackgroundTaskRegistry, EventBus, GsError, GsResult, HealthRegistry, HealthStatus,
    KeyRing, LayerGroupId, LayerId, MasterKey, MemoryBudget, ModuleRegistry, RequestContext,
    ResourceId, RuntimeMode, SecretString, SecurityPrincipal, ShutdownCoordinator, StoreId,
    StyleId, UserId, WorkspaceId, ENC_V1_PREFIX, ENC_V2_PREFIX,
};
use gs_migrator::DataDirMigrator;
use gs_ogcapi::{OgcApiAppState, OgcApiConfig, StoreResolver};
use gs_ows::{
    OwsAppState, OwsDataProvider, OwsGlobalConfig, ServiceProviderMetadata,
};
use gs_render::{
    DefaultMapRenderer, FontRegistry, IconCache, LayerDataSource, MapRenderer, RenderDataProvider,
};
use gs_security::{
    AccessMode, AclEffect, AclEngine, AclRule, AclTarget, AnonymousPolicy, CatalogMode,
    CompiledAclIndex, DefaultAclEngine, DefaultOutboundUrlGuard, OutboundUrlGuard, RoleHierarchy,
};
use gs_store_api::{CoverageReader, StoreFactoryRegistry, StoreHandle, TileSource, VectorStore};
use gs_store_gdal::GdalExtensionConfig;
use gs_style::{StyleCompiler, UnifiedStyleCompiler};
use gs_tilecache::{
    DefaultTileCacheEngine, MapRendererTileDelegate, ObjectStoreTileBackend, TileBlobStore,
    TileCacheEngine, TilePathLayout,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use uuid::Uuid;

/// Normalize Admin UI store kind aliases into canonical `gs-stores` factory identifiers.
#[must_use]
pub fn canonical_store_type_alias(raw: &str) -> String {
    match raw.trim().to_ascii_uppercase().as_str() {
        "SHP" | "SHAPEFILE" => "shapefile".to_owned(),
        "GPKG" | "GEOPACKAGE" => "gpkg".to_owned(),
        "FGB" | "FLATGEOBUF" => "flatgeobuf".to_owned(),
        "PARQUET" | "GEOPARQUET" => "geoparquet".to_owned(),
        "GEOJSON" => "geojson".to_owned(),
        "POSTGIS" | "POSTGRES" | "POSTGRESQL" => "postgis".to_owned(),
        "GEOTIFF" | "TIFF" | "COG" => "geotiff".to_owned(),
        "WORLDIMAGE" | "WORLDFILE" => "worldfile".to_owned(),
        "IMAGE_MOSAIC" | "IMAGEMOSAIC" | "MOSAIC" => "mosaic".to_owned(),
        "PMTILES" => "pmtiles".to_owned(),
        "MBTILES" => "mbtiles".to_owned(),
        "WMS_CASCADE" | "CASCADING_WMS" | "WMS" => "wms".to_owned(),
        "WMTS_CASCADE" | "CASCADING_WMTS" | "WMTS" => "wmts".to_owned(),
        "WFS_CASCADE" | "CASCADING_WFS" | "WFS" => "wfs".to_owned(),
        "REMOTE_XYZ" | "XYZ" => "xyz".to_owned(),
        other => other.to_ascii_lowercase(),
    }
}

/// Load or create the AES-256-GCM [`MasterKey`] used to encrypt store credentials at rest.
///
/// Precedence:
/// 1. `GS_MASTER_KEY` / `GEOSERVER_RS_MASTER_KEY` environment variable
/// 2. `<data_dir>/master.key` file on disk
/// 3. Fresh CSPRNG key persisted to `<data_dir>/master.key` (when writable and not `--safe-mode`)
pub fn load_or_create_master_key(config: &ServerConfig) -> GsResult<MasterKey> {
    for env_var in ["GS_MASTER_KEY", "GEOSERVER_RS_MASTER_KEY"] {
        if let Ok(raw) = std::env::var(env_var) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                if let Ok(key) = MasterKey::parse_encoded("primary", trimmed) {
                    return Ok(key);
                }
                return Ok(MasterKey::derive_from_passphrase("primary", trimmed));
            }
        }
    }

    let key_file = config.data_dir.join("master.key");
    if key_file.is_file() {
        if let Ok(raw) = fs::read_to_string(&key_file) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                if let Ok(key) = MasterKey::parse_encoded("primary", trimmed) {
                    return Ok(key);
                }
                return Ok(MasterKey::derive_from_passphrase("primary", trimmed));
            }
        }
    }

    let key = MasterKey::generate("primary");
    if !config.safe_mode && config.data_dir.is_dir() {
        let hex_key = key.to_hex();
        let _ = fs::write(&key_file, hex_key.expose_secret());
    }
    Ok(key)
}

/// Read-only [`CatalogRepository`] wrapper enforcing `--safe-mode` immutability (`DSK-31`).
pub struct ReadOnlyCatalogRepo {
    inner: Arc<dyn CatalogRepository>,
}

impl std::fmt::Debug for ReadOnlyCatalogRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadOnlyCatalogRepo").finish()
    }
}

impl ReadOnlyCatalogRepo {
    #[must_use]
    pub fn new(inner: Arc<dyn CatalogRepository>) -> Self {
        Self { inner }
    }

    fn err_read_only() -> GsError {
        GsError::Forbidden {
            message: "catalog is read-only in --safe-mode (DSK-31)".to_owned(),
        }
    }
}

#[async_trait]
impl CatalogRepository for ReadOnlyCatalogRepo {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot> {
        self.inner.load_full_snapshot().await
    }

    async fn current_revision(&self) -> GsResult<u64> {
        self.inner.current_revision().await
    }

    async fn upsert_workspace(&self, _ctx: &RequestContext, _ws: &WorkspaceInfo) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn delete_workspace(&self, _ctx: &RequestContext, _id: WorkspaceId) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_store(&self, _ctx: &RequestContext, _store: &StoreInfo) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn delete_store(&self, _ctx: &RequestContext, _id: StoreId) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_resource(&self, _ctx: &RequestContext, _res: &ResourceInfo) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn delete_resource(&self, _ctx: &RequestContext, _id: ResourceId) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_layer(&self, _ctx: &RequestContext, _layer: &LayerInfo) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn delete_layer(&self, _ctx: &RequestContext, _id: LayerId) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_layer_group(
        &self,
        _ctx: &RequestContext,
        _group: &LayerGroupInfo,
    ) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn delete_layer_group(
        &self,
        _ctx: &RequestContext,
        _id: LayerGroupId,
    ) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_style(&self, _ctx: &RequestContext, _style: &StyleInfo) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn delete_style(&self, _ctx: &RequestContext, _id: StyleId) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn apply_batch(
        &self,
        _ctx: &RequestContext,
        _mutations: &[CatalogMutation],
        _base_revision: Option<u64>,
    ) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_service_config(
        &self,
        _ctx: &RequestContext,
        _config: &ServiceConfig,
    ) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn delete_service_config(
        &self,
        _ctx: &RequestContext,
        _workspace_id: Option<WorkspaceId>,
        _service_type: ServiceType,
    ) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_global_settings(
        &self,
        _ctx: &RequestContext,
        _settings: &GlobalSettings,
    ) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_acl_rule(&self, _ctx: &RequestContext, _rule: &AclRule) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_security_role(
        &self,
        _ctx: &RequestContext,
        _role: &PersistedSecurityRole,
    ) -> GsResult<u64> {
        Err(Self::err_read_only())
    }

    async fn upsert_security_user(
        &self,
        _ctx: &RequestContext,
        _user: &PersistedSecurityUser,
    ) -> GsResult<u64> {
        Err(Self::err_read_only())
    }
}

/// Recursively decrypt any inline `enc:v1:...` / `enc:v2:...` secret strings in store params.
fn decrypt_store_params_for_open(ring: &KeyRing, params: &Value) -> Value {
    match params {
        Value::String(s)
            if s.starts_with(ENC_V1_PREFIX) || s.starts_with(ENC_V2_PREFIX) =>
        {
            match ring.decrypt(s) {
                Ok(plain) => match String::from_utf8(plain.expose_secret().to_vec()) {
                    Ok(decoded) => Value::String(decoded),
                    Err(_) => Value::String(s.clone()),
                },
                Err(_) => Value::String(s.clone()),
            }
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), decrypt_store_params_for_open(ring, v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| decrypt_store_params_for_open(ring, v))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Unified runtime data provider bridging `CatalogEngine` + `ResourcePool` + `StoreFactoryRegistry`
/// + `AclEngine` into `gs-render`, `gs-ows`, and `gs-ogcapi`.
pub struct LiveDataProvider {
    catalog: Arc<CatalogEngine>,
    pool: Arc<ResourcePool>,
    store_registry: Arc<StoreFactoryRegistry>,
    acl_engine: Arc<dyn AclEngine>,
    key_ring: Arc<RwLock<KeyRing>>,
}

impl std::fmt::Debug for LiveDataProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveDataProvider")
            .field("pool", &self.pool)
            .finish()
    }
}

impl LiveDataProvider {
    #[must_use]
    pub fn new(
        catalog: Arc<CatalogEngine>,
        pool: Arc<ResourcePool>,
        store_registry: Arc<StoreFactoryRegistry>,
        acl_engine: Arc<dyn AclEngine>,
        key_ring: Arc<RwLock<KeyRing>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            catalog,
            pool,
            store_registry,
            acl_engine,
            key_ring,
        })
    }

    async fn open_store(&self, ctx: &RequestContext, store: &StoreInfo) -> GsResult<StoreHandle> {
        let mut normalized = store.clone();
        normalized.store_type = canonical_store_type_alias(&store.store_type);
        if let Ok(ring) = self.key_ring.read() {
            normalized.connection_params =
                decrypt_store_params_for_open(&ring, &store.connection_params);
        }
        self.pool
            .get_or_open_store(ctx, &normalized, &self.store_registry)
            .await
    }
}

#[async_trait]
impl StoreResolver for LiveDataProvider {
    async fn resolve_store(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
    ) -> GsResult<StoreHandle> {
        self.open_store(ctx, store).await
    }
}

#[async_trait]
impl OwsDataProvider for LiveDataProvider {
    async fn vector_store(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
    ) -> GsResult<Arc<dyn VectorStore>> {
        match self.open_store(ctx, store).await? {
            StoreHandle::Vector(vs) => Ok(vs),
            other => Err(GsError::Store {
                message: format!(
                    "store '{}' is not a vector store (got {other:?})",
                    store.name
                ),
            }),
        }
    }

    async fn coverage_reader(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
        _resource: &ResourceInfo,
    ) -> GsResult<Arc<dyn CoverageReader>> {
        match self.open_store(ctx, store).await? {
            StoreHandle::Raster(reader) => Ok(reader),
            other => Err(GsError::Store {
                message: format!(
                    "store '{}' is not a raster coverage store (got {other:?})",
                    store.name
                ),
            }),
        }
    }

    async fn tile_source(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
        _resource: &ResourceInfo,
    ) -> GsResult<Option<Arc<dyn TileSource>>> {
        match self.open_store(ctx, store).await? {
            StoreHandle::Tile(ts) => Ok(Some(ts)),
            _ => Ok(None),
        }
    }
}

#[async_trait]
impl RenderDataProvider for LiveDataProvider {
    async fn resolve_layer(
        &self,
        ctx: &RequestContext,
        layer_id: LayerId,
    ) -> GsResult<LayerDataSource> {
        let snap = self.catalog.snapshot();
        let layer = snap
            .layers_by_id
            .get(&layer_id)
            .ok_or_else(|| GsError::not_found("layer", layer_id.to_string()))?;
        let resource = snap
            .resources_by_id
            .get(&layer.resource_id)
            .ok_or_else(|| GsError::not_found("resource", layer.resource_id.to_string()))?;
        let store = snap
            .stores_by_id
            .get(&resource.store_id)
            .ok_or_else(|| GsError::not_found("store", resource.store_id.to_string()))?;
        let ws_name = snap
            .workspaces_by_id
            .get(&layer.workspace_id)
            .map(|w| w.name.as_str())
            .unwrap_or("");

        // Evaluate spatial ACL fence (`AllowedArea`) so both vector and raster rendering
        // enforce geometric clipping / alpha masking (`ACL-09`, `RRND-11`).
        let target = AclTarget {
            workspace: ws_name.to_owned(),
            layer: layer.name.clone(),
            service: "WMS".to_owned(),
            operation: "GetMap".to_owned(),
        };
        let acl_clip_geometry = self
            .acl_engine
            .evaluate(&snap.acl_index, ctx, &target, AccessMode::Read)
            .ok()
            .and_then(|dec| dec.allowed_area);

        let handle = self.open_store(ctx, store).await?;
        let qualified_name = if ws_name.is_empty() {
            layer.name.clone()
        } else {
            format!("{ws_name}:{}", layer.name)
        };

        match handle {
            StoreHandle::Vector(vs) => Ok(LayerDataSource::VectorStore {
                layer_name: qualified_name,
                native_name: resource.native_name.clone(),
                store: vs,
                acl_clip_geometry,
            }),
            StoreHandle::Raster(reader) => Ok(LayerDataSource::Coverage {
                layer_name: qualified_name,
                reader,
                acl_clip_geometry,
            }),
            StoreHandle::Tile(_) => Err(GsError::UnsupportedOperation {
                operation: "render_layer".to_owned(),
                message: format!(
                    "layer '{}' is backed by a pre-tiled TileSource and should be served via WMTS/XYZ/OGC API Tiles",
                    layer.name
                ),
            }),
        }
    }
}

/// Hydrate [`AdminState::users`] from the SQLite `security_users` table on startup so
/// bootstrapped/persisted admin & custom users can log in immediately (`AUTH-02`, `AUTH-03`).
pub async fn load_sqlite_users_into_admin_state(
    pool: &SqlitePool,
    admin_state: &AdminState,
) -> GsResult<usize> {
    let rows = sqlx::query(
        "SELECT id, username, password_hash, enabled, attributes_json, created_at \
         FROM security_users ORDER BY username ASC",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| GsError::Store {
        message: format!("failed loading security_users from SQLite: {e}"),
    })?;

    let mut count = 0usize;
    let mut users_map = admin_state.users.write();
    for row in rows {
        let id_str: String = row.get("id");
        let username: String = row.get("username");
        let password_hash: String = row.get("password_hash");
        let enabled: i64 = row.get("enabled");
        let attrs_raw: String = row.get("attributes_json");
        let created_raw: String = row.get("created_at");

        let user_id = Uuid::parse_str(&id_str)
            .map(UserId::from)
            .unwrap_or_else(|_| UserId::new());
        let created_at = DateTime::parse_from_rfc3339(&created_raw)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(|_| Utc::now());

        let attrs: Value = serde_json::from_str(&attrs_raw).unwrap_or(Value::Null);
        let mut roles: Vec<String> = attrs
            .get("roles")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if roles.is_empty() {
            if username == "admin" {
                roles = vec![
                    SecurityPrincipal::ROLE_ADMIN.to_owned(),
                    SecurityPrincipal::ROLE_AUTHENTICATED.to_owned(),
                ];
            } else {
                roles = vec![SecurityPrincipal::ROLE_AUTHENTICATED.to_owned()];
            }
        } else {
            // Map legacy GeoServer ADMIN role to GeoServer-RS ROLE_ADMINISTRATOR seamlessly.
            if roles.iter().any(|r| r.eq_ignore_ascii_case("ADMIN"))
                && !roles.iter().any(|r| r == SecurityPrincipal::ROLE_ADMIN)
            {
                roles.push(SecurityPrincipal::ROLE_ADMIN.to_owned());
            }
            if !roles
                .iter()
                .any(|r| r == SecurityPrincipal::ROLE_AUTHENTICATED)
            {
                roles.push(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
            }
        }
        let groups: Vec<String> = attrs
            .get("groups")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        let stored = StoredUser {
            id: user_id,
            username,
            password_hash,
            enabled: enabled != 0,
            roles,
            groups,
            totp_enabled: false,
            last_login_at: None,
            created_at,
        };
        users_map.insert(stored.id.to_string(), stored);
        count += 1;
    }

    Ok(count)
}

/// Load persisted `security_roles` from SQLite into `AdminState.roles` while preserving system roles.
async fn load_sqlite_roles_into_admin_state(
    pool: &SqlitePool,
    admin_state: &AdminState,
) -> GsResult<usize> {
    let rows = sqlx::query(
        "SELECT id, name, parent_role_id, description FROM security_roles ORDER BY name ASC",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| GsError::Store {
        message: format!("failed loading security_roles from SQLite: {e}"),
    })?;

    let mut name_by_id = std::collections::BTreeMap::new();
    let mut raw_rows = Vec::with_capacity(rows.len());
    for row in rows {
        let id: String = row.get("id");
        let name: String = row.get("name");
        let parent_id: Option<String> = row.get("parent_role_id");
        let description: Option<String> = row.get("description");
        name_by_id.insert(id.clone(), name.clone());
        raw_rows.push((id, name, parent_id, description));
    }

    let mut count = 0usize;
    let mut roles_map = admin_state.roles.write();
    for (id, name, parent_id, description) in raw_rows {
        let already_exists = roles_map
            .values()
            .any(|existing| existing.name.eq_ignore_ascii_case(&name));
        if already_exists {
            continue;
        }
        let parent_role = parent_id.and_then(|pid| name_by_id.get(&pid).cloned());
        roles_map.insert(
            id.clone(),
            RoleInfoDto {
                id,
                name,
                parent_role,
                description,
                system_role: false,
            },
        );
        count += 1;
    }

    Ok(count)
}

fn core_acl_rule_to_dto(rule: &AclRule) -> AclRuleDto {
    let access_mode = match rule.effect {
        AclEffect::Deny => "DENY".to_owned(),
        AclEffect::Allow => "ALLOW".to_owned(),
    };
    let catalog_mode = match rule.catalog_mode {
        CatalogMode::Hide => "HIDE".to_owned(),
        CatalogMode::Mixed => "MIXED".to_owned(),
        CatalogMode::Challenge => "CHALLENGE".to_owned(),
    };
    AclRuleDto {
        id: rule.id.to_string(),
        priority: rule.priority,
        enabled: true,
        description: None,
        role_match: rule.role_match.clone(),
        user_match: rule.user_match.clone(),
        ip_cidr: rule.ip_range.map(|ip| ip.to_string()),
        service_match: rule.service_match.clone(),
        operation_match: rule.operation_match.clone(),
        workspace_match: rule.workspace_match.clone(),
        layer_match: rule.layer_match.clone(),
        access_mode,
        catalog_mode,
        cql2_filter: rule.cql2_filter.clone(),
        write_cql2_filter: None,
        allowed_attributes: rule.allowed_attributes.clone(),
        allowed_area_wkt: None,
        allowed_area_crs: rule.allowed_area_crs.as_ref().map(ToString::to_string),
    }
}

/// Hydrate persisted ACL rules, service configs, and global settings from `CatalogSnapshot`
/// into `AdminState` so `/api/v1/security/acl`, `/api/v1/services`, and `/api/v1/settings`
/// reflect migrated and persisted database state immediately on boot.
fn hydrate_admin_state_from_snapshot(snapshot: &CatalogSnapshot, admin_state: &AdminState) {
    if !snapshot.acl_index.rules.is_empty() {
        let dtos: Vec<AclRuleDto> = snapshot
            .acl_index
            .rules
            .iter()
            .map(core_acl_rule_to_dto)
            .collect();
        *admin_state.acl_rules.write() = dtos;
    }

    if !snapshot.service_configs.is_empty() {
        let mut svc_map = admin_state.services.write();
        for ((ws_id, svc_type), cfg) in &snapshot.service_configs {
            let ws_key = ws_id.map(|id| id.to_string());
            let svc_name = svc_type.as_str().to_owned();
            svc_map.insert(
                (ws_key.clone(), svc_name.clone()),
                ServiceConfigDto {
                    workspace_id: ws_key,
                    service_type: svc_name.clone(),
                    enabled: cfg.enabled,
                    title: cfg
                        .title
                        .clone()
                        .unwrap_or_else(|| format!("GeoServer-RS {svc_name}")),
                    abstract_text: cfg.abstract_text.clone(),
                    cite_compliant: cfg.cite_compliant,
                    max_features: cfg.max_features,
                    max_rendering_time_secs: cfg.max_rendering_time_ms.map(|ms| ms / 1000),
                    max_rendering_memory_mb: cfg
                        .max_rendering_memory_bytes
                        .map(|b| b / (1024 * 1024)),
                    srs_allowlist: (!cfg.srs_allowlist.is_empty())
                        .then(|| cfg.srs_allowlist.clone()),
                    settings: cfg.extra.clone(),
                },
            );
        }
    }

    let gs = &snapshot.global_settings;
    let mut settings = admin_state.settings.write();
    if gs.proxy_base_url.is_some() {
        settings.proxy_base_url = gs.proxy_base_url.clone();
    }
    if gs.contact.organization.is_some() {
        settings.contact_organization = gs.contact.organization.clone();
    }
    if gs.contact.person.is_some() {
        settings.contact_person = gs.contact.person.clone();
    }
    if gs.contact.email.is_some() {
        settings.contact_email = gs.contact.email.clone();
    }
    if !gs.charset.trim().is_empty() {
        settings.charset = gs.charset.clone();
    }
    settings.num_decimals = u32::from(gs.num_decimals);
    settings.verbose_exceptions = gs.verbose_exceptions;
    if !gs.default_locale.trim().is_empty() {
        settings.default_language = gs.default_locale.clone();
    }
}

/// Shared state for OGC principal extraction middleware on `/geoserver/*`.
#[derive(Clone)]
pub struct OgcAuthState {
    pub admin_state: Arc<AdminState>,
    pub session_token: Option<SecretString>,
    pub mode: RuntimeMode,
}

impl std::fmt::Debug for OgcAuthState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OgcAuthState")
            .field("mode", &self.mode)
            .field("has_session_token", &self.session_token.is_some())
            .finish()
    }
}

/// Extract authenticated [`SecurityPrincipal`] (Desktop Bearer token, HS256 JWT, `X-API-Key`,
/// or HTTP Basic) on `/geoserver/*` endpoints and attach updated [`RequestContext`] (both
/// `Arc<RequestContext>` for `gs-ows` and unwrapped `RequestContext` for `gs-ogcapi`) plus
/// [`gs_ows::InjectedPrincipal`].
///
/// Unauthenticated requests remain `SecurityPrincipal::anonymous()` so public read-only
/// OGC services work normally while ACL rules & WFS-T write gates enforce permissions.
pub async fn ogc_principal_extraction_middleware(
    State(state): State<OgcAuthState>,
    mut req: Request,
    next: Next,
) -> Response {
    let resolved_principal = resolve_ogc_principal(&state, req.headers());

    if let Some(existing) = req.extensions().get::<Arc<RequestContext>>().cloned() {
        let mut updated = (*existing).clone();
        if let Some(principal) = resolved_principal {
            let p_arc = Arc::new(principal);
            updated.principal = Arc::clone(&p_arc);
            req.extensions_mut()
                .insert(gs_ows::InjectedPrincipal(p_arc));
        }
        req.extensions_mut().insert(updated.clone());
        req.extensions_mut().insert(Arc::new(updated));
    } else if let Some(principal) = resolved_principal {
        let p_arc = Arc::new(principal.clone());
        let ctx = RequestContext::new(state.mode, principal);
        req.extensions_mut()
            .insert(gs_ows::InjectedPrincipal(p_arc));
        req.extensions_mut().insert(ctx.clone());
        req.extensions_mut().insert(Arc::new(ctx));
    }

    next.run(req).await
}

fn resolve_ogc_principal(
    state: &OgcAuthState,
    headers: &axum::http::HeaderMap,
) -> Option<SecurityPrincipal> {
    // 1. Desktop / system session bearer token
    if let Some(ref expected) = state.session_token {
        if verify_bearer_token(headers, expected) {
            return Some(match state.mode {
                RuntimeMode::DesktopLocal => SecurityPrincipal::desktop_local(),
                RuntimeMode::ServerHeadless => SecurityPrincipal::system(),
            });
        }
    }

    // 2. Authorization header (JWT Bearer or HTTP Basic)
    if let Some(auth_val) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(token) = auth_val
            .strip_prefix("Bearer ")
            .or_else(|| auth_val.strip_prefix("bearer "))
        {
            let token = token.trim();
            if let Ok(claims) = gs_admin_api::verify_jwt(&state.admin_state, token) {
                let user_id = Uuid::parse_str(&claims.sub).ok().map(UserId::from);
                let mut roles: BTreeSet<String> = claims.roles.into_iter().collect();
                roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
                return Some(SecurityPrincipal {
                    user_id,
                    username: claims.username,
                    roles,
                    groups: claims.groups.into_iter().collect(),
                    workspace_admin_of: BTreeSet::new(),
                    auth_method: AuthMethod::JwtBearer,
                    attributes: Default::default(),
                });
            }
        } else if let Some(b64) = auth_val
            .strip_prefix("Basic ")
            .or_else(|| auth_val.strip_prefix("basic "))
        {
            if let Ok(decoded) = BASE64.decode(b64.trim()) {
                if let Ok(pair) = String::from_utf8(decoded) {
                    if let Some((username, password)) = pair.split_once(':') {
                        let candidate = state
                            .admin_state
                            .users
                            .read()
                            .values()
                            .find(|u| u.username == username && u.enabled)
                            .cloned();
                        if let Some(user) = candidate {
                            if let Ok(parsed_hash) = PasswordHash::new(&user.password_hash) {
                                if Argon2::default()
                                    .verify_password(password.as_bytes(), &parsed_hash)
                                    .is_ok()
                                {
                                    let mut roles: BTreeSet<String> =
                                        user.roles.into_iter().collect();
                                    roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
                                    return Some(SecurityPrincipal {
                                        user_id: Some(user.id),
                                        username: user.username,
                                        roles,
                                        groups: user.groups.into_iter().collect(),
                                        workspace_admin_of: BTreeSet::new(),
                                        auth_method: AuthMethod::HttpBasic,
                                        attributes: Default::default(),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 3. X-API-Key header (SHA-256 lookup)
    if let Some(raw_key) = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut hasher = Sha256::new();
        hasher.update(raw_key.as_bytes());
        let digest = hex::encode(hasher.finalize());
        let now = Utc::now();
        let matched = state
            .admin_state
            .api_keys
            .read()
            .values()
            .find(|k| k.key_sha256 == digest && k.expires_at.is_none_or(|exp| exp > now))
            .cloned();
        if let Some(key_rec) = matched {
            let owner = state
                .admin_state
                .users
                .read()
                .values()
                .find(|u| u.username == key_rec.owner_username)
                .cloned();
            let mut roles: BTreeSet<String> = owner
                .as_ref()
                .map(|u| u.roles.iter().cloned().collect())
                .unwrap_or_default();
            if roles.is_empty()
                && key_rec
                    .scopes
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case("admin") || s == "*")
            {
                roles.insert(SecurityPrincipal::ROLE_ADMIN.to_owned());
            }
            roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
            return Some(SecurityPrincipal {
                user_id: owner.as_ref().map(|u| u.id),
                username: key_rec.owner_username,
                roles,
                groups: owner
                    .map(|u| u.groups.into_iter().collect())
                    .unwrap_or_default(),
                workspace_admin_of: BTreeSet::new(),
                auth_method: AuthMethod::ApiKeyHeader,
                attributes: Default::default(),
            });
        }
    }

    None
}

/// Resolve whether default ACL policy allows anonymous reads when no explicit rule matches.
fn resolve_default_acl_allow(config: &ServerConfig) -> bool {
    if let Ok(val) = std::env::var("GS_SECURITY__DEFAULT_ACL_POLICY") {
        let lower = val.trim().to_ascii_lowercase();
        if lower.starts_with("allow") {
            return true;
        }
        if lower.starts_with("deny") {
            return false;
        }
    }
    config.security.allow_anonymous_ogc_read
}

/// Collect configured allowlisted filesystem roots for zero-copy local store registration (`IMP-01`).
fn collect_allowed_local_roots(config: &ServerConfig) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = config.security.local_path_whitelist.clone();
    if let Ok(env_paths) = std::env::var("GS_RUNTIME__ALLOWED_LOCAL_PATHS") {
        for raw in env_paths.split([',', ';']) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                roots.push(PathBuf::from(trimmed));
            }
        }
    }
    if !roots.iter().any(|p| p == &config.data_dir) {
        roots.push(config.data_dir.clone());
    }
    roots
}

/// Bundle of all concrete integrated runtime subsystems returned by [`wire_integrated_runtime`].
pub struct IntegratedRuntime {
    pub shutdown: Arc<ShutdownCoordinator>,
    pub health: Arc<HealthRegistry>,
    pub modules: Arc<ModuleRegistry>,
    pub events: EventBus,
    pub memory_budget: Arc<MemoryBudget>,
    pub tasks: Arc<BackgroundTaskRegistry>,
    pub catalog: Arc<CatalogEngine>,
    pub resource_pool: Arc<ResourcePool>,
    pub store_registry: Arc<StoreFactoryRegistry>,
    pub crs_registry: Arc<dyn CrsRegistry>,
    pub acl_engine: Arc<dyn AclEngine>,
    pub tile_cache: Arc<DefaultTileCacheEngine>,
    pub admin_state: Arc<AdminState>,
    pub ows_state: OwsAppState,
    pub ogcapi_state: Arc<OgcApiAppState>,
}

impl std::fmt::Debug for IntegratedRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntegratedRuntime")
            .field("catalog_revision", &self.catalog.snapshot().revision)
            .field("resource_pool", &self.resource_pool)
            .field("admin_state", &self.admin_state)
            .field("ows_state", &self.ows_state)
            .field("ogcapi_state", &self.ogcapi_state)
            .finish()
    }
}

/// Assemble every concrete GeoServer-RS engine into one live, unified runtime!
pub async fn wire_integrated_runtime(
    config: &Arc<ServerConfig>,
    sqlite_pool: Option<SqlitePool>,
    session_token: Option<SecretString>,
    hooks: &ExtensionHooks,
) -> GsResult<IntegratedRuntime> {
    let layout = config.layout();
    let shutdown = ShutdownCoordinator::new();
    let health = HealthRegistry::new();
    let modules = ModuleRegistry::new();
    let events = EventBus::new(256);
    let memory_budget = MemoryBudget::new(config.max_memory_mb.saturating_mul(1024 * 1024));
    let tasks = BackgroundTaskRegistry::new(shutdown.token());

    // 1. Register built-in pure-Rust stores (+ optional GDAL extension when not in --safe-mode)
    let store_registry = StoreFactoryRegistry::new();
    gs_stores::register_builtin_stores(&store_registry);
    if !config.safe_mode && gs_store_gdal::is_compiled_in() {
        gs_store_gdal::register_gdal_stores(
            &store_registry,
            &GdalExtensionConfig {
                enabled: true,
                ..GdalExtensionConfig::default()
            },
        );
    }

    // 2. Register workspace modules
    register_workspace_modules(&modules, config.safe_mode);

    // 3. MasterKey & shared KeyRing
    let master_key = load_or_create_master_key(config)?;
    let shared_key_ring = Arc::new(RwLock::new(KeyRing::new(master_key.clone())));

    // 4. Persistence repository: real 25-table `gs-catalog::SqliteCatalogRepo` (or InMemory fallback)
    let catalog_backend_name: String;
    let repo: Arc<dyn CatalogRepository> = if sqlite_pool.is_some() {
        if let Some(db_path) = config.sqlite_db_path() {
            catalog_backend_name = "sqlite".to_owned();
            let sqlite_repo =
                SqliteCatalogRepo::open(SqliteRepoConfig::file(&db_path), KeyRing::new(master_key.clone()))
                    .await?;
            let base: Arc<dyn CatalogRepository> = Arc::new(sqlite_repo);
            if config.safe_mode {
                Arc::new(ReadOnlyCatalogRepo::new(base))
            } else {
                base
            }
        } else {
            catalog_backend_name = "memory".to_owned();
            InMemoryCatalogRepository::new()
        }
    } else {
        catalog_backend_name = "memory".to_owned();
        InMemoryCatalogRepository::new()
    };

    let default_acl_allow = resolve_default_acl_allow(config);
    let mut initial_snapshot = repo.load_full_snapshot().await?;
    // Align default ACL fallback policy with ServerConfig while preserving any persisted rules
    let default_catalog_mode = initial_snapshot
        .acl_index
        .rules
        .first()
        .map_or(CatalogMode::Hide, |r| r.catalog_mode);
    initial_snapshot.acl_index = Arc::new(CompiledAclIndex::compile(
        initial_snapshot.acl_index.rules.clone(),
        default_acl_allow,
        default_catalog_mode,
    ));
    let catalog = CatalogEngine::new(initial_snapshot, Arc::clone(&repo), events.clone());

    // 5. Offline CRS registry (357 embedded EPSG entries + `<data_dir>/user_projections`)
    let crs_registry: Arc<dyn CrsRegistry> = if let Some(ref custom) = hooks.crs_registry {
        Arc::clone(custom)
    } else {
        let offline = OfflineCrsRegistry::new();
        if let Err(err) = offline.load_user_projections_dir(&layout.user_projections) {
            tracing::warn!(error = %err, "failed loading custom user_projections");
        }
        Arc::new(offline)
    };

    // 6. CQL2/ECQL/FES filter engine + SLD/MapLibre style compiler + SSRF outbound guard
    let filter_engine: Arc<dyn FilterEngine> = hooks
        .filter_engine
        .clone()
        .unwrap_or_else(|| Arc::new(DefaultFilterEngine::new()));

    let style_compiler: Arc<dyn StyleCompiler> = hooks
        .style_compiler
        .clone()
        .unwrap_or_else(|| Arc::new(UnifiedStyleCompiler::new()));

    let outbound_guard: Arc<dyn OutboundUrlGuard> = hooks
        .outbound_guard
        .clone()
        .unwrap_or_else(|| Arc::new(DefaultOutboundUrlGuard::default()));

    // 7. GeoFence-grade spatial ACL engine
    let acl_engine: Arc<dyn AclEngine> = hooks.acl_engine.clone().unwrap_or_else(|| {
        let anon_policy = if default_acl_allow {
            AnonymousPolicy::AllowReadUnlessDenied
        } else {
            AnonymousPolicy::EvaluateRules
        };
        Arc::new(
            DefaultAclEngine::new(Arc::new(RoleHierarchy::with_builtins()))
                .with_anonymous_policy(anon_policy)
                .with_crs_registry(Arc::clone(&crs_registry))
                .with_filter_engine(Arc::clone(&filter_engine)),
        )
    });

    // 8. ResourcePool + event-driven precision invalidation
    let resource_pool = ResourcePool::default_pool();
    let _pool_events = Arc::clone(&resource_pool).spawn_event_listener(&events, shutdown.token());

    // 9. Unified LiveDataProvider (implements RenderDataProvider, OwsDataProvider, StoreResolver)
    let live_provider = LiveDataProvider::new(
        Arc::clone(&catalog),
        Arc::clone(&resource_pool),
        Arc::clone(&store_registry),
        Arc::clone(&acl_engine),
        Arc::clone(&shared_key_ring),
    );

    // 10. CPU Cartographic MapRenderer + FontRegistry (`<data_dir>/fonts`) + IconCache (`<data_dir>/styles`)
    let map_renderer: Arc<dyn MapRenderer> = if let Some(ref custom) = hooks.renderer {
        Arc::clone(custom)
    } else {
        let fonts = Arc::new(FontRegistry::new());
        let loaded_fonts = fonts.load_font_dir(&layout.fonts);
        if loaded_fonts > 0 {
            tracing::debug!(loaded_fonts, dir = %layout.fonts.display(), "loaded custom fonts");
        }
        let icon_cache = Arc::new(IconCache::default());
        let styles_dir = config.data_dir.join("styles");
        icon_cache.add_search_dir(styles_dir.clone());
        icon_cache.add_search_dir(styles_dir.join("icons"));
        if let Ok(entries) = fs::read_dir(&styles_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    icon_cache.add_search_dir(p);
                }
            }
        }
        icon_cache.add_search_dir(layout.resources.join("styles"));
        icon_cache.add_search_dir(config.data_dir.join("assets").join("icons"));
        Arc::new(
            DefaultMapRenderer::new(Arc::clone(&live_provider) as Arc<dyn RenderDataProvider>)
                .with_fonts(fonts)
                .with_icons(icon_cache)
                .with_memory_budget(Arc::clone(&memory_budget))
                .with_crs_registry(Arc::clone(&crs_registry)),
        )
    };

    // 11. Built-in two-tier TileCacheEngine (L1 moka + L2 local-fs or in-memory) + event invalidation
    let l2_store: Arc<dyn TileBlobStore> = if !config.safe_mode && config.data_dir.is_dir() {
        match ObjectStoreTileBackend::local_fs(&layout.cache, "tiles", TilePathLayout::Xyz, true) {
            Ok(backend) => Arc::new(backend),
            Err(err) => {
                tracing::warn!(error = %err, "falling back to in-memory L2 tile store");
                Arc::new(ObjectStoreTileBackend::in_memory(TilePathLayout::Xyz))
            }
        }
    } else {
        Arc::new(ObjectStoreTileBackend::in_memory(TilePathLayout::Xyz))
    };

    let tile_delegate = Arc::new(
        MapRendererTileDelegate::new(Arc::clone(&map_renderer), Arc::clone(&catalog))
            .with_style_compiler(Arc::clone(&style_compiler)),
    );
    let tile_cache_concrete = Arc::new(
        DefaultTileCacheEngine::builder(tile_delegate)
            .l2_store(l2_store)
            .catalog(Arc::clone(&catalog))
            .crs_registry(Arc::clone(&crs_registry))
            .tasks(Arc::clone(&tasks))
            .events(events.clone())
            .shutdown_token(shutdown.token())
            .build(),
    );
    let _tile_events = tile_cache_concrete.spawn_event_subscriber(&events);

    let tile_cache_dyn: Arc<dyn TileCacheEngine> = hooks
        .tile_cache
        .clone()
        .unwrap_or_else(|| Arc::clone(&tile_cache_concrete) as Arc<dyn TileCacheEngine>);

    // 12. Legacy GeoServer data_dir migrator
    let migrator: Arc<dyn gs_migrator::LegacyMigrator> = Arc::new(
        DataDirMigrator::new()
            .with_target_repository(Arc::clone(&repo), RequestContext::system(config.mode))
            .with_target_data_dir(config.data_dir.clone())
            .with_target_master_key(master_key.clone()),
    );

    // 13. Control-Plane AdminState (`/api/v1/*`)
    let admin_cfg = AdminConfig {
        mode: config.mode,
        safe_mode: config.safe_mode,
        catalog_backend: catalog_backend_name,
        data_dir: config.data_dir.clone(),
        allowed_local_roots: collect_allowed_local_roots(config),
        allowed_hosts: config.security.allowed_hosts.clone(),
        allowed_origins: config.security.allowed_origins.clone(),
        desktop_session_token: session_token.clone(),
        default_acl_allow,
        ..AdminConfig::default()
    };

    let mut admin_state_arc = AdminState::with_catalog(admin_cfg, Arc::clone(&catalog));
    if let Some(admin_mut) = Arc::get_mut(&mut admin_state_arc) {
        admin_mut.tasks = Arc::clone(&tasks);
        admin_mut.modules = Arc::clone(&modules);
        admin_mut.health = Arc::clone(&health);
        admin_mut.shutdown = Arc::clone(&shutdown);
        admin_mut.store_factories = Arc::clone(&store_registry);
        admin_mut.style_compiler = Some(Arc::clone(&style_compiler));
        admin_mut.crs_registry = Some(Arc::clone(&crs_registry));
        admin_mut.map_renderer = Some(Arc::clone(&map_renderer));
        admin_mut.tile_cache = Some(Arc::clone(&tile_cache_dyn));
        admin_mut.acl_engine = Some(Arc::clone(&acl_engine));
        admin_mut.migrator = Some(migrator);
        admin_mut.outbound_url_guard = Some(Arc::clone(&outbound_guard));
        *admin_mut.key_ring.write() = KeyRing::new(master_key);
    }

    // Hydrate persisted SQLite users & roles into AdminState so admin login and RBAC UI work immediately
    if let Some(ref pool) = sqlite_pool {
        if let Err(err) = load_sqlite_users_into_admin_state(pool, &admin_state_arc).await {
            tracing::warn!(error = %err, "failed loading SQLite security_users into AdminState");
        }
        if let Err(err) = load_sqlite_roles_into_admin_state(pool, &admin_state_arc).await {
            tracing::warn!(error = %err, "failed loading SQLite security_roles into AdminState");
        }
    }

    // Hydrate persisted ACL rules, service configs, and global settings from the loaded CatalogSnapshot
    hydrate_admin_state_from_snapshot(&catalog.snapshot(), &admin_state_arc);
    let _ = CatalogBatch::new(); // keep batch import reachable for future batch wiring

    // 14. Classic OWS state (`/geoserver/{ows,wms,wfs,wcs,gwc/service/wmts,tiles,...}`)
    let mut ows_cfg = OwsGlobalConfig {
        runtime_mode: config.mode,
        proxy_base_url: config.proxy_base_url.clone(),
        trust_forwarded_headers: !config.trusted_proxies.is_empty(),
        cite_strict: config.global.cite_strict,
        provider: ServiceProviderMetadata {
            provider_name: config.global.contact_organization.clone(),
            contact_email: config.global.contact_email.clone(),
            ..ServiceProviderMetadata::default()
        },
        ..OwsGlobalConfig::default()
    };
    if let Some(wms_svc) = ows_cfg.global_services.get_mut("WMS") {
        wms_svc.verbose_exceptions = config.global.verbose_exceptions;
    }
    if let Some(wfs_svc) = ows_cfg.global_services.get_mut("WFS") {
        wfs_svc.verbose_exceptions = config.global.verbose_exceptions;
    }
    if let Some(wcs_svc) = ows_cfg.global_services.get_mut("WCS") {
        wcs_svc.verbose_exceptions = config.global.verbose_exceptions;
    }

    let ows_state = OwsAppState::new(
        Arc::clone(&catalog) as Arc<dyn gs_ows::CatalogSnapshotProvider>,
        Arc::clone(&live_provider) as Arc<dyn OwsDataProvider>,
        Arc::clone(&map_renderer),
        events.clone(),
    )
    .with_tile_cache(Arc::clone(&tile_cache_dyn))
    .with_acl_engine(Arc::clone(&acl_engine))
    .with_filter_engine(Arc::clone(&filter_engine))
    .with_crs_registry(Arc::clone(&crs_registry))
    .with_style_compiler(Arc::clone(&style_compiler))
    .with_url_guard(Arc::clone(&outbound_guard))
    .with_memory_budget(Arc::clone(&memory_budget))
    .with_config(ows_cfg);

    // 15. Modern OGC API suite state (`/geoserver/ogc/{features,tiles,maps,styles,coverages,processes}/v1`)
    let ogcapi_cfg = OgcApiConfig {
        base_url: config.proxy_base_url.clone(),
        ..OgcApiConfig::default()
    };
    let ogcapi_state = OgcApiAppState::builder(
        Arc::clone(&catalog),
        Arc::clone(&live_provider) as Arc<dyn StoreResolver>,
    )
    .tasks(Arc::clone(&tasks))
    .memory_budget(Arc::clone(&memory_budget))
    .acl(Arc::clone(&acl_engine))
    .filter_engine(Arc::clone(&filter_engine))
    .crs_registry(Arc::clone(&crs_registry))
    .style_compiler(Arc::clone(&style_compiler))
    .renderer(Arc::clone(&map_renderer))
    .tile_cache(Arc::clone(&tile_cache_dyn))
    .config(ogcapi_cfg)
    .build();

    // Update component health probes
    health.set_component(
        "catalog",
        HealthStatus::Healthy,
        Some(if config.safe_mode {
            "read-only safe mode".to_owned()
        } else {
            "ready".to_owned()
        }),
    );
    health.set_component("crs_registry", HealthStatus::Healthy, None);
    health.set_component("renderer", HealthStatus::Healthy, None);
    health.set_component("tile_cache", HealthStatus::Healthy, None);

    Ok(IntegratedRuntime {
        shutdown,
        health,
        modules,
        events,
        memory_budget,
        tasks,
        catalog,
        resource_pool,
        store_registry,
        crs_registry,
        acl_engine,
        tile_cache: tile_cache_concrete,
        admin_state: admin_state_arc,
        ows_state,
        ogcapi_state,
    })
}
