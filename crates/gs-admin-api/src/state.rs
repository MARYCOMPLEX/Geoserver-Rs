//! Shared control-plane state, in-memory fallback catalog repository, secret encryption,
//! observability metrics tracking, and bounded idempotency/upload/staging stores.

use crate::dto::{
    AclRuleDto, ApiKeyInfoDto, AttributionInfoDto, AuditRecordDto, AuthProviderConfigDto,
    BoundingBoxDto, CatalogSseEventDto, DimensionConfigDto, GlobalSettingsDto, GridSetInfoDto,
    GroupInfoDto, LiveRequestEventDto, LogEntryDto, MetadataLinkDto, MetricsSummaryDto,
    ModuleStatusDto, RoleInfoDto, ServiceConfigDto, StyleVersionDto, SyncHistoryEntryDto,
    TileCacheStatsDto, TileLayerConfigDto, UserInfoDto,
};
use crate::error::{ApiError, ApiResult};
use crate::pagination::sha256_hex;
use crate::AuditLogEntry;
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use compact_str::CompactString;
use dashmap::DashMap;
use gs_catalog::{
    CatalogEngine, CatalogRepository, CatalogSnapshot, LayerGroupInfo, LayerInfo, PublishedRef,
    ResourceInfo, StoreInfo, StyleInfo, WorkspaceInfo,
};
use gs_crs::CrsRegistry;
use gs_kernel::{
    BBox2D, BackgroundTaskRegistry, CatalogEvent, EventBus, EventEnvelope, GsError, GsResult,
    HealthRegistry, HealthStatus, KeyRing, LayerGroupId, LayerId, MasterKey, ModuleCategory,
    ModuleRegistry, ModuleStatus, RequestContext, ResourceId, RoleId, RuleId, RuntimeMode,
    SecretString, ShutdownCoordinator, StoreId, StyleId, UserId, WorkspaceId, REDACTED_MARKER,
};
use gs_migrator::LegacyMigrator;
use gs_render::MapRenderer;
use gs_security::{
    AccessMode, AclEffect, AclEngine, AclRule as CoreAclRule, CatalogMode, CompiledAclIndex,
    OutboundUrlGuard,
};
use gs_store_api::StoreFactoryRegistry;
use gs_style::StyleCompiler;
use gs_tilecache::TileCacheEngine;
use http::StatusCode;
use ipnet::IpNet;
use parking_lot::RwLock;
use rand::rngs::OsRng;
use rand::RngCore;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::broadcast;
use uuid::Uuid;

/// Keys automatically recognized as write-only secrets inside store or provider JSON (`SEC-12`).
pub const SECRET_PARAM_KEYS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "secret_key",
    "access_key",
    "client_secret",
    "api_key",
    "token",
    "bearer_token",
    "private_key",
    "passphrase",
    "master_password",
    "auth_token",
];

/// Returns `true` if a JSON parameter key holds sensitive secret material.
#[must_use]
pub fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SECRET_PARAM_KEYS
        .iter()
        .any(|k| lower == *k || lower.ends_with(&format!("_{k}")))
}

/// Configuration for [`AdminState`].
#[derive(Debug, Clone)]
pub struct AdminConfig {
    pub mode: RuntimeMode,
    pub safe_mode: bool,
    pub catalog_backend: String,
    pub data_dir: PathBuf,
    /// Explicitly allowlisted filesystem roots for local zero-copy registration & migration (`SEC-08`).
    pub allowed_local_roots: Vec<PathBuf>,
    /// Allowed `Host` header values (defaults to loopback in `DesktopLocal`).
    pub allowed_hosts: Vec<String>,
    /// Additional allowed `Origin` values (in addition to loopback / Tauri origins in `DesktopLocal`).
    pub allowed_origins: Vec<String>,
    /// Desktop sidecar session bearer token handed via stdin (`B3`, `DSK-04`).
    pub desktop_session_token: Option<SecretString>,
    /// HMAC-SHA256 secret used to sign & verify admin JWTs (`AUTH-06`).
    pub jwt_secret: SecretString,
    /// JWT expiration duration in seconds.
    pub jwt_ttl_secs: u64,
    /// Maximum allowed total upload size in bytes (`SEC-09`).
    pub max_upload_bytes: u64,
    /// Maximum uncompressed ZIP extraction size in bytes (`IMP-05`).
    pub max_zip_uncompressed_bytes: u64,
    /// Maximum ZIP entry count (`IMP-05`).
    pub max_zip_entries: usize,
    /// Maximum ZIP expansion ratio (uncompressed / compressed) (`IMP-05`).
    pub max_zip_compression_ratio: u64,
    /// Maximum single resource file upload size in bytes (`API-15`).
    pub max_resource_file_bytes: u64,
    /// Maximum audit entries retained in memory.
    pub audit_max_entries: usize,
    /// Default ACL decision when no rule matches (`ACL-14`).
    pub default_acl_allow: bool,
    /// Default ACL catalog mode (`HIDE` / `MIXED` / `CHALLENGE`).
    pub default_acl_catalog_mode: String,
    /// Maximum failed logins before temporary lockout (`AUTH-14`).
    pub max_login_failures: u32,
    /// Temporary login lockout duration in seconds (`AUTH-14`).
    pub login_lockout_secs: i64,
}

impl Default for AdminConfig {
    fn default() -> Self {
        let mut jwt_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut jwt_bytes);
        Self {
            mode: RuntimeMode::ServerHeadless,
            safe_mode: false,
            catalog_backend: "sqlite".to_owned(),
            data_dir: std::env::temp_dir().join(format!("geoserver-rs-{}", Uuid::now_v7())),
            allowed_local_roots: Vec::new(),
            allowed_hosts: Vec::new(),
            allowed_origins: Vec::new(),
            desktop_session_token: None,
            jwt_secret: SecretString::new(hex::encode(jwt_bytes)),
            jwt_ttl_secs: 3600,
            max_upload_bytes: 512 * 1024 * 1024,
            max_zip_uncompressed_bytes: 1024 * 1024 * 1024,
            max_zip_entries: 4096,
            max_zip_compression_ratio: 100,
            max_resource_file_bytes: 32 * 1024 * 1024,
            audit_max_entries: 10_000,
            default_acl_allow: false,
            default_acl_catalog_mode: "HIDE".to_owned(),
            max_login_failures: 5,
            login_lockout_secs: 60,
        }
    }
}

/// Pure in-memory [`CatalogRepository`] used as a default persistence layer when
/// `gs-admin-api` runs standalone or in integration tests.
#[derive(Debug, Default)]
pub struct InMemoryCatalogRepository {
    revision: AtomicU64,
    workspaces: RwLock<HashMap<WorkspaceId, WorkspaceInfo>>,
    stores: RwLock<HashMap<StoreId, StoreInfo>>,
    resources: RwLock<HashMap<ResourceId, ResourceInfo>>,
    layers: RwLock<HashMap<LayerId, LayerInfo>>,
    layer_groups: RwLock<HashMap<LayerGroupId, LayerGroupInfo>>,
    styles: RwLock<HashMap<StyleId, StyleInfo>>,
}

impl InMemoryCatalogRepository {
    /// Create a fresh empty in-memory catalog repository.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn bump_revision(&self) -> u64 {
        self.revision.fetch_add(1, Ordering::AcqRel) + 1
    }
}

#[async_trait]
impl CatalogRepository for InMemoryCatalogRepository {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot> {
        let mut snap = CatalogSnapshot {
            revision: self.revision.load(Ordering::Acquire),
            ..CatalogSnapshot::default()
        };
        for ws in self.workspaces.read().values() {
            snap.workspaces_by_id.insert(ws.id, Arc::new(ws.clone()));
            snap.workspaces_by_name
                .insert(CompactString::new(&ws.name), ws.id);
            if ws.is_default {
                snap.default_workspace = Some(ws.id);
            }
        }
        for st in self.stores.read().values() {
            snap.stores_by_id.insert(st.id, Arc::new(st.clone()));
        }
        for res in self.resources.read().values() {
            snap.resources_by_id.insert(res.id, Arc::new(res.clone()));
        }
        for ly in self.layers.read().values() {
            snap.layers_by_id.insert(ly.id, Arc::new(ly.clone()));
            snap.published_by_qname.insert(
                (ly.workspace_id, CompactString::new(&ly.name)),
                PublishedRef::Layer(ly.id),
            );
        }
        for lg in self.layer_groups.read().values() {
            snap.layer_groups_by_id.insert(lg.id, Arc::new(lg.clone()));
            if let Some(ws_id) = lg.workspace_id {
                snap.published_by_qname.insert(
                    (ws_id, CompactString::new(&lg.name)),
                    PublishedRef::LayerGroup(lg.id),
                );
            }
        }
        for sty in self.styles.read().values() {
            snap.styles_by_id.insert(sty.id, Arc::new(sty.clone()));
        }
        Ok(snap)
    }

    async fn current_revision(&self) -> GsResult<u64> {
        Ok(self.revision.load(Ordering::Acquire))
    }

    async fn upsert_workspace(&self, _ctx: &RequestContext, ws: &WorkspaceInfo) -> GsResult<u64> {
        self.workspaces.write().insert(ws.id, ws.clone());
        Ok(self.bump_revision())
    }

    async fn delete_workspace(&self, _ctx: &RequestContext, id: WorkspaceId) -> GsResult<u64> {
        self.workspaces.write().remove(&id);
        Ok(self.bump_revision())
    }

    async fn upsert_store(&self, _ctx: &RequestContext, store: &StoreInfo) -> GsResult<u64> {
        self.stores.write().insert(store.id, store.clone());
        Ok(self.bump_revision())
    }

    async fn delete_store(&self, _ctx: &RequestContext, id: StoreId) -> GsResult<u64> {
        self.stores.write().remove(&id);
        Ok(self.bump_revision())
    }

    async fn upsert_resource(&self, _ctx: &RequestContext, res: &ResourceInfo) -> GsResult<u64> {
        self.resources.write().insert(res.id, res.clone());
        Ok(self.bump_revision())
    }

    async fn delete_resource(&self, _ctx: &RequestContext, id: ResourceId) -> GsResult<u64> {
        self.resources.write().remove(&id);
        Ok(self.bump_revision())
    }

    async fn upsert_layer(&self, _ctx: &RequestContext, layer: &LayerInfo) -> GsResult<u64> {
        self.layers.write().insert(layer.id, layer.clone());
        Ok(self.bump_revision())
    }

    async fn delete_layer(&self, _ctx: &RequestContext, id: LayerId) -> GsResult<u64> {
        self.layers.write().remove(&id);
        Ok(self.bump_revision())
    }

    async fn upsert_layer_group(
        &self,
        _ctx: &RequestContext,
        group: &LayerGroupInfo,
    ) -> GsResult<u64> {
        self.layer_groups.write().insert(group.id, group.clone());
        Ok(self.bump_revision())
    }

    async fn delete_layer_group(&self, _ctx: &RequestContext, id: LayerGroupId) -> GsResult<u64> {
        self.layer_groups.write().remove(&id);
        Ok(self.bump_revision())
    }

    async fn upsert_style(&self, _ctx: &RequestContext, style: &StyleInfo) -> GsResult<u64> {
        self.styles.write().insert(style.id, style.clone());
        Ok(self.bump_revision())
    }

    async fn delete_style(&self, _ctx: &RequestContext, id: StyleId) -> GsResult<u64> {
        self.styles.write().remove(&id);
        Ok(self.bump_revision())
    }
}

/// Extended per-workspace UI metadata alongside core `WorkspaceInfo`.
#[derive(Debug, Clone)]
pub struct WorkspaceMeta {
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Extended per-store UI metadata alongside core `StoreInfo`.
#[derive(Debug, Clone)]
pub struct StoreMeta {
    pub ui_kind: String,
    pub category: String,
    pub health_status: String,
    pub created_at: DateTime<Utc>,
    /// Encrypted parameter object (secret keys encrypted via AES-256-GCM MasterKey).
    pub encrypted_params: Value,
}

/// Extended per-layer UI metadata alongside core `LayerInfo`.
#[derive(Debug, Clone)]
pub struct LayerMeta {
    pub metadata_links: Vec<MetadataLinkDto>,
    pub attribution: Option<AttributionInfoDto>,
    pub dimensions: Vec<DimensionConfigDto>,
    pub tile_cache_enabled: bool,
    pub created_at: DateTime<Utc>,
}

/// Extended per-layer-group UI metadata alongside core `LayerGroupInfo`.
#[derive(Debug, Clone)]
pub struct LayerGroupMeta {
    pub created_at: DateTime<Utc>,
}

/// Extended per-style UI metadata & version history.
#[derive(Debug, Clone)]
pub struct StyleMeta {
    pub created_at: DateTime<Utc>,
    pub versions: Vec<StyleVersionDto>,
}

/// Auxiliary metadata map accompanying `CatalogEngine`.
#[derive(Debug, Default)]
pub struct CatalogAuxMeta {
    pub workspaces: HashMap<WorkspaceId, WorkspaceMeta>,
    pub stores: HashMap<StoreId, StoreMeta>,
    pub layers: HashMap<LayerId, LayerMeta>,
    pub layer_groups: HashMap<LayerGroupId, LayerGroupMeta>,
    pub styles: HashMap<StyleId, StyleMeta>,
}

/// Stored local security user with Argon2id PHC password hash (`AUTH-02`).
#[derive(Debug, Clone)]
pub struct StoredUser {
    pub id: UserId,
    pub username: String,
    pub password_hash: String,
    pub enabled: bool,
    pub roles: Vec<String>,
    pub groups: Vec<String>,
    pub totp_enabled: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl StoredUser {
    /// Convert to public [`UserInfoDto`] without leaking password hash.
    #[must_use]
    pub fn to_dto(&self) -> UserInfoDto {
        UserInfoDto {
            id: self.id.to_string(),
            username: self.username.clone(),
            enabled: self.enabled,
            roles: self.roles.clone(),
            groups: self.groups.clone(),
            totp_enabled: Some(self.totp_enabled),
            last_login_at: self.last_login_at,
            created_at: self.created_at,
        }
    }
}

/// Stored API key record holding ONLY the SHA-256 digest (`SEC-12`).
#[derive(Debug, Clone)]
pub struct StoredApiKey {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub key_sha256: String,
    pub scopes: Vec<String>,
    pub allow_url_param: bool,
    pub expires_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub owner_username: String,
}

impl StoredApiKey {
    /// Convert to public [`ApiKeyInfoDto`] with `plaintext_key` cleared.
    #[must_use]
    pub fn to_dto(&self) -> ApiKeyInfoDto {
        ApiKeyInfoDto {
            id: self.id.clone(),
            name: self.name.clone(),
            prefix: self.prefix.clone(),
            scopes: self.scopes.clone(),
            allow_url_param: self.allow_url_param,
            expires_at: self.expires_at,
            last_used_at: self.last_used_at,
            created_at: self.created_at,
            plaintext_key: None,
        }
    }
}

/// Per-username brute-force throttle entry (`AUTH-14`).
#[derive(Debug, Clone)]
pub struct LoginThrottle {
    pub failures: u32,
    pub locked_until: Option<DateTime<Utc>>,
}

/// Resumable chunked import upload session (`IMP-02`).
#[derive(Debug, Clone)]
pub struct ChunkedUploadSession {
    pub upload_id: Uuid,
    pub filename: String,
    pub expected_size_bytes: u64,
    pub expected_sha256: String,
    pub chunk_size_bytes: u64,
    pub workspace_id: String,
    pub staging_dir: PathBuf,
    pub uploaded_chunks: BTreeSet<usize>,
    pub created_at: DateTime<Utc>,
    pub completed: bool,
}

/// Sync staging file session (`SYNC-06`, `SYNC-10`, `R15`).
#[derive(Debug, Clone)]
pub struct SyncStagingSession {
    pub upload_id: Uuid,
    pub filename: String,
    pub expected_sha256: Option<String>,
    pub total_chunks: usize,
    pub uploaded_chunks: BTreeSet<usize>,
    pub size_bytes: u64,
    pub staging_dir: PathBuf,
    pub assembled_path: Option<PathBuf>,
    pub verified_sha256: Option<String>,
    pub promoted: bool,
    pub created_at: DateTime<Utc>,
}

/// Cached idempotent response entry (`API-24`).
#[derive(Debug, Clone)]
pub struct CachedIdempotentResponse {
    pub request_hash: String,
    pub status: StatusCode,
    pub body: Vec<u8>,
    pub content_type: String,
    pub etag: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Lightweight real-time HTTP metrics aggregator feeding `/metrics` and `/api/v1/system/metrics`.
#[derive(Debug)]
pub struct MetricsTracker {
    pub total_requests: AtomicU64,
    pub total_errors: AtomicU64,
    pub total_response_bytes: AtomicU64,
    pub protocol_counts: DashMap<String, u64>,
    pub latencies_ms: RwLock<VecDeque<f64>>,
}

impl Default for MetricsTracker {
    fn default() -> Self {
        Self {
            total_requests: AtomicU64::new(0),
            total_errors: AtomicU64::new(0),
            total_response_bytes: AtomicU64::new(0),
            protocol_counts: DashMap::new(),
            latencies_ms: RwLock::new(VecDeque::with_capacity(1024)),
        }
    }
}

impl MetricsTracker {
    /// Record one completed HTTP request.
    pub fn record(&self, protocol: &str, status: u16, duration_ms: f64, response_bytes: u64) {
        self.total_requests.fetch_add(1, Ordering::Relaxed);
        if status >= 500 {
            self.total_errors.fetch_add(1, Ordering::Relaxed);
        }
        self.total_response_bytes
            .fetch_add(response_bytes, Ordering::Relaxed);
        *self.protocol_counts.entry(protocol.to_owned()).or_insert(0) += 1;
        let mut ring = self.latencies_ms.write();
        if ring.len() >= 1024 {
            ring.pop_front();
        }
        ring.push_back(duration_ms);
    }

    /// Compute latency percentile (`p` in `0.0..=1.0`).
    #[must_use]
    pub fn percentile(&self, p: f64) -> f64 {
        let mut samples: Vec<f64> = self.latencies_ms.read().iter().copied().collect();
        if samples.is_empty() {
            return 0.0;
        }
        samples.sort_by(|a, b| a.total_cmp(b));
        let idx = ((samples.len() as f64 - 1.0) * p.clamp(0.0, 1.0)).round() as usize;
        samples[idx.min(samples.len() - 1)]
    }
}

/// Shared state injected into all `/api/v1/*` Axum handlers.
pub struct AdminState {
    pub config: AdminConfig,
    pub started_at: Instant,
    pub catalog: Arc<CatalogEngine>,
    pub catalog_meta: RwLock<CatalogAuxMeta>,
    pub key_ring: RwLock<KeyRing>,
    pub events: EventBus,
    pub recent_catalog_events: RwLock<VecDeque<CatalogSseEventDto>>,
    pub tasks: Arc<BackgroundTaskRegistry>,
    pub modules: Arc<ModuleRegistry>,
    pub health: Arc<HealthRegistry>,
    pub shutdown: Arc<ShutdownCoordinator>,
    pub store_factories: Arc<StoreFactoryRegistry>,

    // Optional cross-crate engine integrations
    pub style_compiler: Option<Arc<dyn StyleCompiler>>,
    pub crs_registry: Option<Arc<dyn CrsRegistry>>,
    pub map_renderer: Option<Arc<dyn MapRenderer>>,
    pub tile_cache: Option<Arc<dyn TileCacheEngine>>,
    pub acl_engine: Option<Arc<dyn AclEngine>>,
    pub migrator: Option<Arc<dyn LegacyMigrator>>,
    pub outbound_url_guard: Option<Arc<dyn OutboundUrlGuard>>,

    // Control-plane state stores
    pub services: RwLock<BTreeMap<(Option<String>, String), ServiceConfigDto>>,
    pub settings: RwLock<GlobalSettingsDto>,
    pub users: RwLock<BTreeMap<String, StoredUser>>,
    pub login_failures: DashMap<String, LoginThrottle>,
    pub revoked_jtis: DashMap<String, DateTime<Utc>>,
    pub roles: RwLock<BTreeMap<String, RoleInfoDto>>,
    pub groups: RwLock<BTreeMap<String, GroupInfoDto>>,
    pub api_keys: RwLock<BTreeMap<String, StoredApiKey>>,
    pub auth_providers: RwLock<BTreeMap<String, AuthProviderConfigDto>>,
    pub acl_rules: RwLock<Vec<AclRuleDto>>,
    pub audit_log: RwLock<VecDeque<AuditRecordDto>>,
    pub tile_layers: RwLock<BTreeMap<String, TileLayerConfigDto>>,
    pub gridsets: RwLock<BTreeMap<String, GridSetInfoDto>>,
    pub uploads: DashMap<Uuid, ChunkedUploadSession>,
    pub sync_staging: DashMap<Uuid, SyncStagingSession>,
    pub sync_history: RwLock<VecDeque<SyncHistoryEntryDto>>,
    pub idempotency: DashMap<String, CachedIdempotentResponse>,
    pub log_level: RwLock<String>,

    // Real-time observability streams & metrics
    pub live_request_tx: broadcast::Sender<LiveRequestEventDto>,
    pub recent_requests: RwLock<VecDeque<LiveRequestEventDto>>,
    pub live_log_tx: broadcast::Sender<LogEntryDto>,
    pub recent_logs: RwLock<VecDeque<LogEntryDto>>,
    pub metrics: MetricsTracker,
}

impl fmt::Debug for AdminState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdminState")
            .field("mode", &self.config.mode)
            .field("safe_mode", &self.config.safe_mode)
            .field("catalog_revision", &self.catalog.snapshot().revision)
            .field("data_dir", &self.config.data_dir)
            .finish()
    }
}

impl AdminState {
    /// Construct a ready-to-use [`AdminState`] backed by an in-memory catalog repository.
    #[must_use]
    pub fn new(config: AdminConfig) -> Arc<Self> {
        let events = EventBus::default();
        let repo = InMemoryCatalogRepository::new();
        let catalog = CatalogEngine::new(CatalogSnapshot::default(), repo, events.clone());
        Self::with_catalog(config, catalog)
    }

    /// Construct an [`AdminState`] wired to a caller-supplied [`CatalogEngine`].
    #[must_use]
    pub fn with_catalog(config: AdminConfig, catalog: Arc<CatalogEngine>) -> Arc<Self> {
        let events = catalog.events().clone();
        let shutdown = ShutdownCoordinator::new();
        let tasks = BackgroundTaskRegistry::new(shutdown.token());
        let modules = ModuleRegistry::new();
        seed_default_modules(&modules);

        let health = HealthRegistry::new();
        health.set_component("catalog", HealthStatus::Healthy, None);
        health.set_component("storage", HealthStatus::Healthy, None);

        let store_factories = StoreFactoryRegistry::new();
        gs_stores::register_builtin_stores(&store_factories);

        let (live_request_tx, _) = broadcast::channel(512);
        let (live_log_tx, _) = broadcast::channel(512);

        let key_ring = KeyRing::new(MasterKey::generate("primary"));

        let state = Arc::new(Self {
            config,
            started_at: Instant::now(),
            catalog,
            catalog_meta: RwLock::new(CatalogAuxMeta::default()),
            key_ring: RwLock::new(key_ring),
            events,
            recent_catalog_events: RwLock::new(VecDeque::with_capacity(256)),
            tasks,
            modules,
            health,
            shutdown,
            store_factories,
            style_compiler: None,
            crs_registry: None,
            map_renderer: None,
            tile_cache: None,
            acl_engine: None,
            migrator: None,
            outbound_url_guard: None,
            services: RwLock::new(seed_default_services()),
            settings: RwLock::new(GlobalSettingsDto::default()),
            users: RwLock::new(BTreeMap::new()),
            login_failures: DashMap::new(),
            revoked_jtis: DashMap::new(),
            roles: RwLock::new(seed_default_roles()),
            groups: RwLock::new(BTreeMap::new()),
            api_keys: RwLock::new(BTreeMap::new()),
            auth_providers: RwLock::new(seed_default_auth_providers()),
            acl_rules: RwLock::new(Vec::new()),
            audit_log: RwLock::new(VecDeque::with_capacity(256)),
            tile_layers: RwLock::new(BTreeMap::new()),
            gridsets: RwLock::new(seed_builtin_gridsets()),
            uploads: DashMap::new(),
            sync_staging: DashMap::new(),
            sync_history: RwLock::new(VecDeque::with_capacity(128)),
            idempotency: DashMap::new(),
            log_level: RwLock::new("info".to_owned()),
            live_request_tx,
            recent_requests: RwLock::new(VecDeque::with_capacity(256)),
            live_log_tx,
            recent_logs: RwLock::new(VecDeque::with_capacity(256)),
            metrics: MetricsTracker::default(),
        });

        let _ = std::fs::create_dir_all(&state.config.data_dir);
        state
    }

    /// Provision an initial administrator account (Argon2id hashed, `AUTH-02`/`AUTH-03`).
    pub fn seed_admin_user(&self, username: &str, password: &str) -> ApiResult<UserInfoDto> {
        let hash = hash_password(password)?;
        let user = StoredUser {
            id: UserId::new(),
            username: username.to_owned(),
            password_hash: hash,
            enabled: true,
            roles: vec![
                gs_kernel::SecurityPrincipal::ROLE_ADMIN.to_owned(),
                gs_kernel::SecurityPrincipal::ROLE_AUTHENTICATED.to_owned(),
            ],
            groups: vec!["administrators".to_owned()],
            totp_enabled: false,
            last_login_at: None,
            created_at: Utc::now(),
        };
        let dto = user.to_dto();
        self.users.write().insert(user.id.to_string(), user);
        Ok(dto)
    }

    /// Provision a non-admin local user (useful for tests & bootstrapping).
    pub fn seed_user(
        &self,
        username: &str,
        password: &str,
        roles: Vec<String>,
    ) -> ApiResult<UserInfoDto> {
        let hash = hash_password(password)?;
        let user = StoredUser {
            id: UserId::new(),
            username: username.to_owned(),
            password_hash: hash,
            enabled: true,
            roles,
            groups: Vec::new(),
            totp_enabled: false,
            last_login_at: None,
            created_at: Utc::now(),
        };
        let dto = user.to_dto();
        self.users.write().insert(user.id.to_string(), user);
        Ok(dto)
    }

    /// Encrypt secret fields in a store/provider JSON object using the active `KeyRing` (`KRN-14`).
    ///
    /// If `existing_encrypted` is provided and an incoming secret key equals `[REDACTED]`,
    /// the previously stored ciphertext is preserved.
    pub fn encrypt_secret_params(
        &self,
        incoming: &Value,
        existing_encrypted: Option<&Value>,
        extra_secret_keys: &[String],
    ) -> ApiResult<Value> {
        let Value::Object(map) = incoming else {
            return Ok(incoming.clone());
        };
        let ring = self.key_ring.read();
        let existing_map = existing_encrypted.and_then(Value::as_object);
        let mut out = serde_json::Map::with_capacity(map.len());
        for (k, v) in map {
            let secret_field =
                is_secret_key(k) || extra_secret_keys.iter().any(|s| s.eq_ignore_ascii_case(k));
            if secret_field {
                match v {
                    Value::String(s) if s == REDACTED_MARKER => {
                        if let Some(prev) = existing_map.and_then(|m| m.get(k)) {
                            out.insert(k.clone(), prev.clone());
                        }
                    }
                    Value::String(s) if MasterKey::is_encrypted(s) => {
                        // Re-encrypt if decryptable by our ring, otherwise encrypt envelope directly
                        let reencrypted = match ring.reencrypt(s) {
                            Ok(re) => re,
                            Err(_) => ring.encrypt(s.as_bytes()).map_err(ApiError::from)?,
                        };
                        out.insert(k.clone(), Value::String(reencrypted));
                    }
                    Value::String(s) if !s.is_empty() => {
                        let enc = ring.encrypt(s.as_bytes()).map_err(ApiError::from)?;
                        out.insert(k.clone(), Value::String(enc));
                    }
                    other => {
                        out.insert(k.clone(), other.clone());
                    }
                }
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
        Ok(Value::Object(out))
    }

    /// Re-encrypt all secret keys in a JSON object under the remote `KeyRing` (`SYNC-08`).
    pub fn reencrypt_params_for_remote(&self, params: &Value) -> ApiResult<Value> {
        self.encrypt_secret_params(params, None, &[])
    }

    /// Redact all secret keys in a JSON parameter object before returning via HTTP (`SEC-12`).
    #[must_use]
    pub fn redact_secret_params(&self, params: &Value, extra_secret_keys: &[String]) -> Value {
        let Value::Object(map) = params else {
            return params.clone();
        };
        let mut out = serde_json::Map::with_capacity(map.len());
        for (k, v) in map {
            let secret_field =
                is_secret_key(k) || extra_secret_keys.iter().any(|s| s.eq_ignore_ascii_case(k));
            if secret_field {
                if !v.is_null() {
                    out.insert(k.clone(), Value::String(REDACTED_MARKER.to_owned()));
                }
            } else if let Value::String(s) = v {
                if MasterKey::is_encrypted(s) {
                    out.insert(k.clone(), Value::String(REDACTED_MARKER.to_owned()));
                } else {
                    out.insert(k.clone(), v.clone());
                }
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
        Value::Object(out)
    }

    /// Replace secret fields with `${ENV_<NAME>}` placeholders for GitOps YAML/bundle export (`PER-13`).
    #[must_use]
    pub fn templatize_secret_params(&self, store_name: &str, params: &Value) -> Value {
        let Value::Object(map) = params else {
            return params.clone();
        };
        let prefix = store_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect::<String>();
        let mut out = serde_json::Map::with_capacity(map.len());
        for (k, v) in map {
            if is_secret_key(k) || v.as_str().is_some_and(MasterKey::is_encrypted) {
                let env_key = format!("${{ENV_{}_{}}}", prefix, k.to_ascii_uppercase());
                out.insert(k.clone(), Value::String(env_key));
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
        Value::Object(out)
    }

    /// Append an audit record for a mutation or security event (`API-23`, `AUD-01`, `AUD-02`).
    #[allow(clippy::too_many_arguments)]
    pub fn record_audit(
        &self,
        actor: impl Into<String>,
        action: impl Into<String>,
        entity_type: impl Into<String>,
        entity_id: Option<String>,
        client_ip: Option<String>,
        summary: impl Into<String>,
        before: Option<Value>,
        after: Option<Value>,
    ) -> AuditRecordDto {
        let diff_json = match (&before, &after) {
            (Some(b), Some(a)) => Some(serde_json::json!({ "before": b, "after": a })),
            (None, Some(a)) => Some(serde_json::json!({ "after": a })),
            (Some(b), None) => Some(serde_json::json!({ "before": b })),
            (None, None) => None,
        };
        let record = AuditRecordDto {
            id: Uuid::now_v7(),
            timestamp: Utc::now(),
            actor: actor.into(),
            action: action.into(),
            entity_type: entity_type.into(),
            entity_id,
            client_ip,
            summary: summary.into(),
            diff_json,
            before,
            after,
        };
        let mut log = self.audit_log.write();
        if log.len() >= self.config.audit_max_entries {
            log.pop_back();
        }
        log.push_front(record.clone());
        record
    }

    /// Convert an [`AuditRecordDto`] to the core [`AuditLogEntry`] contract in `lib.rs`.
    #[must_use]
    pub fn to_core_audit_entry(rec: &AuditRecordDto) -> AuditLogEntry {
        AuditLogEntry {
            id: rec.id,
            timestamp: rec.timestamp,
            actor: rec.actor.clone(),
            action: rec.action.clone(),
            entity_type: rec.entity_type.clone(),
            entity_id: rec.entity_id.clone(),
            before: rec.before.clone(),
            after: rec.after.clone(),
        }
    }

    /// Publish a catalog event on the `EventBus` and record it in the SSE ring buffer.
    pub fn emit_catalog_event(&self, revision: u64, actor: impl Into<String>, event: CatalogEvent) {
        let actor_str = actor.into();
        let envelope = EventEnvelope::new(revision, actor_str.clone(), event.clone());
        let sse_event = catalog_event_to_sse(&envelope);
        {
            let mut ring = self.recent_catalog_events.write();
            if ring.len() >= 256 {
                ring.pop_front();
            }
            ring.push_back(sse_event);
        }
        let _ = self.events.publish(envelope);
    }

    /// Emit a live request telemetry event to `/api/v1/observability/live-stream` and update metrics.
    pub fn emit_live_request(&self, event: LiveRequestEventDto) {
        self.metrics.record(
            &event.protocol,
            event.status,
            event.duration_ms,
            event.response_bytes,
        );
        {
            let mut ring = self.recent_requests.write();
            if ring.len() >= 256 {
                ring.pop_front();
            }
            ring.push_back(event.clone());
        }
        let _ = self.live_request_tx.send(event);
    }

    /// Emit a structured log entry to `/api/v1/observability/logs` streams.
    pub fn emit_log(&self, level: &str, target: &str, message: impl Into<String>) {
        let entry = LogEntryDto {
            timestamp: Utc::now(),
            level: level.to_ascii_uppercase(),
            target: target.to_owned(),
            message: message.into(),
            fields: None,
        };
        {
            let mut ring = self.recent_logs.write();
            if ring.len() >= 512 {
                ring.pop_front();
            }
            ring.push_back(entry.clone());
        }
        let _ = self.live_log_tx.send(entry);
    }

    /// Recompile the `CompiledAclIndex` into the active `CatalogSnapshot` (`ACL-11`).
    pub fn sync_compiled_acl_index(&self) {
        let rules = self.acl_rules.read().clone();
        let compiled_rules: Vec<CoreAclRule> = rules
            .iter()
            .filter(|r| r.enabled)
            .map(dto_to_core_acl_rule)
            .collect();
        let default_mode = parse_catalog_mode(&self.config.default_acl_catalog_mode);
        let index = Arc::new(CompiledAclIndex::compile(
            compiled_rules,
            self.config.default_acl_allow,
            default_mode,
        ));
        let mut next = (*self.catalog.snapshot()).clone();
        next.acl_index = index;
        self.catalog.swap_snapshot(next);
    }

    /// Validate that a local filesystem path stays inside configured `allowed_local_roots` (`IMP-01`, `SEC-08`).
    pub fn validate_local_path_allowed(&self, raw_path: &str) -> ApiResult<PathBuf> {
        if raw_path.trim().is_empty() || raw_path.contains('\0') {
            return Err(ApiError::bad_request("local path must be non-empty"));
        }
        if self.config.allowed_local_roots.is_empty() {
            return Err(ApiError::forbidden(
                "local path access is disabled: no allowed_local_roots configured",
            ));
        }
        let candidate = Path::new(raw_path);
        let canonical = std::fs::canonicalize(candidate)
            .map_err(|e| ApiError::not_found("local_path", format!("{raw_path} ({e})")))?;
        for root in &self.config.allowed_local_roots {
            if let Ok(canon_root) = std::fs::canonicalize(root) {
                if canonical.starts_with(&canon_root) {
                    return Ok(canonical);
                }
            }
        }
        Err(ApiError::forbidden(format!(
            "local path '{}' is outside configured allowed_local_roots",
            raw_path
        )))
    }

    /// Check idempotency cache before executing a mutating operation (`API-24`).
    pub fn check_idempotency(
        &self,
        actor: &str,
        method: &str,
        path: &str,
        key: &str,
        payload_bytes: &[u8],
    ) -> ApiResult<Option<CachedIdempotentResponse>> {
        let composite = format!("{actor}:{method}:{path}:{key}");
        let req_hash = sha256_hex(payload_bytes);
        if let Some(entry) = self.idempotency.get(&composite) {
            if Utc::now() - entry.created_at > Duration::hours(24) {
                drop(entry);
                self.idempotency.remove(&composite);
                return Ok(None);
            }
            if entry.request_hash != req_hash {
                return Err(ApiError::conflict(
                    "Idempotency-Key was already used with a different request payload",
                ));
            }
            return Ok(Some(entry.clone()));
        }
        Ok(None)
    }

    /// Store an idempotent response for future replay (`API-24`).
    #[allow(clippy::too_many_arguments)]
    pub fn store_idempotency(
        &self,
        actor: &str,
        method: &str,
        path: &str,
        key: &str,
        payload_bytes: &[u8],
        status: StatusCode,
        body: Vec<u8>,
        etag: Option<String>,
    ) {
        if self.idempotency.len() > 2048 {
            // Simple bounded eviction of expired entries
            let cutoff = Utc::now() - Duration::hours(24);
            self.idempotency.retain(|_, v| v.created_at > cutoff);
        }
        let composite = format!("{actor}:{method}:{path}:{key}");
        self.idempotency.insert(
            composite,
            CachedIdempotentResponse {
                request_hash: sha256_hex(payload_bytes),
                status,
                body,
                content_type: "application/json".to_owned(),
                etag,
                created_at: Utc::now(),
            },
        );
    }

    /// Build a [`MetricsSummaryDto`] from current live runtime telemetry.
    #[must_use]
    pub fn metrics_summary(&self) -> MetricsSummaryDto {
        let elapsed = self.started_at.elapsed().as_secs_f64().max(1.0);
        let total = self.metrics.total_requests.load(Ordering::Relaxed) as f64;
        let errors = self.metrics.total_errors.load(Ordering::Relaxed) as f64;
        let mut protocol_qps = BTreeMap::new();
        for entry in &self.metrics.protocol_counts {
            protocol_qps.insert(entry.key().clone(), *entry.value() as f64 / elapsed);
        }
        let tile_bytes: u64 = self
            .tile_layers
            .read()
            .values()
            .map(|l| l.disk_usage_bytes)
            .sum();
        MetricsSummaryDto {
            timestamp: Utc::now(),
            requests_per_sec: total / elapsed,
            error_rate: if total > 0.0 { errors / total } else { 0.0 },
            p50_ms: self.metrics.percentile(0.50),
            p95_ms: self.metrics.percentile(0.95),
            p99_ms: self.metrics.percentile(0.99),
            tile_l1_hit_ratio: 0.0,
            tile_l2_hit_ratio: 0.0,
            tile_cache_bytes: tile_bytes,
            active_db_connections: 1,
            memory_budget_used_bytes: 0,
            memory_budget_max_bytes: 512 * 1024 * 1024,
            protocol_qps,
        }
    }

    /// Build [`TileCacheStatsDto`] snapshot.
    #[must_use]
    pub fn tile_cache_stats(&self) -> TileCacheStatsDto {
        let l2_bytes: u64 = self
            .tile_layers
            .read()
            .values()
            .map(|l| l.disk_usage_bytes)
            .sum();
        TileCacheStatsDto {
            l1_entries: 0,
            l1_bytes: 0,
            l1_hit_ratio: 0.0,
            l2_backend: "filesystem".to_owned(),
            l2_bytes,
            l2_quota_bytes: Some(10 * 1024 * 1024 * 1024),
            l2_hit_ratio: 0.0,
        }
    }
}

/// Convert a kernel [`EventEnvelope`] to a frontend [`CatalogSseEventDto`].
#[must_use]
pub fn catalog_event_to_sse(env: &EventEnvelope) -> CatalogSseEventDto {
    let op_str = |op: gs_kernel::ChangeOp| match op {
        gs_kernel::ChangeOp::Added => "created",
        gs_kernel::ChangeOp::Modified => "updated",
        gs_kernel::ChangeOp::Removed => "deleted",
    };
    let (entity_type, entity_id, op) = match &env.event {
        CatalogEvent::WorkspaceChanged { op, workspace_id } => {
            ("workspace", workspace_id.to_string(), op_str(*op))
        }
        CatalogEvent::StoreChanged { op, store_id, .. } => {
            ("store", store_id.to_string(), op_str(*op))
        }
        CatalogEvent::ResourceChanged {
            op, resource_id, ..
        } => ("resource", resource_id.to_string(), op_str(*op)),
        CatalogEvent::LayerChanged { op, layer_id, .. } => {
            ("layer", layer_id.to_string(), op_str(*op))
        }
        CatalogEvent::LayerGroupChanged {
            op, layer_group_id, ..
        } => ("layer_group", layer_group_id.to_string(), op_str(*op)),
        CatalogEvent::StyleChanged { op, style_id, .. } => {
            ("style", style_id.to_string(), op_str(*op))
        }
        CatalogEvent::AclRuleChanged { op, rule_id } => {
            ("acl_rule", rule_id.to_string(), op_str(*op))
        }
        CatalogEvent::ServiceConfigChanged { service_type, .. } => {
            ("service_config", service_type.clone(), "updated")
        }
        CatalogEvent::FeaturesMutated { layer_id, .. } => {
            ("layer", layer_id.to_string(), "features_mutated")
        }
        CatalogEvent::CatalogReloaded { revision } => {
            ("settings", revision.to_string(), "reloaded")
        }
        CatalogEvent::TileCacheInvalidated { layer_id, .. } => {
            ("layer", layer_id.to_string(), "updated")
        }
    };
    CatalogSseEventDto {
        revision: env.revision,
        entity_type: entity_type.to_owned(),
        entity_id,
        op: op.to_owned(),
        actor: Some(env.actor.clone()),
        timestamp: env.timestamp,
    }
}

/// Hash a plaintext password with Argon2id (`AUTH-02`).
pub fn hash_password(password: &str) -> ApiResult<String> {
    if password.len() < 8 {
        return Err(ApiError::bad_request(
            "password must be at least 8 characters long",
        ));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| {
            ApiError::new(GsError::Security {
                message: format!("password hashing failed: {e}"),
            })
        })
}

/// Verify a plaintext password against a stored Argon2id PHC hash.
#[must_use]
pub fn verify_password(password: &str, phc_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// Convert [`AclRuleDto`] to core `gs_security::AclRule`.
fn dto_to_core_acl_rule(r: &AclRuleDto) -> CoreAclRule {
    let id = RuleId::parse_str(&r.id).unwrap_or_else(|_| RuleId::new());
    let effect = if r.access_mode.eq_ignore_ascii_case("DENY") {
        AclEffect::Deny
    } else {
        AclEffect::Allow
    };
    let ip_range = r.ip_cidr.as_deref().and_then(|s| s.parse::<IpNet>().ok());
    let allowed_area = r
        .allowed_area_wkt
        .as_deref()
        .and_then(|w| w.parse::<wkt::Wkt<f64>>().ok())
        .and_then(|w| geo_types::Geometry::<f64>::try_from(w).ok());
    let allowed_area_crs = r
        .allowed_area_crs
        .as_deref()
        .and_then(|c| gs_crs::CrsRef::parse(c).ok());
    CoreAclRule {
        id,
        priority: r.priority,
        effect,
        role_match: r.role_match.clone(),
        user_match: r.user_match.clone(),
        ip_range,
        workspace_match: r.workspace_match.clone(),
        layer_match: r.layer_match.clone(),
        service_match: r.service_match.clone(),
        operation_match: r.operation_match.clone(),
        access_mode: AccessMode::Read,
        catalog_mode: parse_catalog_mode(&r.catalog_mode),
        cql2_filter: r.cql2_filter.clone(),
        allowed_attributes: r.allowed_attributes.clone(),
        allowed_area,
        allowed_area_crs,
    }
}

/// Parse `CatalogMode` string safely.
#[must_use]
pub fn parse_catalog_mode(s: &str) -> CatalogMode {
    match s.to_ascii_uppercase().as_str() {
        "MIXED" => CatalogMode::Mixed,
        "CHALLENGE" => CatalogMode::Challenge,
        _ => CatalogMode::Hide,
    }
}

/// Convert a core [`ModuleStatus`] into the frontend [`ModuleStatusDto`].
#[must_use]
pub fn module_status_to_dto(m: &ModuleStatus) -> ModuleStatusDto {
    let category = match m.category {
        ModuleCategory::Core => "core",
        ModuleCategory::Store => "store",
        ModuleCategory::Protocol => "protocol",
        ModuleCategory::Style | ModuleCategory::Render | ModuleCategory::Cache => "render",
        ModuleCategory::Security => "security",
        ModuleCategory::Extension => "extension",
    };
    ModuleStatusDto {
        id: m.id.clone(),
        name: m.name.clone(),
        category: category.to_owned(),
        enabled: m.is_enabled,
        available: m.is_available,
        version: m.version.clone(),
        message: m.message.clone(),
    }
}

fn seed_default_modules(reg: &ModuleRegistry) {
    let version = env!("CARGO_PKG_VERSION").to_owned();
    let entries = [
        (
            "gs-kernel",
            "GeoServer-RS Micro-Kernel",
            ModuleCategory::Core,
            "RequestContext, crypto, tasks, events",
        ),
        (
            "gs-catalog",
            "Lock-Free RCU Catalog",
            ModuleCategory::Core,
            "ArcSwap + imbl snapshot catalog",
        ),
        (
            "gs-security",
            "Security & Spatial ACL",
            ModuleCategory::Security,
            "Dual-mode auth & row/column/fence ACL",
        ),
        (
            "gs-style",
            "Unified StyleIR Engine",
            ModuleCategory::Style,
            "SLD 1.0/1.1 & MapLibre Style JSON",
        ),
        (
            "gs-render",
            "CPU Cartographic Renderer",
            ModuleCategory::Render,
            "tiny-skia + cosmic-text + MVT",
        ),
        (
            "gs-tilecache",
            "Built-in Tile Cache",
            ModuleCategory::Cache,
            "Singleflight 3x3 metatile L1/L2 cache",
        ),
        (
            "gs-ows",
            "Classic OGC OWS Stack",
            ModuleCategory::Protocol,
            "WMS 1.1/1.3, WFS 1.1/2.0, WMTS, WCS 2.0",
        ),
        (
            "gs-ogcapi",
            "Modern OGC API Stack",
            ModuleCategory::Protocol,
            "Features, Tiles, Maps, Styles, Coverages, Processes",
        ),
        (
            "gs-admin-api",
            "Control Plane REST API",
            ModuleCategory::Core,
            "/api/v1/* OpenAPI 3.1, upload, sync, SSE",
        ),
    ];
    for (id, name, category, msg) in entries {
        reg.register(ModuleStatus {
            id: id.to_owned(),
            name: name.to_owned(),
            component: id.to_owned(),
            category,
            version: version.clone(),
            is_available: true,
            is_enabled: true,
            message: Some(msg.to_owned()),
            standards: Vec::new(),
        });
    }
    reg.register(gs_stores::module_status());
}

fn seed_default_services() -> BTreeMap<(Option<String>, String), ServiceConfigDto> {
    let mut map = BTreeMap::new();
    for (svc, title) in [
        ("WMS", "GeoServer-RS Web Map Service"),
        ("WFS", "GeoServer-RS Web Feature Service"),
        ("WCS", "GeoServer-RS Web Coverage Service"),
        ("WMTS", "GeoServer-RS Web Map Tile Service"),
        ("OGCAPI", "GeoServer-RS OGC API Suite"),
    ] {
        map.insert(
            (None, svc.to_owned()),
            ServiceConfigDto {
                workspace_id: None,
                service_type: svc.to_owned(),
                enabled: true,
                title: title.to_owned(),
                abstract_text: Some(format!("Clean-room {svc} implementation")),
                cite_compliant: false,
                max_features: if svc == "WFS" || svc == "OGCAPI" {
                    Some(10_000)
                } else {
                    None
                },
                max_rendering_time_secs: if svc == "WMS" { Some(60) } else { None },
                max_rendering_memory_mb: if svc == "WMS" { Some(256) } else { None },
                srs_allowlist: None,
                settings: Value::Object(serde_json::Map::new()),
            },
        );
    }
    map
}

fn seed_default_roles() -> BTreeMap<String, RoleInfoDto> {
    let mut map = BTreeMap::new();
    for (name, parent, desc) in [
        (
            gs_kernel::SecurityPrincipal::ROLE_ADMIN,
            None,
            "Full system administrator",
        ),
        (
            "ROLE_WORKSPACE_ADMIN",
            Some(gs_kernel::SecurityPrincipal::ROLE_AUTHENTICATED),
            "Scoped workspace administrator",
        ),
        (
            "ROLE_EDITOR",
            Some(gs_kernel::SecurityPrincipal::ROLE_AUTHENTICATED),
            "WFS-T / feature write access",
        ),
        (
            gs_kernel::SecurityPrincipal::ROLE_AUTHENTICATED,
            None,
            "Any authenticated caller",
        ),
        (
            gs_kernel::SecurityPrincipal::ROLE_ANONYMOUS,
            None,
            "Unauthenticated caller",
        ),
    ] {
        let id = RoleId::new().to_string();
        map.insert(
            id.clone(),
            RoleInfoDto {
                id,
                name: name.to_owned(),
                parent_role: parent.map(ToOwned::to_owned),
                description: Some(desc.to_owned()),
                system_role: true,
            },
        );
    }
    map
}

fn seed_default_auth_providers() -> BTreeMap<String, AuthProviderConfigDto> {
    let mut map = BTreeMap::new();
    for (id, name, kind, enabled, priority) in [
        ("local", "Local Argon2id Users", "LOCAL", true, 10),
        ("jwt", "JWT Bearer Tokens", "JWT", true, 20),
        ("api-key", "API Keys (X-API-Key)", "API_KEY", true, 30),
        ("basic", "HTTP Basic Auth", "BASIC", true, 40),
        ("oidc", "OpenID Connect / OAuth2", "OIDC", false, 50),
        (
            "proxy-header",
            "Trusted Proxy Header",
            "PROXY_HEADER",
            false,
            60,
        ),
    ] {
        map.insert(
            id.to_owned(),
            AuthProviderConfigDto {
                id: id.to_owned(),
                name: name.to_owned(),
                kind: kind.to_owned(),
                enabled,
                priority,
                config: Value::Object(serde_json::Map::new()),
            },
        );
    }
    map
}

fn seed_builtin_gridsets() -> BTreeMap<String, GridSetInfoDto> {
    let mut map = BTreeMap::new();
    map.insert(
        "WebMercatorQuad".to_owned(),
        GridSetInfoDto {
            name: "WebMercatorQuad".to_owned(),
            crs: "EPSG:3857".to_owned(),
            tile_width: 256,
            tile_height: 256,
            extent: BoundingBoxDto {
                min_x: -20_037_508.342_789_244,
                min_y: -20_037_508.342_789_244,
                max_x: 20_037_508.342_789_244,
                max_y: 20_037_508.342_789_244,
                crs: Some("EPSG:3857".to_owned()),
            },
            levels: 22,
            built_in: true,
        },
    );
    map.insert(
        "WorldCRS84Quad".to_owned(),
        GridSetInfoDto {
            name: "WorldCRS84Quad".to_owned(),
            crs: "EPSG:4326".to_owned(),
            tile_width: 256,
            tile_height: 256,
            extent: BoundingBoxDto::from(BBox2D::world_wgs84()).with_crs("EPSG:4326"),
            levels: 21,
            built_in: true,
        },
    );
    map.insert(
        "CGCS2000Quad".to_owned(),
        GridSetInfoDto {
            name: "CGCS2000Quad".to_owned(),
            crs: "EPSG:4490".to_owned(),
            tile_width: 256,
            tile_height: 256,
            extent: BoundingBoxDto::from(BBox2D::world_wgs84()).with_crs("EPSG:4490"),
            levels: 20,
            built_in: true,
        },
    );
    map
}
