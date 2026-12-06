//! Web security hardening middleware (`B3`, `B7`, `SEC-01`..`SEC-04`, `CFG-07`, `CFG-08`, `§8.1`):
//! - `Host` header DNS-rebinding guard on ALL endpoints
//! - `Origin` header CSRF guard & strict no-CORS policy on `/api/v1/*`
//! - Constant-time session bearer token enforcement for `DesktopLocal` management endpoints
//! - Security response headers (CSP, `X-Content-Type-Options`, `Referrer-Policy`, `X-Frame-Options`, optional HSTS)
//! - `RequestContext` + `DropGuard` client-disconnect cancellation + `ShutdownCoordinator` in-flight tracking

use crate::config::ServerConfig;
use crate::logging::redact_uri;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use gs_kernel::{
    GsError, RequestCancelPair, RequestContext, RuntimeMode, SecretString, SecurityPrincipal,
    ShutdownCoordinator,
};
use ipnet::IpNet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Instant;
use subtle::ConstantTimeEq;
use url::Url;
use uuid::Uuid;

/// Shared security policy state attached to HTTP middlewares.
#[derive(Debug, Clone)]
pub struct SecurityMiddlewareState {
    pub config: Arc<ServerConfig>,
    pub trusted_proxies: Arc<Vec<IpNet>>,
    pub session_token: Option<SecretString>,
    pub shutdown: Arc<ShutdownCoordinator>,
}

impl SecurityMiddlewareState {
    #[must_use]
    pub fn new(
        config: Arc<ServerConfig>,
        trusted_proxies: Vec<IpNet>,
        session_token: Option<SecretString>,
        shutdown: Arc<ShutdownCoordinator>,
    ) -> Self {
        Self {
            config,
            trusted_proxies: Arc::new(trusted_proxies),
            session_token,
            shutdown,
        }
    }
}

/// Convert a [`GsError`] into an RFC 7807 `application/problem+json` HTTP [`Response`].
pub fn problem_json_response(
    err: &GsError,
    request_id: Option<Uuid>,
    instance: Option<String>,
) -> Response {
    let status = err.http_status();
    let problem = err.to_problem_details(request_id, instance);
    let body = serde_json::to_string(&problem).unwrap_or_else(|_| {
        r#"{"title":"Internal Server Error","status":500,"detail":"serialization error"}"#.to_owned()
    });
    let mut resp = Response::new(Body::from(body));
    *resp.status_mut() = status;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/problem+json"),
    );
    if let Some(req_id) = request_id {
        if let Ok(v) = HeaderValue::from_str(&req_id.to_string()) {
            resp.headers_mut().insert("x-request-id", v);
        }
    }
    resp
}

/// Validate a `Host` header against DNS rebinding attacks (`B3`, `SEC-01`, `SEC-02`).
pub fn validate_host_header(
    host_raw: Option<&str>,
    config: &ServerConfig,
) -> Result<(), GsError> {
    let Some(raw) = host_raw else {
        return Err(GsError::Forbidden {
            message: "missing required Host header".to_owned(),
        });
    };
    let host = raw.trim();
    if host.is_empty()
        || host.contains('/')
        || host.contains('@')
        || host.contains(' ')
        || host.contains(',')
    {
        return Err(GsError::Forbidden {
            message: format!("malformed Host header '{host}'"),
        });
    }

    let hostname = extract_hostname(host);

    // Explicit allowlist overrides default checks when configured
    if !config.security.allowed_hosts.is_empty() {
        let allowed = config.security.allowed_hosts.iter().any(|pattern| {
            let p = pattern.trim();
            p.eq_ignore_ascii_case(host) || p.eq_ignore_ascii_case(hostname)
        });
        if !allowed {
            return Err(GsError::Forbidden {
                message: format!("Host '{host}' is not in security.allowed_hosts"),
            });
        }
        return Ok(());
    }

    // Strict loopback-only Host enforcement in DesktopLocal mode (unless LAN share enabled, `B3`)
    if config.mode == RuntimeMode::DesktopLocal
        && !config.lan_share
        && !is_loopback_hostname(hostname)
    {
        return Err(GsError::Forbidden {
            message: format!(
                "Host '{host}' rejected by local DNS-rebinding guard (only localhost / 127.0.0.1 / [::1] permitted)"
            ),
        });
    }

    Ok(())
}

/// Validate `Origin` header on management endpoints (`/api/v1/*`, `B3`, `SEC-01`, `SEC-03`).
///
/// Management APIs NEVER permit cross-origin browser access; only same-origin requests
/// (matching the validated `Host`), loopback dev/desktop origins, explicitly allowlisted
/// origins, or Tauri custom WebView schemes (`tauri://localhost`, `https://tauri.localhost`,
/// `http://tauri.localhost`) are accepted.
pub fn validate_admin_origin_header(
    origin_raw: Option<&str>,
    host_raw: Option<&str>,
    config: &ServerConfig,
) -> Result<(), GsError> {
    let Some(raw) = origin_raw else {
        // Non-browser API clients (curl, QGIS, desktop Rust IPC) typically omit Origin
        return Ok(());
    };
    let origin = raw.trim();
    if origin.is_empty() || origin.eq_ignore_ascii_case("null") {
        return Err(GsError::Forbidden {
            message: "Origin 'null' is forbidden on management endpoints".to_owned(),
        });
    }

    // Explicit allowlist check
    if config
        .security
        .allowed_origins
        .iter()
        .any(|allowed| allowed.trim().eq_ignore_ascii_case(origin))
    {
        return Ok(());
    }

    // Tauri v2 desktop WebView custom origins (`B3`)
    if is_tauri_origin(origin) && config.mode == RuntimeMode::DesktopLocal {
        return Ok(());
    }

    let parsed = Url::parse(origin).map_err(|_| GsError::Forbidden {
        message: format!("malformed Origin header '{origin}'"),
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(GsError::Forbidden {
            message: format!("disallowed Origin scheme in '{origin}'"),
        });
    }

    let origin_host = parsed.host_str().unwrap_or_default();
    let origin_authority = match parsed.port() {
        Some(port) => format!("{origin_host}:{port}"),
        None => origin_host.to_owned(),
    };

    // Same-origin match against validated Host header
    if let Some(host) = host_raw.map(str::trim) {
        if host.eq_ignore_ascii_case(&origin_authority) {
            return Ok(());
        }
        // Also handle IPv6 bracketed host match (e.g. `[::1]:8080`)
        let normalized_host = host.trim_start_matches('[').replace("]:", ":");
        let normalized_origin = origin_authority.trim_start_matches('[').replace("]:", ":");
        if normalized_host.eq_ignore_ascii_case(&normalized_origin) {
            return Ok(());
        }
    }

    // In DesktopLocal loopback mode, accept loopback Origin matching loopback host
    if config.mode == RuntimeMode::DesktopLocal
        && !config.lan_share
        && is_loopback_hostname(origin_host)
    {
        return Ok(());
    }

    Err(GsError::Forbidden {
        message: format!(
            "Origin '{origin}' rejected by management API CSRF/Origin guard (B3)"
        ),
    })
}

/// Extract host without port from a `Host` header value (handles IPv6 `[::1]:8080`).
#[must_use]
pub fn extract_hostname(host_header: &str) -> &str {
    if let Some(rest) = host_header.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            return &rest[..end];
        }
    }
    host_header
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(host_header)
}

/// Returns `true` if `hostname` is strictly loopback (`localhost`, `127.0.0.1`, `::1`).
#[must_use]
pub fn is_loopback_hostname(hostname: &str) -> bool {
    let lower = hostname.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    if lower == "localhost" || lower == "127.0.0.1" || lower == "::1" {
        return true;
    }
    lower.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Returns `true` for Tauri v2 WebView origins (`tauri://localhost`, `https://tauri.localhost`, `http://tauri.localhost`).
#[must_use]
pub fn is_tauri_origin(origin: &str) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    lower == "tauri://localhost"
        || lower == "https://tauri.localhost"
        || lower == "http://tauri.localhost"
}

/// Constant-time verification of `Authorization: Bearer <token>` against `expected`.
#[must_use]
pub fn verify_bearer_token(headers: &HeaderMap, expected: &SecretString) -> bool {
    let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(provided) = auth.strip_prefix("Bearer ").map(str::trim) else {
        return false;
    };
    let a = provided.as_bytes();
    let b = expected.expose_secret().as_bytes();
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

/// Middleware enforcing `Host` validation on ALL requests and `Origin` validation on `/api/v1/*` (`B3`, `SEC-01`, `SEC-02`, `SEC-03`).
pub async fn host_and_origin_guard_middleware(
    State(state): State<Arc<SecurityMiddlewareState>>,
    req: Request,
    next: Next,
) -> Response {
    let host_header = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let path = req.uri().path().to_owned();

    if let Err(err) = validate_host_header(host_header.as_deref(), &state.config) {
        return problem_json_response(&err, None, Some(path));
    }

    let origin_header = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let trusted_desktop_webview_origin = state.config.mode == RuntimeMode::DesktopLocal
        && origin_header
            .as_deref()
            .is_some_and(is_tauri_origin);

    if path.starts_with("/api/") || path == "/api" {
        if let Err(err) = validate_admin_origin_header(
            origin_header.as_deref(),
            host_header.as_deref(),
            &state.config,
        ) {
            return problem_json_response(&err, None, Some(path));
        }

        // Allow CORS preflight ONLY for trusted local Tauri WebView origins in DesktopLocal mode;
        // strictly reject all other cross-origin preflights on management APIs (`SEC-03`).
        if req.method() == Method::OPTIONS && origin_header.is_some() {
            if trusted_desktop_webview_origin {
                let mut preflight = Response::new(Body::empty());
                *preflight.status_mut() = StatusCode::NO_CONTENT;
                if let Some(ref origin) = origin_header {
                    if let Ok(val) = HeaderValue::from_str(origin) {
                        preflight
                            .headers_mut()
                            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
                    }
                }
                preflight.headers_mut().insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, HEAD, OPTIONS"),
                );
                preflight.headers_mut().insert(
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    HeaderValue::from_static(
                        "authorization, content-type, accept, x-api-key, idempotency-key, if-match, cache-control, last-event-id",
                    ),
                );
                preflight.headers_mut().insert(
                    header::ACCESS_CONTROL_MAX_AGE,
                    HeaderValue::from_static("600"),
                );
                preflight
                    .headers_mut()
                    .insert(header::VARY, HeaderValue::from_static("Origin"));
                return preflight;
            }
            let err = GsError::Forbidden {
                message: "CORS preflight is disabled on management API endpoints".to_owned(),
            };
            return problem_json_response(&err, None, Some(path));
        }
    }

    let mut resp = next.run(req).await;

    // Echo CORS allow headers strictly for the trusted local Tauri WebView origin in DesktopLocal mode
    // so the embedded desktop shell (`http://tauri.localhost` / `tauri://localhost`) can call its own
    // loopback sidecar engine (`http://127.0.0.1:<port>`) without relaxing external browser security.
    if trusted_desktop_webview_origin {
        if let Some(ref origin) = origin_header {
            if let Ok(val) = HeaderValue::from_str(origin) {
                resp.headers_mut()
                    .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
                resp.headers_mut().insert(
                    header::ACCESS_CONTROL_EXPOSE_HEADERS,
                    HeaderValue::from_static("etag, x-request-id, content-disposition"),
                );
                resp.headers_mut()
                    .insert(header::VARY, HeaderValue::from_static("Origin"));
            }
        }
    }

    resp
}

/// Middleware enforcing authentication on `/api/v1/*` (and on OGC endpoints when `lan_share` is active).
pub async fn admin_auth_middleware(
    State(state): State<Arc<SecurityMiddlewareState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_owned();
    let req_id = req
        .extensions()
        .get::<Arc<RequestContext>>()
        .map(|ctx| ctx.request_id);

    // Reject tokens placed in URL query string on management endpoints (`B3`, `AUTH-13`)
    if let Some(q) = req.uri().query() {
        let q_lower = q.to_ascii_lowercase();
        if q_lower.contains("token=") || q_lower.contains("session_token=") {
            let err = GsError::Unauthorized {
                message: "session tokens must be supplied via Authorization header, never URL query parameters (B3)"
                    .to_owned(),
            };
            return problem_json_response(&err, req_id, Some(path));
        }
    }

    // DesktopLocal mode ALWAYS enforces the stdin-delivered session bearer token (`B3`, `§8.1`)
    if state.config.mode == RuntimeMode::DesktopLocal {
        let Some(ref expected) = state.session_token else {
            let err = GsError::Unauthorized {
                message: "desktop session token not initialized".to_owned(),
            };
            return problem_json_response(&err, req_id, Some(path));
        };
        if !verify_bearer_token(req.headers(), expected) {
            let err = GsError::Unauthorized {
                message: "missing or invalid desktop session bearer token".to_owned(),
            };
            return problem_json_response(&err, req_id, Some(path));
        }
        if let Some(ctx) = req.extensions().get::<Arc<RequestContext>>().cloned() {
            let mut updated = (*ctx).clone();
            updated.principal = Arc::new(SecurityPrincipal::desktop_local());
            req.extensions_mut().insert(Arc::new(updated));
        }
        return next.run(req).await;
    }

    // ServerHeadless mode: accept configured session/bearer/API-Key/Basic credentials on management endpoints
    let has_auth_header = req.headers().contains_key(header::AUTHORIZATION)
        || req.headers().contains_key("x-api-key");

    if let Some(ref expected) = state.session_token {
        if verify_bearer_token(req.headers(), expected) {
            if let Some(ctx) = req.extensions().get::<Arc<RequestContext>>().cloned() {
                let mut updated = (*ctx).clone();
                updated.principal = Arc::new(SecurityPrincipal::system());
                req.extensions_mut().insert(Arc::new(updated));
            }
            return next.run(req).await;
        }
    }

    // Allow read-only unauthenticated health/system info only if explicitly no session token configured
    // and caller hits public login/auth bootstrap; otherwise enforce Authorization header (`§8.1`).
    if !has_auth_header && !is_public_auth_endpoint(&path) {
        let err = GsError::Unauthorized {
            message: "authentication required for management API (supply Authorization or X-API-Key header)"
                .to_owned(),
        };
        return problem_json_response(&err, req_id, Some(path));
    }

    next.run(req).await
}

fn is_public_auth_endpoint(path: &str) -> bool {
    matches!(path, "/api/v1/auth/login" | "/api/v1/auth/providers")
}

/// Middleware enforcing authentication on OGC endpoints ONLY when `lan_share` or
/// `!allow_anonymous_ogc_read` requires it (`B3`, `DSK-11`, `§8.1`).
pub async fn ogc_auth_gate_middleware(
    State(state): State<Arc<SecurityMiddlewareState>>,
    req: Request,
    next: Next,
) -> Response {
    let requires_auth =
        state.config.lan_share || !state.config.security.allow_anonymous_ogc_read;
    if !requires_auth {
        return next.run(req).await;
    }

    let path = req.uri().path().to_owned();
    let req_id = req
        .extensions()
        .get::<Arc<RequestContext>>()
        .map(|ctx| ctx.request_id);

    if let Some(ref expected) = state.session_token {
        if verify_bearer_token(req.headers(), expected) {
            return next.run(req).await;
        }
    }

    let has_auth = req.headers().contains_key(header::AUTHORIZATION)
        || req.headers().contains_key("x-api-key");
    if !has_auth {
        let err = GsError::Unauthorized {
            message: "authentication required for OGC endpoints when LAN sharing or private access is enabled"
                .to_owned(),
        };
        return problem_json_response(&err, req_id, Some(path));
    }

    next.run(req).await
}

/// Middleware constructing [`RequestContext`] with a [`gs_kernel::DropGuard`] tied to the
/// request future lifetime (`KRN-01`, `KRN-05`, `B7`), tracking in-flight requests in
/// [`ShutdownCoordinator`], resolving trusted reverse-proxy headers (`CFG-07`, `CFG-08`),
/// recording Prometheus metrics, and emitting redacted structured access logs (`SEC-11`).
pub async fn request_context_and_cancellation_middleware(
    State(state): State<Arc<SecurityMiddlewareState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let method = req.method().clone();
    let redacted_path = if state.config.logging.redact_secrets {
        redact_uri(req.uri())
    } else {
        req.uri().to_string()
    };

    // Track in-flight request; reject new work with 503 if server is draining (`KRN-21`, `SRV-04`)
    let Some(_in_flight_guard) = state.shutdown.track_request() else {
        let body = serde_json::json!({
            "type": "urn:geoserver-rs:problem:service-unavailable",
            "title": "Service Unavailable",
            "status": 503,
            "detail": "server is shutting down and draining in-flight requests",
            "instance": req.uri().path(),
            "code": "SERVICE_UNAVAILABLE"
        })
        .to_string();
        let mut resp = Response::new(Body::from(body));
        *resp.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        return resp;
    };

    // Bind a DropGuard directly to this async future so client disconnect (Hyper dropping future)
    // immediately cancels the request's CancellationToken (`KRN-05`, `B7`)!
    let cancel_pair = RequestCancelPair::child_of(&state.shutdown.token());
    let cancel_drop_guard = cancel_pair.guard;

    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));

    let is_trusted_proxy = state
        .trusted_proxies
        .iter()
        .any(|net| net.contains(&peer_ip));

    let client_ip = if is_trusted_proxy {
        extract_forwarded_client_ip(req.headers()).unwrap_or(peer_ip)
    } else {
        peer_ip
    };

    let base_url = resolve_base_url(req.headers(), &state.config, is_trusted_proxy);
    let accept_lang = req
        .headers()
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let mut ctx = RequestContext::anonymous(state.config.mode)
        .with_cancel_token(cancel_pair.token)
        .with_client_ip(client_ip);
    if let Some(url) = base_url {
        ctx = ctx.with_base_url(url);
    }
    if let Some(lang) = accept_lang {
        ctx = ctx.with_language(lang);
    }

    let request_id = ctx.request_id;
    req.extensions_mut().insert(Arc::new(ctx));

    let mut resp = next.run(req).await;

    if let Ok(val) = HeaderValue::from_str(&request_id.to_string()) {
        resp.headers_mut().insert("x-request-id", val);
    }

    let status_u16 = resp.status().as_u16();
    let elapsed_secs = started.elapsed().as_secs_f64();
    let elapsed_ms = started.elapsed().as_millis();

    metrics::counter!(
        "geoserver_http_requests_total",
        "method" => method.to_string(),
        "status" => status_u16.to_string()
    )
    .increment(1);
    metrics::histogram!(
        "geoserver_http_request_duration_seconds",
        "method" => method.to_string()
    )
    .record(elapsed_secs);

    if state.config.logging.access_log {
        tracing::info!(
            request_id = %request_id,
            method = %method,
            uri = %redacted_path,
            status = status_u16,
            client_ip = %client_ip,
            elapsed_ms = u64::try_from(elapsed_ms).unwrap_or(u64::MAX),
            "http request completed"
        );
    }

    // Disarm DropGuard once handler response headers are ready so streaming WFS/SSE bodies
    // don't have `ctx.cancel_token` cancelled prematurely upon returning `resp`.
    let _ = cancel_drop_guard.disarm();

    resp
}

/// Middleware attaching hardened security response headers (`SEC-04`).
pub async fn security_headers_middleware(
    State(state): State<Arc<SecurityMiddlewareState>>,
    req: Request,
    next: Next,
) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    if !headers.contains_key(header::CONTENT_SECURITY_POLICY) {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' http://127.0.0.1:* http://localhost:* https:; worker-src 'self' blob:; frame-ancestors 'none'",
            ),
        );
    }
    if state.config.tls.enabled && state.config.tls.hsts_enabled {
        let hsts = format!(
            "max-age={}; includeSubDomains",
            state.config.tls.hsts_max_age_secs
        );
        if let Ok(v) = HeaderValue::from_str(&hsts) {
            headers.insert(header::STRICT_TRANSPORT_SECURITY, v);
        }
    }
    resp
}

/// Extract client IP from `X-Forwarded-For` or `Forwarded` header (only called for trusted proxies).
#[must_use]
pub fn extract_forwarded_client_ip(headers: &HeaderMap) -> Option<IpAddr> {
    if let Some(xff) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
    {
        if let Some(first) = xff.split(',').next().map(str::trim) {
            if let Ok(ip) = first.parse::<IpAddr>() {
                return Some(ip);
            }
        }
    }
    if let Some(fwd) = headers.get(header::FORWARDED).and_then(|v| v.to_str().ok()) {
        for part in fwd.split(';') {
            let trimmed = part.trim();
            if let Some(val) = trimmed
                .strip_prefix("for=")
                .or_else(|| trimmed.strip_prefix("FOR="))
            {
                let cleaned = val.trim_matches('"').trim_matches(['[', ']']);
                let ip_str = cleaned
                    .rsplit_once(':')
                    .map(|(h, _)| h)
                    .unwrap_or(cleaned);
                if let Ok(ip) = ip_str.parse::<IpAddr>() {
                    return Some(ip);
                }
            }
        }
    }
    None
}

/// Resolve public external base URL from `proxy_base_url` or trusted forwarding headers (`CFG-07`, `CFG-08`).
#[must_use]
pub fn resolve_base_url(
    headers: &HeaderMap,
    config: &ServerConfig,
    is_trusted_proxy: bool,
) -> Option<String> {
    if let Some(ref configured) = config.proxy_base_url {
        return Some(configured.trim_end_matches('/').to_owned());
    }
    if is_trusted_proxy {
        let proto = headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .filter(|p| matches!(*p, "http" | "https"))
            .unwrap_or(if config.tls.enabled { "https" } else { "http" });
        if let Some(host) = headers
            .get("x-forwarded-host")
            .or_else(|| headers.get(header::HOST))
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|h| !h.is_empty())
        {
            return Some(format!("{proto}://{host}"));
        }
    }
    let scheme = if config.tls.enabled { "https" } else { "http" };
    headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(|host| format!("{scheme}://{host}"))
}
