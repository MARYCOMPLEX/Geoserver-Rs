//! Authentication & session endpoints (`/api/v1/auth/*`, `AUTH-05`, `AUTH-06`, `AUTH-14`, `AUTH-15`).

use crate::dto::{AuthLoginRequest, AuthLoginResponse, AuthLoginUserDto, AuthMeResponse};
use crate::error::{ApiError, ApiResult};
use crate::security::{issue_jwt, AdminCaller};
use crate::state::{verify_password, AdminState, LoginThrottle};
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{Duration, Utc};
use gs_kernel::AuthMethod;
use std::sync::Arc;

/// Authenticate with username and password to receive an HS256 Bearer JWT.
#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    tag = "Auth",
    request_body = AuthLoginRequest,
    responses(
        (status = 200, description = "Authenticated successfully", body = AuthLoginResponse),
        (status = 401, description = "Invalid credentials"),
        (status = 429, description = "Temporarily locked due to repeated failed logins")
    )
)]
pub async fn login(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<AuthLoginRequest>,
) -> ApiResult<Json<AuthLoginResponse>> {
    let username = req.username.trim();
    if username.is_empty() || req.password.is_empty() {
        return Err(ApiError::bad_request("username and password are required"));
    }

    let now = Utc::now();
    // Brute-force lockout check (AUTH-14)
    if let Some(entry) = state.login_failures.get(username) {
        if let Some(until) = entry.locked_until {
            if until > now {
                state.record_audit(
                    username,
                    "auth.login_blocked",
                    "user",
                    None,
                    Some(caller.client_ip_str()),
                    format!("Login blocked for locked account '{username}'"),
                    None,
                    None,
                );
                return Err(ApiError::new(gs_kernel::GsError::RateLimited {
                    message: format!("account '{username}' is temporarily locked; retry later"),
                }));
            }
        }
    }

    let matched = {
        let mut users = state.users.write();
        let found = users
            .values_mut()
            .find(|u| u.username == username && u.enabled);
        match found {
            Some(user) if verify_password(&req.password, &user.password_hash) => {
                user.last_login_at = Some(now);
                Some((
                    user.id.to_string(),
                    user.username.clone(),
                    user.roles.clone(),
                    user.groups.clone(),
                ))
            }
            _ => None,
        }
    };

    let Some((user_id, uname, roles, groups)) = matched else {
        let mut throttle =
            state
                .login_failures
                .entry(username.to_owned())
                .or_insert(LoginThrottle {
                    failures: 0,
                    locked_until: None,
                });
        throttle.failures = throttle.failures.saturating_add(1);
        if throttle.failures >= state.config.max_login_failures {
            throttle.locked_until = Some(now + Duration::seconds(state.config.login_lockout_secs));
        }
        state.record_audit(
            username,
            "auth.login_failed",
            "user",
            None,
            Some(caller.client_ip_str()),
            format!("Failed login attempt for '{username}'"),
            None,
            None,
        );
        return Err(ApiError::unauthorized("invalid username or password"));
    };

    state.login_failures.remove(&uname);
    let (token, expires_in, _jti) = issue_jwt(&state, &user_id, &uname, roles.clone(), groups)?;

    state.record_audit(
        &uname,
        "auth.login",
        "user",
        Some(user_id.clone()),
        Some(caller.client_ip_str()),
        format!("User '{uname}' logged in"),
        None,
        None,
    );

    Ok(Json(AuthLoginResponse {
        access_token: token,
        token_type: "Bearer".to_owned(),
        expires_in,
        user: AuthLoginUserDto {
            id: user_id,
            username: uname,
            roles,
            auth_method: "jwt_bearer".to_owned(),
        },
    }))
}

/// Revoke the active session JWT (`AUTH-15`).
#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    tag = "Auth",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "Logged out"))
)]
pub async fn logout(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<StatusCode> {
    if let Some(jti) = &caller.jti {
        state.revoked_jtis.insert(jti.clone(), Utc::now());
    }
    state.record_audit(
        caller.actor(),
        "auth.logout",
        "session",
        caller.jti.clone(),
        Some(caller.client_ip_str()),
        format!("User '{}' logged out", caller.actor()),
        None,
        None,
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Inspect the currently authenticated principal.
#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    tag = "Auth",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Current principal", body = AuthMeResponse))
)]
pub async fn me(Extension(caller): Extension<AdminCaller>) -> Json<AuthMeResponse> {
    let p = &caller.ctx.principal;
    let id = p
        .user_id
        .map(|u| u.to_string())
        .unwrap_or_else(|| p.username.clone());
    Json(AuthMeResponse {
        id,
        username: p.username.clone(),
        roles: p.roles.iter().cloned().collect(),
        groups: p.groups.iter().cloned().collect(),
        auth_method: auth_method_str(p.auth_method).to_owned(),
        is_admin: p.is_admin(),
    })
}

/// Refresh an active bearer token into a new JWT with extended lifetime (`AUTH-06`).
#[utoipa::path(
    post,
    path = "/api/v1/auth/refresh",
    tag = "Auth",
    security(("bearerAuth" = [])),
    responses((status = 200, description = "Refreshed token", body = AuthLoginResponse))
)]
pub async fn refresh(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<AuthLoginResponse>> {
    let p = &caller.ctx.principal;
    let user_id = p
        .user_id
        .map(|u| u.to_string())
        .unwrap_or_else(|| p.username.clone());
    let roles: Vec<String> = p.roles.iter().cloned().collect();
    let groups: Vec<String> = p.groups.iter().cloned().collect();

    if let Some(old_jti) = &caller.jti {
        state.revoked_jtis.insert(old_jti.clone(), Utc::now());
    }
    let (token, expires_in, _new_jti) =
        issue_jwt(&state, &user_id, &p.username, roles.clone(), groups)?;

    Ok(Json(AuthLoginResponse {
        access_token: token,
        token_type: "Bearer".to_owned(),
        expires_in,
        user: AuthLoginUserDto {
            id: user_id,
            username: p.username.clone(),
            roles,
            auth_method: auth_method_str(p.auth_method).to_owned(),
        },
    }))
}

fn auth_method_str(method: AuthMethod) -> &'static str {
    match method {
        AuthMethod::Anonymous => "anonymous",
        AuthMethod::DesktopSessionToken => "desktop_session_token",
        AuthMethod::JwtBearer => "jwt_bearer",
        AuthMethod::ApiKeyHeader => "api_key_header",
        AuthMethod::ApiKeyQuery => "api_key_query",
        AuthMethod::HttpBasic => "http_basic",
        AuthMethod::Oidc => "oidc",
        AuthMethod::ProxyHeader => "proxy_header",
        AuthMethod::SystemInternal => "system_internal",
    }
}
