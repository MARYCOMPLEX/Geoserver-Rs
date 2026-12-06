//! Runtime [`ResourcePool`] managing store handles, normalized connection-string pool sharing,
//! global connection caps, schema/reader/style/CRS/Capabilities caches, Singleflight cold-load
//! coalescing, event-driven precision invalidation, and per-store circuit breakers
//! (`POOL-01`..`POOL-13`, `R8`).

use crate::model::{ResourceInfo, StoreInfo, StyleInfo};
use chrono::{DateTime, Utc};
use dashmap::DashMap;
use gs_crs::{CoordTransform, CrsRef, CrsRegistry};
use gs_kernel::{
    CatalogEvent, ChangeOp, EventBus, GsError, GsResult, RequestContext, ResourceId, StoreId,
    StyleId,
};
use gs_store_api::{
    ConnectionTestResult, CoverageReader, FeatureSchema, StoreFactoryRegistry, StoreHandle,
};
use gs_style::{StyleCompiler, StyleIR};
use moka::future::Cache;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use url::Url;

/// Deterministic normalized key identifying a shareable underlying connection pool (`POOL-02`, `R8`).
///
/// Stores pointing to the same database server, port, database, and credentials (even across
/// different schemas or workspaces) hash to the same `SharedPoolKey` so they share one pool.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SharedPoolKey(pub String);

/// Non-pool display or logical namespace parameters stripped when computing a [`SharedPoolKey`].
const NON_POOL_IDENTITY_PARAMS: &[&str] = &[
    "schema",
    "search_path",
    "table",
    "layer",
    "namespace",
    "description",
    "title",
    "display_name",
    "application_name",
    "validate_connections",
];

/// Compute a normalized, credential-safe SHA-256 [`SharedPoolKey`] for a store's connection
/// parameters (`POOL-02`, `R8`).
#[must_use]
pub fn normalize_connection_key(store_type: &str, params: &Value) -> SharedPoolKey {
    let st_norm = store_type.trim().to_ascii_lowercase();
    let mut canonical = BTreeMap::<String, String>::new();
    canonical.insert("__store_type".to_owned(), st_norm.clone());

    if let Value::Object(map) = params {
        for (raw_k, raw_v) in map {
            let k = raw_k.trim().to_ascii_lowercase();
            if NON_POOL_IDENTITY_PARAMS.contains(&k.as_str()) {
                continue;
            }
            if matches!(k.as_str(), "url" | "dsn" | "connection_string" | "uri") {
                if let Some(s) = raw_v.as_str() {
                    if let Some(norm_url) = normalize_dsn_url(s) {
                        canonical.insert("url".to_owned(), norm_url);
                        continue;
                    }
                }
            }
            let normalized_val = match raw_v {
                Value::String(s) => {
                    let trimmed = s.trim();
                    if matches!(k.as_str(), "host" | "hostname" | "sslmode" | "ssl_mode") {
                        trimmed.to_ascii_lowercase()
                    } else if matches!(k.as_str(), "path" | "file" | "filename") {
                        trimmed.replace('\\', "/")
                    } else {
                        trimmed.to_owned()
                    }
                }
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                Value::Null => continue,
                other => other.to_string(),
            };
            // Normalize common aliases so `db` / `database` and `user` / `username` share pools
            let canon_key = match k.as_str() {
                "hostname" => "host".to_owned(),
                "db" | "dbname" => "database".to_owned(),
                "username" => "user".to_owned(),
                "ssl_mode" => "sslmode".to_owned(),
                "file" | "filename" => "path".to_owned(),
                other => other.to_owned(),
            };
            canonical.insert(canon_key, normalized_val);
        }
    }

    // Apply default PostGIS port when host is present and port omitted
    if matches!(st_norm.as_str(), "postgis" | "postgres" | "postgresql")
        && canonical.contains_key("host")
        && !canonical.contains_key("port")
    {
        canonical.insert("port".to_owned(), "5432".to_owned());
    }
    if matches!(st_norm.as_str(), "postgis" | "postgres" | "postgresql")
        && canonical.contains_key("host")
        && !canonical.contains_key("sslmode")
    {
        canonical.insert("sslmode".to_owned(), "prefer".to_owned());
    }

    let mut hasher = Sha256::new();
    hasher.update(b"geoserver-rs:shared-pool:v1:");
    for (k, v) in &canonical {
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
        hasher.update(b"\0");
    }
    SharedPoolKey(format!(
        "{st_norm}:{}",
        hex::encode(&hasher.finalize()[..16])
    ))
}

fn normalize_dsn_url(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw.trim()).ok()?;
    let scheme = match parsed.scheme().to_ascii_lowercase().as_str() {
        "postgresql" => "postgres".to_owned(),
        other => other.to_owned(),
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "postgres" => Some(5432),
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    };
    let port = parsed.port().or(default_port);
    let user = parsed.username();
    let pass = parsed.password().unwrap_or("");
    let path = parsed.path();

    let mut qparams: BTreeMap<String, String> = parsed
        .query_pairs()
        .filter(|(k, _)| !NON_POOL_IDENTITY_PARAMS.contains(&k.to_ascii_lowercase().as_str()))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.into_owned()))
        .collect();
    if scheme == "postgres" && !qparams.contains_key("sslmode") {
        qparams.insert("sslmode".to_owned(), "prefer".to_owned());
    }
    let query_str: String = qparams
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");

    Some(format!(
        "{scheme}://{user}:{pass}@{host}:{}{path}?{query_str}",
        port.map_or_else(String::new, |p| p.to_string())
    ))
}

/// Circuit breaker thresholds for protecting the server against flapping/offline data stores (`POOL-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitBreakerConfig {
    /// Consecutive failures required to trip the circuit open.
    pub failure_threshold: u32,
    /// Duration the circuit stays open before allowing a half-open probe.
    pub open_duration: Duration,
    /// Consecutive successes in half-open state required to close the circuit.
    pub half_open_success_threshold: u32,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 5,
            open_duration: Duration::from_secs(30),
            half_open_success_threshold: 2,
        }
    }
}

/// Current state of a store's circuit breaker (`POOL-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

/// Observable health snapshot for a single store (`POOL-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreHealthStatus {
    pub store_id: StoreId,
    pub state: CircuitState,
    pub consecutive_failures: u32,
    pub total_failures: u64,
    pub total_successes: u64,
    pub last_error: Option<String>,
    pub last_checked_at: Option<DateTime<Utc>>,
}

#[derive(Debug)]
struct CircuitEntry {
    state: CircuitState,
    consecutive_failures: u32,
    half_open_successes: u32,
    total_failures: u64,
    total_successes: u64,
    opened_at: Option<Instant>,
    last_error: Option<String>,
    last_checked_at: Option<DateTime<Utc>>,
}

impl Default for CircuitEntry {
    fn default() -> Self {
        Self {
            state: CircuitState::Closed,
            consecutive_failures: 0,
            half_open_successes: 0,
            total_failures: 0,
            total_successes: 0,
            opened_at: None,
            last_error: None,
            last_checked_at: None,
        }
    }
}

/// Configuration for [`ResourcePool`] cache sizes, TTLs, connection cap, and circuit breaker (`POOL-03`, `POOL-11`).
#[derive(Debug, Clone)]
pub struct ResourcePoolConfig {
    pub max_stores: u64,
    pub max_schemas: u64,
    pub max_readers: u64,
    pub max_styles: u64,
    pub max_crs_transforms: u64,
    pub max_remote_capabilities: u64,
    pub idle_timeout: Duration,
    pub remote_capabilities_ttl: Duration,
    /// Global maximum simultaneous active pooled store handles across all stores (`POOL-03`, `R8`).
    pub global_max_connections: usize,
    pub connection_acquire_timeout: Duration,
    pub circuit_breaker: CircuitBreakerConfig,
}

impl Default for ResourcePoolConfig {
    fn default() -> Self {
        Self {
            max_stores: 512,
            max_schemas: 4_096,
            max_readers: 1_024,
            max_styles: 2_048,
            max_crs_transforms: 1_024,
            max_remote_capabilities: 512,
            idle_timeout: Duration::from_secs(300),
            remote_capabilities_ttl: Duration::from_secs(600),
            global_max_connections: 256,
            connection_acquire_timeout: Duration::from_secs(5),
            circuit_breaker: CircuitBreakerConfig::default(),
        }
    }
}

/// Telemetry & capacity counters returned by [`ResourcePool::stats`] (`POOL-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourcePoolStats {
    pub cached_shared_stores: u64,
    pub cached_store_bindings: u64,
    pub cached_schemas: u64,
    pub cached_readers: u64,
    pub cached_styles: u64,
    pub cached_crs_transforms: u64,
    pub cached_remote_capabilities: u64,
    pub active_connections: usize,
    pub global_max_connections: usize,
    pub open_circuits: usize,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub invalidations: u64,
}

/// Cached remote OGC Capabilities document with fetch metadata (`POOL-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedCapabilities {
    pub endpoint_url: String,
    pub service_type: String,
    pub raw_xml: String,
    pub fetched_at: DateTime<Utc>,
}

/// Guard tying a cached [`StoreHandle`] to its global connection budget permit (`POOL-03`).
struct PooledStoreHandle {
    handle: StoreHandle,
    _permit: OwnedSemaphorePermit,
    active_counter: Arc<AtomicUsize>,
}

impl std::fmt::Debug for PooledStoreHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PooledStoreHandle")
            .field("handle", &self.handle)
            .finish()
    }
}

impl Drop for PooledStoreHandle {
    fn drop(&mut self) {
        let prev = self.active_counter.fetch_sub(1, Ordering::Relaxed);
        metrics::gauge!("gs_resource_pool_active_connections").set(prev.saturating_sub(1) as f64);
    }
}

/// Multi-tier asynchronous resource pool with shared connection handles, Singleflight
/// cold-load coalescing, event-driven precision invalidation, and circuit breakers (`POOL-01`..`POOL-13`).
pub struct ResourcePool {
    config: ResourcePoolConfig,
    /// Shared underlying store handles keyed by normalized connection string (`POOL-02`, `R8`).
    shared_stores: Cache<SharedPoolKey, Arc<PooledStoreHandle>>,
    /// Store-versioned handle bindings mapping `(StoreId, version)` -> `SharedPoolKey` (`POOL-01`).
    store_bindings: Cache<(StoreId, u64), SharedPoolKey>,
    /// Cached [`FeatureSchema`] keyed by `(ResourceId, resource_version)` (`POOL-04`).
    schemas: Cache<(ResourceId, u64), Arc<FeatureSchema>>,
    /// Cached [`CoverageReader`] keyed by `(ResourceId, resource_version)` (`POOL-05`).
    readers: Cache<(ResourceId, u64), Arc<dyn CoverageReader>>,
    /// Cached compiled [`StyleIR`] keyed by `(StyleId, style_version)` (`POOL-06`).
    styles: Cache<(StyleId, u64), Arc<StyleIR>>,
    /// Cached CRS [`CoordTransform`] keyed by `(source, target)` (`POOL-07`).
    crs_transforms: Cache<(CrsRef, CrsRef), Arc<dyn CoordTransform>>,
    /// TTL-bounded remote Capabilities cache keyed by `(StoreId, endpoint_url)` (`POOL-08`).
    remote_capabilities: Cache<(StoreId, String), Arc<CachedCapabilities>>,

    // Precision reverse tracking tables for event-driven invalidation (`POOL-10`)
    store_versions: DashMap<StoreId, HashSet<u64>>,
    store_to_shared_key: DashMap<StoreId, SharedPoolKey>,
    shared_key_holders: DashMap<SharedPoolKey, HashSet<StoreId>>,
    store_resources: DashMap<StoreId, HashSet<ResourceId>>,
    resource_versions: DashMap<ResourceId, HashSet<u64>>,
    style_versions: DashMap<StyleId, HashSet<u64>>,
    store_remote_urls: DashMap<StoreId, HashSet<String>>,

    // Global connection cap (`POOL-03`, `R8`)
    connection_sem: Arc<Semaphore>,
    active_connections: Arc<AtomicUsize>,

    // Per-store circuit breakers (`POOL-12`)
    circuits: DashMap<StoreId, Mutex<CircuitEntry>>,

    // Metrics counters (`POOL-11`)
    cache_hits: AtomicU64,
    cache_misses: AtomicU64,
    invalidations: AtomicU64,
}

impl std::fmt::Debug for ResourcePool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResourcePool")
            .field(
                "active_connections",
                &self.active_connections.load(Ordering::Relaxed),
            )
            .field(
                "global_max_connections",
                &self.config.global_max_connections,
            )
            .finish()
    }
}

impl ResourcePool {
    /// Construct a new [`ResourcePool`] with the supplied [`ResourcePoolConfig`].
    #[must_use]
    pub fn new(config: ResourcePoolConfig) -> Arc<Self> {
        let shared_stores = Cache::builder()
            .max_capacity(config.max_stores)
            .time_to_idle(config.idle_timeout)
            .build();
        let store_bindings = Cache::builder()
            .max_capacity(config.max_stores.saturating_mul(4))
            .time_to_idle(config.idle_timeout)
            .build();
        let schemas = Cache::builder()
            .max_capacity(config.max_schemas)
            .time_to_idle(config.idle_timeout)
            .build();
        let readers = Cache::builder()
            .max_capacity(config.max_readers)
            .time_to_idle(config.idle_timeout)
            .build();
        let styles = Cache::builder()
            .max_capacity(config.max_styles)
            .time_to_idle(config.idle_timeout)
            .build();
        let crs_transforms = Cache::builder()
            .max_capacity(config.max_crs_transforms)
            .time_to_idle(config.idle_timeout)
            .build();
        let remote_capabilities = Cache::builder()
            .max_capacity(config.max_remote_capabilities)
            .time_to_live(config.remote_capabilities_ttl)
            .build();

        let cap = config.global_max_connections.max(1);
        Arc::new(Self {
            config,
            shared_stores,
            store_bindings,
            schemas,
            readers,
            styles,
            crs_transforms,
            remote_capabilities,
            store_versions: DashMap::new(),
            store_to_shared_key: DashMap::new(),
            shared_key_holders: DashMap::new(),
            store_resources: DashMap::new(),
            resource_versions: DashMap::new(),
            style_versions: DashMap::new(),
            store_remote_urls: DashMap::new(),
            connection_sem: Arc::new(Semaphore::new(cap)),
            active_connections: Arc::new(AtomicUsize::new(0)),
            circuits: DashMap::new(),
            cache_hits: AtomicU64::new(0),
            cache_misses: AtomicU64::new(0),
            invalidations: AtomicU64::new(0),
        })
    }

    /// Construct a [`ResourcePool`] using [`ResourcePoolConfig::default`].
    #[must_use]
    pub fn default_pool() -> Arc<Self> {
        Self::new(ResourcePoolConfig::default())
    }

    // -------------------------------------------------------------------------
    // Store Handle Cache with Normalized Pool Sharing, Singleflight & Cap (`POOL-01`..`03`, `09`, `12`)
    // -------------------------------------------------------------------------

    /// Obtain or lazily open a [`StoreHandle`] using a [`StoreFactoryRegistry`].
    pub async fn get_or_open_store(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
        factories: &StoreFactoryRegistry,
    ) -> GsResult<StoreHandle> {
        let store_type = store.store_type.clone();
        let params = store.connection_params.clone();
        self.get_or_open_store_with(store, || async move {
            factories.open(ctx, &store_type, &params).await
        })
        .await
    }

    /// Obtain or lazily open a [`StoreHandle`] with a custom async loader, enforcing:
    /// - Circuit breaker guard (`POOL-12`)
    /// - Normalized connection-string pool sharing (`POOL-02`, `R8`)
    /// - Singleflight cold-load coalescing (`POOL-09`)
    /// - Global connection cap with idle eviction fallback (`POOL-03`, `R8`)
    pub async fn get_or_open_store_with<F, Fut>(
        &self,
        store: &StoreInfo,
        loader: F,
    ) -> GsResult<StoreHandle>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = GsResult<StoreHandle>>,
    {
        if !store.enabled {
            return Err(GsError::Store {
                message: format!("store '{}' is disabled", store.name),
            });
        }
        self.check_circuit_before_call(store.id)?;

        let shared_key = normalize_connection_key(&store.store_type, &store.connection_params);

        // Fast path: check shared cache hit first
        if let Some(existing) = self.shared_stores.get(&shared_key).await {
            self.record_hit();
            self.track_store_binding(store.id, store.version, &shared_key)
                .await;
            self.record_circuit_success(store.id);
            return Ok(existing.handle.clone());
        }

        // Singleflight cold load via moka::future::Cache::try_get_with (`POOL-09`)
        let mut loaded_here = false;
        let result = self
            .shared_stores
            .try_get_with(shared_key.clone(), async {
                loaded_here = true;
                let permit = self.acquire_connection_permit().await?;
                let handle = loader().await?;
                let active = self.active_connections.fetch_add(1, Ordering::Relaxed) + 1;
                metrics::gauge!("gs_resource_pool_active_connections").set(active as f64);
                Ok::<Arc<PooledStoreHandle>, GsError>(Arc::new(PooledStoreHandle {
                    handle,
                    _permit: permit,
                    active_counter: Arc::clone(&self.active_connections),
                }))
            })
            .await;

        match result {
            Ok(pooled) => {
                if loaded_here {
                    self.record_miss();
                } else {
                    self.record_hit();
                }
                self.track_store_binding(store.id, store.version, &shared_key)
                    .await;
                self.record_circuit_success(store.id);
                Ok(pooled.handle.clone())
            }
            Err(arc_err) => {
                self.record_circuit_failure(store.id, &arc_err.to_string());
                Err(clone_gs_error(&arc_err))
            }
        }
    }

    async fn track_store_binding(
        &self,
        store_id: StoreId,
        version: u64,
        shared_key: &SharedPoolKey,
    ) {
        self.store_bindings
            .insert((store_id, version), shared_key.clone())
            .await;
        self.store_versions
            .entry(store_id)
            .or_default()
            .insert(version);
        if let Some(prev_key) = self
            .store_to_shared_key
            .insert(store_id, shared_key.clone())
        {
            if prev_key != *shared_key {
                if let Some(mut holders) = self.shared_key_holders.get_mut(&prev_key) {
                    holders.remove(&store_id);
                }
            }
        }
        self.shared_key_holders
            .entry(shared_key.clone())
            .or_default()
            .insert(store_id);
    }

    async fn acquire_connection_permit(&self) -> GsResult<OwnedSemaphorePermit> {
        if let Ok(permit) = Arc::clone(&self.connection_sem).try_acquire_owned() {
            return Ok(permit);
        }
        // Flush pending idle evictions in moka before failing or waiting (`POOL-03`)
        self.shared_stores.run_pending_tasks().await;
        if let Ok(permit) = Arc::clone(&self.connection_sem).try_acquire_owned() {
            return Ok(permit);
        }
        tokio::time::timeout(
            self.config.connection_acquire_timeout,
            Arc::clone(&self.connection_sem).acquire_owned(),
        )
        .await
        .map_err(|_| GsError::RateLimited {
            message: format!(
                "global store connection cap ({}) reached; timed out waiting for an available connection slot",
                self.config.global_max_connections
            ),
        })?
        .map_err(|_| GsError::Internal {
            message: "resource pool connection semaphore closed".to_owned(),
        })
    }

    // -------------------------------------------------------------------------
    // FeatureSchema Cache (`POOL-04`, `POOL-09`)
    // -------------------------------------------------------------------------

    /// Get or load a [`FeatureSchema`] for `resource` with Singleflight coalescing.
    pub async fn get_or_load_schema<F, Fut>(
        &self,
        resource: &ResourceInfo,
        loader: F,
    ) -> GsResult<Arc<FeatureSchema>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = GsResult<Arc<FeatureSchema>>>,
    {
        let key = (resource.id, resource.version);
        if let Some(hit) = self.schemas.get(&key).await {
            self.record_hit();
            return Ok(hit);
        }
        let mut loaded_here = false;
        let res = self
            .schemas
            .try_get_with(key, async {
                loaded_here = true;
                loader().await
            })
            .await;
        match res {
            Ok(schema) => {
                if loaded_here {
                    self.record_miss();
                } else {
                    self.record_hit();
                }
                self.track_resource(resource.store_id, resource.id, resource.version);
                Ok(schema)
            }
            Err(e) => Err(clone_gs_error(&e)),
        }
    }

    // -------------------------------------------------------------------------
    // CoverageReader Cache (`POOL-05`, `POOL-09`)
    // -------------------------------------------------------------------------

    /// Get or open a [`CoverageReader`] (preserving cached COG IFD/header metadata) with Singleflight.
    pub async fn get_or_load_reader<F, Fut>(
        &self,
        resource: &ResourceInfo,
        loader: F,
    ) -> GsResult<Arc<dyn CoverageReader>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = GsResult<Arc<dyn CoverageReader>>>,
    {
        let key = (resource.id, resource.version);
        if let Some(hit) = self.readers.get(&key).await {
            self.record_hit();
            return Ok(hit);
        }
        let mut loaded_here = false;
        let res = self
            .readers
            .try_get_with(key, async {
                loaded_here = true;
                loader().await
            })
            .await;
        match res {
            Ok(reader) => {
                if loaded_here {
                    self.record_miss();
                } else {
                    self.record_hit();
                }
                self.track_resource(resource.store_id, resource.id, resource.version);
                Ok(reader)
            }
            Err(e) => Err(clone_gs_error(&e)),
        }
    }

    fn track_resource(&self, store_id: StoreId, resource_id: ResourceId, version: u64) {
        self.store_resources
            .entry(store_id)
            .or_default()
            .insert(resource_id);
        self.resource_versions
            .entry(resource_id)
            .or_default()
            .insert(version);
    }

    // -------------------------------------------------------------------------
    // Compiled StyleIR Cache (`POOL-06`, `POOL-09`)
    // -------------------------------------------------------------------------

    /// Get or compile [`StyleIR`] for `style` using a [`StyleCompiler`].
    pub async fn get_or_compile_style(
        &self,
        style: &StyleInfo,
        compiler: &dyn StyleCompiler,
    ) -> GsResult<Arc<StyleIR>> {
        self.get_or_load_style_with(style, || async move {
            if let Some(precompiled) = &style.compiled_ir {
                return Ok(Arc::new(precompiled.clone()));
            }
            let (ir, _report) = compiler.parse(style.format, &style.raw_content)?;
            Ok(Arc::new(ir))
        })
        .await
    }

    /// Get or load compiled [`StyleIR`] with a custom async loader and Singleflight coalescing.
    pub async fn get_or_load_style_with<F, Fut>(
        &self,
        style: &StyleInfo,
        loader: F,
    ) -> GsResult<Arc<StyleIR>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = GsResult<Arc<StyleIR>>>,
    {
        let key = (style.id, style.version);
        if let Some(hit) = self.styles.get(&key).await {
            self.record_hit();
            return Ok(hit);
        }
        let mut loaded_here = false;
        let res = self
            .styles
            .try_get_with(key, async {
                loaded_here = true;
                loader().await
            })
            .await;
        match res {
            Ok(ir) => {
                if loaded_here {
                    self.record_miss();
                } else {
                    self.record_hit();
                }
                self.style_versions
                    .entry(style.id)
                    .or_default()
                    .insert(style.version);
                Ok(ir)
            }
            Err(e) => Err(clone_gs_error(&e)),
        }
    }

    // -------------------------------------------------------------------------
    // CRS Transform Cache (`POOL-07`, `POOL-09`)
    // -------------------------------------------------------------------------

    /// Get or construct a cached [`CoordTransform`] between `source` and `target` CRS.
    pub async fn get_or_load_crs_transform(
        &self,
        source: &CrsRef,
        target: &CrsRef,
        registry: &dyn CrsRegistry,
    ) -> GsResult<Arc<dyn CoordTransform>> {
        let key = (source.clone(), target.clone());
        if let Some(hit) = self.crs_transforms.get(&key).await {
            self.record_hit();
            return Ok(hit);
        }
        let mut loaded_here = false;
        let res = self
            .crs_transforms
            .try_get_with(key, async {
                loaded_here = true;
                registry.transform(source, target)
            })
            .await;
        match res {
            Ok(tf) => {
                if loaded_here {
                    self.record_miss();
                } else {
                    self.record_hit();
                }
                Ok(tf)
            }
            Err(e) => Err(clone_gs_error(&e)),
        }
    }

    // -------------------------------------------------------------------------
    // Remote Capabilities TTL Cache (`POOL-08`, `POOL-09`)
    // -------------------------------------------------------------------------

    /// Get or fetch remote WMS/WMTS/WFS Capabilities with TTL expiry and Singleflight coalescing.
    pub async fn get_or_fetch_capabilities<F, Fut>(
        &self,
        store_id: StoreId,
        endpoint_url: &str,
        loader: F,
    ) -> GsResult<Arc<CachedCapabilities>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = GsResult<CachedCapabilities>>,
    {
        self.check_circuit_before_call(store_id)?;
        let key = (store_id, endpoint_url.to_owned());
        if let Some(hit) = self.remote_capabilities.get(&key).await {
            self.record_hit();
            return Ok(hit);
        }
        let mut loaded_here = false;
        let res = self
            .remote_capabilities
            .try_get_with(key, async {
                loaded_here = true;
                loader().await.map(Arc::new)
            })
            .await;
        match res {
            Ok(caps) => {
                if loaded_here {
                    self.record_miss();
                } else {
                    self.record_hit();
                }
                self.store_remote_urls
                    .entry(store_id)
                    .or_default()
                    .insert(endpoint_url.to_owned());
                self.record_circuit_success(store_id);
                Ok(caps)
            }
            Err(e) => {
                self.record_circuit_failure(store_id, &e.to_string());
                Err(clone_gs_error(&e))
            }
        }
    }

    // -------------------------------------------------------------------------
    // Circuit Breaker & Health Check (`POOL-12`)
    // -------------------------------------------------------------------------

    fn check_circuit_before_call(&self, store_id: StoreId) -> GsResult<()> {
        let Some(entry_ref) = self.circuits.get(&store_id) else {
            return Ok(());
        };
        let mut entry = entry_ref.lock();
        if entry.state == CircuitState::Open {
            let elapsed = entry.opened_at.map_or(Duration::ZERO, |t| t.elapsed());
            if elapsed >= self.config.circuit_breaker.open_duration {
                entry.state = CircuitState::HalfOpen;
                entry.half_open_successes = 0;
                Ok(())
            } else {
                let remaining = self
                    .config
                    .circuit_breaker
                    .open_duration
                    .saturating_sub(elapsed);
                Err(GsError::Store {
                    message: format!(
                        "circuit breaker OPEN for store {store_id} (retry in {}ms): {}",
                        remaining.as_millis(),
                        entry
                            .last_error
                            .as_deref()
                            .unwrap_or("consecutive failures")
                    ),
                })
            }
        } else {
            Ok(())
        }
    }

    /// Record a successful operation against `store_id` (updates circuit breaker state).
    pub fn record_circuit_success(&self, store_id: StoreId) {
        let entry_ref = self.circuits.entry(store_id).or_default();
        let mut entry = entry_ref.lock();
        entry.total_successes = entry.total_successes.saturating_add(1);
        entry.consecutive_failures = 0;
        entry.last_checked_at = Some(Utc::now());
        if entry.state == CircuitState::HalfOpen {
            entry.half_open_successes = entry.half_open_successes.saturating_add(1);
            if entry.half_open_successes
                >= self
                    .config
                    .circuit_breaker
                    .half_open_success_threshold
                    .max(1)
            {
                entry.state = CircuitState::Closed;
                entry.opened_at = None;
                entry.last_error = None;
            }
        } else {
            entry.state = CircuitState::Closed;
            entry.opened_at = None;
        }
    }

    /// Record a failure against `store_id` (trips circuit breaker open once threshold is hit).
    pub fn record_circuit_failure(&self, store_id: StoreId, error_message: &str) {
        let entry_ref = self.circuits.entry(store_id).or_default();
        let mut entry = entry_ref.lock();
        entry.total_failures = entry.total_failures.saturating_add(1);
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        entry.last_error = Some(error_message.to_owned());
        entry.last_checked_at = Some(Utc::now());

        let threshold = self.config.circuit_breaker.failure_threshold.max(1);
        if entry.state == CircuitState::HalfOpen || entry.consecutive_failures >= threshold {
            entry.state = CircuitState::Open;
            entry.opened_at = Some(Instant::now());
            entry.half_open_successes = 0;
            metrics::counter!("gs_resource_pool_circuit_opened_total").increment(1);
        }
    }

    /// Inspect current health / circuit breaker status of `store_id` (`POOL-12`).
    #[must_use]
    pub fn store_health(&self, store_id: StoreId) -> StoreHealthStatus {
        let Some(entry_ref) = self.circuits.get(&store_id) else {
            return StoreHealthStatus {
                store_id,
                state: CircuitState::Closed,
                consecutive_failures: 0,
                total_failures: 0,
                total_successes: 0,
                last_error: None,
                last_checked_at: None,
            };
        };
        let entry = entry_ref.lock();
        let effective_state = if entry.state == CircuitState::Open
            && entry
                .opened_at
                .is_some_and(|t| t.elapsed() >= self.config.circuit_breaker.open_duration)
        {
            CircuitState::HalfOpen
        } else {
            entry.state
        };
        StoreHealthStatus {
            store_id,
            state: effective_state,
            consecutive_failures: entry.consecutive_failures,
            total_failures: entry.total_failures,
            total_successes: entry.total_successes,
            last_error: entry.last_error.clone(),
            last_checked_at: entry.last_checked_at,
        }
    }

    /// Inspect health status for all tracked stores (`POOL-12`).
    #[must_use]
    pub fn all_store_health(&self) -> Vec<StoreHealthStatus> {
        let ids: Vec<StoreId> = self.circuits.iter().map(|e| *e.key()).collect();
        ids.into_iter().map(|id| self.store_health(id)).collect()
    }

    /// Actively probe a store via its [`StoreFactoryRegistry`] and update its circuit breaker (`POOL-12`).
    pub async fn probe_store_health(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
        factories: &StoreFactoryRegistry,
    ) -> GsResult<ConnectionTestResult> {
        let factory = factories
            .get(&store.store_type)
            .ok_or_else(|| GsError::not_found("store_factory", &store.store_type))?;
        match factory.test_connection(ctx, &store.connection_params).await {
            Ok(res) => {
                if res.ok {
                    self.record_circuit_success(store.id);
                } else {
                    self.record_circuit_failure(store.id, &res.message);
                }
                Ok(res)
            }
            Err(e) => {
                self.record_circuit_failure(store.id, &e.to_string());
                Err(e)
            }
        }
    }

    // -------------------------------------------------------------------------
    // Event-Driven Precision Invalidation & Manual Reset (`POOL-10`, `POOL-13`)
    // -------------------------------------------------------------------------

    /// Spawn a background task subscribing to `events` and precisely invalidating affected
    /// caches whenever catalog changes occur (`POOL-10`).
    pub fn spawn_event_listener(
        self: Arc<Self>,
        events: &EventBus,
        cancel: CancellationToken,
    ) -> JoinHandle<()> {
        let mut rx = events.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = cancel.cancelled() => break,
                    msg = rx.recv() => {
                        match msg {
                            Ok(envelope) => {
                                self.handle_event(&envelope.event).await;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                                tracing::warn!(skipped, "ResourcePool event subscriber lagged; resetting all caches");
                                self.reset_all().await;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        })
    }

    /// Process a single [`CatalogEvent`] and precisely invalidate affected pool entries (`POOL-10`).
    pub async fn handle_event(&self, event: &CatalogEvent) {
        match event {
            CatalogEvent::StoreChanged { store_id, .. } => {
                self.invalidate_store(*store_id).await;
            }
            CatalogEvent::ResourceChanged { resource_id, .. } => {
                self.invalidate_resource(*resource_id).await;
            }
            CatalogEvent::StyleChanged { style_id, .. } => {
                self.invalidate_style(*style_id).await;
            }
            CatalogEvent::WorkspaceChanged {
                op: ChangeOp::Removed,
                ..
            }
            | CatalogEvent::CatalogReloaded { .. } => {
                self.reset_all().await;
            }
            _ => {}
        }
    }

    /// Precisely invalidate cached handles, schemas, readers, remote capabilities, and circuit
    /// breaker state for a single store (`POOL-10`, `POOL-13`).
    pub async fn invalidate_store(&self, store_id: StoreId) {
        self.invalidations.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_resource_pool_invalidations_total", "scope" => "store").increment(1);

        if let Some((_, versions)) = self.store_versions.remove(&store_id) {
            for v in versions {
                self.store_bindings.invalidate(&(store_id, v)).await;
            }
        }
        if let Some((_, shared_key)) = self.store_to_shared_key.remove(&store_id) {
            let mut should_evict_shared = true;
            if let Some(mut holders) = self.shared_key_holders.get_mut(&shared_key) {
                holders.remove(&store_id);
                should_evict_shared = holders.is_empty();
            }
            if should_evict_shared {
                self.shared_key_holders.remove(&shared_key);
                self.shared_stores.invalidate(&shared_key).await;
            }
        }
        if let Some((_, resources)) = self.store_resources.remove(&store_id) {
            for rid in resources {
                self.invalidate_resource(rid).await;
            }
        }
        if let Some((_, urls)) = self.store_remote_urls.remove(&store_id) {
            for url in urls {
                self.remote_capabilities.invalidate(&(store_id, url)).await;
            }
        }
        self.circuits.remove(&store_id);
        self.shared_stores.run_pending_tasks().await;
    }

    /// Precisely invalidate cached [`FeatureSchema`] and [`CoverageReader`] for a resource (`POOL-10`).
    pub async fn invalidate_resource(&self, resource_id: ResourceId) {
        self.invalidations.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_resource_pool_invalidations_total", "scope" => "resource")
            .increment(1);
        if let Some((_, versions)) = self.resource_versions.remove(&resource_id) {
            for v in versions {
                self.schemas.invalidate(&(resource_id, v)).await;
                self.readers.invalidate(&(resource_id, v)).await;
            }
        }
    }

    /// Precisely invalidate cached compiled [`StyleIR`] for a style (`POOL-10`).
    pub async fn invalidate_style(&self, style_id: StyleId) {
        self.invalidations.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_resource_pool_invalidations_total", "scope" => "style").increment(1);
        if let Some((_, versions)) = self.style_versions.remove(&style_id) {
            for v in versions {
                self.styles.invalidate(&(style_id, v)).await;
            }
        }
    }

    /// Reset all caches, shared handles, and circuit breakers (equivalent to legacy catalog reset, `POOL-13`).
    pub async fn reset_all(&self) {
        self.invalidations.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_resource_pool_invalidations_total", "scope" => "all").increment(1);
        self.shared_stores.invalidate_all();
        self.store_bindings.invalidate_all();
        self.schemas.invalidate_all();
        self.readers.invalidate_all();
        self.styles.invalidate_all();
        self.crs_transforms.invalidate_all();
        self.remote_capabilities.invalidate_all();

        self.store_versions.clear();
        self.store_to_shared_key.clear();
        self.shared_key_holders.clear();
        self.store_resources.clear();
        self.resource_versions.clear();
        self.style_versions.clear();
        self.store_remote_urls.clear();
        self.circuits.clear();

        self.shared_stores.run_pending_tasks().await;
        self.store_bindings.run_pending_tasks().await;
        self.schemas.run_pending_tasks().await;
        self.readers.run_pending_tasks().await;
        self.styles.run_pending_tasks().await;
        self.crs_transforms.run_pending_tasks().await;
        self.remote_capabilities.run_pending_tasks().await;
    }

    /// Trigger pending idle eviction maintenance and return current pool statistics (`POOL-11`).
    pub async fn stats(&self) -> ResourcePoolStats {
        self.shared_stores.run_pending_tasks().await;
        self.store_bindings.run_pending_tasks().await;
        self.schemas.run_pending_tasks().await;
        self.readers.run_pending_tasks().await;
        self.styles.run_pending_tasks().await;
        self.crs_transforms.run_pending_tasks().await;
        self.remote_capabilities.run_pending_tasks().await;

        let open_circuits = self
            .circuits
            .iter()
            .filter(|e| e.value().lock().state == CircuitState::Open)
            .count();

        ResourcePoolStats {
            cached_shared_stores: self.shared_stores.entry_count(),
            cached_store_bindings: self.store_bindings.entry_count(),
            cached_schemas: self.schemas.entry_count(),
            cached_readers: self.readers.entry_count(),
            cached_styles: self.styles.entry_count(),
            cached_crs_transforms: self.crs_transforms.entry_count(),
            cached_remote_capabilities: self.remote_capabilities.entry_count(),
            active_connections: self.active_connections.load(Ordering::Relaxed),
            global_max_connections: self.config.global_max_connections,
            open_circuits,
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
            cache_misses: self.cache_misses.load(Ordering::Relaxed),
            invalidations: self.invalidations.load(Ordering::Relaxed),
        }
    }

    fn record_hit(&self) {
        self.cache_hits.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_resource_pool_hits_total").increment(1);
    }

    fn record_miss(&self) {
        self.cache_misses.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_resource_pool_misses_total").increment(1);
    }
}

fn clone_gs_error(err: &GsError) -> GsError {
    match err {
        GsError::MissingParameter { locator, message } => GsError::MissingParameter {
            locator: locator.clone(),
            message: message.clone(),
        },
        GsError::InvalidParameter { locator, message } => GsError::InvalidParameter {
            locator: locator.clone(),
            message: message.clone(),
        },
        GsError::Validation { message, locator } => GsError::Validation {
            message: message.clone(),
            locator: locator.clone(),
        },
        GsError::NotFound { entity, identifier } => GsError::NotFound {
            entity: entity.clone(),
            identifier: identifier.clone(),
        },
        GsError::Conflict { message } => GsError::Conflict {
            message: message.clone(),
        },
        GsError::PreconditionFailed { message } => GsError::PreconditionFailed {
            message: message.clone(),
        },
        GsError::Unauthorized { message } => GsError::Unauthorized {
            message: message.clone(),
        },
        GsError::Forbidden { message } => GsError::Forbidden {
            message: message.clone(),
        },
        GsError::UnsupportedFormat { format, message } => GsError::UnsupportedFormat {
            format: format.clone(),
            message: message.clone(),
        },
        GsError::UnsupportedOperation { operation, message } => GsError::UnsupportedOperation {
            operation: operation.clone(),
            message: message.clone(),
        },
        GsError::Crs { message, code } => GsError::Crs {
            message: message.clone(),
            code: code.clone(),
        },
        GsError::Filter { message } => GsError::Filter {
            message: message.clone(),
        },
        GsError::Style { message } => GsError::Style {
            message: message.clone(),
        },
        GsError::Store { message } => GsError::Store {
            message: message.clone(),
        },
        GsError::Query { message } => GsError::Query {
            message: message.clone(),
        },
        GsError::Render { message } => GsError::Render {
            message: message.clone(),
        },
        GsError::Security { message } => GsError::Security {
            message: message.clone(),
        },
        GsError::RateLimited { message } => GsError::RateLimited {
            message: message.clone(),
        },
        GsError::Timeout { message } => GsError::Timeout {
            message: message.clone(),
        },
        GsError::Cancelled => GsError::Cancelled,
        GsError::MemoryBudgetExceeded {
            requested_bytes,
            available_bytes,
        } => GsError::MemoryBudgetExceeded {
            requested_bytes: *requested_bytes,
            available_bytes: *available_bytes,
        },
        GsError::PayloadTooLarge { limit_bytes } => GsError::PayloadTooLarge {
            limit_bytes: *limit_bytes,
        },
        GsError::Crypto { message } => GsError::Crypto {
            message: message.clone(),
        },
        GsError::Config { message } => GsError::Config {
            message: message.clone(),
        },
        GsError::ExternalService { message } => GsError::ExternalService {
            message: message.clone(),
        },
        GsError::Internal { message } => GsError::Internal {
            message: message.clone(),
        },
    }
}
