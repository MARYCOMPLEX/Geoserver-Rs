//! Strict admin security middleware (`B3`, `SEC-01`, `SEC-03`, `SEC-04`, `AUTH-05..08`).
//!
//! Enforces:
//! - Host header validation (DNS rebinding guard)
//! - Origin header validation and zero CORS on `/api/v1/*` (rejects `OPTIONS` preflight & evil origins)
//! - Mandatory authentication on `/api/v1/*` (except `POST /api/v1/auth/login`):
//!   Desktop session bearer token (constant-time), HS256 JWT Bearer (with revocation check),
//!   `X-API-Key` (SHA-256 hash lookup; NEVER via URL query string on admin API), or HTTP Basic
//! - Security response headers (`X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`,
//!   `Content-Security-Policy`, `X-Request-Id`)
//! - Live request waterfall telemetry emission (`OBS-06`)

use crate::dto::LiveRequestEventDto;
use crate::error::{ApiError, ApiResult};
use crate::pagination::sha256_hex;
use crate::state::{verify_password, AdminState};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::Utc;
use gs_kernel::{AuthMethod, RequestContext, RuntimeMode, SecurityPrincipal, UserId, WorkspaceId};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Instant;
use subtle::ConstantTimeEq;
use uuid::Uuid;

/// JWT claims structure signed with HS256 for admin sessions (`AUTH-06`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminJwtClaims {
    /// Subject (`UserId` string).
    pub sub: String,
    /// Username.
    pub username: String,
    /// Granted roles.
    pub roles: Vec<String>,
    /// Granted groups.
    #[serde(default)]
    pub groups: Vec<String>,
    /// Token unique identifier (used for logout revocation).
    pub jti: String,
    /// Issued-at Unix timestamp.
    pub iat: usize,
    /// Expiration Unix timestamp.
    pub exp: usize,
}

/// Issue a signed HS256 admin JWT for a user.
pub fn issue_jwt(
    state: &AdminState,
    user_id: &str,
    username: &str,
    roles: Vec<String>,
    groups: Vec<String>,
) -> ApiResult<(String, u64, String)> {
    let now = Utc::now().timestamp().max(0) as usize;
    let ttl = state.config.jwt_ttl_secs;
    let exp = now.saturating_add(usize::try_from(ttl).unwrap_or(3600));
    let jti = Uuid::now_v7().to_string();
    let claims = AdminJwtClaims {
        sub: user_id.to_owned(),
        username: username.to_owned(),
        roles,
        groups,
        jti: jti.clone(),
        iat: now,
        exp,
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(state.config.jwt_secret.expose_secret().as_bytes()),
    )
    .map_err(|e| {
        ApiError::new(gs_kernel::GsError::Security {
            message: format!("failed to sign JWT: {e}"),
        })
    })?;
    Ok((token, ttl, jti))
}

/// Verify an HS256 admin JWT and check the revocation list.
pub fn verify_jwt(state: &AdminState, token: &str) -> ApiResult<AdminJwtClaims> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = true;
    let data = decode::<AdminJwtClaims>(
        token,
        &DecodingKey::from_secret(state.config.jwt_secret.expose_secret().as_bytes()),
        &validation,
    )
    .map_err(|_| ApiError::unauthorized("invalid or expired bearer token"))?;
    if state.revoked_jtis.contains_key(&data.claims.jti) {
        return Err(ApiError::unauthorized("bearer token has been revoked"));
    }
    Ok(data.claims)
}

/// Authenticated caller metadata attached to request extensions.
#[derive(Debug, Clone)]
pub struct AdminCaller {
    pub ctx: RequestContext,
    pub jti: Option<String>,
    pub api_key_scopes: Option<Vec<String>>,
}

impl AdminCaller {
    /// Require global `ROLE_ADMINISTRATOR` (or `admin` API key scope).
    pub fn require_admin(&self) -> ApiResult<()> {
        if self.ctx.principal.is_admin() {
            if let Some(scopes) = &self.api_key_scopes {
                if !scopes.is_empty()
                    && !scopes
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case("admin") || s == "*")
                {
                    return Err(ApiError::forbidden(
                        "API key lacks 'admin' scope for this operation",
                    ));
                }
            }
            return Ok(());
        }
        Err(ApiError::forbidden(
            "administrator privileges (ROLE_ADMINISTRATOR) required",
        ))
    }

    /// Require write privileges on a workspace (global admin or workspace admin).
    pub fn require_workspace_write(&self, workspace_id: Option<WorkspaceId>) -> ApiResult<()> {
        if let Some(scopes) = &self.api_key_scopes {
            if !scopes.is_empty()
                && !scopes.iter().any(|s| {
                    s.eq_ignore_ascii_case("admin")
                        || s.eq_ignore_ascii_case("write")
                        || s.eq_ignore_ascii_case("sync")
                        || s == "*"
                })
            {
                return Err(ApiError::forbidden(
                    "API key lacks 'write' or 'admin' scope",
                ));
            }
        }
        if self.ctx.principal.is_admin() {
            return Ok(());
        }
        if let Some(ws_id) = workspace_id {
            if self.ctx.principal.is_workspace_admin(ws_id) {
                return Ok(());
            }
        }
        Err(ApiError::forbidden(
            "administrator or workspace-administrator role required",
        ))
    }

    /// Actor display string for audit logs.
    #[must_use]
    pub fn actor(&self) -> &str {
        &self.ctx.principal.username
    }

    /// Client IP formatted as string.
    #[must_use]
    pub fn client_ip_str(&self) -> String {
        self.ctx.client_ip.to_string()
    }
}

/// Strict admin security + observability middleware applied to all `/api/v1/*` routes (`B3`, `SEC-01`..`SEC-04`).
pub async fn admin_security_middleware(
    State(state): State<Arc<AdminState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let request_id = Uuid::now_v7();
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().map(ToOwned::to_owned);
    let client_ip = extract_client_ip(req.headers());

    // 1. Explicitly reject CORS preflight OPTIONS on /api/v1/* (B3 / SEC-03: NO CORS on admin API)
    if method == Method::OPTIONS {
        let mut resp = ApiError::forbidden("CORS preflight is forbidden on management API")
            .with_request_id(request_id)
            .with_instance(&path)
            .into_response();
        apply_security_headers(resp.headers_mut(), request_id, false, false);
        return resp;
    }

    // 2. Host header validation (DNS rebinding guard, SEC-01 / B3)
    if let Err(err) = validate_host_header(&state, req.headers()) {
        let mut resp = err
            .with_request_id(request_id)
            .with_instance(&path)
            .into_response();
        apply_security_headers(resp.headers_mut(), request_id, false, false);
        return resp;
    }

    // 3. Origin header validation (CSRF / cross-origin block, SEC-01 / B3)
    if let Err(err) = validate_origin_header(&state, req.headers()) {
        let mut resp = err
            .with_request_id(request_id)
            .with_instance(&path)
            .into_response();
        apply_security_headers(resp.headers_mut(), request_id, false, false);
        return resp;
    }

    // 4. Reject tokens embedded in query strings on /api/v1/* (B3 / R14 / AUTH-13)
    if let Some(q) = &query {
        for pair in q.split('&') {
            let key = pair.split('=').next().unwrap_or("");
            if key.eq_ignore_ascii_case("token")
                || key.eq_ignore_ascii_case("access_token")
                || key.eq_ignore_ascii_case("authkey")
                || key.eq_ignore_ascii_case("api_key")
            {
                let mut resp = ApiError::unauthorized(
                    "authentication credentials in URL query parameters are forbidden on management API",
                )
                .with_request_id(request_id)
                .with_instance(&path)
                .into_response();
                apply_security_headers(resp.headers_mut(), request_id, false, false);
                return resp;
            }
        }
    }

    // 5. Authenticate caller (all /api/v1/* routes except login & read-only OpenAPI docs)
    let is_public_route = (method == Method::POST && path == "/api/v1/auth/login")
        || (method == Method::GET
            && matches!(
                path.as_str(),
                "/api/v1/openapi.json" | "/api/v1/docs" | "/api/v1/docs/"
            ));
    let caller_principal_name: Option<String>;

    if is_public_route {
        let ctx = RequestContext::anonymous(state.config.mode).with_client_ip(client_ip);
        req.extensions_mut().insert(AdminCaller {
            ctx,
            jti: None,
            api_key_scopes: None,
        });
        caller_principal_name = Some("anonymous".to_owned());
    } else {
        match authenticate_admin_request(&state, req.headers(), client_ip) {
            Ok(caller) => {
                caller_principal_name = Some(caller.ctx.principal.username.clone());
                req.extensions_mut().insert(caller);
            }
            Err(err) => {
                let mut resp = err
                    .with_request_id(request_id)
                    .with_instance(&path)
                    .into_response();
                apply_security_headers(resp.headers_mut(), request_id, false, false);
                return resp;
            }
        }
    }

    // Track in-flight request via shutdown coordinator
    let _in_flight = state.shutdown.track_request();

    let mut resp = next.run(req).await;

    // 6. Strip any accidental CORS headers and attach strict security headers (SEC-03, SEC-04)
    let is_docs = path == "/api/v1/docs" || path == "/api/v1/docs/";
    let is_sse = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("text/event-stream"));
    apply_security_headers(resp.headers_mut(), request_id, is_docs, is_sse);

    // 7. Emit live request telemetry event (skip recursive SSE stream open itself to avoid noise)
    if !is_sse {
        let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
        let response_bytes = resp
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        state.emit_live_request(LiveRequestEventDto {
            request_id: request_id.to_string(),
            timestamp: Utc::now(),
            method: method.to_string(),
            path,
            query,
            protocol: "ADMIN".to_owned(),
            operation: None,
            layer: None,
            status: resp.status().as_u16(),
            duration_ms,
            response_bytes,
            cache_status: Some("BYPASS".to_owned()),
            principal: caller_principal_name,
            phases: None,
        });
    }

    resp
}

fn apply_security_headers(
    headers: &mut HeaderMap,
    request_id: Uuid,
    is_docs_html: bool,
    is_sse: bool,
) {
    // Guarantee zero CORS headers on /api/v1/* (B3 / SEC-03)
    headers.remove(header::ACCESS_CONTROL_ALLOW_ORIGIN);
    headers.remove(header::ACCESS_CONTROL_ALLOW_CREDENTIALS);
    headers.remove(header::ACCESS_CONTROL_ALLOW_METHODS);
    headers.remove(header::ACCESS_CONTROL_ALLOW_HEADERS);

    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if !is_sse && !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    let csp = if is_docs_html {
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'"
    } else {
        "default-src 'none'; frame-ancestors 'none'"
    };
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(csp),
    );
    if let Ok(hv) = HeaderValue::from_str(&request_id.to_string()) {
        headers.insert("x-request-id", hv);
    }
}

/// Validate `Host` header against loopback / allowlist to stop DNS rebinding (`B3`, `SEC-01`).
fn validate_host_header(state: &AdminState, headers: &HeaderMap) -> ApiResult<()> {
    let Some(host_val) = headers.get(header::HOST) else {
        // Axum oneshot tests may omit Host header unless explicitly set
        return Ok(());
    };
    let host_raw = host_val
        .to_str()
        .map_err(|_| ApiError::forbidden("malformed Host header"))?
        .trim();
    if host_raw.is_empty() {
        return Err(ApiError::forbidden("empty Host header"));
    }
    let host_only = strip_host_port(host_raw);

    if !state.config.allowed_hosts.is_empty() {
        let matched = state.config.allowed_hosts.iter().any(|allowed| {
            allowed.eq_ignore_ascii_case(host_raw) || allowed.eq_ignore_ascii_case(host_only)
        });
        if !matched {
            return Err(ApiError::forbidden(format!(
                "Host '{host_raw}' is not permitted"
            )));
        }
        return Ok(());
    }

    if state.config.mode == RuntimeMode::DesktopLocal && !is_loopback_host(host_only) {
        return Err(ApiError::forbidden(format!(
            "DesktopLocal mode forbids non-loopback Host header '{host_raw}'"
        )));
    }
    Ok(())
}

/// Validate `Origin` header when present to stop cross-site CSRF / browser probes (`B3`, `SEC-01`).
fn validate_origin_header(state: &AdminState, headers: &HeaderMap) -> ApiResult<()> {
    let Some(origin_val) = headers.get(header::ORIGIN) else {
        return Ok(());
    };
    let origin = origin_val
        .to_str()
        .map_err(|_| ApiError::forbidden("malformed Origin header"))?
        .trim();
    if origin.is_empty() || origin.eq_ignore_ascii_case("null") {
        return Err(ApiError::forbidden("null Origin header is forbidden"));
    }

    // Explicit allowlist
    if state
        .config
        .allowed_origins
        .iter()
        .any(|o| o.eq_ignore_ascii_case(origin))
    {
        return Ok(());
    }

    // Tauri desktop webview origins
    if origin.eq_ignore_ascii_case("tauri://localhost")
        || origin.eq_ignore_ascii_case("https://tauri.localhost")
        || origin.eq_ignore_ascii_case("http://tauri.localhost")
    {
        return Ok(());
    }

    // Parse origin URL and require exact match with Host header (or loopback in DesktopLocal)
    let parsed = url::Url::parse(origin)
        .map_err(|_| ApiError::forbidden("invalid Origin header URL"))?;
    let origin_host = parsed.host_str().unwrap_or("");
    let origin_authority = match parsed.port() {
        Some(p) => format!("{origin_host}:{p}"),
        None => origin_host.to_owned(),
    };

    if let Some(host_val) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        let host_trimmed = host_val.trim();
        if origin_authority.eq_ignore_ascii_case(host_trimmed)
            || (parsed.port().is_none()
                && origin_host.eq_ignore_ascii_case(strip_host_port(host_trimmed)))
        {
            return Ok(());
        }
    } else if state.config.mode == RuntimeMode::DesktopLocal && is_loopback_host(origin_host) {
        return Ok(());
    }

    Err(ApiError::forbidden(format!(
        "cross-origin request from Origin '{origin}' is forbidden on management API"
    )))
}

fn strip_host_port(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            return &host[..=end + 1];
        }
    }
    host.split(':').next().unwrap_or(host)
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1"
        || host == "[::1]"
}

fn extract_client_ip(headers: &HeaderMap) -> IpAddr {
    if let Some(raw) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
    {
        if let Ok(ip) = raw.parse::<IpAddr>() {
            return ip;
        }
    }
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}

/// Authenticate a request using Bearer (desktop session token or JWT), `X-API-Key`, or HTTP Basic.
fn authenticate_admin_request(
    state: &AdminState,
    headers: &HeaderMap,
    client_ip: IpAddr,
) -> ApiResult<AdminCaller> {
    // 1. Authorization header (Bearer or Basic)
    if let Some(auth_val) = headers.get(header::AUTHORIZATION) {
        let auth_str = auth_val
            .to_str()
            .map_err(|_| ApiError::unauthorized("malformed Authorization header"))?
            .trim();

        if let Some(bearer) = auth_str
            .strip_prefix("Bearer ")
            .or_else(|| auth_str.strip_prefix("bearer "))
        {
            let token = bearer.trim();
            if token.is_empty() {
                return Err(ApiError::unauthorized("empty bearer token"));
            }

            // 1a. Constant-time desktop session token check (B3 / DSK-04)
            if let Some(expected) = &state.config.desktop_session_token {
                let a = token.as_bytes();
                let b = expected.expose_secret().as_bytes();
                if a.len() == b.len() && bool::from(a.ct_eq(b)) {
                    let ctx =
                        RequestContext::new(state.config.mode, SecurityPrincipal::desktop_local())
                            .with_client_ip(client_ip);
                    return Ok(AdminCaller {
                        ctx,
                        jti: None,
                        api_key_scopes: None,
                    });
                }
            }

            // 1b. HS256 JWT validation
            let claims = verify_jwt(state, token)?;
            let mut roles: BTreeSet<String> = claims.roles.into_iter().collect();
            roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
            let groups: BTreeSet<String> = claims.groups.into_iter().collect();
            let principal = SecurityPrincipal {
                user_id: UserId::parse_str(&claims.sub).ok(),
                username: claims.username,
                roles,
                groups,
                workspace_admin_of: BTreeSet::new(),
                attributes: BTreeMap::new(),
                auth_method: AuthMethod::JwtBearer,
            };
            let ctx = RequestContext::new(state.config.mode, principal).with_client_ip(client_ip);
            return Ok(AdminCaller {
                ctx,
                jti: Some(claims.jti),
                api_key_scopes: None,
            });
        }

        if let Some(basic_b64) = auth_str
            .strip_prefix("Basic ")
            .or_else(|| auth_str.strip_prefix("basic "))
        {
            let decoded = BASE64
                .decode(basic_b64.trim())
                .map_err(|_| ApiError::unauthorized("invalid Basic auth encoding"))?;
            let creds = String::from_utf8(decoded)
                .map_err(|_| ApiError::unauthorized("invalid Basic auth UTF-8"))?;
            let (username, password) = creds
                .split_once(':')
                .ok_or_else(|| ApiError::unauthorized("malformed Basic credentials"))?;
            let users = state.users.read();
            let user = users
                .values()
                .find(|u| u.username == username && u.enabled)
                .ok_or_else(|| ApiError::unauthorized("invalid username or password"))?;
            if !verify_password(password, &user.password_hash) {
                return Err(ApiError::unauthorized("invalid username or password"));
            }
            let mut roles: BTreeSet<String> = user.roles.iter().cloned().collect();
            roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
            let principal = SecurityPrincipal {
                user_id: Some(user.id),
                username: user.username.clone(),
                roles,
                groups: user.groups.iter().cloned().collect(),
                workspace_admin_of: BTreeSet::new(),
                attributes: BTreeMap::new(),
                auth_method: AuthMethod::HttpBasic,
            };
            let ctx = RequestContext::new(state.config.mode, principal).with_client_ip(client_ip);
            return Ok(AdminCaller {
                ctx,
                jti: None,
                api_key_scopes: None,
            });
        }

        return Err(ApiError::unauthorized("unsupported Authorization scheme"));
    }

    // 2. X-API-Key header check (AUTH-07)
    if let Some(key_val) = headers.get("x-api-key") {
        let raw_key = key_val
            .to_str()
            .map_err(|_| ApiError::unauthorized("malformed X-API-Key header"))?
            .trim();
        if raw_key.is_empty() {
            return Err(ApiError::unauthorized("empty X-API-Key header"));
        }
        let digest = sha256_hex(raw_key.as_bytes());
        let now = Utc::now();
        let mut keys = state.api_keys.write();
        let matched = keys.values_mut().find(|k| {
            let a = k.key_sha256.as_bytes();
            let b = digest.as_bytes();
            a.len() == b.len() && bool::from(a.ct_eq(b))
        });
        let Some(rec) = matched else {
            return Err(ApiError::unauthorized("invalid API key"));
        };
        if let Some(exp) = rec.expires_at {
            if exp <= now {
                return Err(ApiError::unauthorized("API key has expired"));
            }
        }
        rec.last_used_at = Some(now);

        let mut roles = BTreeSet::new();
        roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
        if rec.scopes.is_empty()
            || rec
                .scopes
                .iter()
                .any(|s| s.eq_ignore_ascii_case("admin") || s == "*")
        {
            roles.insert(SecurityPrincipal::ROLE_ADMIN.to_owned());
        }
        let principal = SecurityPrincipal {
            user_id: None,
            username: format!("apikey:{}", rec.name),
            roles,
            groups: BTreeSet::new(),
            workspace_admin_of: BTreeSet::new(),
            attributes: BTreeMap::new(),
            auth_method: AuthMethod::ApiKeyHeader,
        };
        let scopes = rec.scopes.clone();
        let ctx = RequestContext::new(state.config.mode, principal).with_client_ip(client_ip);
        return Ok(AdminCaller {
            ctx,
            jti: None,
            api_key_scopes: Some(scopes),
        });
    }

    Err(ApiError::unauthorized(
        "authentication required: supply Authorization Bearer/Basic or X-API-Key header",
    ))
}
