//! QoS concurrency isolation, token-bucket rate limiting, IP allow/deny lists,
//! and queue-timeout Tower middleware (`QOS-01`..`QOS-09`).
//!
//! Isolates heavy workloads (`render`, `wfs_export`, `wcs`, `process`) from lightweight
//! cached tiles (`tile_hit`) and administrative control-plane endpoints (`admin`) using
//! independent bounded Tokio semaphores and monotonic per-IP / per-user token buckets.

use crate::auth::desktop_guard::error_to_problem_response;
use crate::auth::ClientPeerIp;
use axum::body::Body;
use axum::response::{IntoResponse, Response};
use dashmap::DashMap;
use futures::future::BoxFuture;
use gs_kernel::{GsError, SecurityPrincipal};
use http::header::{HeaderValue, CONTENT_TYPE, RETRY_AFTER};
use http::{Request, StatusCode};
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tower::{Layer, Service};

/// Isolated workload concurrency pool (`QOS-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QosPool {
    Render,
    TileHit,
    WfsExport,
    Wcs,
    Process,
    Admin,
}

impl QosPool {
    /// All six canonical workload pools.
    pub const ALL: [Self; 6] = [
        Self::Render,
        Self::TileHit,
        Self::WfsExport,
        Self::Wcs,
        Self::Process,
        Self::Admin,
    ];
}

/// Classify an HTTP request path and optional query string into a [`QosPool`] (`QOS-02`).
#[must_use]
pub fn classify_qos_pool(path: &str, query: Option<&str>) -> QosPool {
    let lower = path.to_ascii_lowercase();
    if lower == "/api/v1" || lower.starts_with("/api/v1/") {
        return QosPool::Admin;
    }
    if lower.contains("/ogc/processes") {
        return QosPool::Process;
    }
    if lower.starts_with("/tiles/")
        || lower.starts_with("/tms/")
        || lower.contains("/gwc/")
        || lower.contains("/wmts")
        || lower.contains("/ogc/tiles")
    {
        return QosPool::TileHit;
    }
    if lower.contains("/wcs") || lower.contains("/ogc/coverages") {
        return QosPool::Wcs;
    }
    if lower.contains("/wfs") || lower.contains("/ogc/features") {
        return QosPool::WfsExport;
    }

    if let Some(q) = query {
        let mut is_tiled = false;
        let mut service = None;
        for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
            if k.eq_ignore_ascii_case("service") {
                service = Some(v.to_ascii_uppercase());
            } else if k.eq_ignore_ascii_case("tiled") && v.eq_ignore_ascii_case("true") {
                is_tiled = true;
            }
        }
        if let Some(svc) = service {
            match svc.as_str() {
                "WMTS" => return QosPool::TileHit,
                "WCS" => return QosPool::Wcs,
                "WFS" => return QosPool::WfsExport,
                "WMS" if is_tiled => return QosPool::TileHit,
                "WMS" => return QosPool::Render,
                _ => {}
            }
        } else if is_tiled {
            return QosPool::TileHit;
        }
    }

    QosPool::Render
}

/// IP CIDR allow/deny access control list (`QOS-08`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpAccessList {
    /// If non-empty, ONLY clients matching at least one CIDR here are permitted.
    #[serde(default)]
    pub allow_list: Vec<IpNet>,
    /// Any client matching a CIDR here is unconditionally rejected (takes precedence over `allow_list`).
    #[serde(default)]
    pub deny_list: Vec<IpNet>,
}

impl IpAccessList {
    /// Returns `true` if `ip` is permitted by this allow/deny list.
    #[must_use]
    pub fn is_allowed(&self, ip: IpAddr) -> bool {
        let norm = normalize_ip(ip);
        if self.deny_list.iter().any(|cidr| cidr.contains(&norm)) {
            return false;
        }
        if self.allow_list.is_empty() {
            return true;
        }
        self.allow_list.iter().any(|cidr| cidr.contains(&norm))
    }
}

/// Token-bucket rate limiter parameters (`QOS-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenBucketConfig {
    /// Maximum burst size (tokens).
    pub capacity: f64,
    /// Continuous token replenishment rate (tokens per second).
    pub refill_per_sec: f64,
    /// Maximum number of distinct keys tracked concurrently.
    pub max_tracked_keys: usize,
}

impl Default for TokenBucketConfig {
    fn default() -> Self {
        Self {
            capacity: 100.0,
            refill_per_sec: 20.0,
            max_tracked_keys: 65_536,
        }
    }
}

#[derive(Debug, Clone)]
struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

/// Thread-safe monotonic token-bucket rate limiter keyed by IP or username (`QOS-03`).
#[derive(Debug)]
pub struct TokenBucketLimiter {
    config: TokenBucketConfig,
    buckets: DashMap<String, BucketState>,
}

impl TokenBucketLimiter {
    #[must_use]
    pub fn new(config: TokenBucketConfig) -> Self {
        Self {
            config,
            buckets: DashMap::new(),
        }
    }

    /// Attempt to consume `cost` tokens for `key` at timestamp `now`.
    ///
    /// Returns `Ok(())` on success, or `Err(retry_after)` indicating when `cost` tokens will be available.
    pub fn try_acquire_at(&self, key: &str, cost: f64, now: Instant) -> Result<(), Duration> {
        let cap = self.config.capacity.max(1.0);
        let rate = self.config.refill_per_sec.max(0.001);
        let cost = cost.max(0.0);

        // Opportunistic size cap to prevent unbounded memory growth under IP-spoof floods.
        if self.buckets.len() >= self.config.max_tracked_keys.max(16)
            && !self.buckets.contains_key(key)
        {
            let stale_cutoff = Duration::from_secs(((cap / rate).ceil() as u64).max(60));
            self.buckets
                .retain(|_, b| now.saturating_duration_since(b.last_refill) < stale_cutoff);
        }

        let mut entry = self
            .buckets
            .entry(key.to_owned())
            .or_insert_with(|| BucketState {
                tokens: cap,
                last_refill: now,
            });

        let elapsed = now
            .saturating_duration_since(entry.last_refill)
            .as_secs_f64();
        if elapsed > 0.0 {
            entry.tokens = (entry.tokens + elapsed * rate).min(cap);
            entry.last_refill = now;
        }

        if entry.tokens >= cost {
            entry.tokens -= cost;
            Ok(())
        } else {
            let deficit = cost - entry.tokens;
            let wait_secs = (deficit / rate).max(0.001);
            Err(Duration::from_secs_f64(wait_secs))
        }
    }

    /// Attempt to consume 1 token for `key` at `Instant::now()`.
    pub fn try_acquire(&self, key: &str) -> Result<(), Duration> {
        self.try_acquire_at(key, 1.0, Instant::now())
    }
}

/// Complete QoS resource governance configuration (`QOS-01`..`QOS-09`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QosConfig {
    /// Server-wide simultaneous in-flight request cap (`QOS-01`).
    pub global_max_concurrency: usize,
    /// Per-workload isolated semaphore capacities (`QOS-02`).
    pub pool_limits: BTreeMap<QosPool, usize>,
    /// Maximum time a request may wait for a semaphore slot before failing with `503` (`QOS-04`).
    pub queue_timeout_ms: u64,
    /// Optional per-pool execution timeout (`QOS-05`) returning `504 Gateway Timeout`.
    #[serde(default)]
    pub pool_execution_timeouts_ms: BTreeMap<QosPool, u64>,
    /// Optional per-IP token bucket (`QOS-03`).
    pub per_ip_rate_limit: Option<TokenBucketConfig>,
    /// Optional per-authenticated-user token bucket (`QOS-03`).
    pub per_user_rate_limit: Option<TokenBucketConfig>,
    /// IP CIDR allow/deny list (`QOS-08`).
    #[serde(default)]
    pub ip_access_list: IpAccessList,
    /// Allow `Admin` pool requests to bypass global saturation so operators are never locked out (`QOS-09`).
    pub admin_bypasses_global_cap: bool,
}

impl Default for QosConfig {
    fn default() -> Self {
        let mut pool_limits = BTreeMap::new();
        pool_limits.insert(QosPool::Render, 32);
        pool_limits.insert(QosPool::TileHit, 256);
        pool_limits.insert(QosPool::WfsExport, 16);
        pool_limits.insert(QosPool::Wcs, 8);
        pool_limits.insert(QosPool::Process, 8);
        pool_limits.insert(QosPool::Admin, 32);

        Self {
            global_max_concurrency: 256,
            pool_limits,
            queue_timeout_ms: 2_000,
            pool_execution_timeouts_ms: BTreeMap::new(),
            per_ip_rate_limit: Some(TokenBucketConfig::default()),
            per_user_rate_limit: None,
            ip_access_list: IpAccessList::default(),
            admin_bypasses_global_cap: true,
        }
    }
}

/// Specific QoS rejection reason mapped to HTTP status codes (`403`, `429`, `503`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QosRejection {
    IpDenied {
        client_ip: IpAddr,
    },
    RateLimited {
        scope: &'static str,
        retry_after: Duration,
    },
    ConcurrencyQueueTimeout {
        pool: QosPool,
        retry_after: Duration,
    },
}

impl QosRejection {
    /// Convert rejection into an RFC 7807 `application/problem+json` HTTP response with `Retry-After`.
    #[must_use]
    pub fn into_response(self) -> Response {
        match self {
            Self::IpDenied { client_ip } => {
                let err = GsError::Forbidden {
                    message: format!("client IP '{client_ip}' is blocked by IP access policy"),
                };
                error_to_problem_response(&err)
            }
            Self::RateLimited { scope, retry_after } => {
                let err = GsError::RateLimited {
                    message: format!("rate limit exceeded ({scope} token bucket)"),
                };
                let mut resp = error_to_problem_response(&err);
                attach_retry_after(&mut resp, retry_after);
                resp
            }
            Self::ConcurrencyQueueTimeout { pool, retry_after } => {
                let problem = GsError::MemoryBudgetExceeded {
                    requested_bytes: 0,
                    available_bytes: 0,
                }
                .to_problem_details(None, None);
                let payload = serde_json::json!({
                    "type": "urn:geoserver-rs:problem:service-overloaded",
                    "title": "Service Unavailable",
                    "status": 503,
                    "detail": format!("concurrency queue timed out for QoS pool '{pool:?}'"),
                    "code": problem.code,
                });
                let mut resp =
                    (StatusCode::SERVICE_UNAVAILABLE, payload.to_string()).into_response();
                resp.headers_mut().insert(
                    CONTENT_TYPE,
                    HeaderValue::from_static("application/problem+json"),
                );
                attach_retry_after(&mut resp, retry_after);
                resp
            }
        }
    }
}

fn attach_retry_after(resp: &mut Response, delay: Duration) {
    let secs = delay.as_secs().max(1);
    if let Ok(val) = HeaderValue::from_str(&secs.to_string()) {
        resp.headers_mut().insert(RETRY_AFTER, val);
    }
}

/// RAII concurrency guard releasing both pool and global semaphore permits on drop.
#[derive(Debug)]
pub struct QosPermitGuard {
    _pool_permit: OwnedSemaphorePermit,
    _global_permit: Option<OwnedSemaphorePermit>,
    active_counter: Arc<AtomicUsize>,
    pool: QosPool,
}

impl QosPermitGuard {
    #[must_use]
    pub const fn pool(&self) -> QosPool {
        self.pool
    }
}

impl Drop for QosPermitGuard {
    fn drop(&mut self) {
        self.active_counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Observable counters snapshot for Prometheus/admin diagnostics (`QOS-01`..`QOS-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QosMetricsSnapshot {
    pub active_requests: usize,
    pub rejected_ip: u64,
    pub rejected_rate_limit: u64,
    pub rejected_concurrency: u64,
    pub timed_out_execution: u64,
    pub pool_available_permits: BTreeMap<QosPool, usize>,
}

/// Central QoS resource governor coordinating semaphores, token buckets, and IP ACLs (`QOS-01`..`QOS-09`).
#[derive(Debug)]
pub struct QosGovernor {
    config: QosConfig,
    global_sem: Arc<Semaphore>,
    pool_sems: BTreeMap<QosPool, Arc<Semaphore>>,
    ip_limiter: Option<TokenBucketLimiter>,
    user_limiter: Option<TokenBucketLimiter>,
    active_requests: Arc<AtomicUsize>,
    rejected_ip: AtomicU64,
    rejected_rate_limit: AtomicU64,
    rejected_concurrency: AtomicU64,
    timed_out_execution: AtomicU64,
}

impl QosGovernor {
    #[must_use]
    pub fn new(config: QosConfig) -> Self {
        let global_sem = Arc::new(Semaphore::new(config.global_max_concurrency.max(1)));
        let mut pool_sems = BTreeMap::new();
        for pool in QosPool::ALL {
            let cap = config
                .pool_limits
                .get(&pool)
                .copied()
                .unwrap_or(config.global_max_concurrency)
                .max(1);
            pool_sems.insert(pool, Arc::new(Semaphore::new(cap)));
        }
        let ip_limiter = config
            .per_ip_rate_limit
            .clone()
            .map(TokenBucketLimiter::new);
        let user_limiter = config
            .per_user_rate_limit
            .clone()
            .map(TokenBucketLimiter::new);

        Self {
            config,
            global_sem,
            pool_sems,
            ip_limiter,
            user_limiter,
            active_requests: Arc::new(AtomicUsize::new(0)),
            rejected_ip: AtomicU64::new(0),
            rejected_rate_limit: AtomicU64::new(0),
            rejected_concurrency: AtomicU64::new(0),
            timed_out_execution: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn config(&self) -> &QosConfig {
        &self.config
    }

    /// Enforce IP access policy, token buckets, and acquire pool + global semaphore permits.
    pub async fn acquire(
        &self,
        pool: QosPool,
        client_ip: IpAddr,
        principal: Option<&SecurityPrincipal>,
    ) -> Result<QosPermitGuard, QosRejection> {
        // 1. IP allow/deny list (`QOS-08`).
        if !self.config.ip_access_list.is_allowed(client_ip) {
            self.rejected_ip.fetch_add(1, Ordering::Relaxed);
            return Err(QosRejection::IpDenied { client_ip });
        }

        // 2. Per-IP and per-user token buckets (`QOS-03`).
        let is_admin = principal.is_some_and(SecurityPrincipal::is_admin);
        if !(is_admin && pool == QosPool::Admin && self.config.admin_bypasses_global_cap) {
            if let Some(Err(retry_after)) = self
                .ip_limiter
                .as_ref()
                .map(|lim| lim.try_acquire(&client_ip.to_string()))
            {
                self.rejected_rate_limit.fetch_add(1, Ordering::Relaxed);
                return Err(QosRejection::RateLimited {
                    scope: "ip",
                    retry_after,
                });
            }
            if let Some(Err(retry_after)) = self
                .user_limiter
                .as_ref()
                .zip(principal.filter(|p| !p.is_anonymous()))
                .map(|(lim, p)| lim.try_acquire(&p.username))
            {
                self.rejected_rate_limit.fetch_add(1, Ordering::Relaxed);
                return Err(QosRejection::RateLimited {
                    scope: "user",
                    retry_after,
                });
            }
        }

        // 3. Isolated pool semaphore + global concurrency cap with bounded queue timeout (`QOS-01`, `QOS-02`, `QOS-04`).
        let timeout = Duration::from_millis(self.config.queue_timeout_ms);
        let deadline = Instant::now() + timeout;

        let pool_sem = self
            .pool_sems
            .get(&pool)
            .cloned()
            .unwrap_or_else(|| Arc::clone(&self.global_sem));

        let pool_permit = acquire_with_deadline(pool_sem, deadline)
            .await
            .ok_or_else(|| {
                self.rejected_concurrency.fetch_add(1, Ordering::Relaxed);
                QosRejection::ConcurrencyQueueTimeout {
                    pool,
                    retry_after: Duration::from_secs(1),
                }
            })?;

        let bypass_global = pool == QosPool::Admin && self.config.admin_bypasses_global_cap;
        let global_permit = if bypass_global {
            None
        } else {
            let permit = acquire_with_deadline(Arc::clone(&self.global_sem), deadline)
                .await
                .ok_or_else(|| {
                    self.rejected_concurrency.fetch_add(1, Ordering::Relaxed);
                    QosRejection::ConcurrencyQueueTimeout {
                        pool,
                        retry_after: Duration::from_secs(1),
                    }
                })?;
            Some(permit)
        };

        self.active_requests.fetch_add(1, Ordering::AcqRel);
        Ok(QosPermitGuard {
            _pool_permit: pool_permit,
            _global_permit: global_permit,
            active_counter: Arc::clone(&self.active_requests),
            pool,
        })
    }

    /// Return the configured execution timeout for `pool`, if any (`QOS-05`).
    #[must_use]
    pub fn execution_timeout(&self, pool: QosPool) -> Option<Duration> {
        self.config
            .pool_execution_timeouts_ms
            .get(&pool)
            .copied()
            .filter(|&ms| ms > 0)
            .map(Duration::from_millis)
    }

    /// Record an execution timeout event.
    pub fn record_execution_timeout(&self) {
        self.timed_out_execution.fetch_add(1, Ordering::Relaxed);
    }

    /// Snapshot live concurrency and rejection metrics.
    #[must_use]
    pub fn metrics(&self) -> QosMetricsSnapshot {
        let pool_available_permits = self
            .pool_sems
            .iter()
            .map(|(&pool, sem)| (pool, sem.available_permits()))
            .collect();
        QosMetricsSnapshot {
            active_requests: self.active_requests.load(Ordering::Acquire),
            rejected_ip: self.rejected_ip.load(Ordering::Relaxed),
            rejected_rate_limit: self.rejected_rate_limit.load(Ordering::Relaxed),
            rejected_concurrency: self.rejected_concurrency.load(Ordering::Relaxed),
            timed_out_execution: self.timed_out_execution.load(Ordering::Relaxed),
            pool_available_permits,
        }
    }
}

async fn acquire_with_deadline(
    sem: Arc<Semaphore>,
    deadline: Instant,
) -> Option<OwnedSemaphorePermit> {
    if let Ok(permit) = sem.clone().try_acquire_owned() {
        return Some(permit);
    }
    let remaining = deadline.checked_duration_since(Instant::now())?;
    if remaining.is_zero() {
        return None;
    }
    tokio::time::timeout(remaining, sem.acquire_owned())
        .await
        .ok()?
        .ok()
}

/// Tower [`Layer`] enforcing [`QosGovernor`] isolation, rate limits, IP ACLs, and timeouts (`QOS-01`..`QOS-09`).
#[derive(Debug, Clone)]
pub struct QosLayer {
    governor: Arc<QosGovernor>,
}

impl QosLayer {
    #[must_use]
    pub fn new(governor: Arc<QosGovernor>) -> Self {
        Self { governor }
    }
}

impl<S> Layer<S> for QosLayer {
    type Service = QosService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        QosService {
            inner,
            governor: Arc::clone(&self.governor),
        }
    }
}

/// Tower [`Service`] enforcing QoS concurrency pools and rate limiting.
#[derive(Debug, Clone)]
pub struct QosService<S> {
    inner: S,
    governor: Arc<QosGovernor>,
}

impl<S> Service<Request<Body>> for QosService<S>
where
    S: Service<Request<Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        let governor = Arc::clone(&self.governor);
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);

        Box::pin(async move {
            let pool = classify_qos_pool(req.uri().path(), req.uri().query());
            let client_ip = req
                .extensions()
                .get::<ClientPeerIp>()
                .map(|c| c.0)
                .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
            let principal = req.extensions().get::<Arc<SecurityPrincipal>>().cloned();

            let _permit = match governor
                .acquire(pool, client_ip, principal.as_deref())
                .await
            {
                Ok(p) => p,
                Err(rej) => return Ok(rej.into_response()),
            };

            if let Some(exec_timeout) = governor.execution_timeout(pool) {
                match tokio::time::timeout(exec_timeout, inner.call(req)).await {
                    Ok(res) => res,
                    Err(_) => {
                        governor.record_execution_timeout();
                        let err = GsError::Timeout {
                            message: format!(
                                "request execution timed out after {}ms in QoS pool '{pool:?}'",
                                exec_timeout.as_millis()
                            ),
                        };
                        Ok(error_to_problem_response(&err))
                    }
                }
            } else {
                inner.call(req).await
            }
        })
    }
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        other => other,
    }
}
