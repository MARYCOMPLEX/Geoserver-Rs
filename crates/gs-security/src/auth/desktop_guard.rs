//! Strict `Host` & `Origin` anti-CSRF / anti-DNS-rebinding middleware (`B3`, `SEC-01`, `SEC-02`, `SEC-03`).
//!
//! Enforces:
//! 1. Valid `Host` header on **every** endpoint (prevents DNS rebinding against `127.0.0.1` and servers).
//! 2. Strict `Origin` / `Referer` / `Sec-Fetch-Site` check on management endpoints (`/api/v1/*`).
//! 3. Zero CORS headers and explicit `403 Forbidden` rejection of CORS preflights on `/api/v1/*`.
//! 4. Prohibition of desktop session tokens in URL query parameters (`B3`, `AUTH-13`).
//! 5. Read-only OGC endpoints allowed unauthenticated in `DesktopLocal` ONLY when Host is valid
//!    loopback and LAN sharing is disabled.

use axum::body::Body;
use axum::response::{IntoResponse, Response};
use futures::future::BoxFuture;
use gs_kernel::{GsError, GsResult, RuntimeMode};
use http::header::{
    HeaderName, HeaderValue, ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_HEADERS,
    ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_MAX_AGE,
    CONTENT_TYPE, HOST, ORIGIN, REFERER, VARY,
};
use http::{HeaderMap, Method, Request, StatusCode, Uri};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};
use url::Url;

/// Classification of an incoming HTTP route for dual-posture security policy (`B3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointKind {
    /// Administrative control-plane REST API (`/api/v1/*`).
    AdminApi,
    /// Read-only OGC protocol endpoint (WMS GetMap/GetCapabilities/GetFeatureInfo, WFS GetFeature, WMTS, WCS, OGC API GET).
    OgcReadOnly,
    /// Mutating OGC protocol endpoint (WFS-T Transaction, OGC API POST/PUT/PATCH/DELETE).
    OgcWrite,
    /// Liveness / readiness probes (`/healthz`, `/readyz`).
    HealthPublic,
    /// Embedded static web UI or other assets.
    StaticUi,
}

/// Classify a request path, HTTP method, and optional query string into an [`EndpointKind`].
#[must_use]
pub fn classify_endpoint(method: &Method, path: &str, query: Option<&str>) -> EndpointKind {
    let p = path.trim();
    if p == "/api/v1" || p.starts_with("/api/v1/") {
        return EndpointKind::AdminApi;
    }
    if p == "/healthz" || p == "/readyz" {
        return EndpointKind::HealthPublic;
    }
    if is_ogc_path(p) {
        if matches!(*method, Method::GET | Method::HEAD) {
            if query_requests_ogc_mutation(query) {
                return EndpointKind::OgcWrite;
            }
            return EndpointKind::OgcReadOnly;
        }
        return EndpointKind::OgcWrite;
    }
    EndpointKind::StaticUi
}

fn is_ogc_path(path: &str) -> bool {
    const OGC_PREFIXES: &[&str] = &[
        "/geoserver/",
        "/geoserver",
        "/ows",
        "/wms",
        "/wfs",
        "/wcs",
        "/wmts",
        "/gwc/",
        "/tiles/",
        "/tms/",
        "/ogc/",
    ];
    let lower = path.to_ascii_lowercase();
    OGC_PREFIXES.iter().any(|pref| {
        if pref.ends_with('/') {
            lower.starts_with(pref)
        } else {
            lower == *pref || lower.starts_with(&format!("{pref}/"))
        }
    })
}

fn query_requests_ogc_mutation(query: Option<&str>) -> bool {
    let Some(q) = query else {
        return false;
    };
    for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
        if k.eq_ignore_ascii_case("request") {
            let val = v.trim();
            if val.eq_ignore_ascii_case("Transaction")
                || val.eq_ignore_ascii_case("LockFeature")
                || val.eq_ignore_ascii_case("GetFeatureWithLock")
                || val.eq_ignore_ascii_case("CreateStoredQuery")
                || val.eq_ignore_ascii_case("DropStoredQuery")
            {
                return true;
            }
        }
    }
    false
}

/// CORS configuration applicable ONLY to OGC protocol endpoints (`SEC-03`).
///
/// Management endpoints (`/api/v1/*`) ALWAYS forbid CORS regardless of this setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OgcCorsConfig {
    pub enabled: bool,
    /// Allowed origins (`"*"` permits any origin when `allow_credentials` is false).
    pub allowed_origins: Vec<String>,
    pub allow_credentials: bool,
    pub max_age_secs: u64,
}

impl Default for OgcCorsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allowed_origins: Vec::new(),
            allow_credentials: false,
            max_age_secs: 600,
        }
    }
}

/// Configuration for [`HostOriginGuard`] (`B3`, `SEC-01`, `SEC-02`, `SEC-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostOriginConfig {
    pub mode: RuntimeMode,
    /// When `true` in `DesktopLocal`, disables loopback unauthenticated OGC convenience (`DSK-11`).
    pub lan_sharing_enabled: bool,
    /// Exact lowercase `host` or `host:port` values permitted in the HTTP `Host` header.
    pub allowed_hosts: Vec<String>,
    /// Exact lowercase `scheme://host[:port]` origins permitted on `/api/v1/*`.
    pub allowed_admin_origins: Vec<String>,
    /// Allow non-browser admin API clients that omit `Origin`/`Referer` (still requires auth token).
    pub allow_missing_origin_on_admin: bool,
    /// OGC-only CORS policy (never applied to `/api/v1/*`).
    pub ogc_cors: OgcCorsConfig,
}

impl HostOriginConfig {
    /// Strict `DesktopLocal` posture bound to loopback on `port` (`B3`, `SEC-01`..`SEC-03`).
    #[must_use]
    pub fn desktop_local(port: u16) -> Self {
        Self {
            mode: RuntimeMode::DesktopLocal,
            lan_sharing_enabled: false,
            allowed_hosts: vec![
                format!("127.0.0.1:{port}"),
                format!("localhost:{port}"),
                format!("[::1]:{port}"),
            ],
            allowed_admin_origins: vec![
                "tauri://localhost".to_owned(),
                "https://tauri.localhost".to_owned(),
                "http://tauri.localhost".to_owned(),
                format!("http://127.0.0.1:{port}"),
                format!("http://localhost:{port}"),
                format!("http://[::1]:{port}"),
            ],
            allow_missing_origin_on_admin: true,
            ogc_cors: OgcCorsConfig::default(),
        }
    }

    /// Strict `ServerHeadless` posture with explicit allowed `Host` and admin `Origin` lists.
    #[must_use]
    pub fn server_headless(allowed_hosts: Vec<String>, allowed_admin_origins: Vec<String>) -> Self {
        Self {
            mode: RuntimeMode::ServerHeadless,
            lan_sharing_enabled: false,
            allowed_hosts,
            allowed_admin_origins,
            allow_missing_origin_on_admin: true,
            ogc_cors: OgcCorsConfig::default(),
        }
    }
}

/// Validation outcome attached to request extensions by [`HostOriginLayer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostOriginVerdict {
    pub endpoint_kind: EndpointKind,
    pub validated_host: String,
    pub cors_allow_origin: Option<String>,
}

/// Anti-CSRF & anti-DNS-rebinding validator for `Host`, `Origin`, `Referer`, and query tokens (`B3`).
#[derive(Debug, Clone)]
pub struct HostOriginGuard {
    config: HostOriginConfig,
    normalized_hosts: Vec<String>,
    normalized_admin_origins: Vec<String>,
}

impl HostOriginGuard {
    #[must_use]
    pub fn new(config: HostOriginConfig) -> Self {
        let normalized_hosts = config
            .allowed_hosts
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        let normalized_admin_origins = config
            .allowed_admin_origins
            .iter()
            .map(|o| o.trim().trim_end_matches('/').to_ascii_lowercase())
            .filter(|o| !o.is_empty())
            .collect();
        Self {
            config,
            normalized_hosts,
            normalized_admin_origins,
        }
    }

    #[must_use]
    pub fn config(&self) -> &HostOriginConfig {
        &self.config
    }

    /// Validate the HTTP `Host` header against configured allowed hosts (`SEC-02`, anti-DNS-rebinding).
    pub fn validate_host(&self, headers: &HeaderMap) -> GsResult<String> {
        let mut host_values = headers.get_all(HOST).iter();
        let Some(first) = host_values.next() else {
            return Err(GsError::Security {
                message: "missing required Host header".to_owned(),
            });
        };
        if host_values.next().is_some() {
            return Err(GsError::Security {
                message: "multiple Host headers are forbidden".to_owned(),
            });
        }
        let raw_host = first
            .to_str()
            .map_err(|_| GsError::Security {
                message: "Host header contains invalid UTF-8".to_owned(),
            })?
            .trim();
        if raw_host.is_empty()
            || raw_host.contains('/')
            || raw_host.contains('@')
            || raw_host.contains('\\')
            || raw_host.chars().any(char::is_whitespace)
            || raw_host.chars().any(char::is_control)
        {
            return Err(GsError::Security {
                message: "malformed Host header".to_owned(),
            });
        }
        let lower = raw_host.to_ascii_lowercase();
        if !self.normalized_hosts.is_empty() && !self.normalized_hosts.iter().any(|h| h == &lower) {
            return Err(GsError::Security {
                message: format!("unauthorized Host header '{raw_host}' (possible DNS rebinding)"),
            });
        }
        Ok(lower)
    }

    /// Validate `Origin`, `Referer`, and `Sec-Fetch-Site` headers for management endpoints (`SEC-01`, `B3`).
    pub fn validate_admin_origin(&self, headers: &HeaderMap) -> GsResult<()> {
        if headers
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|val| val.trim().eq_ignore_ascii_case("cross-site"))
        {
            return Err(GsError::Security {
                message: "cross-site requests to management API are forbidden".to_owned(),
            });
        }

        let mut origin_values = headers.get_all(ORIGIN).iter();
        if let Some(first_origin) = origin_values.next() {
            if origin_values.next().is_some() {
                return Err(GsError::Security {
                    message: "multiple Origin headers are forbidden".to_owned(),
                });
            }
            let raw_origin = first_origin
                .to_str()
                .map_err(|_| GsError::Security {
                    message: "Origin header contains invalid UTF-8".to_owned(),
                })?
                .trim();
            if raw_origin.eq_ignore_ascii_case("null") || raw_origin.is_empty() {
                return Err(GsError::Security {
                    message: "null or empty Origin header is forbidden on management API"
                        .to_owned(),
                });
            }
            let norm = raw_origin.trim_end_matches('/').to_ascii_lowercase();
            if !self.is_allowed_admin_origin(&norm) {
                return Err(GsError::Security {
                    message: format!("unauthorized Origin '{raw_origin}' for management API"),
                });
            }
            return Ok(());
        }

        if let Some(referer) = headers.get(REFERER) {
            let raw_ref = referer.to_str().map_err(|_| GsError::Security {
                message: "Referer header contains invalid UTF-8".to_owned(),
            })?;
            let origin_from_ref =
                extract_origin_from_url(raw_ref).ok_or_else(|| GsError::Security {
                    message: "malformed Referer header on management API".to_owned(),
                })?;
            if !self.is_allowed_admin_origin(&origin_from_ref) {
                return Err(GsError::Security {
                    message: format!(
                        "unauthorized Referer origin '{origin_from_ref}' for management API"
                    ),
                });
            }
            return Ok(());
        }

        if !self.config.allow_missing_origin_on_admin {
            return Err(GsError::Security {
                message: "missing Origin header on management API".to_owned(),
            });
        }
        Ok(())
    }

    /// Reject any URL query parameter attempting to transport a session/bearer token (`B3`, `AUTH-13`).
    pub fn reject_forbidden_query_tokens(
        endpoint_kind: EndpointKind,
        query: Option<&str>,
    ) -> GsResult<()> {
        let Some(q) = query else {
            return Ok(());
        };
        for (k, _) in url::form_urlencoded::parse(q.as_bytes()) {
            let key = k.trim();
            if key.eq_ignore_ascii_case("token")
                || key.eq_ignore_ascii_case("session_token")
                || key.eq_ignore_ascii_case("access_token")
                || key.eq_ignore_ascii_case("jwt")
            {
                return Err(GsError::Security {
                    message: format!(
                        "passing authentication token in URL query parameter '{key}' is forbidden; use request headers"
                    ),
                });
            }
            if endpoint_kind == EndpointKind::AdminApi && key.eq_ignore_ascii_case("authkey") {
                return Err(GsError::Security {
                    message:
                        "passing authkey in URL query parameter is forbidden on management API"
                            .to_owned(),
                });
            }
        }
        Ok(())
    }

    /// Perform complete `Host` + `Origin` + CORS + query-token validation for an HTTP request.
    pub fn validate_request(
        &self,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
    ) -> GsResult<HostOriginVerdict> {
        let validated_host = self.validate_host(headers)?;
        let endpoint_kind = classify_endpoint(method, uri.path(), uri.query());

        Self::reject_forbidden_query_tokens(endpoint_kind, uri.query())?;

        match endpoint_kind {
            EndpointKind::AdminApi => {
                // SEC-03: Management endpoints NEVER allow CORS or CORS preflight.
                if *method == Method::OPTIONS
                    || headers.contains_key("access-control-request-method")
                {
                    return Err(GsError::Security {
                        message: "CORS preflight is forbidden on management API (/api/v1/*)"
                            .to_owned(),
                    });
                }
                self.validate_admin_origin(headers)?;
                Ok(HostOriginVerdict {
                    endpoint_kind,
                    validated_host,
                    cors_allow_origin: None,
                })
            }
            EndpointKind::OgcReadOnly | EndpointKind::OgcWrite => {
                // On OGC write endpoints, reject cross-site browser requests if Origin is present and untrusted.
                if endpoint_kind == EndpointKind::OgcWrite
                    && headers.contains_key(ORIGIN)
                    && !self.config.ogc_cors.enabled
                {
                    let origin = headers
                        .get(ORIGIN)
                        .and_then(|v| v.to_str().ok())
                        .map(|s| s.trim().trim_end_matches('/').to_ascii_lowercase())
                        .unwrap_or_default();
                    if !self.is_allowed_admin_origin(&origin) {
                        return Err(GsError::Security {
                            message: format!(
                                "cross-origin OGC write request from '{origin}' is forbidden"
                            ),
                        });
                    }
                }
                let cors_allow_origin = self.resolve_ogc_cors_origin(headers);
                Ok(HostOriginVerdict {
                    endpoint_kind,
                    validated_host,
                    cors_allow_origin,
                })
            }
            EndpointKind::HealthPublic | EndpointKind::StaticUi => Ok(HostOriginVerdict {
                endpoint_kind,
                validated_host,
                cors_allow_origin: None,
            }),
        }
    }

    fn is_allowed_admin_origin(&self, normalized_origin: &str) -> bool {
        self.normalized_admin_origins
            .iter()
            .any(|allowed| allowed == normalized_origin)
    }

    fn resolve_ogc_cors_origin(&self, headers: &HeaderMap) -> Option<String> {
        if !self.config.ogc_cors.enabled {
            return None;
        }
        let origin = headers.get(ORIGIN)?.to_str().ok()?.trim();
        if origin.is_empty() || origin.eq_ignore_ascii_case("null") {
            return None;
        }
        let norm = origin.trim_end_matches('/').to_ascii_lowercase();
        for allowed in &self.config.ogc_cors.allowed_origins {
            if allowed == "*" && !self.config.ogc_cors.allow_credentials {
                return Some("*".to_owned());
            }
            if allowed
                .trim()
                .trim_end_matches('/')
                .eq_ignore_ascii_case(&norm)
            {
                return Some(origin.to_owned());
            }
        }
        None
    }
}

fn extract_origin_from_url(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw).ok()?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    let host = parsed.host_str()?.to_ascii_lowercase();
    match parsed.port() {
        Some(port) => Some(format!("{scheme}://{host}:{port}")),
        None => Some(format!("{scheme}://{host}")),
    }
}

/// Tower [`Layer`] enforcing [`HostOriginGuard`] on every HTTP request (`B3`, `SEC-01`..`SEC-03`).
#[derive(Debug, Clone)]
pub struct HostOriginLayer {
    guard: Arc<HostOriginGuard>,
}

impl HostOriginLayer {
    #[must_use]
    pub fn new(guard: Arc<HostOriginGuard>) -> Self {
        Self { guard }
    }
}

impl<S> Layer<S> for HostOriginLayer {
    type Service = HostOriginService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        HostOriginService {
            inner,
            guard: Arc::clone(&self.guard),
        }
    }
}

/// Tower [`Service`] enforcing `Host` & `Origin` validation and OGC-only CORS.
#[derive(Debug, Clone)]
pub struct HostOriginService<S> {
    inner: S,
    guard: Arc<HostOriginGuard>,
}

impl<S> Service<Request<Body>> for HostOriginService<S>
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

    fn call(&mut self, mut req: Request<Body>) -> Self::Future {
        let guard = Arc::clone(&self.guard);
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);

        Box::pin(async move {
            let verdict = match guard.validate_request(req.method(), req.uri(), req.headers()) {
                Ok(v) => v,
                Err(err) => return Ok(error_to_problem_response(&err)),
            };

            // Handle allowed OGC CORS preflight directly.
            if matches!(
                verdict.endpoint_kind,
                EndpointKind::OgcReadOnly | EndpointKind::OgcWrite
            ) && *req.method() == Method::OPTIONS
                && req.headers().contains_key("access-control-request-method")
            {
                let Some(allow_origin) = verdict.cors_allow_origin else {
                    return Ok(error_to_problem_response(&GsError::Security {
                        message: "CORS preflight rejected by OGC CORS policy".to_owned(),
                    }));
                };
                let mut resp = StatusCode::NO_CONTENT.into_response();
                apply_ogc_cors_headers(resp.headers_mut(), &allow_origin, &guard.config().ogc_cors);
                return Ok(resp);
            }

            let endpoint_kind = verdict.endpoint_kind;
            let cors_origin = verdict.cors_allow_origin.clone();
            req.extensions_mut().insert(verdict);

            let mut resp = inner.call(req).await?;

            if endpoint_kind == EndpointKind::AdminApi {
                // Defense-in-depth: guarantee no downstream handler emits CORS headers on /api/v1/*.
                resp.headers_mut().remove(ACCESS_CONTROL_ALLOW_ORIGIN);
                resp.headers_mut().remove(ACCESS_CONTROL_ALLOW_CREDENTIALS);
                resp.headers_mut().remove(ACCESS_CONTROL_ALLOW_METHODS);
                resp.headers_mut().remove(ACCESS_CONTROL_ALLOW_HEADERS);
            } else if let Some(ref origin) = cors_origin {
                apply_ogc_cors_headers(resp.headers_mut(), origin, &guard.config().ogc_cors);
            }

            Ok(resp)
        })
    }
}

pub(crate) fn apply_ogc_cors_headers(
    headers: &mut HeaderMap,
    allow_origin: &str,
    cfg: &OgcCorsConfig,
) {
    if let Ok(val) = HeaderValue::from_str(allow_origin) {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, val);
    }
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, HEAD, POST, OPTIONS"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type, X-API-Key, Accept"),
    );
    if let Ok(age) = HeaderValue::from_str(&cfg.max_age_secs.to_string()) {
        headers.insert(ACCESS_CONTROL_MAX_AGE, age);
    }
    if cfg.allow_credentials && allow_origin != "*" {
        headers.insert(
            ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("true"),
        );
    }
    headers.append(VARY, HeaderValue::from_static("Origin"));
}

/// Convert a [`GsError`] into an RFC 7807 `application/problem+json` Axum [`Response`].
pub(crate) fn error_to_problem_response(err: &GsError) -> Response {
    let status = err.http_status();
    let problem = err.to_problem_details(None, None);
    let body = serde_json::to_string(&problem).unwrap_or_else(|_| {
        "{\"title\":\"Error\",\"status\":500,\"detail\":\"internal serialization error\"}"
            .to_owned()
    });
    let mut resp = (status, body).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/problem+json"),
    );
    if status == StatusCode::UNAUTHORIZED {
        resp.headers_mut().insert(
            HeaderName::from_static("www-authenticate"),
            HeaderValue::from_static("Bearer realm=\"GeoServer-RS\""),
        );
    }
    resp
}
