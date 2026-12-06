//! Security management, Spatial ACL rules & simulator, and Audit Log handlers
//! (`API-11`, `API-12`, `API-23`, `AUD-01`..`AUD-05`, `SEC-12`).

use crate::dto::{
    AclRuleDto, AclTestRequest, AclTestResultDto, ApiKeyInfoDto, AuditRecordDto,
    AuthProviderConfigDto, CreateAclRuleRequest, CreateApiKeyRequest, CreateGroupRequest,
    CreateRoleRequest, CreateUserRequest, GroupInfoDto, PaginatedResponse, ReorderAclRulesRequest,
    RoleInfoDto, UpdateAclRuleRequest, UpdateAuthProviderRequest, UpdateUserRequest, UserInfoDto,
};
use crate::error::{ApiError, ApiResult};
use crate::pagination::{paginate_vec, paginated_json_response, sha256_hex, ListQuery};
use crate::security::AdminCaller;
use crate::state::{hash_password, AdminState, StoredApiKey, StoredUser};
use axum::extract::{Extension, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use gs_kernel::{ApiKeyId, CatalogEvent, ChangeOp, RoleId, RuleId, SecurityPrincipal, UserId};
use ipnet::IpNet;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::Deserialize;
use std::net::IpAddr;
use std::sync::Arc;
use uuid::Uuid;

/* -------------------------------------------------------------------------- */
/* Users (`API-11`, `AUTH-02`, `AUTH-04`)                                     */
/* -------------------------------------------------------------------------- */

/// List all local security users (password hashes never returned).
#[utoipa::path(
    get,
    path = "/api/v1/security/users",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Users", body = [UserInfoDto]))
)]
pub async fn list_users(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<Vec<UserInfoDto>>> {
    caller.require_admin()?;
    let mut list: Vec<UserInfoDto> = state
        .users
        .read()
        .values()
        .map(StoredUser::to_dto)
        .collect();
    list.sort_by(|a, b| a.username.cmp(&b.username));
    Ok(Json(list))
}

/// Create a new local user with Argon2id password hashing.
#[utoipa::path(
    post,
    path = "/api/v1/security/users",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateUserRequest,
    responses(
        (status = 201, description = "User created", body = UserInfoDto),
        (status = 409, description = "Username already exists")
    )
)]
pub async fn create_user(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<CreateUserRequest>,
) -> ApiResult<(StatusCode, Json<UserInfoDto>)> {
    caller.require_admin()?;
    let username = req.username.trim();
    if username.is_empty() || username.len() > 64 {
        return Err(ApiError::bad_request("username must be 1..=64 characters"));
    }
    let password_hash = hash_password(&req.password)?;

    let user = {
        let mut users = state.users.write();
        if users
            .values()
            .any(|u| u.username.eq_ignore_ascii_case(username))
        {
            return Err(ApiError::conflict(format!(
                "user '{username}' already exists"
            )));
        }
        let mut roles = req.roles;
        if !roles
            .iter()
            .any(|r| r == SecurityPrincipal::ROLE_AUTHENTICATED)
        {
            roles.push(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
        }
        let id = UserId::new();
        let u = StoredUser {
            id,
            username: username.to_owned(),
            password_hash,
            enabled: req.enabled.unwrap_or(true),
            roles,
            groups: req.groups.unwrap_or_default(),
            totp_enabled: false,
            last_login_at: None,
            created_at: Utc::now(),
        };
        let dto = u.to_dto();
        users.insert(id.to_string(), u);
        dto
    };

    state.record_audit(
        caller.actor(),
        "security.user.create",
        "user",
        Some(user.id.clone()),
        Some(caller.client_ip_str()),
        format!("Created user '{}'", user.username),
        None,
        serde_json::to_value(&user).ok(),
    );

    Ok((StatusCode::CREATED, Json(user)))
}

/// Update an existing user (roles, enabled state, or re-hashed password).
#[utoipa::path(
    patch,
    path = "/api/v1/security/users/{id}",
    tag = "Security",
    params(("id" = String, Path, description = "User UUID or username")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateUserRequest,
    responses((status = 200, description = "User updated", body = UserInfoDto))
)]
pub async fn update_user(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    Json(req): Json<UpdateUserRequest>,
) -> ApiResult<Json<UserInfoDto>> {
    caller.require_admin()?;
    let new_hash = match &req.password {
        Some(pw) if !pw.is_empty() => Some(hash_password(pw)?),
        _ => None,
    };
    let (before, after) = {
        let mut users = state.users.write();
        let key = users
            .iter()
            .find(|(k, u)| *k == &id || u.username == id)
            .map(|(k, _)| k.clone())
            .ok_or_else(|| ApiError::not_found("user", &id))?;
        let user = users
            .get_mut(&key)
            .ok_or_else(|| ApiError::not_found("user", &id))?;
        let before = user.to_dto();
        if let Some(en) = req.enabled {
            user.enabled = en;
        }
        if let Some(roles) = req.roles {
            user.roles = roles;
        }
        if let Some(groups) = req.groups {
            user.groups = groups;
        }
        if let Some(totp) = req.totp_enabled {
            user.totp_enabled = totp;
        }
        if let Some(hash) = new_hash {
            user.password_hash = hash;
        }
        (before, user.to_dto())
    };

    state.record_audit(
        caller.actor(),
        "security.user.update",
        "user",
        Some(after.id.clone()),
        Some(caller.client_ip_str()),
        format!("Updated user '{}'", after.username),
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok(),
    );

    Ok(Json(after))
}

/// Delete a user (prevents deleting the last enabled administrator).
#[utoipa::path(
    delete,
    path = "/api/v1/security/users/{id}",
    tag = "Security",
    params(("id" = String, Path, description = "User UUID or username")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "User deleted"))
)]
pub async fn delete_user(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    caller.require_admin()?;
    let removed = {
        let mut users = state.users.write();
        let key = users
            .iter()
            .find(|(k, u)| *k == &id || u.username == id)
            .map(|(k, _)| k.clone())
            .ok_or_else(|| ApiError::not_found("user", &id))?;
        let target = users
            .get(&key)
            .ok_or_else(|| ApiError::not_found("user", &id))?;
        let is_target_admin = target
            .roles
            .iter()
            .any(|r| r == SecurityPrincipal::ROLE_ADMIN);
        if is_target_admin {
            let other_admins = users
                .iter()
                .filter(|(k, u)| {
                    **k != key
                        && u.enabled
                        && u.roles.iter().any(|r| r == SecurityPrincipal::ROLE_ADMIN)
                })
                .count();
            if other_admins == 0 {
                return Err(ApiError::conflict(
                    "cannot delete the last active administrator user",
                ));
            }
        }
        users
            .remove(&key)
            .ok_or_else(|| ApiError::not_found("user", &id))?
            .to_dto()
    };

    state.record_audit(
        caller.actor(),
        "security.user.delete",
        "user",
        Some(removed.id.clone()),
        Some(caller.client_ip_str()),
        format!("Deleted user '{}'", removed.username),
        serde_json::to_value(&removed).ok(),
        None,
    );

    Ok(StatusCode::NO_CONTENT)
}

/* -------------------------------------------------------------------------- */
/* Roles & Groups                                                             */
/* -------------------------------------------------------------------------- */

/// List all roles.
#[utoipa::path(
    get,
    path = "/api/v1/security/roles",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Roles", body = [RoleInfoDto]))
)]
pub async fn list_roles(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<Vec<RoleInfoDto>>> {
    caller.require_admin()?;
    let mut roles: Vec<RoleInfoDto> = state.roles.read().values().cloned().collect();
    roles.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(roles))
}

/// Create a custom role.
#[utoipa::path(
    post,
    path = "/api/v1/security/roles",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateRoleRequest,
    responses((status = 201, description = "Role created", body = RoleInfoDto))
)]
pub async fn create_role(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<CreateRoleRequest>,
) -> ApiResult<(StatusCode, Json<RoleInfoDto>)> {
    caller.require_admin()?;
    let name = req.name.trim().to_owned();
    if name.is_empty() {
        return Err(ApiError::bad_request("role name must not be empty"));
    }
    let role = {
        let mut roles = state.roles.write();
        if roles.values().any(|r| r.name == name) {
            return Err(ApiError::conflict(format!("role '{name}' already exists")));
        }
        let id = RoleId::new().to_string();
        let dto = RoleInfoDto {
            id: id.clone(),
            name: name.clone(),
            parent_role: req.parent_role,
            description: req.description,
            system_role: false,
        };
        roles.insert(id, dto.clone());
        dto
    };

    state.record_audit(
        caller.actor(),
        "security.role.create",
        "role",
        Some(role.id.clone()),
        Some(caller.client_ip_str()),
        format!("Created role '{}'", role.name),
        None,
        serde_json::to_value(&role).ok(),
    );

    Ok((StatusCode::CREATED, Json(role)))
}

/// Delete a custom role (built-in system roles cannot be removed).
#[utoipa::path(
    delete,
    path = "/api/v1/security/roles/{id}",
    tag = "Security",
    params(("id" = String, Path, description = "Role UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "Role deleted"))
)]
pub async fn delete_role(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    caller.require_admin()?;
    let removed = {
        let mut roles = state.roles.write();
        let key = roles
            .iter()
            .find(|(k, r)| *k == &id || r.name == id)
            .map(|(k, _)| k.clone())
            .ok_or_else(|| ApiError::not_found("role", &id))?;
        if roles.get(&key).is_some_and(|r| r.system_role) {
            return Err(ApiError::conflict("built-in system role cannot be deleted"));
        }
        roles
            .remove(&key)
            .ok_or_else(|| ApiError::not_found("role", &id))?
    };

    state.record_audit(
        caller.actor(),
        "security.role.delete",
        "role",
        Some(removed.id.clone()),
        Some(caller.client_ip_str()),
        format!("Deleted role '{}'", removed.name),
        serde_json::to_value(&removed).ok(),
        None,
    );

    Ok(StatusCode::NO_CONTENT)
}

/// List user groups (`GET /api/v1/security/groups`).
#[utoipa::path(
    get,
    path = "/api/v1/security/groups",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Groups", body = [GroupInfoDto]))
)]
pub async fn list_groups(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<Vec<GroupInfoDto>>> {
    caller.require_admin()?;
    let mut groups: Vec<GroupInfoDto> = state.groups.read().values().cloned().collect();
    groups.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(groups))
}

/// Create a user group (`POST /api/v1/security/groups`).
#[utoipa::path(
    post,
    path = "/api/v1/security/groups",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateGroupRequest,
    responses((status = 201, description = "Group created", body = GroupInfoDto))
)]
pub async fn create_group(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<CreateGroupRequest>,
) -> ApiResult<(StatusCode, Json<GroupInfoDto>)> {
    caller.require_admin()?;
    let name = req.name.trim().to_owned();
    if name.is_empty() {
        return Err(ApiError::bad_request("group name must not be empty"));
    }
    let id = Uuid::now_v7().to_string();
    let dto = GroupInfoDto {
        id: id.clone(),
        name: name.clone(),
        roles: req.roles,
        members: req.members,
    };
    {
        let mut groups = state.groups.write();
        if groups.values().any(|g| g.name == name) {
            return Err(ApiError::conflict(format!("group '{name}' already exists")));
        }
        groups.insert(id, dto.clone());
    }
    state.record_audit(
        caller.actor(),
        "security.group.create",
        "group",
        Some(dto.id.clone()),
        Some(caller.client_ip_str()),
        format!("Created group '{}'", dto.name),
        None,
        serde_json::to_value(&dto).ok(),
    );
    Ok((StatusCode::CREATED, Json(dto)))
}

/* -------------------------------------------------------------------------- */
/* API Keys (`AUTH-07`, `SEC-12`)                                             */
/* -------------------------------------------------------------------------- */

/// List API keys (secrets never returned after creation).
#[utoipa::path(
    get,
    path = "/api/v1/security/api-keys",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "API keys", body = [ApiKeyInfoDto]))
)]
pub async fn list_api_keys(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<Vec<ApiKeyInfoDto>>> {
    caller.require_admin()?;
    let mut keys: Vec<ApiKeyInfoDto> = state
        .api_keys
        .read()
        .values()
        .map(StoredApiKey::to_dto)
        .collect();
    keys.sort_by_key(|b| std::cmp::Reverse(b.created_at));
    Ok(Json(keys))
}

/// Issue a new CSPRNG API key; returns `plaintext_key` ONCE (`AUTH-07`, `SEC-12`).
#[utoipa::path(
    post,
    path = "/api/v1/security/api-keys",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateApiKeyRequest,
    responses((status = 201, description = "API key created", body = ApiKeyInfoDto))
)]
pub async fn create_api_key(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<CreateApiKeyRequest>,
) -> ApiResult<(StatusCode, Json<ApiKeyInfoDto>)> {
    caller.require_admin()?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("API key name must not be empty"));
    }

    let mut raw_bytes = [0u8; 24];
    OsRng.fill_bytes(&mut raw_bytes);
    let plaintext = format!("gsrs_{}", hex::encode(raw_bytes));
    let prefix = plaintext[..12].to_owned();
    let key_sha256 = sha256_hex(plaintext.as_bytes());
    let id = ApiKeyId::new().to_string();
    let now = Utc::now();

    let stored = StoredApiKey {
        id: id.clone(),
        name: name.to_owned(),
        prefix: prefix.clone(),
        key_sha256,
        scopes: req.scopes.clone(),
        allow_url_param: req.allow_url_param.unwrap_or(false),
        expires_at: req.expires_at,
        last_used_at: None,
        created_at: now,
        owner_username: caller.actor().to_owned(),
    };

    let mut response_dto = stored.to_dto();
    let redacted_audit = serde_json::to_value(&response_dto).ok();
    response_dto.plaintext_key = Some(plaintext);

    state.api_keys.write().insert(id.clone(), stored);

    state.record_audit(
        caller.actor(),
        "security.api_key.create",
        "api_key",
        Some(id),
        Some(caller.client_ip_str()),
        format!("Issued API key '{name}' (prefix={prefix})"),
        None,
        redacted_audit,
    );

    Ok((StatusCode::CREATED, Json(response_dto)))
}

/// Revoke an API key immediately (`DELETE /api/v1/security/api-keys/{id}`).
#[utoipa::path(
    delete,
    path = "/api/v1/security/api-keys/{id}",
    tag = "Security",
    params(("id" = String, Path, description = "API key UUID")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "API key revoked"))
)]
pub async fn revoke_api_key(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    caller.require_admin()?;
    let removed = state
        .api_keys
        .write()
        .remove(&id)
        .ok_or_else(|| ApiError::not_found("api_key", &id))?;
    state.record_audit(
        caller.actor(),
        "security.api_key.revoke",
        "api_key",
        Some(removed.id.clone()),
        Some(caller.client_ip_str()),
        format!("Revoked API key '{}'", removed.name),
        serde_json::to_value(removed.to_dto()).ok(),
        None,
    );
    Ok(StatusCode::NO_CONTENT)
}

/* -------------------------------------------------------------------------- */
/* Authentication Providers                                                   */
/* -------------------------------------------------------------------------- */

/// List configured authentication providers (secrets redacted).
#[utoipa::path(
    get,
    path = "/api/v1/security/providers",
    tag = "Security",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Authentication providers", body = [AuthProviderConfigDto]))
)]
pub async fn list_auth_providers(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<Vec<AuthProviderConfigDto>>> {
    caller.require_admin()?;
    let mut providers: Vec<AuthProviderConfigDto> = state
        .auth_providers
        .read()
        .values()
        .map(|p| {
            let mut copy = p.clone();
            copy.config = state.redact_secret_params(&p.config, &[]);
            copy
        })
        .collect();
    providers.sort_by_key(|p| p.priority);
    Ok(Json(providers))
}

/// Update an authentication provider encrypting secret config keys (`SEC-12`).
#[utoipa::path(
    put,
    path = "/api/v1/security/providers/{id}",
    tag = "Security",
    params(("id" = String, Path, description = "Auth provider ID")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateAuthProviderRequest,
    responses((status = 200, description = "Updated auth provider", body = AuthProviderConfigDto))
)]
pub async fn update_auth_provider(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    Json(req): Json<UpdateAuthProviderRequest>,
) -> ApiResult<Json<AuthProviderConfigDto>> {
    caller.require_admin()?;
    let updated = {
        let mut map = state.auth_providers.write();
        let entry = map
            .get_mut(&id)
            .ok_or_else(|| ApiError::not_found("auth_provider", &id))?;
        if let Some(name) = req.name {
            entry.name = name;
        }
        if let Some(en) = req.enabled {
            entry.enabled = en;
        }
        if let Some(prio) = req.priority {
            entry.priority = prio;
        }
        if let Some(cfg) = &req.config {
            entry.config = state.encrypt_secret_params(cfg, Some(&entry.config), &[])?;
        }
        let mut dto = entry.clone();
        dto.config = state.redact_secret_params(&entry.config, &[]);
        dto
    };

    state.record_audit(
        caller.actor(),
        "security.provider.update",
        "auth_provider",
        Some(id),
        Some(caller.client_ip_str()),
        format!("Updated auth provider '{}'", updated.name),
        None,
        serde_json::to_value(&updated).ok(),
    );

    Ok(Json(updated))
}

/* -------------------------------------------------------------------------- */
/* Spatial ACL Rules & Simulator (`API-11`, `API-12`, `ACL-06`..`ACL-11`)     */
/* -------------------------------------------------------------------------- */

/// List spatial ACL rules ordered by priority (`GET /api/v1/security/acl` & `/acl-rules`).
#[utoipa::path(
    get,
    path = "/api/v1/security/acl",
    tag = "ACL",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "ACL rules ordered by priority", body = [AclRuleDto]))
)]
pub async fn list_acl_rules(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<Vec<AclRuleDto>>> {
    caller.require_admin()?;
    let mut rules = state.acl_rules.read().clone();
    rules.sort_by_key(|r| r.priority);
    Ok(Json(rules))
}

/// Create a spatial ACL rule (`POST /api/v1/security/acl` & `/acl-rules`).
#[utoipa::path(
    post,
    path = "/api/v1/security/acl",
    tag = "ACL",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateAclRuleRequest,
    responses((status = 201, description = "ACL rule created", body = AclRuleDto))
)]
pub async fn create_acl_rule(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<CreateAclRuleRequest>,
) -> ApiResult<(StatusCode, Json<AclRuleDto>)> {
    caller.require_admin()?;
    let access_mode = normalize_acl_access_mode(&req.access_mode)?;
    let catalog_mode = normalize_catalog_mode(&req.catalog_mode)?;
    validate_acl_fields(req.ip_cidr.as_deref(), req.allowed_area_wkt.as_deref())?;

    let rule_id = RuleId::new();
    let rule = AclRuleDto {
        id: rule_id.to_string(),
        priority: req.priority,
        enabled: req.enabled,
        description: req.description,
        role_match: clean_opt(req.role_match),
        user_match: clean_opt(req.user_match),
        ip_cidr: clean_opt(req.ip_cidr),
        service_match: clean_opt(req.service_match),
        operation_match: clean_opt(req.operation_match),
        workspace_match: clean_opt(req.workspace_match),
        layer_match: clean_opt(req.layer_match),
        access_mode,
        catalog_mode,
        cql2_filter: clean_opt(req.cql2_filter),
        write_cql2_filter: clean_opt(req.write_cql2_filter),
        allowed_attributes: req.allowed_attributes,
        allowed_area_wkt: clean_opt(req.allowed_area_wkt),
        allowed_area_crs: clean_opt(req.allowed_area_crs),
    };

    {
        let mut rules = state.acl_rules.write();
        rules.push(rule.clone());
        rules.sort_by_key(|r| r.priority);
    }
    state.sync_compiled_acl_index();

    let rev = state.catalog.snapshot().revision;
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::AclRuleChanged {
            op: ChangeOp::Added,
            rule_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "acl.create",
        "acl_rule",
        Some(rule.id.clone()),
        Some(caller.client_ip_str()),
        format!(
            "Created ACL rule (priority={}, mode={})",
            rule.priority, rule.access_mode
        ),
        None,
        serde_json::to_value(&rule).ok(),
    );

    Ok((StatusCode::CREATED, Json(rule)))
}

/// Update an existing ACL rule (`PATCH /api/v1/security/acl/{id}` & `/acl-rules/{id}`).
#[utoipa::path(
    patch,
    path = "/api/v1/security/acl/{id}",
    tag = "ACL",
    params(("id" = String, Path, description = "ACL Rule UUID")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateAclRuleRequest,
    responses((status = 200, description = "ACL rule updated", body = AclRuleDto))
)]
pub async fn update_acl_rule(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    Json(req): Json<UpdateAclRuleRequest>,
) -> ApiResult<Json<AclRuleDto>> {
    caller.require_admin()?;
    validate_acl_fields(req.ip_cidr.as_deref(), req.allowed_area_wkt.as_deref())?;

    let (before, after) = {
        let mut rules = state.acl_rules.write();
        let entry = rules
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| ApiError::not_found("acl_rule", &id))?;
        let before = entry.clone();
        if let Some(p) = req.priority {
            entry.priority = p;
        }
        if let Some(en) = req.enabled {
            entry.enabled = en;
        }
        if let Some(d) = req.description {
            entry.description = Some(d);
        }
        if let Some(v) = req.role_match {
            entry.role_match = clean_opt(Some(v));
        }
        if let Some(v) = req.user_match {
            entry.user_match = clean_opt(Some(v));
        }
        if let Some(v) = req.ip_cidr {
            entry.ip_cidr = clean_opt(Some(v));
        }
        if let Some(v) = req.service_match {
            entry.service_match = clean_opt(Some(v));
        }
        if let Some(v) = req.operation_match {
            entry.operation_match = clean_opt(Some(v));
        }
        if let Some(v) = req.workspace_match {
            entry.workspace_match = clean_opt(Some(v));
        }
        if let Some(v) = req.layer_match {
            entry.layer_match = clean_opt(Some(v));
        }
        if let Some(m) = req.access_mode {
            entry.access_mode = normalize_acl_access_mode(&m)?;
        }
        if let Some(cm) = req.catalog_mode {
            entry.catalog_mode = normalize_catalog_mode(&cm)?;
        }
        if let Some(v) = req.cql2_filter {
            entry.cql2_filter = clean_opt(Some(v));
        }
        if let Some(v) = req.write_cql2_filter {
            entry.write_cql2_filter = clean_opt(Some(v));
        }
        if let Some(attrs) = req.allowed_attributes {
            entry.allowed_attributes = Some(attrs);
        }
        if let Some(wkt) = req.allowed_area_wkt {
            entry.allowed_area_wkt = clean_opt(Some(wkt));
        }
        if let Some(crs) = req.allowed_area_crs {
            entry.allowed_area_crs = clean_opt(Some(crs));
        }
        let after = entry.clone();
        rules.sort_by_key(|r| r.priority);
        (before, after)
    };
    state.sync_compiled_acl_index();

    if let Ok(rule_id) = RuleId::parse_str(&after.id) {
        let rev = state.catalog.snapshot().revision;
        state.emit_catalog_event(
            rev,
            caller.actor(),
            CatalogEvent::AclRuleChanged {
                op: ChangeOp::Modified,
                rule_id,
            },
        );
    }
    state.record_audit(
        caller.actor(),
        "acl.update",
        "acl_rule",
        Some(after.id.clone()),
        Some(caller.client_ip_str()),
        format!("Updated ACL rule '{}'", after.id),
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok(),
    );

    Ok(Json(after))
}

/// Reorder ACL rule priorities according to `ordered_ids` (`POST /api/v1/security/acl/reorder`).
#[utoipa::path(
    post,
    path = "/api/v1/security/acl/reorder",
    tag = "ACL",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = ReorderAclRulesRequest,
    responses((status = 200, description = "Reordered ACL rules", body = [AclRuleDto]))
)]
pub async fn reorder_acl_rules(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<ReorderAclRulesRequest>,
) -> ApiResult<Json<Vec<AclRuleDto>>> {
    caller.require_admin()?;
    let updated = {
        let mut rules = state.acl_rules.write();
        for (idx, id) in req.ordered_ids.iter().enumerate() {
            if let Some(r) = rules.iter_mut().find(|r| &r.id == id) {
                r.priority = ((idx + 1) * 10) as i32;
            }
        }
        rules.sort_by_key(|r| r.priority);
        rules.clone()
    };
    state.sync_compiled_acl_index();
    state.record_audit(
        caller.actor(),
        "acl.reorder",
        "acl_rule",
        None,
        Some(caller.client_ip_str()),
        format!("Reordered {} ACL rules", req.ordered_ids.len()),
        None,
        None,
    );
    Ok(Json(updated))
}

/// Delete an ACL rule (`DELETE /api/v1/security/acl/{id}` & `/acl-rules/{id}`).
#[utoipa::path(
    delete,
    path = "/api/v1/security/acl/{id}",
    tag = "ACL",
    params(("id" = String, Path, description = "ACL Rule UUID")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "ACL rule deleted"))
)]
pub async fn delete_acl_rule(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    caller.require_admin()?;
    let removed = {
        let mut rules = state.acl_rules.write();
        let pos = rules
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| ApiError::not_found("acl_rule", &id))?;
        rules.remove(pos)
    };
    state.sync_compiled_acl_index();

    if let Ok(rule_id) = RuleId::parse_str(&removed.id) {
        let rev = state.catalog.snapshot().revision;
        state.emit_catalog_event(
            rev,
            caller.actor(),
            CatalogEvent::AclRuleChanged {
                op: ChangeOp::Removed,
                rule_id,
            },
        );
    }
    state.record_audit(
        caller.actor(),
        "acl.delete",
        "acl_rule",
        Some(removed.id.clone()),
        Some(caller.client_ip_str()),
        format!("Deleted ACL rule '{}'", removed.id),
        serde_json::to_value(&removed).ok(),
        None,
    );

    Ok(StatusCode::NO_CONTENT)
}

/// Evaluate spatial ACL rules for a simulated request and explain the matched rule (`API-12`).
#[utoipa::path(
    post,
    path = "/api/v1/security/acl-test",
    tag = "ACL",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = AclTestRequest,
    responses((status = 200, description = "ACL evaluation decision and explanation", body = AclTestResultDto))
)]
pub async fn test_acl_rules(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<AclTestRequest>,
) -> ApiResult<Json<AclTestResultDto>> {
    caller.require_admin()?;

    let client_ip: Option<IpAddr> = match &req.client_ip {
        Some(s) if !s.trim().is_empty() => Some(
            s.trim()
                .parse::<IpAddr>()
                .map_err(|_| ApiError::bad_request(format!("invalid client_ip '{s}'")))?,
        ),
        _ => None,
    };

    // Administrators bypass restrictions unconditionally
    if req
        .roles
        .iter()
        .any(|r| r.eq_ignore_ascii_case(SecurityPrincipal::ROLE_ADMIN))
    {
        return Ok(Json(AclTestResultDto {
            decision: "ALLOW".to_owned(),
            catalog_mode: state.config.default_acl_catalog_mode.clone(),
            matched_rule_id: None,
            reason: "Caller holds ROLE_ADMINISTRATOR; unrestricted access granted".to_owned(),
            effective_cql2_filter: None,
            effective_attributes: None,
            effective_area_wkt: None,
        }));
    }

    let mut rules = state.acl_rules.read().clone();
    rules.sort_by_key(|r| r.priority);

    for rule in rules.iter().filter(|r| r.enabled) {
        if !rule_matches_request(rule, &req, client_ip) {
            continue;
        }
        let desc = rule
            .description
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|d| format!(" ({d})"))
            .unwrap_or_default();
        let reason = format!(
            "Matched rule '{}' at priority {}{desc}: access_mode={} on service={} operation={} workspace={} layer={}",
            rule.id,
            rule.priority,
            rule.access_mode,
            rule.service_match.as_deref().unwrap_or("*"),
            rule.operation_match.as_deref().unwrap_or("*"),
            rule.workspace_match.as_deref().unwrap_or("*"),
            rule.layer_match.as_deref().unwrap_or("*"),
        );

        let is_write_op = is_write_operation(&req.operation);
        let effective_filter = if is_write_op {
            rule.write_cql2_filter
                .clone()
                .or_else(|| rule.cql2_filter.clone())
        } else {
            rule.cql2_filter.clone()
        };

        return Ok(Json(AclTestResultDto {
            decision: rule.access_mode.clone(),
            catalog_mode: rule.catalog_mode.clone(),
            matched_rule_id: Some(rule.id.clone()),
            reason,
            effective_cql2_filter: effective_filter,
            effective_attributes: rule.allowed_attributes.clone(),
            effective_area_wkt: rule.allowed_area_wkt.clone(),
        }));
    }

    let default_decision = if state.config.default_acl_allow {
        "ALLOW"
    } else {
        "DENY"
    };
    Ok(Json(AclTestResultDto {
        decision: default_decision.to_owned(),
        catalog_mode: state.config.default_acl_catalog_mode.clone(),
        matched_rule_id: None,
        reason: format!(
            "No enabled ACL rule matched; applied server default policy ({default_decision}, catalog_mode={})",
            state.config.default_acl_catalog_mode
        ),
        effective_cql2_filter: None,
        effective_attributes: None,
        effective_area_wkt: None,
    }))
}

/* -------------------------------------------------------------------------- */
/* Audit Log Query & Export (`API-23`, `AUD-01`..`AUD-05`)                    */
/* -------------------------------------------------------------------------- */

/// Query paginated audit log (`GET /api/v1/audit`).
#[utoipa::path(
    get,
    path = "/api/v1/audit",
    tag = "Audit",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Paginated audit log", body = PaginatedResponse<AuditRecordDto>))
)]
pub async fn list_audit_logs(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Response> {
    caller.require_admin()?;
    let q = query.search_term();
    let actor_filter = query
        .actor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let action_filter = query
        .action
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut items: Vec<AuditRecordDto> = state
        .audit_log
        .read()
        .iter()
        .filter(|e| {
            if let Some(a) = actor_filter {
                if !e.actor.eq_ignore_ascii_case(a) {
                    return false;
                }
            }
            if let Some(act) = action_filter {
                if !e
                    .action
                    .to_ascii_lowercase()
                    .contains(&act.to_ascii_lowercase())
                {
                    return false;
                }
            }
            q.as_ref().is_none_or(|term| {
                e.actor.to_ascii_lowercase().contains(term)
                    || e.action.to_ascii_lowercase().contains(term)
                    || e.entity_type.to_ascii_lowercase().contains(term)
                    || e.summary.to_ascii_lowercase().contains(term)
            })
        })
        .cloned()
        .collect();

    if query
        .order
        .as_deref()
        .is_some_and(|o| o.eq_ignore_ascii_case("asc"))
    {
        items.reverse();
    }

    let page = paginate_vec(items, &query, None);
    paginated_json_response(page, &query)
}

/// Optional format query for audit export.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AuditExportQuery {
    #[serde(default)]
    pub format: Option<String>,
}

/// Export audit log in JSON or CSV (`GET /api/v1/audit/export`, `AUD-04`).
#[utoipa::path(
    get,
    path = "/api/v1/audit/export",
    tag = "Audit",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Exported audit records"))
)]
pub async fn export_audit_logs(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Query(q): Query<AuditExportQuery>,
) -> ApiResult<Response> {
    caller.require_admin()?;
    let entries: Vec<AuditRecordDto> = state.audit_log.read().iter().cloned().collect();
    if q.format
        .as_deref()
        .is_some_and(|f| f.eq_ignore_ascii_case("csv"))
    {
        let mut csv =
            String::from("id,timestamp,actor,action,entity_type,entity_id,client_ip,summary\n");
        for e in &entries {
            let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
            csv.push_str(&format!(
                "{},{},{},{},{},{},{},{}\n",
                e.id,
                e.timestamp.to_rfc3339(),
                esc(&e.actor),
                esc(&e.action),
                esc(&e.entity_type),
                esc(e.entity_id.as_deref().unwrap_or("")),
                esc(e.client_ip.as_deref().unwrap_or("")),
                esc(&e.summary),
            ));
        }
        let mut resp = (StatusCode::OK, csv).into_response();
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/csv; charset=utf-8"),
        );
        return Ok(resp);
    }
    Ok(Json(entries).into_response())
}

/* -------------------------------------------------------------------------- */
/* Helpers                                                                    */
/* -------------------------------------------------------------------------- */

fn clean_opt(val: Option<String>) -> Option<String> {
    val.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn normalize_acl_access_mode(raw: &str) -> ApiResult<String> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "ALLOW" | "DENY" | "LIMIT" => Ok(upper),
        _ => Err(ApiError::bad_request(format!(
            "invalid access_mode '{raw}'; expected ALLOW, DENY, or LIMIT"
        ))),
    }
}

fn normalize_catalog_mode(raw: &str) -> ApiResult<String> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "HIDE" | "MIXED" | "CHALLENGE" => Ok(upper),
        _ => Err(ApiError::bad_request(format!(
            "invalid catalog_mode '{raw}'; expected HIDE, MIXED, or CHALLENGE"
        ))),
    }
}

fn validate_acl_fields(ip_cidr: Option<&str>, wkt_area: Option<&str>) -> ApiResult<()> {
    if let Some(cidr) = ip_cidr.map(str::trim).filter(|s| !s.is_empty()) {
        cidr.parse::<IpNet>()
            .map_err(|e| ApiError::bad_request(format!("invalid ip_cidr '{cidr}': {e}")))?;
    }
    if let Some(wkt_str) = wkt_area.map(str::trim).filter(|s| !s.is_empty()) {
        wkt_str
            .parse::<wkt::Wkt<f64>>()
            .map_err(|e| ApiError::bad_request(format!("invalid allowed_area_wkt: {e}")))?;
    }
    Ok(())
}

fn rule_matches_request(
    rule: &AclRuleDto,
    req: &AclTestRequest,
    client_ip: Option<IpAddr>,
) -> bool {
    if let Some(role_pat) = &rule.role_match {
        if role_pat != "*" && !req.roles.iter().any(|r| wildcard_match(role_pat, r)) {
            return false;
        }
    }
    if let Some(user_pat) = &rule.user_match {
        if user_pat != "*" {
            let Some(u) = req.username.as_deref() else {
                return false;
            };
            if !wildcard_match(user_pat, u) {
                return false;
            }
        }
    }
    if let Some(cidr_str) = &rule.ip_cidr {
        if let Ok(net) = cidr_str.parse::<IpNet>() {
            let Some(ip) = client_ip else {
                return false;
            };
            if !net.contains(&ip) {
                return false;
            }
        }
    }
    if let Some(svc_pat) = &rule.service_match {
        if !wildcard_match(svc_pat, &req.service) {
            return false;
        }
    }
    if let Some(op_pat) = &rule.operation_match {
        if !wildcard_match(op_pat, &req.operation) {
            return false;
        }
    }
    if let Some(ws_pat) = &rule.workspace_match {
        if ws_pat != "*" {
            let Some(ws) = req.workspace.as_deref() else {
                return false;
            };
            if !wildcard_match(ws_pat, ws) {
                return false;
            }
        }
    }
    if let Some(ly_pat) = &rule.layer_match {
        if ly_pat != "*" {
            let Some(ly) = req.layer.as_deref() else {
                return false;
            };
            if !wildcard_match(ly_pat, ly) {
                return false;
            }
        }
    }
    true
}

fn wildcard_match(pattern: &str, value: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let pat = pattern.to_ascii_lowercase();
    let val = value.to_ascii_lowercase();
    if let Some(prefix) = pat.strip_suffix('*') {
        val.starts_with(prefix)
    } else if let Some(suffix) = pat.strip_prefix('*') {
        val.ends_with(suffix)
    } else {
        pat == val
    }
}

fn is_write_operation(op: &str) -> bool {
    let lower = op.to_ascii_lowercase();
    lower.contains("transaction")
        || lower.contains("insert")
        || lower.contains("update")
        || lower.contains("delete")
        || lower == "write"
}
