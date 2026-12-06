//! Cascading remote OGC & XYZ store adapters (`CAS-01`..`CAS-08`):
//! - Shared `GuardedHttpClient` enforcing `gs_security::OutboundUrlGuard` SSRF checks (`CAS-06`)
//! - Encrypted credential decryption (`gs_kernel::KeyRing`) + Basic / Bearer / API-Key auth headers (`CAS-05`)
//! - Per-endpoint timeout, exponential-backoff retry, and 3-state Circuit Breaker (`CAS-07`)
//! - Remote WMS, WMTS, WFS, and XYZ/TileJSON adapters.

pub mod wfs;
pub mod wms;
pub mod wmts;
pub mod xyz;

pub use wfs::{parse_wfs_capabilities, CascadingWfsFactory, CascadingWfsStore, WfsFeatureTypeMeta};
pub use wms::{parse_wms_capabilities, CascadingWmsFactory, CascadingWmsStore, WmsLayerMeta};
pub use wmts::{parse_wmts_capabilities, CascadingWmtsFactory, CascadingWmtsStore, WmtsLayerMeta};
pub use xyz::{RemoteXyzStoreFactory, RemoteXyzTileSource};

use base64::Engine;
use bytes::Bytes;
use gs_kernel::{GsError, GsResult, KeyRing, RequestContext, ENC_V1_PREFIX, ENC_V2_PREFIX};
use gs_security::OutboundUrlGuard;
use parking_lot::Mutex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

/// Authentication scheme for cascading remote OGC / tile endpoints (`CAS-05`).
///
/// Any secret string prefixed with `enc:v1:` or `enc:v2:` is transparently decrypted
/// via [`gs_kernel::KeyRing`] before building HTTP headers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CascadeAuth {
    #[default]
    None,
    Basic {
        username: String,
        password: String,
    },
    Bearer {
        token: String,
    },
    ApiKeyHeader {
        header_name: String,
        api_key: String,
    },
    CustomHeaders {
        headers: BTreeMap<String, String>,
    },
}

impl CascadeAuth {
    /// Resolve and decrypt secret fields into a ready-to-send [`HeaderMap`].
    pub fn build_headers(&self, key_ring: Option<&KeyRing>) -> GsResult<HeaderMap> {
        let mut map = HeaderMap::new();
        let decrypt = |raw: &str| -> GsResult<String> {
            if raw.starts_with(ENC_V1_PREFIX) || raw.starts_with(ENC_V2_PREFIX) {
                let kr = key_ring.ok_or_else(|| GsError::Crypto {
                    message: "encrypted cascade credential requires an active MasterKey/KeyRing"
                        .to_owned(),
                })?;
                let secret = kr.decrypt(raw)?;
                String::from_utf8(secret.expose_secret().clone()).map_err(|e| GsError::Crypto {
                    message: format!("decrypted cascade credential is not valid UTF-8: {e}"),
                })
            } else {
                Ok(raw.to_owned())
            }
        };

        match self {
            Self::None => {}
            Self::Basic { username, password } => {
                let pw = decrypt(password)?;
                let encoded =
                    base64::engine::general_purpose::STANDARD.encode(format!("{username}:{pw}"));
                let hv = HeaderValue::from_str(&format!("Basic {encoded}")).map_err(|e| {
                    GsError::invalid_param("authorization", format!("invalid Basic header: {e}"))
                })?;
                map.insert(AUTHORIZATION, hv);
            }
            Self::Bearer { token } => {
                let tok = decrypt(token)?;
                let hv = HeaderValue::from_str(&format!("Bearer {tok}")).map_err(|e| {
                    GsError::invalid_param("authorization", format!("invalid Bearer header: {e}"))
                })?;
                map.insert(AUTHORIZATION, hv);
            }
            Self::ApiKeyHeader {
                header_name,
                api_key,
            } => {
                let val = decrypt(api_key)?;
                let hn = HeaderName::from_bytes(header_name.as_bytes()).map_err(|e| {
                    GsError::invalid_param("header_name", format!("invalid header name: {e}"))
                })?;
                let hv = HeaderValue::from_str(&val).map_err(|e| {
                    GsError::invalid_param("api_key", format!("invalid API key header value: {e}"))
                })?;
                map.insert(hn, hv);
            }
            Self::CustomHeaders { headers } => {
                for (k, v) in headers {
                    let dec = decrypt(v)?;
                    let hn = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
                        GsError::invalid_param("headers", format!("invalid header name '{k}': {e}"))
                    })?;
                    let hv = HeaderValue::from_str(&dec).map_err(|e| {
                        GsError::invalid_param(
                            "headers",
                            format!("invalid header value for '{k}': {e}"),
                        )
                    })?;
                    map.insert(hn, hv);
                }
            }
        }
        Ok(map)
    }
}

/// Circuit breaker state (`CAS-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Debug)]
struct BreakerInner {
    state: CircuitState,
    consecutive_failures: u32,
    opened_at: Option<Instant>,
}

/// Thread-safe 3-state Circuit Breaker protecting cascading calls against unhealthy upstreams (`CAS-07`).
#[derive(Debug)]
pub struct CircuitBreaker {
    failure_threshold: u32,
    reset_timeout: Duration,
    inner: Mutex<BreakerInner>,
}

impl CircuitBreaker {
    #[must_use]
    pub fn new(failure_threshold: u32, reset_timeout: Duration) -> Self {
        Self {
            failure_threshold: failure_threshold.max(1),
            reset_timeout,
            inner: Mutex::new(BreakerInner {
                state: CircuitState::Closed,
                consecutive_failures: 0,
                opened_at: None,
            }),
        }
    }

    /// Return current circuit state.
    #[must_use]
    pub fn state(&self) -> CircuitState {
        let mut guard = self.inner.lock();
        if guard.state == CircuitState::Open {
            if let Some(opened) = guard.opened_at {
                if opened.elapsed() >= self.reset_timeout {
                    guard.state = CircuitState::HalfOpen;
                }
            }
        }
        guard.state
    }

    /// Check whether a new request is allowed through the breaker.
    pub fn check_allow(&self) -> GsResult<()> {
        match self.state() {
            CircuitState::Closed | CircuitState::HalfOpen => Ok(()),
            CircuitState::Open => Err(GsError::ExternalService {
                message: "cascading upstream circuit breaker is OPEN due to repeated failures"
                    .to_owned(),
            }),
        }
    }

    /// Record a successful upstream call, closing the circuit.
    pub fn record_success(&self) {
        let mut guard = self.inner.lock();
        guard.state = CircuitState::Closed;
        guard.consecutive_failures = 0;
        guard.opened_at = None;
    }

    /// Record a failed upstream call, opening the circuit once `failure_threshold` is reached.
    pub fn record_failure(&self) {
        let mut guard = self.inner.lock();
        guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
        if guard.consecutive_failures >= self.failure_threshold
            || guard.state == CircuitState::HalfOpen
        {
            guard.state = CircuitState::Open;
            guard.opened_at = Some(Instant::now());
        }
    }
}

/// Configuration for [`GuardedHttpClient`].
#[derive(Debug, Clone)]
pub struct CascadeHttpOptions {
    pub timeout: Duration,
    pub max_retries: u32,
    pub failure_threshold: u32,
    pub circuit_reset_timeout: Duration,
}

impl Default for CascadeHttpOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
            max_retries: 2,
            failure_threshold: 5,
            circuit_reset_timeout: Duration::from_secs(30),
        }
    }
}

/// Shared outbound HTTP client enforcing SSRF [`OutboundUrlGuard`], auth headers, timeout,
/// retries, and [`CircuitBreaker`] (`CAS-05`, `CAS-06`, `CAS-07`).
pub struct GuardedHttpClient {
    client: reqwest::Client,
    guard: Arc<dyn OutboundUrlGuard>,
    auth_headers: HeaderMap,
    breaker: CircuitBreaker,
    max_retries: u32,
}

impl std::fmt::Debug for GuardedHttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuardedHttpClient")
            .field("breaker_state", &self.breaker.state())
            .field("max_retries", &self.max_retries)
            .finish()
    }
}

impl GuardedHttpClient {
    pub fn new(
        guard: Arc<dyn OutboundUrlGuard>,
        auth: &CascadeAuth,
        key_ring: Option<&KeyRing>,
        opts: CascadeHttpOptions,
    ) -> GsResult<Self> {
        let auth_headers = auth.build_headers(key_ring)?;
        let client = reqwest::Client::builder()
            .timeout(opts.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| GsError::Store {
                message: format!("failed to construct cascade HTTP client: {e}"),
            })?;
        Ok(Self {
            client,
            guard,
            auth_headers,
            breaker: CircuitBreaker::new(opts.failure_threshold, opts.circuit_reset_timeout),
            max_retries: opts.max_retries,
        })
    }

    /// Access the circuit breaker for diagnostics/tests.
    #[must_use]
    pub fn circuit_breaker(&self) -> &CircuitBreaker {
        &self.breaker
    }

    /// Perform an SSRF-validated GET request returning `(status, content_type, body_bytes)`.
    pub async fn get_bytes(
        &self,
        ctx: &RequestContext,
        url: &Url,
    ) -> GsResult<(http::StatusCode, Option<String>, Bytes)> {
        ctx.check_cancelled()?;
        // 1. Always enforce SSRF guard BEFORE touching network or circuit breaker!
        self.guard.validate_url(url)?;
        // 2. Enforce circuit breaker
        self.breaker.check_allow()?;

        let mut last_err: Option<GsError> = None;
        for attempt in 0..=self.max_retries {
            ctx.check_cancelled()?;
            let req = self
                .client
                .get(url.clone())
                .headers(self.auth_headers.clone());
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let ct = resp
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .map(ToOwned::to_owned);
                    if status.is_server_error() {
                        self.breaker.record_failure();
                        last_err = Some(GsError::ExternalService {
                            message: format!("upstream '{}' returned HTTP {}", url, status),
                        });
                        if attempt < self.max_retries {
                            tokio::time::sleep(Duration::from_millis(50 * (1u64 << attempt))).await;
                            continue;
                        }
                        break;
                    }
                    let body = resp.bytes().await.map_err(|e| {
                        self.breaker.record_failure();
                        GsError::ExternalService {
                            message: format!("failed reading response body from '{url}': {e}"),
                        }
                    })?;
                    self.breaker.record_success();
                    return Ok((status, ct, body));
                }
                Err(e) => {
                    self.breaker.record_failure();
                    last_err = Some(if e.is_timeout() {
                        GsError::Timeout {
                            message: format!("cascading request to '{url}' timed out: {e}"),
                        }
                    } else {
                        GsError::ExternalService {
                            message: format!("cascading request to '{url}' failed: {e}"),
                        }
                    });
                    if attempt < self.max_retries {
                        tokio::time::sleep(Duration::from_millis(50 * (1u64 << attempt))).await;
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| GsError::ExternalService {
            message: format!("cascading request to '{url}' failed"),
        }))
    }
}

/// Extract [`CascadeAuth`] from standard store factory JSON parameters (`CAS-05`).
pub fn auth_from_params(params: &serde_json::Value) -> CascadeAuth {
    let mode = params
        .get("auth_mode")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("none");
    match mode {
        "basic" => CascadeAuth::Basic {
            username: params
                .get("username")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned(),
            password: params
                .get("password")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned(),
        },
        "bearer" => CascadeAuth::Bearer {
            token: params
                .get("auth_token")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned(),
        },
        "api_key" => CascadeAuth::ApiKeyHeader {
            header_name: params
                .get("api_key_header")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("X-API-Key")
                .to_owned(),
            api_key: params
                .get("api_key")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned(),
        },
        _ => CascadeAuth::None,
    }
}
