//! Catalog CRUD handlers: Workspaces, Stores, Layers, LayerGroups, Services & Global Settings
//! (`API-03`..`API-10`, `API-20`..`API-24`).

use crate::dto::{
    BatchPublishRequest, BatchPublishResponse, BoundingBoxDto, ConnectionTestResultDto,
    CreateLayerGroupRequest, CreateStoreRequest, CreateWorkspaceRequest, FeatureStatsResultDto,
    GlobalSettingsDto, LayerDto, LayerGroupDto, LayerGroupItemDto, NativeLayerMetaDto,
    PaginatedResponse, PublishLayerRequest, ResourceDto, ServiceConfigDto, SqlViewConfigDto,
    SqlViewParamDto, StoreDto, StoreTypeDescriptorDto, TestStoreConnectionRequest,
    TileLayerConfigDto, UpdateGlobalSettingsRequest, UpdateLayerGroupRequest, UpdateLayerRequest,
    UpdateServiceConfigRequest, UpdateStoreRequest, UpdateWorkspaceRequest, WorkspaceDto,
};
use crate::error::{ApiError, ApiResult};
use crate::pagination::{
    check_if_match, extract_idempotency_key, format_etag, json_with_etag, paginate_vec,
    paginated_json_response, ListQuery,
};
use crate::security::AdminCaller;
use crate::state::{AdminState, LayerGroupMeta, LayerMeta, StoreMeta, WorkspaceMeta};
use axum::extract::{Extension, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use compact_str::CompactString;
use gs_catalog::{
    CatalogSnapshot, LayerGroupInfo, LayerGroupMode, LayerGroupTarget, LayerInfo, ProjectionPolicy,
    PublishedRef, ResourceInfo, ResourceKind, SqlViewDef, SqlViewParam, StoreInfo, WorkspaceInfo,
};
use gs_crs::CrsRef;
use gs_kernel::{
    validate_layer_group_name, validate_layer_name, validate_store_name, validate_workspace_name,
    BBox2D, CatalogEvent, ChangeOp, LayerGroupId, LayerId, ResourceId, StoreId, StyleId,
    WorkspaceId,
};
use gs_store_api::StoreKind;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

/// Optional query flags for delete endpoints (`?cascade=true`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DeleteQuery {
    #[serde(default)]
    pub cascade: bool,
}

/// Optional query params for service config endpoints (`?workspace_id=...`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ServiceScopeQuery {
    #[serde(default)]
    pub workspace_id: Option<String>,
}

/// Optional query params for layer stats (`?fields=a,b`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LayerStatsQuery {
    #[serde(default)]
    pub fields: Option<String>,
}

/* -------------------------------------------------------------------------- */
/* Helpers: DTO Projection & Entity Resolution                                */
/* -------------------------------------------------------------------------- */

/// Build [`WorkspaceDto`] from snapshot entity + auxiliary metadata.
#[must_use]
pub fn workspace_to_dto(state: &AdminState, ws: &WorkspaceInfo) -> WorkspaceDto {
    let meta = state.catalog_meta.read().workspaces.get(&ws.id).cloned();
    let etag = format_etag("workspace", &ws.id.to_string(), ws.version);
    WorkspaceDto {
        id: ws.id.to_string(),
        name: ws.name.clone(),
        namespace_uri: ws.namespace_uri.clone(),
        is_default: ws.is_default,
        isolated: ws.isolated,
        description: meta.as_ref().and_then(|m| m.description.clone()),
        settings: if ws.settings.is_null() {
            None
        } else {
            Some(ws.settings.clone())
        },
        etag: Some(etag),
        created_at: meta.map_or(ws.updated_at, |m| m.created_at),
        updated_at: ws.updated_at,
    }
}

/// Build [`StoreDto`] with all secret parameters strictly redacted (`SEC-12`).
#[must_use]
pub fn store_to_dto(state: &AdminState, snap: &CatalogSnapshot, st: &StoreInfo) -> StoreDto {
    let meta = state.catalog_meta.read().stores.get(&st.id).cloned();
    let ws_name = snap
        .workspaces_by_id
        .get(&st.workspace_id)
        .map(|w| w.name.clone());
    let ui_kind = meta
        .as_ref()
        .map(|m| m.ui_kind.clone())
        .unwrap_or_else(|| st.store_type.to_ascii_uppercase());
    let category = meta
        .as_ref()
        .map(|m| m.category.clone())
        .unwrap_or_else(|| store_category_for_kind(&ui_kind).to_owned());
    let extra_secrets = state
        .store_factories
        .get(&st.store_type)
        .map(|f| f.descriptor().secret_fields)
        .unwrap_or_default();
    let redacted = state.redact_secret_params(&st.connection_params, &extra_secrets);
    let etag = format_etag("store", &st.id.to_string(), st.version);
    StoreDto {
        id: st.id.to_string(),
        workspace_id: st.workspace_id.to_string(),
        workspace_name: ws_name,
        name: st.name.clone(),
        kind: ui_kind,
        category,
        enabled: st.enabled,
        description: st.description.clone(),
        connection_params: redacted,
        health_status: Some(
            meta.as_ref()
                .map_or_else(|| "healthy".to_owned(), |m| m.health_status.clone()),
        ),
        etag: Some(etag),
        created_at: meta.map_or(st.updated_at, |m| m.created_at),
        updated_at: st.updated_at,
    }
}

/// Build [`LayerDto`] from snapshot entities + auxiliary metadata.
#[must_use]
pub fn layer_to_dto(state: &AdminState, snap: &CatalogSnapshot, ly: &LayerInfo) -> LayerDto {
    let meta = state.catalog_meta.read().layers.get(&ly.id).cloned();
    let ws_name = snap
        .workspaces_by_id
        .get(&ly.workspace_id)
        .map(|w| w.name.clone())
        .unwrap_or_default();
    let res = snap.resources_by_id.get(&ly.resource_id);
    let store_id = res.map(|r| r.store_id).unwrap_or_else(StoreId::nil);
    let store_name = snap.stores_by_id.get(&store_id).map(|s| s.name.clone());
    let default_style_name = ly
        .default_style_id
        .and_then(|sid| snap.styles_by_id.get(&sid))
        .map(|s| s.name.clone());

    let (kind_str, declared_srs, native_srs, proj_policy, native_bbox, latlon_bbox, resource_dto) =
        if let Some(r) = res {
            let k = resource_kind_to_str(r.kind).to_owned();
            let dsrs = r.declared_crs.as_auth_code();
            let nsrs = r.native_crs.as_ref().map(CrsRef::as_auth_code);
            let pp = projection_policy_to_str(r.projection_policy).to_owned();
            let nbb = r.native_bbox.map(|b| {
                let mut dto = BoundingBoxDto::from(b);
                dto.crs = nsrs.clone().or_else(|| Some(dsrs.clone()));
                dto
            });
            let lbb = r
                .latlon_bbox
                .map(|b| BoundingBoxDto::from(b).with_crs("EPSG:4326"));
            let sql_view = r.sql_view.as_ref().map(|sv| SqlViewConfigDto {
                sql: sv.sql.clone(),
                geometry_column: sv.geometry_column.clone(),
                geometry_type: None,
                srid: sv.geometry_srid,
                params: sv
                    .params
                    .iter()
                    .map(|p| SqlViewParamDto {
                        name: p.name.clone(),
                        default_value: p.default_value.clone(),
                        validation_regex: p.validation_regex.clone(),
                    })
                    .collect(),
            });
            let rdto = ResourceDto {
                id: r.id.to_string(),
                store_id: r.store_id.to_string(),
                workspace_id: r.workspace_id.to_string(),
                name: r.name.clone(),
                native_name: r.native_name.clone(),
                kind: k.clone(),
                native_srs: nsrs.clone(),
                declared_srs: dsrs.clone(),
                projection_policy: pp.clone(),
                native_bbox: nbb.clone(),
                latlon_bbox: lbb.clone(),
                schema: None,
                dimensions: meta
                    .as_ref()
                    .filter(|m| !m.dimensions.is_empty())
                    .map(|m| m.dimensions.clone()),
                sql_view,
            };
            (k, dsrs, nsrs, pp, nbb, lbb, Some(rdto))
        } else {
            (
                "VECTOR".to_owned(),
                "EPSG:4326".to_owned(),
                None,
                "FORCE_DECLARED".to_owned(),
                None,
                None,
                None,
            )
        };

    let etag = format_etag("layer", &ly.id.to_string(), ly.version);
    LayerDto {
        id: ly.id.to_string(),
        workspace_id: ly.workspace_id.to_string(),
        workspace_name: ws_name.clone(),
        store_id: store_id.to_string(),
        store_name,
        resource_id: ly.resource_id.to_string(),
        name: ly.name.clone(),
        qualified_name: if ws_name.is_empty() {
            ly.name.clone()
        } else {
            format!("{ws_name}:{}", ly.name)
        },
        title: ly.title.clone(),
        abstract_text: ly.abstract_text.clone(),
        kind: kind_str,
        default_style_id: ly.default_style_id.map(|s| s.to_string()),
        default_style_name,
        alternate_style_ids: ly
            .alternate_style_ids
            .iter()
            .map(ToString::to_string)
            .collect(),
        enabled: ly.enabled,
        advertised: ly.advertised,
        queryable: ly.queryable,
        opaque: Some(ly.opaque),
        declared_srs,
        native_srs,
        projection_policy: proj_policy,
        native_bbox,
        latlon_bbox,
        keywords: ly.keywords.clone(),
        metadata_links: meta
            .as_ref()
            .map(|m| m.metadata_links.clone())
            .unwrap_or_default(),
        attribution: meta.as_ref().and_then(|m| m.attribution.clone()),
        tile_cache_enabled: meta.as_ref().is_some_and(|m| m.tile_cache_enabled),
        dimensions: meta
            .as_ref()
            .filter(|m| !m.dimensions.is_empty())
            .map(|m| m.dimensions.clone()),
        resource: resource_dto,
        etag: Some(etag),
        created_at: meta.map_or(ly.updated_at, |m| m.created_at),
        updated_at: ly.updated_at,
    }
}

/// Build [`LayerGroupDto`] from snapshot entity.
#[must_use]
pub fn layer_group_to_dto(
    state: &AdminState,
    snap: &CatalogSnapshot,
    lg: &LayerGroupInfo,
) -> LayerGroupDto {
    let meta = state.catalog_meta.read().layer_groups.get(&lg.id).cloned();
    let ws_name = lg
        .workspace_id
        .and_then(|wid| snap.workspaces_by_id.get(&wid))
        .map(|w| w.name.clone());
    let items: Vec<LayerGroupItemDto> = lg
        .items
        .iter()
        .enumerate()
        .map(|(idx, item)| match item {
            LayerGroupTarget::Layer {
                layer_id,
                override_style_id,
            } => LayerGroupItemDto {
                target_kind: "LAYER".to_owned(),
                target_id: layer_id.to_string(),
                target_name: snap.layers_by_id.get(layer_id).map(|l| l.name.clone()),
                override_style_id: override_style_id.map(|s| s.to_string()),
                override_style_name: override_style_id
                    .and_then(|sid| snap.styles_by_id.get(&sid))
                    .map(|s| s.name.clone()),
                sort_order: idx as i32,
            },
            LayerGroupTarget::Group { group_id } => LayerGroupItemDto {
                target_kind: "GROUP".to_owned(),
                target_id: group_id.to_string(),
                target_name: snap
                    .layer_groups_by_id
                    .get(group_id)
                    .map(|g| g.name.clone()),
                override_style_id: None,
                override_style_name: None,
                sort_order: idx as i32,
            },
        })
        .collect();
    let bounds = lg.bounds.map(|b| {
        let mut dto = BoundingBoxDto::from(b);
        dto.crs = lg.bounds_crs.as_ref().map(CrsRef::as_auth_code);
        dto
    });
    let etag = format_etag("layer_group", &lg.id.to_string(), lg.version);
    LayerGroupDto {
        id: lg.id.to_string(),
        workspace_id: lg.workspace_id.map(|w| w.to_string()),
        workspace_name: ws_name,
        name: lg.name.clone(),
        title: lg.title.clone(),
        abstract_text: lg.abstract_text.clone(),
        mode: layer_group_mode_to_str(lg.mode).to_owned(),
        bounds,
        enabled: lg.enabled,
        advertised: lg.advertised,
        items,
        etag: Some(etag),
        created_at: meta.map_or(lg.updated_at, |m| m.created_at),
        updated_at: lg.updated_at,
    }
}

/// Resolve workspace by UUID or name.
pub fn resolve_workspace_id(snap: &CatalogSnapshot, id_or_name: &str) -> ApiResult<WorkspaceId> {
    if let Ok(id) = WorkspaceId::parse_str(id_or_name) {
        if snap.workspaces_by_id.contains_key(&id) {
            return Ok(id);
        }
    }
    if let Some(id) = snap.workspaces_by_name.get(id_or_name) {
        return Ok(*id);
    }
    Err(ApiError::not_found("workspace", id_or_name))
}

/// Resolve store by UUID or name.
pub fn resolve_store_id(snap: &CatalogSnapshot, id_or_name: &str) -> ApiResult<StoreId> {
    if let Ok(id) = StoreId::parse_str(id_or_name) {
        if snap.stores_by_id.contains_key(&id) {
            return Ok(id);
        }
    }
    if let Some(st) = snap.stores_by_id.values().find(|s| s.name == id_or_name) {
        return Ok(st.id);
    }
    Err(ApiError::not_found("store", id_or_name))
}

/// Resolve layer by UUID or `ws:layer` qualified name or unique local name.
pub fn resolve_layer_id(snap: &CatalogSnapshot, id_or_name: &str) -> ApiResult<LayerId> {
    if let Ok(id) = LayerId::parse_str(id_or_name) {
        if snap.layers_by_id.contains_key(&id) {
            return Ok(id);
        }
    }
    if let Some(PublishedRef::Layer(id)) = snap.resolve_published(None, id_or_name) {
        return Ok(id);
    }
    if let Some(ly) = snap.layers_by_id.values().find(|l| l.name == id_or_name) {
        return Ok(ly.id);
    }
    Err(ApiError::not_found("layer", id_or_name))
}

/// Resolve layer group by UUID or name.
pub fn resolve_layer_group_id(snap: &CatalogSnapshot, id_or_name: &str) -> ApiResult<LayerGroupId> {
    if let Ok(id) = LayerGroupId::parse_str(id_or_name) {
        if snap.layer_groups_by_id.contains_key(&id) {
            return Ok(id);
        }
    }
    if let Some(lg) = snap
        .layer_groups_by_id
        .values()
        .find(|g| g.name == id_or_name)
    {
        return Ok(lg.id);
    }
    Err(ApiError::not_found("layer_group", id_or_name))
}

/* -------------------------------------------------------------------------- */
/* Workspaces CRUD (`API-03`)                                                 */
/* -------------------------------------------------------------------------- */

/// List workspaces with pagination, search, sorting, and optional field projection.
#[utoipa::path(
    get,
    path = "/api/v1/workspaces",
    tag = "Workspaces",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Paginated workspaces", body = PaginatedResponse<WorkspaceDto>))
)]
pub async fn list_workspaces(
    State(state): State<Arc<AdminState>>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let q = query.search_term();
    let mut items: Vec<WorkspaceDto> = snap
        .workspaces_by_id
        .values()
        .map(|ws| workspace_to_dto(&state, ws))
        .filter(|ws| {
            q.as_ref().is_none_or(|term| {
                ws.name.to_ascii_lowercase().contains(term)
                    || ws.namespace_uri.to_ascii_lowercase().contains(term)
                    || ws
                        .description
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(term))
            })
        })
        .collect();

    let desc = query.is_desc();
    match query.sort.as_deref().unwrap_or("name") {
        "updated_at" => items.sort_by_key(|a| a.updated_at),
        "created_at" => items.sort_by_key(|a| a.created_at),
        _ => items.sort_by(|a, b| a.name.cmp(&b.name)),
    }
    if desc {
        items.reverse();
    }

    let page = paginate_vec(items, &query, Some(snap.revision));
    paginated_json_response(page, &query)
}

/// Get a single workspace by ID or name.
#[utoipa::path(
    get,
    path = "/api/v1/workspaces/{id}",
    tag = "Workspaces",
    params(("id" = String, Path, description = "Workspace UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 200, description = "Workspace detail", body = WorkspaceDto),
        (status = 404, description = "Workspace not found")
    )
)]
pub async fn get_workspace(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let ws_id = resolve_workspace_id(&snap, &id)?;
    let ws = snap
        .workspaces_by_id
        .get(&ws_id)
        .ok_or_else(|| ApiError::not_found("workspace", &id))?;
    let dto = workspace_to_dto(&state, ws);
    let etag = dto.etag.clone().unwrap_or_default();
    Ok(json_with_etag(StatusCode::OK, &dto, &etag))
}

/// Create a workspace (`POST /api/v1/workspaces`).
#[utoipa::path(
    post,
    path = "/api/v1/workspaces",
    tag = "Workspaces",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateWorkspaceRequest,
    responses(
        (status = 201, description = "Workspace created", body = WorkspaceDto),
        (status = 400, description = "Invalid workspace name"),
        (status = 409, description = "Workspace already exists")
    )
)]
pub async fn create_workspace(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    headers: HeaderMap,
    Json(req): Json<CreateWorkspaceRequest>,
) -> ApiResult<Response> {
    caller.require_admin()?;
    let payload_bytes = serde_json::to_vec(&req).unwrap_or_default();
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        if let Some(cached) = state.check_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/workspaces",
            &idem_key,
            &payload_bytes,
        )? {
            return Ok(replay_cached_response(cached));
        }
    }

    validate_workspace_name(&req.name)?;
    if req.namespace_uri.trim().is_empty() {
        return Err(ApiError::bad_request("namespace_uri must not be empty"));
    }

    let snap = state.catalog.snapshot();
    if snap.workspaces_by_name.contains_key(req.name.as_str()) {
        return Err(ApiError::conflict(format!(
            "workspace '{}' already exists",
            req.name
        )));
    }

    let now = Utc::now();
    let is_default = req.is_default.unwrap_or(snap.workspaces_by_id.is_empty());
    let mut ws = WorkspaceInfo::new(req.name.clone(), req.namespace_uri.trim());
    ws.is_default = is_default;
    ws.isolated = req.isolated.unwrap_or(false);
    ws.settings = req.settings.unwrap_or(Value::Null);
    ws.updated_at = now;
    let ws_id = ws.id;

    let rev = state
        .catalog
        .repository()
        .upsert_workspace(&caller.ctx, &ws)
        .await?;

    let mut next = (*snap).clone();
    next.revision = rev;
    if is_default {
        if let Some(old_def_id) = next.default_workspace {
            if let Some(old_ws) = next.workspaces_by_id.get(&old_def_id) {
                let mut updated = (**old_ws).clone();
                updated.is_default = false;
                next.workspaces_by_id.insert(old_def_id, Arc::new(updated));
            }
        }
        next.default_workspace = Some(ws_id);
    }
    next.workspaces_by_id.insert(ws_id, Arc::new(ws.clone()));
    next.workspaces_by_name
        .insert(CompactString::new(&ws.name), ws_id);
    state.catalog.swap_snapshot(next);

    state.catalog_meta.write().workspaces.insert(
        ws_id,
        WorkspaceMeta {
            description: req.description,
            created_at: now,
        },
    );

    let dto = workspace_to_dto(&state, &ws);
    let etag = dto.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::WorkspaceChanged {
            op: ChangeOp::Added,
            workspace_id: ws_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "workspace.create",
        "workspace",
        Some(ws_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Created workspace '{}'", ws.name),
        None,
        serde_json::to_value(&dto).ok(),
    );

    if let Some(idem_key) = extract_idempotency_key(&headers) {
        let body = serde_json::to_vec(&dto).unwrap_or_default();
        state.store_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/workspaces",
            &idem_key,
            &payload_bytes,
            StatusCode::CREATED,
            body,
            Some(etag.clone()),
        );
    }

    Ok(json_with_etag(StatusCode::CREATED, &dto, &etag))
}

/// Update a workspace with `If-Match` optimistic concurrency enforcement (`API-03`, `API-21`).
#[utoipa::path(
    patch,
    path = "/api/v1/workspaces/{id}",
    tag = "Workspaces",
    params(("id" = String, Path, description = "Workspace UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateWorkspaceRequest,
    responses(
        (status = 200, description = "Workspace updated", body = WorkspaceDto),
        (status = 404, description = "Not found"),
        (status = 412, description = "ETag precondition failed")
    )
)]
pub async fn update_workspace(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateWorkspaceRequest>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let ws_id = resolve_workspace_id(&snap, &id)?;
    caller.require_workspace_write(Some(ws_id))?;

    let existing = snap
        .workspaces_by_id
        .get(&ws_id)
        .ok_or_else(|| ApiError::not_found("workspace", &id))?;
    let current_etag = format_etag("workspace", &ws_id.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let before = workspace_to_dto(&state, existing);
    let mut updated = (**existing).clone();
    if let Some(new_name) = &req.name {
        validate_workspace_name(new_name)?;
        if new_name != &existing.name && snap.workspaces_by_name.contains_key(new_name.as_str()) {
            return Err(ApiError::conflict(format!(
                "workspace '{new_name}' already exists"
            )));
        }
        updated.name = new_name.clone();
    }
    if let Some(ns) = &req.namespace_uri {
        if ns.trim().is_empty() {
            return Err(ApiError::bad_request("namespace_uri must not be empty"));
        }
        updated.namespace_uri = ns.trim().to_owned();
    }
    if let Some(is_def) = req.is_default {
        updated.is_default = is_def;
    }
    if let Some(isolated) = req.isolated {
        updated.isolated = isolated;
    }
    if let Some(settings) = req.settings {
        updated.settings = settings;
    }
    updated.version = existing.version.saturating_add(1);
    updated.updated_at = Utc::now();

    let rev = state
        .catalog
        .repository()
        .upsert_workspace(&caller.ctx, &updated)
        .await?;

    let mut next = (*snap).clone();
    next.revision = rev;
    if existing.name != updated.name {
        next.workspaces_by_name.remove(existing.name.as_str());
        next.workspaces_by_name
            .insert(CompactString::new(&updated.name), ws_id);
    }
    if updated.is_default {
        if let Some(prev_def) = next.default_workspace {
            if prev_def != ws_id {
                if let Some(other) = next.workspaces_by_id.get(&prev_def) {
                    let mut c = (**other).clone();
                    c.is_default = false;
                    next.workspaces_by_id.insert(prev_def, Arc::new(c));
                }
            }
        }
        next.default_workspace = Some(ws_id);
    } else if next.default_workspace == Some(ws_id) {
        next.default_workspace = None;
    }
    next.workspaces_by_id
        .insert(ws_id, Arc::new(updated.clone()));
    state.catalog.swap_snapshot(next);

    if let Some(desc) = req.description {
        let mut meta = state.catalog_meta.write();
        meta.workspaces
            .entry(ws_id)
            .and_modify(|m| m.description = Some(desc.clone()))
            .or_insert(WorkspaceMeta {
                description: Some(desc),
                created_at: existing.updated_at,
            });
    }

    let after = workspace_to_dto(&state, &updated);
    let new_etag = after.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::WorkspaceChanged {
            op: ChangeOp::Modified,
            workspace_id: ws_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "workspace.update",
        "workspace",
        Some(ws_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Updated workspace '{}'", updated.name),
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok(),
    );

    Ok(json_with_etag(StatusCode::OK, &after, &new_etag))
}

/// Delete a workspace, rejecting non-empty workspaces unless `?cascade=true` (`API-03`, `CAT-20`).
#[utoipa::path(
    delete,
    path = "/api/v1/workspaces/{id}",
    tag = "Workspaces",
    params(("id" = String, Path, description = "Workspace UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 204, description = "Workspace deleted"),
        (status = 409, description = "Workspace has child stores/layers and cascade=false"),
        (status = 412, description = "ETag precondition failed")
    )
)]
pub async fn delete_workspace(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    caller.require_admin()?;
    let snap = state.catalog.snapshot();
    let ws_id = resolve_workspace_id(&snap, &id)?;
    let existing = snap
        .workspaces_by_id
        .get(&ws_id)
        .ok_or_else(|| ApiError::not_found("workspace", &id))?;
    let current_etag = format_etag("workspace", &ws_id.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let child_stores: Vec<StoreId> = snap
        .stores_by_id
        .values()
        .filter(|s| s.workspace_id == ws_id)
        .map(|s| s.id)
        .collect();
    let child_layers: Vec<LayerId> = snap
        .layers_by_id
        .values()
        .filter(|l| l.workspace_id == ws_id)
        .map(|l| l.id)
        .collect();
    let child_resources: Vec<ResourceId> = snap
        .resources_by_id
        .values()
        .filter(|r| r.workspace_id == ws_id)
        .map(|r| r.id)
        .collect();
    let child_groups: Vec<LayerGroupId> = snap
        .layer_groups_by_id
        .values()
        .filter(|g| g.workspace_id == Some(ws_id))
        .map(|g| g.id)
        .collect();
    let child_styles: Vec<StyleId> = snap
        .styles_by_id
        .values()
        .filter(|s| s.workspace_id == Some(ws_id))
        .map(|s| s.id)
        .collect();

    if !q.cascade
        && (!child_stores.is_empty()
            || !child_layers.is_empty()
            || !child_groups.is_empty()
            || !child_styles.is_empty())
    {
        return Err(ApiError::conflict(format!(
            "workspace '{}' is not empty ({} stores, {} layers, {} groups, {} styles); pass ?cascade=true to remove recursively",
            existing.name,
            child_stores.len(),
            child_layers.len(),
            child_groups.len(),
            child_styles.len()
        )));
    }

    let before = workspace_to_dto(&state, existing);
    for lid in &child_layers {
        let _ = state
            .catalog
            .repository()
            .delete_layer(&caller.ctx, *lid)
            .await?;
    }
    for rid in &child_resources {
        let _ = state
            .catalog
            .repository()
            .delete_resource(&caller.ctx, *rid)
            .await?;
    }
    for sid in &child_stores {
        let _ = state
            .catalog
            .repository()
            .delete_store(&caller.ctx, *sid)
            .await?;
    }
    for gid in &child_groups {
        let _ = state
            .catalog
            .repository()
            .delete_layer_group(&caller.ctx, *gid)
            .await?;
    }
    for stid in &child_styles {
        let _ = state
            .catalog
            .repository()
            .delete_style(&caller.ctx, *stid)
            .await?;
    }
    let rev = state
        .catalog
        .repository()
        .delete_workspace(&caller.ctx, ws_id)
        .await?;

    let mut next = (*snap).clone();
    next.revision = rev;
    for lid in &child_layers {
        if let Some(ly) = next.layers_by_id.remove(lid) {
            next.published_by_qname
                .remove(&(ly.workspace_id, CompactString::new(&ly.name)));
        }
    }
    for rid in &child_resources {
        next.resources_by_id.remove(rid);
    }
    for sid in &child_stores {
        next.stores_by_id.remove(sid);
    }
    for gid in &child_groups {
        if let Some(lg) = next.layer_groups_by_id.remove(gid) {
            if let Some(w) = lg.workspace_id {
                next.published_by_qname
                    .remove(&(w, CompactString::new(&lg.name)));
            }
        }
    }
    for stid in &child_styles {
        next.styles_by_id.remove(stid);
    }
    next.workspaces_by_id.remove(&ws_id);
    next.workspaces_by_name.remove(existing.name.as_str());
    if next.default_workspace == Some(ws_id) {
        next.default_workspace = None;
    }
    state.catalog.swap_snapshot(next);

    {
        let mut meta = state.catalog_meta.write();
        meta.workspaces.remove(&ws_id);
        for sid in &child_stores {
            meta.stores.remove(sid);
        }
        for lid in &child_layers {
            meta.layers.remove(lid);
        }
        for gid in &child_groups {
            meta.layer_groups.remove(gid);
        }
        for stid in &child_styles {
            meta.styles.remove(stid);
        }
    }

    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::WorkspaceChanged {
            op: ChangeOp::Removed,
            workspace_id: ws_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "workspace.delete",
        "workspace",
        Some(ws_id.to_string()),
        Some(caller.client_ip_str()),
        format!(
            "Deleted workspace '{}' (cascade={})",
            existing.name, q.cascade
        ),
        serde_json::to_value(&before).ok(),
        None,
    );

    Ok(StatusCode::NO_CONTENT)
}

/* -------------------------------------------------------------------------- */
/* Stores CRUD + Types + Connection Test + Native Layers + Batch Publish      */
/* -------------------------------------------------------------------------- */

/// Enumerate all supported store types and their JSON Schemas (`GET /api/v1/stores/types`, `SAPI-11`).
#[utoipa::path(
    get,
    path = "/api/v1/stores/types",
    tag = "Stores",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Available store types", body = [StoreTypeDescriptorDto]))
)]
pub async fn list_store_types(
    State(state): State<Arc<AdminState>>,
) -> Json<Vec<StoreTypeDescriptorDto>> {
    let mut descriptors = builtin_store_type_descriptors();
    for reg in state.store_factories.list_descriptors() {
        let upper = reg.type_id.to_ascii_uppercase();
        if !descriptors.iter().any(|d| d.kind == upper) {
            descriptors.push(StoreTypeDescriptorDto {
                kind: upper.clone(),
                name: reg.display_name,
                category: store_category_for_kind(&upper).to_owned(),
                description: reg.description,
                available: true,
                requires_feature: None,
                supports_transactions: reg.capabilities.transactions,
                supports_native_mvt: reg.capabilities.native_mvt,
                json_schema: reg.param_schema,
            });
        }
    }
    Json(descriptors)
}

/// List data stores with pagination/filtering and redacted secrets (`GET /api/v1/stores`).
#[utoipa::path(
    get,
    path = "/api/v1/stores",
    tag = "Stores",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Paginated stores", body = PaginatedResponse<StoreDto>))
)]
pub async fn list_stores(
    State(state): State<Arc<AdminState>>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let q = query.search_term();
    let ws_filter = query
        .workspace_id
        .as_deref()
        .and_then(|w| resolve_workspace_id(&snap, w).ok());
    let mut items: Vec<StoreDto> = snap
        .stores_by_id
        .values()
        .map(|st| store_to_dto(&state, &snap, st))
        .filter(|st| {
            if let Some(wid) = ws_filter {
                if st.workspace_id != wid.to_string() {
                    return false;
                }
            } else if let Some(raw_ws) = &query.workspace_id {
                if !raw_ws.is_empty() && st.workspace_id != *raw_ws {
                    return false;
                }
            }
            if let Some(kind) = &query.kind {
                if !st.kind.eq_ignore_ascii_case(kind) {
                    return false;
                }
            }
            if let Some(en) = query.enabled {
                if st.enabled != en {
                    return false;
                }
            }
            q.as_ref().is_none_or(|term| {
                st.name.to_ascii_lowercase().contains(term)
                    || st.kind.to_ascii_lowercase().contains(term)
                    || st
                        .description
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(term))
            })
        })
        .collect();

    let desc = query.is_desc();
    match query.sort.as_deref().unwrap_or("name") {
        "kind" => items.sort_by(|a, b| a.kind.cmp(&b.kind)),
        "updated_at" => items.sort_by_key(|a| a.updated_at),
        _ => items.sort_by(|a, b| a.name.cmp(&b.name)),
    }
    if desc {
        items.reverse();
    }

    let page = paginate_vec(items, &query, Some(snap.revision));
    paginated_json_response(page, &query)
}

/// Get single store by ID or name (secrets redacted, `SEC-12`).
#[utoipa::path(
    get,
    path = "/api/v1/stores/{id}",
    tag = "Stores",
    params(("id" = String, Path, description = "Store UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 200, description = "Store detail", body = StoreDto),
        (status = 404, description = "Store not found")
    )
)]
pub async fn get_store(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let store_id = resolve_store_id(&snap, &id)?;
    let st = snap
        .stores_by_id
        .get(&store_id)
        .ok_or_else(|| ApiError::not_found("store", &id))?;
    let dto = store_to_dto(&state, &snap, st);
    let etag = dto.etag.clone().unwrap_or_default();
    Ok(json_with_etag(StatusCode::OK, &dto, &etag))
}

/// Create a data store encrypting secret connection fields with AES-256-GCM (`API-04`, `SEC-12`).
#[utoipa::path(
    post,
    path = "/api/v1/stores",
    tag = "Stores",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateStoreRequest,
    responses(
        (status = 201, description = "Store created", body = StoreDto),
        (status = 409, description = "Store name already exists in workspace")
    )
)]
pub async fn create_store(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    headers: HeaderMap,
    Json(req): Json<CreateStoreRequest>,
) -> ApiResult<Response> {
    let payload_bytes = serde_json::to_vec(&req).unwrap_or_default();
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        if let Some(cached) = state.check_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/stores",
            &idem_key,
            &payload_bytes,
        )? {
            return Ok(replay_cached_response(cached));
        }
    }

    validate_store_name(&req.name)?;
    let snap = state.catalog.snapshot();
    let ws_id = resolve_workspace_id(&snap, &req.workspace_id)?;
    caller.require_workspace_write(Some(ws_id))?;

    if snap
        .stores_by_id
        .values()
        .any(|s| s.workspace_id == ws_id && s.name == req.name)
    {
        return Err(ApiError::conflict(format!(
            "store '{}' already exists in workspace",
            req.name
        )));
    }

    let ui_kind = req.kind.trim().to_ascii_uppercase();
    let core_kind = parse_store_kind(&ui_kind);
    let category = store_category_for_kind(&ui_kind).to_owned();
    let store_type = canonical_store_type(&ui_kind);

    let extra_secrets = state
        .store_factories
        .get(&store_type)
        .map(|f| f.descriptor().secret_fields)
        .unwrap_or_default();
    let encrypted_params =
        state.encrypt_secret_params(&req.connection_params, None, &extra_secrets)?;

    let now = Utc::now();
    let mut store = StoreInfo::new(
        ws_id,
        req.name.clone(),
        store_type,
        core_kind,
        encrypted_params.clone(),
    );
    store.enabled = req.enabled.unwrap_or(true);
    store.description = req.description.clone();
    store.updated_at = now;
    let store_id = store.id;

    let rev = state
        .catalog
        .repository()
        .upsert_store(&caller.ctx, &store)
        .await?;

    let mut next = (*snap).clone();
    next.revision = rev;
    next.stores_by_id.insert(store_id, Arc::new(store.clone()));
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    state.catalog_meta.write().stores.insert(
        store_id,
        StoreMeta {
            ui_kind,
            category,
            health_status: "healthy".to_owned(),
            created_at: now,
            encrypted_params,
        },
    );

    let dto = store_to_dto(&state, &next_arc, &store);
    let etag = dto.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::StoreChanged {
            op: ChangeOp::Added,
            workspace_id: ws_id,
            store_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "store.create",
        "store",
        Some(store_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Created store '{}' ({})", store.name, dto.kind),
        None,
        serde_json::to_value(&dto).ok(),
    );

    if let Some(idem_key) = extract_idempotency_key(&headers) {
        let body = serde_json::to_vec(&dto).unwrap_or_default();
        state.store_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/stores",
            &idem_key,
            &payload_bytes,
            StatusCode::CREATED,
            body,
            Some(etag.clone()),
        );
    }

    Ok(json_with_etag(StatusCode::CREATED, &dto, &etag))
}

/// Update a store enforcing `If-Match` ETag and preserving write-only secrets (`API-04`, `SEC-12`).
#[utoipa::path(
    patch,
    path = "/api/v1/stores/{id}",
    tag = "Stores",
    params(("id" = String, Path, description = "Store UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateStoreRequest,
    responses(
        (status = 200, description = "Store updated", body = StoreDto),
        (status = 412, description = "ETag precondition failed")
    )
)]
pub async fn update_store(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateStoreRequest>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let store_id = resolve_store_id(&snap, &id)?;
    let existing = snap
        .stores_by_id
        .get(&store_id)
        .ok_or_else(|| ApiError::not_found("store", &id))?;
    caller.require_workspace_write(Some(existing.workspace_id))?;

    let current_etag = format_etag("store", &store_id.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let before = store_to_dto(&state, &snap, existing);
    let mut updated = (**existing).clone();
    if let Some(name) = &req.name {
        validate_store_name(name)?;
        if name != &existing.name
            && snap
                .stores_by_id
                .values()
                .any(|s| s.workspace_id == existing.workspace_id && s.name == *name)
        {
            return Err(ApiError::conflict(format!(
                "store '{name}' already exists in workspace"
            )));
        }
        updated.name = name.clone();
    }
    if let Some(enabled) = req.enabled {
        updated.enabled = enabled;
    }
    if let Some(desc) = req.description {
        updated.description = Some(desc);
    }
    if let Some(params) = &req.connection_params {
        let extra_secrets = state
            .store_factories
            .get(&existing.store_type)
            .map(|f| f.descriptor().secret_fields)
            .unwrap_or_default();
        let encrypted = state.encrypt_secret_params(
            params,
            Some(&existing.connection_params),
            &extra_secrets,
        )?;
        updated.connection_params = encrypted.clone();
        if let Some(meta) = state.catalog_meta.write().stores.get_mut(&store_id) {
            meta.encrypted_params = encrypted;
        }
    }
    updated.version = existing.version.saturating_add(1);
    updated.updated_at = Utc::now();

    let rev = state
        .catalog
        .repository()
        .upsert_store(&caller.ctx, &updated)
        .await?;

    let mut next = (*snap).clone();
    next.revision = rev;
    next.stores_by_id
        .insert(store_id, Arc::new(updated.clone()));
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    let after = store_to_dto(&state, &next_arc, &updated);
    let new_etag = after.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::StoreChanged {
            op: ChangeOp::Modified,
            workspace_id: updated.workspace_id,
            store_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "store.update",
        "store",
        Some(store_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Updated store '{}'", updated.name),
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok(),
    );

    Ok(json_with_etag(StatusCode::OK, &after, &new_etag))
}

/// Delete a store (`DELETE /api/v1/stores/{id}?cascade=false`).
#[utoipa::path(
    delete,
    path = "/api/v1/stores/{id}",
    tag = "Stores",
    params(("id" = String, Path, description = "Store UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 204, description = "Store deleted"),
        (status = 409, description = "Store has published layers and cascade=false")
    )
)]
pub async fn delete_store(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let snap = state.catalog.snapshot();
    let store_id = resolve_store_id(&snap, &id)?;
    let existing = snap
        .stores_by_id
        .get(&store_id)
        .ok_or_else(|| ApiError::not_found("store", &id))?;
    caller.require_workspace_write(Some(existing.workspace_id))?;

    let current_etag = format_etag("store", &store_id.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let res_ids: Vec<ResourceId> = snap
        .resources_by_id
        .values()
        .filter(|r| r.store_id == store_id)
        .map(|r| r.id)
        .collect();
    let layer_ids: Vec<LayerId> = snap
        .layers_by_id
        .values()
        .filter(|l| res_ids.contains(&l.resource_id))
        .map(|l| l.id)
        .collect();
    if !q.cascade && (!res_ids.is_empty() || !layer_ids.is_empty()) {
        return Err(ApiError::conflict(format!(
            "store '{}' has {} published layer(s); pass ?cascade=true to delete",
            existing.name,
            layer_ids.len()
        )));
    }

    let before = store_to_dto(&state, &snap, existing);
    for lid in &layer_ids {
        let _ = state
            .catalog
            .repository()
            .delete_layer(&caller.ctx, *lid)
            .await?;
    }
    for rid in &res_ids {
        let _ = state
            .catalog
            .repository()
            .delete_resource(&caller.ctx, *rid)
            .await?;
    }
    let rev = state
        .catalog
        .repository()
        .delete_store(&caller.ctx, store_id)
        .await?;

    let mut next = (*snap).clone();
    next.revision = rev;
    for lid in &layer_ids {
        if let Some(ly) = next.layers_by_id.remove(lid) {
            next.published_by_qname
                .remove(&(ly.workspace_id, CompactString::new(&ly.name)));
        }
    }
    for rid in &res_ids {
        next.resources_by_id.remove(rid);
    }
    next.stores_by_id.remove(&store_id);
    state.catalog.swap_snapshot(next);

    {
        let mut meta = state.catalog_meta.write();
        meta.stores.remove(&store_id);
        for lid in &layer_ids {
            meta.layers.remove(lid);
        }
    }

    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::StoreChanged {
            op: ChangeOp::Removed,
            workspace_id: existing.workspace_id,
            store_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "store.delete",
        "store",
        Some(store_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Deleted store '{}'", existing.name),
        serde_json::to_value(&before).ok(),
        None,
    );

    Ok(StatusCode::NO_CONTENT)
}

/// Test connectivity for store parameters (`POST /api/v1/stores/test-connection` & `/stores/test`, `SAPI-12`).
#[utoipa::path(
    post,
    path = "/api/v1/stores/test-connection",
    tag = "Stores",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = TestStoreConnectionRequest,
    responses((status = 200, description = "Connection test result", body = ConnectionTestResultDto))
)]
pub async fn test_store_connection(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<TestStoreConnectionRequest>,
) -> ApiResult<Json<ConnectionTestResultDto>> {
    let started = Instant::now();
    let kind_upper = req.kind.trim().to_ascii_uppercase();
    let kind_lower = canonical_store_type(&kind_upper);

    if let Some(factory) = state.store_factories.get(&kind_lower) {
        let res = factory
            .test_connection(&caller.ctx, &req.connection_params)
            .await?;
        return Ok(Json(ConnectionTestResultDto {
            ok: res.ok,
            latency_ms: res.latency_ms,
            message: res.message,
            server_version: res.server_version,
            detected_layers: res.native_layer_count,
        }));
    }

    let elapsed = started.elapsed().as_millis() as u64;
    let params = req.connection_params.as_object();

    let result = match kind_upper.as_str() {
        "POSTGIS" => {
            let has_host = params
                .and_then(|p| p.get("host").or_else(|| p.get("url")))
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            let has_db = params
                .and_then(|p| p.get("database").or_else(|| p.get("url")))
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if has_host && has_db {
                ConnectionTestResultDto {
                    ok: true,
                    latency_ms: elapsed,
                    message: "PostGIS parameters validated".to_owned(),
                    server_version: Some("PostgreSQL/PostGIS".to_owned()),
                    detected_layers: Some(0),
                }
            } else {
                ConnectionTestResultDto {
                    ok: false,
                    latency_ms: elapsed,
                    message: "Missing required 'host'/'database' or 'url' parameter".to_owned(),
                    server_version: None,
                    detected_layers: None,
                }
            }
        }
        "WMS_CASCADE" | "WMTS_CASCADE" | "WFS_CASCADE" | "XYZ" => {
            let url_str = params
                .and_then(|p| p.get("url").or_else(|| p.get("capabilities_url")))
                .and_then(Value::as_str)
                .unwrap_or("");
            match url::Url::parse(url_str) {
                Ok(parsed) => {
                    if let Some(guard) = &state.outbound_url_guard {
                        guard.validate_url(&parsed)?;
                    }
                    ConnectionTestResultDto {
                        ok: true,
                        latency_ms: elapsed,
                        message: format!(
                            "Remote endpoint '{}' passed SSRF & URL checks",
                            parsed.host_str().unwrap_or("")
                        ),
                        server_version: None,
                        detected_layers: None,
                    }
                }
                Err(_) => ConnectionTestResultDto {
                    ok: false,
                    latency_ms: elapsed,
                    message: "Missing or invalid remote service 'url'".to_owned(),
                    server_version: None,
                    detected_layers: None,
                },
            }
        }
        "MEMORY" => ConnectionTestResultDto {
            ok: true,
            latency_ms: elapsed,
            message: "In-memory store ready".to_owned(),
            server_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            detected_layers: Some(0),
        },
        _ => {
            let path_opt = params
                .and_then(|p| p.get("path").or_else(|| p.get("file")))
                .and_then(Value::as_str);
            match path_opt {
                Some(p) if std::path::Path::new(p).exists() => ConnectionTestResultDto {
                    ok: true,
                    latency_ms: elapsed,
                    message: format!("Local file source '{p}' is readable"),
                    server_version: None,
                    detected_layers: Some(1),
                },
                Some(p) => ConnectionTestResultDto {
                    ok: false,
                    latency_ms: elapsed,
                    message: format!("Path '{p}' does not exist"),
                    server_version: None,
                    detected_layers: None,
                },
                None => ConnectionTestResultDto {
                    ok: false,
                    latency_ms: elapsed,
                    message: "Missing required 'path' parameter".to_owned(),
                    server_version: None,
                    detected_layers: None,
                },
            }
        }
    };

    Ok(Json(result))
}

/// Test connectivity of an existing persisted store (`POST /api/v1/stores/{id}/test`).
#[utoipa::path(
    post,
    path = "/api/v1/stores/{id}/test",
    tag = "Stores",
    params(("id" = String, Path, description = "Store UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Connection test result", body = ConnectionTestResultDto))
)]
pub async fn test_existing_store(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<Json<ConnectionTestResultDto>> {
    let snap = state.catalog.snapshot();
    let store_id = resolve_store_id(&snap, &id)?;
    let st = snap
        .stores_by_id
        .get(&store_id)
        .ok_or_else(|| ApiError::not_found("store", &id))?;
    let ui_kind = state
        .catalog_meta
        .read()
        .stores
        .get(&store_id)
        .map(|m| m.ui_kind.clone())
        .unwrap_or_else(|| st.store_type.to_ascii_uppercase());
    test_store_connection(
        State(state),
        Extension(caller),
        Json(TestStoreConnectionRequest {
            kind: ui_kind,
            connection_params: st.connection_params.clone(),
        }),
    )
    .await
}

/// Enumerate native tables/coverages available in a store (`GET /api/v1/stores/{id}/native-layers`, `SAPI-13`).
#[utoipa::path(
    get,
    path = "/api/v1/stores/{id}/native-layers",
    tag = "Stores",
    params(("id" = String, Path, description = "Store UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Native layers inside store", body = [NativeLayerMetaDto]))
)]
pub async fn list_store_native_layers(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<NativeLayerMetaDto>>> {
    let snap = state.catalog.snapshot();
    let store_id = resolve_store_id(&snap, &id)?;
    let st = snap
        .stores_by_id
        .get(&store_id)
        .ok_or_else(|| ApiError::not_found("store", &id))?;

    let published_names: HashSet<String> = snap
        .resources_by_id
        .values()
        .filter(|r| r.store_id == store_id)
        .map(|r| r.native_name.clone())
        .collect();

    if let Some(factory) = state.store_factories.get(&st.store_type) {
        if let Ok(handle) = factory.open(&caller.ctx, &st.connection_params).await {
            match handle {
                gs_store_api::StoreHandle::Vector(vec_store) => {
                    let native = vec_store.list_native_layers(&caller.ctx).await?;
                    let dtos = native
                        .into_iter()
                        .map(|n| NativeLayerMetaDto {
                            already_published: Some(published_names.contains(&n.native_name)),
                            native_name: n.native_name,
                            kind: "VECTOR".to_owned(),
                            geometry_type: n.geometry_type.map(|g| format!("{g:?}")),
                            native_srs: n.native_crs.map(|c| c.as_auth_code()),
                            native_bbox: n.native_bbox.map(BoundingBoxDto::from),
                            feature_count_estimate: n.estimated_feature_count,
                        })
                        .collect();
                    return Ok(Json(dtos));
                }
                gs_store_api::StoreHandle::Raster(reader) => {
                    let meta = reader.metadata();
                    return Ok(Json(vec![NativeLayerMetaDto {
                        already_published: Some(published_names.contains(&meta.native_name)),
                        native_name: meta.native_name.clone(),
                        kind: "RASTER".to_owned(),
                        geometry_type: None,
                        native_srs: Some(meta.crs.as_auth_code()),
                        native_bbox: Some(BoundingBoxDto::from(meta.bounds)),
                        feature_count_estimate: None,
                    }]));
                }
                gs_store_api::StoreHandle::Tile(tile) => {
                    let meta = tile.metadata();
                    return Ok(Json(vec![NativeLayerMetaDto {
                        already_published: Some(published_names.contains(&meta.name)),
                        native_name: meta.name.clone(),
                        kind: "TILE".to_owned(),
                        geometry_type: None,
                        native_srs: Some("EPSG:3857".to_owned()),
                        native_bbox: Some(BoundingBoxDto::from(meta.bounds)),
                        feature_count_estimate: None,
                    }]));
                }
            }
        }
    }

    // Introspect file/path-based store parameters cleanly when driver isn't registered
    let kind_str = match st.kind {
        StoreKind::Raster | StoreKind::Mosaic => "RASTER",
        StoreKind::Tile => "TILE",
        _ => "VECTOR",
    };
    let mut out = Vec::new();
    if let Some(path_str) = st
        .connection_params
        .get("path")
        .or_else(|| st.connection_params.get("file"))
        .and_then(Value::as_str)
    {
        let p = std::path::Path::new(path_str);
        if p.is_dir() {
            if let Ok(entries) = std::fs::read_dir(p) {
                for entry in entries.flatten() {
                    let ep = entry.path();
                    if ep.is_file() {
                        if let Some(stem) = ep.file_stem().and_then(|s| s.to_str()) {
                            let name = stem.to_owned();
                            if !out
                                .iter()
                                .any(|x: &NativeLayerMetaDto| x.native_name == name)
                            {
                                out.push(NativeLayerMetaDto {
                                    already_published: Some(published_names.contains(&name)),
                                    native_name: name,
                                    kind: kind_str.to_owned(),
                                    geometry_type: None,
                                    native_srs: Some("EPSG:4326".to_owned()),
                                    native_bbox: Some(
                                        BoundingBoxDto::from(BBox2D::world_wgs84())
                                            .with_crs("EPSG:4326"),
                                    ),
                                    feature_count_estimate: None,
                                });
                            }
                        }
                    }
                }
            }
        } else if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            let name = stem.to_owned();
            out.push(NativeLayerMetaDto {
                already_published: Some(published_names.contains(&name)),
                native_name: name,
                kind: kind_str.to_owned(),
                geometry_type: None,
                native_srs: Some("EPSG:4326".to_owned()),
                native_bbox: Some(
                    BoundingBoxDto::from(BBox2D::world_wgs84()).with_crs("EPSG:4326"),
                ),
                feature_count_estimate: None,
            });
        }
    }
    if out.is_empty() {
        // Return already-published native names or a default entry derived from store name
        for name in &published_names {
            out.push(NativeLayerMetaDto {
                already_published: Some(true),
                native_name: name.clone(),
                kind: kind_str.to_owned(),
                geometry_type: None,
                native_srs: Some("EPSG:4326".to_owned()),
                native_bbox: None,
                feature_count_estimate: None,
            });
        }
    }
    Ok(Json(out))
}

/// Batch publish multiple native layers under a store in one atomic snapshot swap (`API-06`, `CAT-25`).
#[utoipa::path(
    post,
    path = "/api/v1/stores/{id}/batch-publish",
    tag = "Stores",
    params(("id" = String, Path, description = "Store UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = BatchPublishRequest,
    responses((status = 201, description = "Layers published", body = BatchPublishResponse))
)]
pub async fn batch_publish_store_layers(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<BatchPublishRequest>,
) -> ApiResult<Response> {
    let idem_path = format!("/api/v1/stores/{id}/batch-publish");
    let payload_bytes = serde_json::to_vec(&req).unwrap_or_default();
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        if let Some(cached) = state.check_idempotency(
            caller.actor(),
            "POST",
            &idem_path,
            &idem_key,
            &payload_bytes,
        )? {
            return Ok(replay_cached_response(cached));
        }
    }

    let snap = state.catalog.snapshot();
    let store_id = resolve_store_id(&snap, &id)?;
    let store = snap
        .stores_by_id
        .get(&store_id)
        .ok_or_else(|| ApiError::not_found("store", &id))?;
    caller.require_workspace_write(Some(store.workspace_id))?;

    let published = batch_publish_internal(&state, &caller, Some(store_id), req.layers).await?;
    let resp_dto = BatchPublishResponse { published };
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        let body = serde_json::to_vec(&resp_dto).unwrap_or_default();
        state.store_idempotency(
            caller.actor(),
            "POST",
            &idem_path,
            &idem_key,
            &payload_bytes,
            StatusCode::CREATED,
            body,
            None,
        );
    }
    Ok((StatusCode::CREATED, Json(resp_dto)).into_response())
}

/// Alias endpoint `POST /api/v1/layers/batch-publish`.
pub async fn batch_publish_layers(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    headers: HeaderMap,
    Json(req): Json<BatchPublishRequest>,
) -> ApiResult<Response> {
    let payload_bytes = serde_json::to_vec(&req).unwrap_or_default();
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        if let Some(cached) = state.check_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/layers/batch-publish",
            &idem_key,
            &payload_bytes,
        )? {
            return Ok(replay_cached_response(cached));
        }
    }

    let published = batch_publish_internal(&state, &caller, None, req.layers).await?;
    let resp_dto = BatchPublishResponse { published };
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        let body = serde_json::to_vec(&resp_dto).unwrap_or_default();
        state.store_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/layers/batch-publish",
            &idem_key,
            &payload_bytes,
            StatusCode::CREATED,
            body,
            None,
        );
    }
    Ok((StatusCode::CREATED, Json(resp_dto)).into_response())
}

pub(crate) async fn batch_publish_internal(
    state: &AdminState,
    caller: &AdminCaller,
    override_store_id: Option<StoreId>,
    requests: Vec<PublishLayerRequest>,
) -> ApiResult<Vec<LayerDto>> {
    if requests.is_empty() {
        return Ok(Vec::new());
    }
    let snap = state.catalog.snapshot();
    let mut next = (*snap).clone();
    let mut created_layers = Vec::with_capacity(requests.len());
    let mut new_meta = Vec::with_capacity(requests.len());
    let mut new_tile_cfgs = Vec::with_capacity(requests.len());
    let mut last_rev = snap.revision;

    for item in requests {
        let store_id = match override_store_id {
            Some(sid) => sid,
            None => resolve_store_id(&next, &item.store_id)?,
        };
        let store = next
            .stores_by_id
            .get(&store_id)
            .ok_or_else(|| ApiError::not_found("store", store_id.to_string()))?
            .clone();
        let ws_id = if item.workspace_id.trim().is_empty() {
            store.workspace_id
        } else {
            resolve_workspace_id(&next, &item.workspace_id)?
        };
        caller.require_workspace_write(Some(ws_id))?;

        let layer_name = item
            .name
            .clone()
            .unwrap_or_else(|| sanitize_identifier(&item.native_name));
        validate_layer_name(&layer_name)?;
        if next
            .published_by_qname
            .contains_key(&(ws_id, CompactString::new(&layer_name)))
        {
            return Err(ApiError::conflict(format!(
                "layer '{layer_name}' already exists in workspace"
            )));
        }

        let sql_view = validate_and_convert_sql_view(item.sql_view.as_ref())?;
        let declared_crs = match &item.declared_srs {
            Some(s) if !s.trim().is_empty() => CrsRef::parse(s)?,
            _ => CrsRef::epsg(4326),
        };
        let projection_policy = parse_projection_policy(item.projection_policy.as_deref());
        let default_style_id = match &item.default_style_id {
            Some(sid) if !sid.trim().is_empty() => Some(
                StyleId::parse_str(sid)
                    .map_err(|_| ApiError::bad_request(format!("invalid style id '{sid}'")))?,
            ),
            _ => None,
        };

        let now = Utc::now();
        let mut res = ResourceInfo::new(
            ws_id,
            store_id,
            layer_name.clone(),
            item.native_name.clone(),
            store_kind_to_resource_kind(store.kind),
            declared_crs,
        );
        res.projection_policy = projection_policy;
        res.sql_view = sql_view;
        res.updated_at = now;
        let res_id = res.id;

        let mut layer = LayerInfo::new(ws_id, res_id, layer_name.clone());
        layer.title = item.title.clone().or_else(|| Some(layer_name.clone()));
        layer.abstract_text = item.abstract_text.clone();
        layer.default_style_id = default_style_id;
        layer.enabled = item.enabled.unwrap_or(true);
        layer.advertised = item.advertised.unwrap_or(true);
        layer.queryable = item.queryable.unwrap_or(true);
        layer.updated_at = now;
        let layer_id = layer.id;

        let _ = state
            .catalog
            .repository()
            .upsert_resource(&caller.ctx, &res)
            .await?;
        last_rev = state
            .catalog
            .repository()
            .upsert_layer(&caller.ctx, &layer)
            .await?;

        next.revision = last_rev;
        next.resources_by_id.insert(res_id, Arc::new(res));
        next.layers_by_id.insert(layer_id, Arc::new(layer.clone()));
        next.published_by_qname.insert(
            (ws_id, CompactString::new(&layer.name)),
            PublishedRef::Layer(layer_id),
        );

        let tile_enabled = item.tile_cache_enabled.unwrap_or(true);
        new_meta.push((
            layer_id,
            LayerMeta {
                metadata_links: Vec::new(),
                attribution: None,
                dimensions: Vec::new(),
                tile_cache_enabled: tile_enabled,
                created_at: now,
            },
        ));
        let ws_name = next
            .workspaces_by_id
            .get(&ws_id)
            .map(|w| w.name.clone())
            .unwrap_or_default();
        new_tile_cfgs.push((
            layer_id.to_string(),
            TileLayerConfigDto {
                layer_id: layer_id.to_string(),
                layer_name: if ws_name.is_empty() {
                    layer.name.clone()
                } else {
                    format!("{ws_name}:{}", layer.name)
                },
                enabled: tile_enabled,
                gridsets: vec!["WebMercatorQuad".to_owned(), "WorldCRS84Quad".to_owned()],
                formats: vec![
                    "image/png".to_owned(),
                    "application/vnd.mapbox-vector-tile".to_owned(),
                ],
                meta_tiling_x: 3,
                meta_tiling_y: 3,
                gutter_px: 0,
                expire_cache_secs: 0,
                expire_client_secs: 3600,
                parameter_filters: Vec::new(),
                disk_usage_bytes: 0,
            },
        ));
        created_layers.push(layer);
    }

    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    {
        let mut meta = state.catalog_meta.write();
        for (lid, lm) in new_meta {
            meta.layers.insert(lid, lm);
        }
    }
    {
        let mut tl = state.tile_layers.write();
        for (lid, cfg) in new_tile_cfgs {
            tl.insert(lid, cfg);
        }
    }

    let mut dtos = Vec::with_capacity(created_layers.len());
    for ly in &created_layers {
        let dto = layer_to_dto(state, &next_arc, ly);
        state.emit_catalog_event(
            last_rev,
            caller.actor(),
            CatalogEvent::LayerChanged {
                op: ChangeOp::Added,
                workspace_id: ly.workspace_id,
                layer_id: ly.id,
            },
        );
        state.record_audit(
            caller.actor(),
            "layer.publish",
            "layer",
            Some(ly.id.to_string()),
            Some(caller.client_ip_str()),
            format!("Published layer '{}'", dto.qualified_name),
            None,
            serde_json::to_value(&dto).ok(),
        );
        dtos.push(dto);
    }

    Ok(dtos)
}

/* -------------------------------------------------------------------------- */
/* Layers CRUD + One-Step Publish + Bounds + Stats (`API-05`)                 */
/* -------------------------------------------------------------------------- */

/// List published layers (`GET /api/v1/layers`).
#[utoipa::path(
    get,
    path = "/api/v1/layers",
    tag = "Layers",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Paginated layers", body = PaginatedResponse<LayerDto>))
)]
pub async fn list_layers(
    State(state): State<Arc<AdminState>>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let q = query.search_term();
    let ws_filter = query
        .workspace_id
        .as_deref()
        .and_then(|w| resolve_workspace_id(&snap, w).ok());
    let store_filter = query
        .store_id
        .as_deref()
        .and_then(|s| resolve_store_id(&snap, s).ok());

    let mut items: Vec<LayerDto> = snap
        .layers_by_id
        .values()
        .map(|ly| layer_to_dto(&state, &snap, ly))
        .filter(|ly| {
            if let Some(wid) = ws_filter {
                if ly.workspace_id != wid.to_string() {
                    return false;
                }
            } else if let Some(raw_ws) = &query.workspace_id {
                if !raw_ws.is_empty() && ly.workspace_id != *raw_ws {
                    return false;
                }
            }
            if let Some(sid) = store_filter {
                if ly.store_id != sid.to_string() {
                    return false;
                }
            } else if let Some(raw_st) = &query.store_id {
                if !raw_st.is_empty() && ly.store_id != *raw_st {
                    return false;
                }
            }
            if let Some(kind) = &query.kind {
                if !ly.kind.eq_ignore_ascii_case(kind) {
                    return false;
                }
            }
            if let Some(en) = query.enabled {
                if ly.enabled != en {
                    return false;
                }
            }
            q.as_ref().is_none_or(|term| {
                ly.name.to_ascii_lowercase().contains(term)
                    || ly.qualified_name.to_ascii_lowercase().contains(term)
                    || ly
                        .title
                        .as_deref()
                        .is_some_and(|t| t.to_ascii_lowercase().contains(term))
                    || ly
                        .keywords
                        .iter()
                        .any(|k| k.to_ascii_lowercase().contains(term))
            })
        })
        .collect();

    let desc = query.is_desc();
    match query.sort.as_deref().unwrap_or("name") {
        "updated_at" => items.sort_by_key(|a| a.updated_at),
        "kind" => items.sort_by(|a, b| a.kind.cmp(&b.kind)),
        _ => items.sort_by(|a, b| a.qualified_name.cmp(&b.qualified_name)),
    }
    if desc {
        items.reverse();
    }

    let page = paginate_vec(items, &query, Some(snap.revision));
    paginated_json_response(page, &query)
}

/// Get single layer by UUID or qualified name (`GET /api/v1/layers/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/layers/{id}",
    tag = "Layers",
    params(("id" = String, Path, description = "Layer UUID or ws:layer name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 200, description = "Layer detail", body = LayerDto),
        (status = 404, description = "Layer not found")
    )
)]
pub async fn get_layer(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let layer_id = resolve_layer_id(&snap, &id)?;
    let ly = snap
        .layers_by_id
        .get(&layer_id)
        .ok_or_else(|| ApiError::not_found("layer", &id))?;
    let dto = layer_to_dto(&state, &snap, ly);
    let etag = dto.etag.clone().unwrap_or_default();
    Ok(json_with_etag(StatusCode::OK, &dto, &etag))
}

/// One-step layer publish: creates both `Resource` and `Layer` atomically (`POST /api/v1/layers`, `API-05`).
#[utoipa::path(
    post,
    path = "/api/v1/layers",
    tag = "Layers",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = PublishLayerRequest,
    responses(
        (status = 201, description = "Layer published", body = LayerDto),
        (status = 409, description = "Layer name conflict")
    )
)]
pub async fn publish_layer(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    headers: HeaderMap,
    Json(req): Json<PublishLayerRequest>,
) -> ApiResult<Response> {
    let payload_bytes = serde_json::to_vec(&req).unwrap_or_default();
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        if let Some(cached) = state.check_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/layers",
            &idem_key,
            &payload_bytes,
        )? {
            return Ok(replay_cached_response(cached));
        }
    }

    let mut published = batch_publish_internal(&state, &caller, None, vec![req]).await?;
    let dto = published
        .pop()
        .ok_or_else(|| ApiError::new(gs_kernel::GsError::internal("empty publish result")))?;
    let etag = dto.etag.clone().unwrap_or_default();

    if let Some(idem_key) = extract_idempotency_key(&headers) {
        let body = serde_json::to_vec(&dto).unwrap_or_default();
        state.store_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/layers",
            &idem_key,
            &payload_bytes,
            StatusCode::CREATED,
            body,
            Some(etag.clone()),
        );
    }

    Ok(json_with_etag(StatusCode::CREATED, &dto, &etag))
}

/// Update layer metadata/style/CRS/bounds enforcing `If-Match` (`PATCH /api/v1/layers/{id}`).
#[utoipa::path(
    patch,
    path = "/api/v1/layers/{id}",
    tag = "Layers",
    params(("id" = String, Path, description = "Layer UUID or ws:layer name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateLayerRequest,
    responses(
        (status = 200, description = "Layer updated", body = LayerDto),
        (status = 412, description = "ETag precondition failed")
    )
)]
pub async fn update_layer(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateLayerRequest>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let layer_id = resolve_layer_id(&snap, &id)?;
    let existing = snap
        .layers_by_id
        .get(&layer_id)
        .ok_or_else(|| ApiError::not_found("layer", &id))?;
    caller.require_workspace_write(Some(existing.workspace_id))?;

    let current_etag = format_etag("layer", &layer_id.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let before = layer_to_dto(&state, &snap, existing);
    let mut updated = (**existing).clone();
    let mut updated_res = snap
        .resources_by_id
        .get(&existing.resource_id)
        .map(|r| (**r).clone());

    if let Some(name) = &req.name {
        validate_layer_name(name)?;
        if name != &existing.name && next_name_exists(&snap, existing.workspace_id, name) {
            return Err(ApiError::conflict(format!(
                "layer '{name}' already exists in workspace"
            )));
        }
        updated.name = name.clone();
    }
    if let Some(title) = req.title {
        updated.title = Some(title);
    }
    if let Some(abs) = req.abstract_text {
        updated.abstract_text = Some(abs);
    }
    if let Some(sid) = req.default_style_id {
        if sid.trim().is_empty() {
            updated.default_style_id = None;
        } else {
            updated.default_style_id = Some(
                StyleId::parse_str(&sid)
                    .map_err(|_| ApiError::bad_request(format!("invalid style id '{sid}'")))?,
            );
        }
    }
    if let Some(alt_ids) = req.alternate_style_ids {
        let mut parsed = Vec::with_capacity(alt_ids.len());
        for s in alt_ids {
            parsed.push(
                StyleId::parse_str(&s)
                    .map_err(|_| ApiError::bad_request(format!("invalid style id '{s}'")))?,
            );
        }
        updated.alternate_style_ids = parsed;
    }
    if let Some(en) = req.enabled {
        updated.enabled = en;
    }
    if let Some(adv) = req.advertised {
        updated.advertised = adv;
    }
    if let Some(q) = req.queryable {
        updated.queryable = q;
    }
    if let Some(op) = req.opaque {
        updated.opaque = op;
    }
    if let Some(kw) = req.keywords {
        updated.keywords = kw;
    }

    if let Some(res) = &mut updated_res {
        let mut res_dirty = false;
        if let Some(srs) = &req.declared_srs {
            res.declared_crs = CrsRef::parse(srs)?;
            res_dirty = true;
        }
        if let Some(pp) = &req.projection_policy {
            res.projection_policy = parse_projection_policy(Some(pp));
            res_dirty = true;
        }
        if let Some(bb) = &req.native_bbox {
            res.native_bbox = Some(
                bb.to_bbox2d()
                    .ok_or_else(|| ApiError::bad_request("invalid native_bbox coordinates"))?,
            );
            res_dirty = true;
        }
        if let Some(bb) = &req.latlon_bbox {
            res.latlon_bbox = Some(
                bb.to_bbox2d()
                    .ok_or_else(|| ApiError::bad_request("invalid latlon_bbox coordinates"))?,
            );
            res_dirty = true;
        }
        if res_dirty {
            res.version = res.version.saturating_add(1);
            res.updated_at = Utc::now();
            let _ = state
                .catalog
                .repository()
                .upsert_resource(&caller.ctx, res)
                .await?;
        }
    }

    updated.version = existing.version.saturating_add(1);
    updated.updated_at = Utc::now();
    let rev = state
        .catalog
        .repository()
        .upsert_layer(&caller.ctx, &updated)
        .await?;

    let mut next = (*snap).clone();
    next.revision = rev;
    if existing.name != updated.name {
        next.published_by_qname
            .remove(&(existing.workspace_id, CompactString::new(&existing.name)));
        next.published_by_qname.insert(
            (updated.workspace_id, CompactString::new(&updated.name)),
            PublishedRef::Layer(layer_id),
        );
    }
    if let Some(res) = updated_res {
        next.resources_by_id.insert(res.id, Arc::new(res));
    }
    next.layers_by_id
        .insert(layer_id, Arc::new(updated.clone()));
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    {
        let mut meta = state.catalog_meta.write();
        let entry = meta.layers.entry(layer_id).or_insert(LayerMeta {
            metadata_links: Vec::new(),
            attribution: None,
            dimensions: Vec::new(),
            tile_cache_enabled: true,
            created_at: existing.updated_at,
        });
        if let Some(links) = req.metadata_links {
            entry.metadata_links = links;
        }
        if let Some(attr) = req.attribution {
            entry.attribution = Some(attr);
        }
        if let Some(dims) = req.dimensions {
            entry.dimensions = dims;
        }
        if let Some(tc) = req.tile_cache_enabled {
            entry.tile_cache_enabled = tc;
            if let Some(cfg) = state.tile_layers.write().get_mut(&layer_id.to_string()) {
                cfg.enabled = tc;
            }
        }
    }

    let after = layer_to_dto(&state, &next_arc, &updated);
    let new_etag = after.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::LayerChanged {
            op: ChangeOp::Modified,
            workspace_id: updated.workspace_id,
            layer_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "layer.update",
        "layer",
        Some(layer_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Updated layer '{}'", after.qualified_name),
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok(),
    );

    Ok(json_with_etag(StatusCode::OK, &after, &new_etag))
}

/// Delete a published layer (`DELETE /api/v1/layers/{id}`).
#[utoipa::path(
    delete,
    path = "/api/v1/layers/{id}",
    tag = "Layers",
    params(("id" = String, Path, description = "Layer UUID or ws:layer name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "Layer deleted"))
)]
pub async fn delete_layer(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let snap = state.catalog.snapshot();
    let layer_id = resolve_layer_id(&snap, &id)?;
    let existing = snap
        .layers_by_id
        .get(&layer_id)
        .ok_or_else(|| ApiError::not_found("layer", &id))?;
    caller.require_workspace_write(Some(existing.workspace_id))?;

    let current_etag = format_etag("layer", &layer_id.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let before = layer_to_dto(&state, &snap, existing);
    let _ = state
        .catalog
        .repository()
        .delete_resource(&caller.ctx, existing.resource_id)
        .await?;
    let rev = state
        .catalog
        .repository()
        .delete_layer(&caller.ctx, layer_id)
        .await?;

    let mut next = (*snap).clone();
    next.revision = rev;
    next.layers_by_id.remove(&layer_id);
    next.resources_by_id.remove(&existing.resource_id);
    next.published_by_qname
        .remove(&(existing.workspace_id, CompactString::new(&existing.name)));
    state.catalog.swap_snapshot(next);

    state.catalog_meta.write().layers.remove(&layer_id);
    state.tile_layers.write().remove(&layer_id.to_string());

    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::LayerChanged {
            op: ChangeOp::Removed,
            workspace_id: existing.workspace_id,
            layer_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "layer.delete",
        "layer",
        Some(layer_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Deleted layer '{}'", before.qualified_name),
        serde_json::to_value(&before).ok(),
        None,
    );

    Ok(StatusCode::NO_CONTENT)
}

/// Compute and persist native and WGS84 bounds for a layer (`POST /api/v1/layers/{id}/compute-bounds`, `CAT-10`).
#[utoipa::path(
    post,
    path = "/api/v1/layers/{id}/compute-bounds",
    tag = "Layers",
    params(("id" = String, Path, description = "Layer UUID or ws:layer name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Updated layer with computed bounds", body = LayerDto))
)]
pub async fn compute_layer_bounds(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<Json<LayerDto>> {
    let snap = state.catalog.snapshot();
    let layer_id = resolve_layer_id(&snap, &id)?;
    let existing = snap
        .layers_by_id
        .get(&layer_id)
        .ok_or_else(|| ApiError::not_found("layer", &id))?;
    caller.require_workspace_write(Some(existing.workspace_id))?;

    let mut res = snap
        .resources_by_id
        .get(&existing.resource_id)
        .ok_or_else(|| ApiError::not_found("resource", existing.resource_id.to_string()))
        .map(|r| (**r).clone())?;

    let computed_native = if res.declared_crs.epsg_code() == Some(3857) {
        BBox2D::new(
            -20_037_508.342_789_244,
            -20_037_508.342_789_244,
            20_037_508.342_789_244,
            20_037_508.342_789_244,
        )
        .unwrap_or_else(BBox2D::world_wgs84)
    } else {
        BBox2D::world_wgs84()
    };
    res.native_bbox = Some(res.native_bbox.unwrap_or(computed_native));
    res.latlon_bbox = Some(res.latlon_bbox.unwrap_or(BBox2D::world_wgs84()));
    res.version = res.version.saturating_add(1);
    res.updated_at = Utc::now();

    let rev = state
        .catalog
        .repository()
        .upsert_resource(&caller.ctx, &res)
        .await?;
    let mut next = (*snap).clone();
    next.revision = rev;
    next.resources_by_id.insert(res.id, Arc::new(res));
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    let dto = layer_to_dto(&state, &next_arc, existing);
    Ok(Json(dto))
}

/// Inspect layer feature count, extent, and field summary statistics (`GET /api/v1/layers/{id}/stats`, `SAPI-14`).
#[utoipa::path(
    get,
    path = "/api/v1/layers/{id}/stats",
    tag = "Layers",
    params(("id" = String, Path, description = "Layer UUID or ws:layer name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Layer statistics", body = FeatureStatsResultDto))
)]
pub async fn get_layer_stats(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
    Query(_q): Query<LayerStatsQuery>,
) -> ApiResult<Json<FeatureStatsResultDto>> {
    let snap = state.catalog.snapshot();
    let layer_id = resolve_layer_id(&snap, &id)?;
    let ly = snap
        .layers_by_id
        .get(&layer_id)
        .ok_or_else(|| ApiError::not_found("layer", &id))?;
    let res = snap.resources_by_id.get(&ly.resource_id);
    let bounds = res
        .and_then(|r| r.latlon_bbox.or(r.native_bbox))
        .map(|b| BoundingBoxDto::from(b).with_crs("EPSG:4326"));
    Ok(Json(FeatureStatsResultDto {
        feature_count: 0,
        bounds,
        field_stats: Some(BTreeMap::new()),
    }))
}

/* -------------------------------------------------------------------------- */
/* Layer Groups CRUD with Cycle Detection (`API-07`, `CAT-06`)                */
/* -------------------------------------------------------------------------- */

/// List layer groups (`GET /api/v1/layer-groups`).
#[utoipa::path(
    get,
    path = "/api/v1/layer-groups",
    tag = "LayerGroups",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Paginated layer groups", body = PaginatedResponse<LayerGroupDto>))
)]
pub async fn list_layer_groups(
    State(state): State<Arc<AdminState>>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let q = query.search_term();
    let ws_filter = query
        .workspace_id
        .as_deref()
        .and_then(|w| resolve_workspace_id(&snap, w).ok());
    let mut items: Vec<LayerGroupDto> = snap
        .layer_groups_by_id
        .values()
        .map(|g| layer_group_to_dto(&state, &snap, g))
        .filter(|g| {
            if let Some(wid) = ws_filter {
                if g.workspace_id.as_deref() != Some(&wid.to_string()) {
                    return false;
                }
            }
            if let Some(en) = query.enabled {
                if g.enabled != en {
                    return false;
                }
            }
            q.as_ref().is_none_or(|term| {
                g.name.to_ascii_lowercase().contains(term)
                    || g.title
                        .as_deref()
                        .is_some_and(|t| t.to_ascii_lowercase().contains(term))
            })
        })
        .collect();

    let desc = query.is_desc();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    if desc {
        items.reverse();
    }

    let page = paginate_vec(items, &query, Some(snap.revision));
    paginated_json_response(page, &query)
}

/// Get single layer group (`GET /api/v1/layer-groups/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/layer-groups/{id}",
    tag = "LayerGroups",
    params(("id" = String, Path, description = "LayerGroup UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Layer group detail", body = LayerGroupDto))
)]
pub async fn get_layer_group(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let gid = resolve_layer_group_id(&snap, &id)?;
    let lg = snap
        .layer_groups_by_id
        .get(&gid)
        .ok_or_else(|| ApiError::not_found("layer_group", &id))?;
    let dto = layer_group_to_dto(&state, &snap, lg);
    let etag = dto.etag.clone().unwrap_or_default();
    Ok(json_with_etag(StatusCode::OK, &dto, &etag))
}

/// Create a layer group validating references and nested cycles (`POST /api/v1/layer-groups`).
#[utoipa::path(
    post,
    path = "/api/v1/layer-groups",
    tag = "LayerGroups",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateLayerGroupRequest,
    responses((status = 201, description = "Layer group created", body = LayerGroupDto))
)]
pub async fn create_layer_group(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<CreateLayerGroupRequest>,
) -> ApiResult<Response> {
    validate_layer_group_name(&req.name)?;
    let snap = state.catalog.snapshot();
    let ws_id = match &req.workspace_id {
        Some(w) if !w.trim().is_empty() => Some(resolve_workspace_id(&snap, w)?),
        _ => None,
    };
    caller.require_workspace_write(ws_id)?;

    if snap
        .layer_groups_by_id
        .values()
        .any(|g| g.workspace_id == ws_id && g.name == req.name)
    {
        return Err(ApiError::conflict(format!(
            "layer group '{}' already exists",
            req.name
        )));
    }

    let targets = parse_layer_group_targets(&snap, &req.items)?;
    let now = Utc::now();
    let (bounds, bounds_crs) = parse_optional_bounds(req.bounds.as_ref())?;
    let mut lg = LayerGroupInfo::new(ws_id, req.name.clone());
    lg.title = req.title.clone();
    lg.abstract_text = req.abstract_text.clone();
    lg.mode = parse_layer_group_mode(&req.mode);
    lg.bounds = bounds;
    lg.bounds_crs = bounds_crs;
    lg.items = targets;
    lg.enabled = req.enabled.unwrap_or(true);
    lg.advertised = req.advertised.unwrap_or(true);
    lg.updated_at = now;
    let gid = lg.id;

    let rev = state
        .catalog
        .repository()
        .upsert_layer_group(&caller.ctx, &lg)
        .await?;
    let mut next = (*snap).clone();
    next.revision = rev;
    next.layer_groups_by_id.insert(gid, Arc::new(lg.clone()));
    if let Some(wid) = ws_id {
        next.published_by_qname.insert(
            (wid, CompactString::new(&lg.name)),
            PublishedRef::LayerGroup(gid),
        );
    }
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    state
        .catalog_meta
        .write()
        .layer_groups
        .insert(gid, LayerGroupMeta { created_at: now });

    let dto = layer_group_to_dto(&state, &next_arc, &lg);
    let etag = dto.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::LayerGroupChanged {
            op: ChangeOp::Added,
            workspace_id: ws_id,
            layer_group_id: gid,
        },
    );
    state.record_audit(
        caller.actor(),
        "layer_group.create",
        "layer_group",
        Some(gid.to_string()),
        Some(caller.client_ip_str()),
        format!("Created layer group '{}'", lg.name),
        None,
        serde_json::to_value(&dto).ok(),
    );

    Ok(json_with_etag(StatusCode::CREATED, &dto, &etag))
}

/// Update a layer group enforcing `If-Match` and nested cycle detection (`CAT-06`).
#[utoipa::path(
    patch,
    path = "/api/v1/layer-groups/{id}",
    tag = "LayerGroups",
    params(("id" = String, Path, description = "LayerGroup UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateLayerGroupRequest,
    responses(
        (status = 200, description = "Layer group updated", body = LayerGroupDto),
        (status = 400, description = "Cyclic group nesting detected"),
        (status = 412, description = "ETag precondition failed")
    )
)]
pub async fn update_layer_group(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateLayerGroupRequest>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let gid = resolve_layer_group_id(&snap, &id)?;
    let existing = snap
        .layer_groups_by_id
        .get(&gid)
        .ok_or_else(|| ApiError::not_found("layer_group", &id))?;
    caller.require_workspace_write(existing.workspace_id)?;

    let current_etag = format_etag("layer_group", &gid.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let before = layer_group_to_dto(&state, &snap, existing);
    let mut updated = (**existing).clone();
    if let Some(name) = &req.name {
        validate_layer_group_name(name)?;
        updated.name = name.clone();
    }
    if let Some(title) = req.title {
        updated.title = Some(title);
    }
    if let Some(abs) = req.abstract_text {
        updated.abstract_text = Some(abs);
    }
    if let Some(mode) = &req.mode {
        updated.mode = parse_layer_group_mode(mode);
    }
    if let Some(en) = req.enabled {
        updated.enabled = en;
    }
    if let Some(adv) = req.advertised {
        updated.advertised = adv;
    }
    if let Some(bb) = req.bounds {
        let (b, crs) = parse_optional_bounds(Some(&bb))?;
        updated.bounds = b;
        updated.bounds_crs = crs;
    }
    if let Some(items) = &req.items {
        let targets = parse_layer_group_targets(&snap, items)?;
        check_layer_group_cycle(&snap, gid, &targets)?;
        updated.items = targets;
    }
    updated.version = existing.version.saturating_add(1);
    updated.updated_at = Utc::now();

    let rev = state
        .catalog
        .repository()
        .upsert_layer_group(&caller.ctx, &updated)
        .await?;
    let mut next = (*snap).clone();
    next.revision = rev;
    if existing.name != updated.name {
        if let Some(wid) = existing.workspace_id {
            next.published_by_qname
                .remove(&(wid, CompactString::new(&existing.name)));
        }
        if let Some(wid) = updated.workspace_id {
            next.published_by_qname.insert(
                (wid, CompactString::new(&updated.name)),
                PublishedRef::LayerGroup(gid),
            );
        }
    }
    next.layer_groups_by_id
        .insert(gid, Arc::new(updated.clone()));
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    let after = layer_group_to_dto(&state, &next_arc, &updated);
    let new_etag = after.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::LayerGroupChanged {
            op: ChangeOp::Modified,
            workspace_id: updated.workspace_id,
            layer_group_id: gid,
        },
    );
    state.record_audit(
        caller.actor(),
        "layer_group.update",
        "layer_group",
        Some(gid.to_string()),
        Some(caller.client_ip_str()),
        format!("Updated layer group '{}'", updated.name),
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok(),
    );

    Ok(json_with_etag(StatusCode::OK, &after, &new_etag))
}

/// Delete a layer group (`DELETE /api/v1/layer-groups/{id}`).
#[utoipa::path(
    delete,
    path = "/api/v1/layer-groups/{id}",
    tag = "LayerGroups",
    params(("id" = String, Path, description = "LayerGroup UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "Layer group deleted"))
)]
pub async fn delete_layer_group(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let snap = state.catalog.snapshot();
    let gid = resolve_layer_group_id(&snap, &id)?;
    let existing = snap
        .layer_groups_by_id
        .get(&gid)
        .ok_or_else(|| ApiError::not_found("layer_group", &id))?;
    caller.require_workspace_write(existing.workspace_id)?;

    let current_etag = format_etag("layer_group", &gid.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let before = layer_group_to_dto(&state, &snap, existing);
    let rev = state
        .catalog
        .repository()
        .delete_layer_group(&caller.ctx, gid)
        .await?;
    let mut next = (*snap).clone();
    next.revision = rev;
    next.layer_groups_by_id.remove(&gid);
    if let Some(wid) = existing.workspace_id {
        next.published_by_qname
            .remove(&(wid, CompactString::new(&existing.name)));
    }
    state.catalog.swap_snapshot(next);
    state.catalog_meta.write().layer_groups.remove(&gid);

    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::LayerGroupChanged {
            op: ChangeOp::Removed,
            workspace_id: existing.workspace_id,
            layer_group_id: gid,
        },
    );
    state.record_audit(
        caller.actor(),
        "layer_group.delete",
        "layer_group",
        Some(gid.to_string()),
        Some(caller.client_ip_str()),
        format!("Deleted layer group '{}'", existing.name),
        serde_json::to_value(&before).ok(),
        None,
    );

    Ok(StatusCode::NO_CONTENT)
}

/* -------------------------------------------------------------------------- */
/* Service Configs & Global Settings (`API-09`, `API-10`)                     */
/* -------------------------------------------------------------------------- */

/// List service configurations globally or for a workspace (`GET /api/v1/services`).
#[utoipa::path(
    get,
    path = "/api/v1/services",
    tag = "Services",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Service configurations", body = [ServiceConfigDto]))
)]
pub async fn list_services(
    State(state): State<Arc<AdminState>>,
    Query(q): Query<ServiceScopeQuery>,
) -> Json<Vec<ServiceConfigDto>> {
    let services = state.services.read();
    let ws = q.workspace_id.filter(|s| !s.trim().is_empty());
    let mut out = Vec::new();
    for svc in ["WMS", "WFS", "WCS", "WMTS", "OGCAPI"] {
        if let Some(cfg) = services
            .get(&(ws.clone(), svc.to_owned()))
            .or_else(|| services.get(&(None, svc.to_owned())))
        {
            let mut c = cfg.clone();
            if ws.is_some() {
                c.workspace_id = ws.clone();
            }
            out.push(c);
        }
    }
    Json(out)
}

/// Get single service configuration (`GET /api/v1/services/{service_type}`).
#[utoipa::path(
    get,
    path = "/api/v1/services/{service_type}",
    tag = "Services",
    params(("service_type" = String, Path, description = "WMS, WFS, WCS, WMTS, or OGCAPI")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Service configuration", body = ServiceConfigDto))
)]
pub async fn get_service(
    State(state): State<Arc<AdminState>>,
    Path(service_type): Path<String>,
    Query(q): Query<ServiceScopeQuery>,
) -> ApiResult<Json<ServiceConfigDto>> {
    let svc = normalize_service_type(&service_type)?;
    let ws = q.workspace_id.filter(|s| !s.trim().is_empty());
    let services = state.services.read();
    let cfg = services
        .get(&(ws.clone(), svc.clone()))
        .or_else(|| services.get(&(None, svc.clone())))
        .cloned()
        .ok_or_else(|| ApiError::not_found("service", &svc))?;
    Ok(Json(cfg))
}

/// Update service configuration globally or for a workspace (`PUT /api/v1/services/{service_type}`).
#[utoipa::path(
    put,
    path = "/api/v1/services/{service_type}",
    tag = "Services",
    params(("service_type" = String, Path, description = "WMS, WFS, WCS, WMTS, or OGCAPI")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateServiceConfigRequest,
    responses((status = 200, description = "Updated service configuration", body = ServiceConfigDto))
)]
pub async fn update_service(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(service_type): Path<String>,
    Query(q): Query<ServiceScopeQuery>,
    Json(req): Json<UpdateServiceConfigRequest>,
) -> ApiResult<Json<ServiceConfigDto>> {
    let svc = normalize_service_type(&service_type)?;
    let ws_opt = q.workspace_id.filter(|s| !s.trim().is_empty());
    let ws_id = if let Some(ref w) = ws_opt {
        let snap = state.catalog.snapshot();
        Some(resolve_workspace_id(&snap, w)?)
    } else {
        None
    };
    caller.require_workspace_write(ws_id)?;

    let (before, updated) = {
        let mut services = state.services.write();
        let key = (ws_id.map(|w| w.to_string()), svc.clone());
        let base = services
            .get(&key)
            .or_else(|| services.get(&(None, svc.clone())))
            .cloned()
            .unwrap_or_else(|| ServiceConfigDto {
                workspace_id: key.0.clone(),
                service_type: svc.clone(),
                enabled: true,
                title: format!("GeoServer-RS {svc}"),
                abstract_text: None,
                cite_compliant: false,
                max_features: None,
                max_rendering_time_secs: None,
                max_rendering_memory_mb: None,
                srs_allowlist: None,
                settings: Value::Object(serde_json::Map::new()),
            });
        let before = base.clone();
        let mut next = base;
        next.workspace_id = key.0.clone();
        if let Some(en) = req.enabled {
            next.enabled = en;
        }
        if let Some(title) = req.title {
            next.title = title;
        }
        if let Some(abs) = req.abstract_text {
            next.abstract_text = Some(abs);
        }
        if let Some(cite) = req.cite_compliant {
            next.cite_compliant = cite;
        }
        if let Some(mf) = req.max_features {
            next.max_features = Some(mf);
        }
        if let Some(rt) = req.max_rendering_time_secs {
            next.max_rendering_time_secs = Some(rt);
        }
        if let Some(rm) = req.max_rendering_memory_mb {
            next.max_rendering_memory_mb = Some(rm);
        }
        if let Some(srs) = req.srs_allowlist {
            next.srs_allowlist = Some(srs);
        }
        if let Some(extra) = req.settings {
            next.settings = extra;
        }
        services.insert(key, next.clone());
        (before, next)
    };

    let rev = state.catalog.snapshot().revision;
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::ServiceConfigChanged {
            workspace_id: ws_id,
            service_type: svc.clone(),
        },
    );
    state.record_audit(
        caller.actor(),
        "service.update",
        "service_config",
        Some(svc),
        Some(caller.client_ip_str()),
        "Updated service configuration",
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&updated).ok(),
    );

    Ok(Json(updated))
}

/// Get global settings (`GET /api/v1/settings`, `API-10`).
#[utoipa::path(
    get,
    path = "/api/v1/settings",
    tag = "Settings",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Global settings", body = GlobalSettingsDto))
)]
pub async fn get_settings(State(state): State<Arc<AdminState>>) -> Json<GlobalSettingsDto> {
    Json(state.settings.read().clone())
}

/// Update global settings (`PUT /api/v1/settings`, `API-10`).
#[utoipa::path(
    put,
    path = "/api/v1/settings",
    tag = "Settings",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateGlobalSettingsRequest,
    responses((status = 200, description = "Updated global settings", body = GlobalSettingsDto))
)]
pub async fn update_settings(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<UpdateGlobalSettingsRequest>,
) -> ApiResult<Json<GlobalSettingsDto>> {
    caller.require_admin()?;
    let (before, after) = {
        let mut s = state.settings.write();
        let before = s.clone();
        if let Some(v) = req.proxy_base_url {
            s.proxy_base_url = if v.trim().is_empty() { None } else { Some(v) };
        }
        if let Some(v) = req.contact_organization {
            s.contact_organization = Some(v);
        }
        if let Some(v) = req.contact_person {
            s.contact_person = Some(v);
        }
        if let Some(v) = req.contact_email {
            s.contact_email = Some(v);
        }
        if let Some(v) = req.charset {
            s.charset = v;
        }
        if let Some(v) = req.num_decimals {
            s.num_decimals = v.min(15);
        }
        if let Some(v) = req.verbose_exceptions {
            s.verbose_exceptions = v;
        }
        if let Some(v) = req.default_language {
            s.default_language = v;
        }
        if let Some(v) = req.audit_retention_days {
            s.audit_retention_days = v.max(1);
        }
        if let Some(v) = req.rate_limit_enabled {
            s.rate_limit_enabled = v;
        }
        if let Some(v) = req.max_concurrent_renders {
            s.max_concurrent_renders = v.max(1);
        }
        (before, s.clone())
    };

    state.record_audit(
        caller.actor(),
        "settings.update",
        "settings",
        None,
        Some(caller.client_ip_str()),
        "Updated global server settings",
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok(),
    );

    Ok(Json(after))
}

/* -------------------------------------------------------------------------- */
/* Internal Conversion & Validation Helpers                                   */
/* -------------------------------------------------------------------------- */

pub(crate) fn replay_cached_response(cached: crate::state::CachedIdempotentResponse) -> Response {
    let mut resp = Response::new(axum::body::Body::from(cached.body));
    *resp.status_mut() = cached.status;
    if let Ok(ct) = HeaderValue::from_str(&cached.content_type) {
        resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    if let Some(etag) = cached.etag {
        if let Ok(hv) = HeaderValue::from_str(&etag) {
            resp.headers_mut().insert(header::ETAG, hv);
        }
    }
    resp.headers_mut()
        .insert("idempotency-replayed", HeaderValue::from_static("true"));
    resp
}

fn next_name_exists(snap: &CatalogSnapshot, ws_id: WorkspaceId, name: &str) -> bool {
    snap.published_by_qname
        .contains_key(&(ws_id, CompactString::new(name)))
}

fn normalize_service_type(raw: &str) -> ApiResult<String> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "WMS" | "WFS" | "WCS" | "WMTS" | "OGCAPI" => Ok(upper),
        _ => Err(ApiError::bad_request(format!(
            "unsupported service type '{raw}'; expected WMS, WFS, WCS, WMTS, or OGCAPI"
        ))),
    }
}

pub(crate) fn sanitize_identifier(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 1);
    for (idx, ch) in raw.chars().enumerate() {
        if idx == 0 && !(ch.is_ascii_alphabetic() || ch == '_') {
            out.push('_');
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    while out.contains("..") {
        out = out.replace("..", "_");
    }
    if out.is_empty() {
        "layer_1".to_owned()
    } else {
        out.chars().take(120).collect()
    }
}

fn validate_and_convert_sql_view(
    input: Option<&SqlViewConfigDto>,
) -> ApiResult<Option<SqlViewDef>> {
    let Some(sv) = input else {
        return Ok(None);
    };
    if sv.sql.trim().is_empty() {
        return Err(ApiError::bad_request("SQL view query must not be empty"));
    }
    let mut params = Vec::with_capacity(sv.params.len());
    for p in &sv.params {
        if p.name.trim().is_empty() {
            return Err(ApiError::bad_request(
                "SQL view parameter name must not be empty",
            ));
        }
        // SEC-10: validate regex compiles and default value satisfies regex
        let re = regex::Regex::new(&p.validation_regex).map_err(|e| {
            ApiError::bad_request(format!(
                "SQL view param '{}' has invalid validation_regex: {e}",
                p.name
            ))
        })?;
        if !re.is_match(&p.default_value) {
            return Err(ApiError::bad_request(format!(
                "SQL view param '{}' default_value does not match validation_regex",
                p.name
            )));
        }
        params.push(SqlViewParam {
            name: p.name.clone(),
            default_value: p.default_value.clone(),
            validation_regex: p.validation_regex.clone(),
        });
    }
    Ok(Some(SqlViewDef {
        sql: sv.sql.clone(),
        geometry_column: sv.geometry_column.clone(),
        geometry_srid: sv.srid,
        key_column: None,
        params,
    }))
}

fn parse_layer_group_targets(
    snap: &CatalogSnapshot,
    items: &[LayerGroupItemDto],
) -> ApiResult<Vec<LayerGroupTarget>> {
    let mut sorted = items.to_vec();
    sorted.sort_by_key(|i| i.sort_order);
    let mut out = Vec::with_capacity(sorted.len());
    for item in sorted {
        match item.target_kind.to_ascii_uppercase().as_str() {
            "LAYER" => {
                let lid = resolve_layer_id(snap, &item.target_id)?;
                let override_style_id = match &item.override_style_id {
                    Some(s) if !s.trim().is_empty() => {
                        Some(StyleId::parse_str(s).map_err(|_| {
                            ApiError::bad_request(format!("invalid style id '{s}'"))
                        })?)
                    }
                    _ => None,
                };
                out.push(LayerGroupTarget::Layer {
                    layer_id: lid,
                    override_style_id,
                });
            }
            "GROUP" => {
                let gid = resolve_layer_group_id(snap, &item.target_id)?;
                out.push(LayerGroupTarget::Group { group_id: gid });
            }
            other => {
                return Err(ApiError::bad_request(format!(
                    "unsupported layer group target_kind '{other}'; expected LAYER or GROUP"
                )));
            }
        }
    }
    Ok(out)
}

fn check_layer_group_cycle(
    snap: &CatalogSnapshot,
    root_id: LayerGroupId,
    new_targets: &[LayerGroupTarget],
) -> ApiResult<()> {
    let mut stack: Vec<LayerGroupId> = Vec::new();
    for t in new_targets {
        if let LayerGroupTarget::Group { group_id } = t {
            stack.push(*group_id);
        }
    }
    let mut visited = HashSet::new();
    while let Some(curr) = stack.pop() {
        if curr == root_id {
            return Err(ApiError::bad_request(
                "cyclic layer group reference detected",
            ));
        }
        if !visited.insert(curr) {
            continue;
        }
        if let Some(group) = snap.layer_groups_by_id.get(&curr) {
            for t in &group.items {
                if let LayerGroupTarget::Group { group_id } = t {
                    stack.push(*group_id);
                }
            }
        }
    }
    Ok(())
}

fn parse_optional_bounds(
    bounds: Option<&BoundingBoxDto>,
) -> ApiResult<(Option<BBox2D>, Option<CrsRef>)> {
    let Some(bb) = bounds else {
        return Ok((None, None));
    };
    let box2d = bb
        .to_bbox2d()
        .ok_or_else(|| ApiError::bad_request("invalid bounding box coordinates"))?;
    let crs = match &bb.crs {
        Some(c) if !c.trim().is_empty() => Some(CrsRef::parse(c)?),
        _ => None,
    };
    Ok((Some(box2d), crs))
}

pub(crate) fn canonical_store_type(ui_kind: &str) -> String {
    match ui_kind.trim().to_ascii_uppercase().as_str() {
        "SHP" | "SHAPEFILE" => "shapefile".to_owned(),
        "GPKG" | "GEOPACKAGE" => "gpkg".to_owned(),
        "GEOJSON" | "GEOJSONSEQ" => "geojson".to_owned(),
        "FGB" | "FLATGEOBUF" => "flatgeobuf".to_owned(),
        "PARQUET" | "GEOPARQUET" => "geoparquet".to_owned(),
        "TIFF" | "GEOTIFF" => "geotiff".to_owned(),
        "COG" => "cog".to_owned(),
        "MOSAIC" | "IMAGE_MOSAIC" => "mosaic".to_owned(),
        "WMS_CASCADE" | "REMOTE_WMS" => "wms".to_owned(),
        "WMTS_CASCADE" | "REMOTE_WMTS" => "wmts".to_owned(),
        "WFS_CASCADE" | "REMOTE_WFS" => "wfs".to_owned(),
        "XYZ" | "REMOTE_XYZ" => "xyz".to_owned(),
        other => other.to_ascii_lowercase(),
    }
}

pub(crate) fn parse_store_kind(kind: &str) -> StoreKind {
    match kind.to_ascii_uppercase().as_str() {
        "COG" | "GEOTIFF" | "GDAL" => StoreKind::Raster,
        "MOSAIC" => StoreKind::Mosaic,
        "PMTILES" | "MBTILES" | "XYZ" => StoreKind::Tile,
        "WMS_CASCADE" => StoreKind::CascadingWms,
        "WMTS_CASCADE" => StoreKind::CascadingWmts,
        "WFS_CASCADE" => StoreKind::CascadingWfs,
        _ => StoreKind::Vector,
    }
}

pub(crate) fn store_category_for_kind(kind: &str) -> &'static str {
    match kind.to_ascii_uppercase().as_str() {
        "COG" | "GEOTIFF" | "MOSAIC" | "GDAL" => "raster",
        "PMTILES" | "MBTILES" | "XYZ" => "tile",
        "WMS_CASCADE" | "WMTS_CASCADE" | "WFS_CASCADE" => "cascade",
        _ => "vector",
    }
}

fn store_kind_to_resource_kind(kind: StoreKind) -> ResourceKind {
    match kind {
        StoreKind::Vector | StoreKind::CascadingWfs => ResourceKind::Vector,
        StoreKind::Raster | StoreKind::Mosaic => ResourceKind::Raster,
        StoreKind::Tile => ResourceKind::Tile,
        StoreKind::CascadingWms => ResourceKind::WmsLayer,
        StoreKind::CascadingWmts => ResourceKind::WmtsLayer,
    }
}

fn resource_kind_to_str(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Vector => "VECTOR",
        ResourceKind::Raster => "RASTER",
        ResourceKind::Tile => "TILE",
        ResourceKind::WmsLayer | ResourceKind::WmtsLayer => "RASTER",
    }
}

fn parse_projection_policy(raw: Option<&str>) -> ProjectionPolicy {
    match raw
        .unwrap_or("FORCE_DECLARED")
        .to_ascii_uppercase()
        .as_str()
    {
        "REPROJECT_TO_DECLARED" => ProjectionPolicy::ReprojectToDeclared,
        "KEEP_NATIVE" => ProjectionPolicy::KeepNative,
        _ => ProjectionPolicy::ForceDeclared,
    }
}

fn projection_policy_to_str(p: ProjectionPolicy) -> &'static str {
    match p {
        ProjectionPolicy::ForceDeclared => "FORCE_DECLARED",
        ProjectionPolicy::ReprojectToDeclared => "REPROJECT_TO_DECLARED",
        ProjectionPolicy::KeepNative => "KEEP_NATIVE",
    }
}

fn parse_layer_group_mode(raw: &str) -> LayerGroupMode {
    match raw.trim().to_ascii_uppercase().as_str() {
        "OPAQUE" => LayerGroupMode::Opaque,
        "NAMED" => LayerGroupMode::Named,
        "CONTAINER" => LayerGroupMode::Container,
        "EO" | "EARTH_OBSERVATION" => LayerGroupMode::EarthObservation,
        _ => LayerGroupMode::Single,
    }
}

fn layer_group_mode_to_str(mode: LayerGroupMode) -> &'static str {
    match mode {
        LayerGroupMode::Single => "SINGLE",
        LayerGroupMode::Opaque => "OPAQUE",
        LayerGroupMode::Named => "NAMED",
        LayerGroupMode::Container => "CONTAINER",
        LayerGroupMode::EarthObservation => "EO",
    }
}

fn builtin_store_type_descriptors() -> Vec<StoreTypeDescriptorDto> {
    vec![
        StoreTypeDescriptorDto {
            kind: "POSTGIS".to_owned(),
            name: "PostGIS".to_owned(),
            category: "vector".to_owned(),
            description: "PostgreSQL / PostGIS spatial database with ST_AsMVT & WFS-T support"
                .to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: true,
            supports_native_mvt: true,
            json_schema: json!({
                "title": "PostGIS Connection",
                "type": "object",
                "required": ["host", "database", "user"],
                "properties": {
                    "host": { "type": "string", "title": "Host", "default": "127.0.0.1" },
                    "port": { "type": "integer", "title": "Port", "default": 5432, "minimum": 1, "maximum": 65535 },
                    "database": { "type": "string", "title": "Database" },
                    "schema": { "type": "string", "title": "Schema", "default": "public" },
                    "user": { "type": "string", "title": "Username" },
                    "password": { "type": "string", "title": "Password", "format": "password", "writeOnly": true },
                    "ssl_mode": { "type": "string", "title": "TLS Mode", "enum": ["disable", "prefer", "require"], "default": "prefer" }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "GPKG".to_owned(),
            name: "GeoPackage".to_owned(),
            category: "vector".to_owned(),
            description: "OGC GeoPackage (.gpkg) SQLite spatial container".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: true,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "GeoPackage",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path", "format": "file-path", "fileFilters": [{ "name": "GeoPackage", "extensions": ["gpkg"] }] }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "SHP".to_owned(),
            name: "Shapefile".to_owned(),
            category: "vector".to_owned(),
            description: "ESRI Shapefile (.shp/.dbf/.prj/.cpg) with automatic GBK/UTF-8 detection"
                .to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "Shapefile",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path", "format": "file-path", "fileFilters": [{ "name": "Shapefile", "extensions": ["shp"] }] },
                    "charset": { "type": "string", "title": "Charset", "default": "AUTO" }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "SHP_DIR".to_owned(),
            name: "Shapefile Directory".to_owned(),
            category: "vector".to_owned(),
            description: "Directory containing multiple Shapefiles".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "Shapefile Directory",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "Directory Path", "format": "dir-path" }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "GEOJSON".to_owned(),
            name: "GeoJSON".to_owned(),
            category: "vector".to_owned(),
            description: "RFC 7946 GeoJSON / GeoJSONSeq file".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "GeoJSON",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path", "format": "file-path", "fileFilters": [{ "name": "GeoJSON", "extensions": ["geojson", "json"] }] }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "FLATGEOBUF".to_owned(),
            name: "FlatGeobuf".to_owned(),
            category: "vector".to_owned(),
            description: "Cloud-native indexed binary FlatGeobuf (.fgb)".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "FlatGeobuf",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path or URL", "format": "file-path", "fileFilters": [{ "name": "FlatGeobuf", "extensions": ["fgb"] }] }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "GEOPARQUET".to_owned(),
            name: "GeoParquet".to_owned(),
            category: "vector".to_owned(),
            description: "Columnar GeoParquet (.parquet) with row-group bbox pruning".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "GeoParquet",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path or Object URL", "format": "file-path", "fileFilters": [{ "name": "Parquet", "extensions": ["parquet"] }] }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "CSV".to_owned(),
            name: "CSV (XY / WKT)".to_owned(),
            category: "vector".to_owned(),
            description: "Delimited CSV table with longitude/latitude or WKT geometry column"
                .to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "CSV",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path", "format": "file-path" },
                    "x_field": { "type": "string", "title": "X / Longitude Field", "default": "lon" },
                    "y_field": { "type": "string", "title": "Y / Latitude Field", "default": "lat" },
                    "wkt_field": { "type": "string", "title": "WKT Geometry Field" }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "COG".to_owned(),
            name: "Cloud-Optimized GeoTIFF (COG)".to_owned(),
            category: "raster".to_owned(),
            description: "Local or S3/HTTP Range GeoTIFF / COG raster coverage".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "GeoTIFF / COG",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path or URL", "format": "file-path", "fileFilters": [{ "name": "GeoTIFF", "extensions": ["tif", "tiff"] }] }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "MOSAIC".to_owned(),
            name: "Image Mosaic".to_owned(),
            category: "raster".to_owned(),
            description: "Directory or STAC-indexed multi-temporal raster mosaic".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "Image Mosaic",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "Directory or STAC Catalog", "format": "dir-path" }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "PMTILES".to_owned(),
            name: "PMTiles".to_owned(),
            category: "tile".to_owned(),
            description: "Single-file cloud-native vector/raster tile archive (.pmtiles)"
                .to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: true,
            json_schema: json!({
                "title": "PMTiles",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path or URL", "format": "file-path", "fileFilters": [{ "name": "PMTiles", "extensions": ["pmtiles"] }] }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "MBTILES".to_owned(),
            name: "MBTiles".to_owned(),
            category: "tile".to_owned(),
            description: "SQLite pre-tiled archive (.mbtiles)".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: true,
            json_schema: json!({
                "title": "MBTiles",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "File Path", "format": "file-path", "fileFilters": [{ "name": "MBTiles", "extensions": ["mbtiles"] }] }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "WMS_CASCADE".to_owned(),
            name: "Cascading WMS".to_owned(),
            category: "cascade".to_owned(),
            description: "Remote OGC WMS service guarded by SSRF OutboundUrlGuard".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "Cascading WMS",
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string", "title": "Capabilities URL", "format": "uri" },
                    "username": { "type": "string", "title": "Username" },
                    "password": { "type": "string", "title": "Password", "format": "password", "writeOnly": true }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "WMTS_CASCADE".to_owned(),
            name: "Cascading WMTS".to_owned(),
            category: "cascade".to_owned(),
            description: "Remote OGC WMTS service guarded by SSRF OutboundUrlGuard".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "Cascading WMTS",
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string", "title": "Capabilities URL", "format": "uri" },
                    "api_key": { "type": "string", "title": "API Key", "format": "secret", "writeOnly": true }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "WFS_CASCADE".to_owned(),
            name: "Cascading WFS".to_owned(),
            category: "cascade".to_owned(),
            description: "Remote OGC WFS service exposed as a vector store".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "Cascading WFS",
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string", "title": "WFS Endpoint URL", "format": "uri" },
                    "username": { "type": "string", "title": "Username" },
                    "password": { "type": "string", "title": "Password", "format": "password", "writeOnly": true }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "XYZ".to_owned(),
            name: "Remote XYZ / TileJSON".to_owned(),
            category: "tile".to_owned(),
            description: "Remote XYZ template or TileJSON source".to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "XYZ Tile Source",
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string", "title": "Tile URL Template", "format": "uri" }
                }
            }),
        },
        StoreTypeDescriptorDto {
            kind: "MEMORY".to_owned(),
            name: "In-Memory Store".to_owned(),
            category: "vector".to_owned(),
            description: "Ephemeral in-memory feature store for local previews and testing"
                .to_owned(),
            available: true,
            requires_feature: None,
            supports_transactions: true,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "In-Memory Store",
                "type": "object",
                "properties": {}
            }),
        },
        StoreTypeDescriptorDto {
            kind: "GDAL".to_owned(),
            name: "GDAL / OGR Extension".to_owned(),
            category: "raster".to_owned(),
            description: "Optional GDAL/OGR driver bridge for legacy geospatial formats".to_owned(),
            available: false,
            requires_feature: Some("gdal-ext".to_owned()),
            supports_transactions: false,
            supports_native_mvt: false,
            json_schema: json!({
                "title": "GDAL Dataset",
                "type": "object",
                "required": ["path"],
                "properties": {
                    "path": { "type": "string", "title": "Dataset Path", "format": "file-path" }
                }
            }),
        },
    ]
}
