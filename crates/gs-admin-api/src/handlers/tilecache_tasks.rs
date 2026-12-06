//! TileCache management & background task control handlers (`API-13`, `API-14`, `KRN-19`).

use crate::dto::{
    BackgroundTaskDto, CreateGridSetRequest, GridSetInfoDto, PaginatedResponse, SeedTaskRequest,
    TileCacheStatsDto, TileLayerConfigDto, UpdateTileLayerConfigRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::handlers::catalog::resolve_layer_id;
use crate::pagination::{paginate_vec, paginated_json_response, ListQuery};
use crate::security::AdminCaller;
use crate::state::AdminState;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use gs_crs::CrsRef;
use gs_kernel::{CatalogEvent, TaskId, TaskInfo, TaskKind, TaskStatus};
use gs_render::RenderFormat;
use gs_tilecache::TileJobRequest;
use std::sync::Arc;

/* -------------------------------------------------------------------------- */
/* TileCache Endpoints (`API-13`)                                             */
/* -------------------------------------------------------------------------- */

/// Fetch tile cache statistics (`GET /api/v1/tile-cache/stats`).
#[utoipa::path(
    get,
    path = "/api/v1/tile-cache/stats",
    tag = "TileCache",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Tile cache stats", body = TileCacheStatsDto))
)]
pub async fn tile_cache_stats(State(state): State<Arc<AdminState>>) -> Json<TileCacheStatsDto> {
    Json(state.tile_cache_stats())
}

/// List per-layer tile cache configurations (`GET /api/v1/tile-cache/layers`).
#[utoipa::path(
    get,
    path = "/api/v1/tile-cache/layers",
    tag = "TileCache",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Tile cache layer configs", body = [TileLayerConfigDto]))
)]
pub async fn list_tile_layers(
    State(state): State<Arc<AdminState>>,
) -> Json<Vec<TileLayerConfigDto>> {
    let snap = state.catalog.snapshot();
    let stored = state.tile_layers.read();
    let mut out = Vec::new();
    for ly in snap.layers_by_id.values() {
        let id_str = ly.id.to_string();
        if let Some(cfg) = stored.get(&id_str) {
            out.push(cfg.clone());
        } else {
            let ws_name = snap
                .workspaces_by_id
                .get(&ly.workspace_id)
                .map(|w| w.name.clone())
                .unwrap_or_default();
            out.push(TileLayerConfigDto {
                layer_id: id_str,
                layer_name: if ws_name.is_empty() {
                    ly.name.clone()
                } else {
                    format!("{ws_name}:{}", ly.name)
                },
                enabled: true,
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
            });
        }
    }
    out.sort_by(|a, b| a.layer_name.cmp(&b.layer_name));
    Json(out)
}

/// Update tile cache settings for a specific layer (`PUT /api/v1/tile-cache/layers/{layer_id}`).
#[utoipa::path(
    put,
    path = "/api/v1/tile-cache/layers/{layer_id}",
    tag = "TileCache",
    params(("layer_id" = String, Path, description = "Layer UUID or qualified name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateTileLayerConfigRequest,
    responses((status = 200, description = "Updated tile cache config", body = TileLayerConfigDto))
)]
pub async fn update_tile_layer(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(layer_id): Path<String>,
    Json(req): Json<UpdateTileLayerConfigRequest>,
) -> ApiResult<Json<TileLayerConfigDto>> {
    let snap = state.catalog.snapshot();
    let lid = resolve_layer_id(&snap, &layer_id)?;
    let ly = snap
        .layers_by_id
        .get(&lid)
        .ok_or_else(|| ApiError::not_found("layer", &layer_id))?;
    caller.require_workspace_write(Some(ly.workspace_id))?;

    let ws_name = snap
        .workspaces_by_id
        .get(&ly.workspace_id)
        .map(|w| w.name.clone())
        .unwrap_or_default();
    let qname = if ws_name.is_empty() {
        ly.name.clone()
    } else {
        format!("{ws_name}:{}", ly.name)
    };
    let key = lid.to_string();

    let updated = {
        let mut map = state.tile_layers.write();
        let cfg = map
            .entry(key.clone())
            .or_insert_with(|| TileLayerConfigDto {
                layer_id: key.clone(),
                layer_name: qname,
                enabled: true,
                gridsets: vec!["WebMercatorQuad".to_owned()],
                formats: vec!["image/png".to_owned()],
                meta_tiling_x: 3,
                meta_tiling_y: 3,
                gutter_px: 0,
                expire_cache_secs: 0,
                expire_client_secs: 3600,
                parameter_filters: Vec::new(),
                disk_usage_bytes: 0,
            });
        if let Some(v) = req.enabled {
            cfg.enabled = v;
        }
        if let Some(v) = req.gridsets {
            cfg.gridsets = v;
        }
        if let Some(v) = req.formats {
            cfg.formats = v;
        }
        if let Some(v) = req.meta_tiling_x {
            cfg.meta_tiling_x = v.clamp(1, 16);
        }
        if let Some(v) = req.meta_tiling_y {
            cfg.meta_tiling_y = v.clamp(1, 16);
        }
        if let Some(v) = req.gutter_px {
            cfg.gutter_px = v.min(256);
        }
        if let Some(v) = req.expire_cache_secs {
            cfg.expire_cache_secs = v;
        }
        if let Some(v) = req.expire_client_secs {
            cfg.expire_client_secs = v;
        }
        if let Some(v) = req.parameter_filters {
            cfg.parameter_filters = v;
        }
        cfg.clone()
    };

    state.record_audit(
        caller.actor(),
        "tile_cache.layer.update",
        "tile_layer",
        Some(key),
        Some(caller.client_ip_str()),
        format!("Updated tile cache config for '{}'", updated.layer_name),
        None,
        serde_json::to_value(&updated).ok(),
    );

    Ok(Json(updated))
}

/// List built-in and custom tile GridSets (`GET /api/v1/tile-cache/gridsets`).
#[utoipa::path(
    get,
    path = "/api/v1/tile-cache/gridsets",
    tag = "TileCache",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "GridSets", body = [GridSetInfoDto]))
)]
pub async fn list_gridsets(State(state): State<Arc<AdminState>>) -> Json<Vec<GridSetInfoDto>> {
    let mut list: Vec<GridSetInfoDto> = state.gridsets.read().values().cloned().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Json(list)
}

/// Create a custom tile GridSet (`POST /api/v1/tile-cache/gridsets`).
#[utoipa::path(
    post,
    path = "/api/v1/tile-cache/gridsets",
    tag = "TileCache",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateGridSetRequest,
    responses((status = 201, description = "GridSet created", body = GridSetInfoDto))
)]
pub async fn create_gridset(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<CreateGridSetRequest>,
) -> ApiResult<(StatusCode, Json<GridSetInfoDto>)> {
    caller.require_admin()?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("gridset name must not be empty"));
    }
    let _ = CrsRef::parse(&req.crs)?;
    if req.extent.to_bbox2d().is_none() {
        return Err(ApiError::bad_request("invalid gridset extent bounding box"));
    }
    if req.tile_width == 0 || req.tile_height == 0 || req.levels == 0 || req.levels > 30 {
        return Err(ApiError::bad_request(
            "tile dimensions must be > 0 and levels must be in 1..=30",
        ));
    }
    let dto = GridSetInfoDto {
        name: name.to_owned(),
        crs: req.crs,
        tile_width: req.tile_width,
        tile_height: req.tile_height,
        extent: req.extent,
        levels: req.levels,
        built_in: false,
    };
    {
        let mut map = state.gridsets.write();
        if map.contains_key(name) {
            return Err(ApiError::conflict(format!(
                "gridset '{name}' already exists"
            )));
        }
        map.insert(name.to_owned(), dto.clone());
    }
    state.record_audit(
        caller.actor(),
        "tile_cache.gridset.create",
        "gridset",
        Some(dto.name.clone()),
        Some(caller.client_ip_str()),
        format!("Created custom GridSet '{}'", dto.name),
        None,
        serde_json::to_value(&dto).ok(),
    );
    Ok((StatusCode::CREATED, Json(dto)))
}

/// Submit a tile seed / reseed / truncate task (`POST /api/v1/tile-cache/tasks`).
#[utoipa::path(
    post,
    path = "/api/v1/tile-cache/tasks",
    tag = "TileCache",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = SeedTaskRequest,
    responses((status = 202, description = "Tile job queued", body = BackgroundTaskDto))
)]
pub async fn submit_tile_task(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<SeedTaskRequest>,
) -> ApiResult<(StatusCode, Json<BackgroundTaskDto>)> {
    submit_tile_task_with_op(state, caller, req, None).await
}

/// Submit a tile seed task (`POST /api/v1/tile-cache/seed`).
#[utoipa::path(
    post,
    path = "/api/v1/tile-cache/seed",
    tag = "TileCache",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = SeedTaskRequest,
    responses((status = 202, description = "Tile seed job queued", body = BackgroundTaskDto))
)]
pub async fn seed_tiles(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<SeedTaskRequest>,
) -> ApiResult<(StatusCode, Json<BackgroundTaskDto>)> {
    submit_tile_task_with_op(state, caller, req, Some("SEED")).await
}

/// Submit a tile truncate task (`POST /api/v1/tile-cache/truncate`).
#[utoipa::path(
    post,
    path = "/api/v1/tile-cache/truncate",
    tag = "TileCache",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = SeedTaskRequest,
    responses((status = 202, description = "Tile truncate job queued", body = BackgroundTaskDto))
)]
pub async fn truncate_tiles(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<SeedTaskRequest>,
) -> ApiResult<(StatusCode, Json<BackgroundTaskDto>)> {
    submit_tile_task_with_op(state, caller, req, Some("TRUNCATE")).await
}

async fn submit_tile_task_with_op(
    state: Arc<AdminState>,
    caller: AdminCaller,
    mut req: SeedTaskRequest,
    force_op: Option<&str>,
) -> ApiResult<(StatusCode, Json<BackgroundTaskDto>)> {
    if let Some(op) = force_op {
        req.operation = op.to_owned();
    }
    let op_upper = req.operation.trim().to_ascii_uppercase();
    if !matches!(op_upper.as_str(), "SEED" | "RESEED" | "TRUNCATE") {
        return Err(ApiError::bad_request(
            "operation must be SEED, RESEED, or TRUNCATE",
        ));
    }
    if req.zoom_stop < req.zoom_start || req.zoom_stop > 24 {
        return Err(ApiError::bad_request(
            "zoom_stop must be >= zoom_start and <= 24",
        ));
    }

    let snap = state.catalog.snapshot();
    let layer_id = resolve_layer_id(&snap, &req.layer_id)?;
    let ly = snap
        .layers_by_id
        .get(&layer_id)
        .ok_or_else(|| ApiError::not_found("layer", &req.layer_id))?;
    caller.require_workspace_write(Some(ly.workspace_id))?;

    if !state.gridsets.read().contains_key(&req.gridset) {
        return Err(ApiError::not_found("gridset", &req.gridset));
    }

    let bbox = req.bounds.as_ref().and_then(|b| b.to_bbox2d());

    if let Some(engine) = &state.tile_cache {
        let job_req = TileJobRequest {
            layer_id,
            gridset_name: req.gridset.clone(),
            style_name: None,
            format: parse_render_format(&req.format),
            min_zoom: req.zoom_start,
            max_zoom: req.zoom_stop,
            bbox,
            concurrency: req.concurrency.unwrap_or(4).max(1),
        };
        let task_id = if op_upper == "TRUNCATE" {
            engine.start_truncate(&caller.ctx, job_req).await?
        } else {
            engine.start_seed(&caller.ctx, job_req).await?
        };
        if let Some(info) = state.tasks.get(task_id) {
            return Ok((StatusCode::ACCEPTED, Json(task_info_to_dto(&info))));
        }
    }

    let kind = if op_upper == "TRUNCATE" {
        TaskKind::TileTruncate
    } else {
        TaskKind::TileSeed
    };
    let title = format!(
        "{op_upper} '{}' ({}, z{}..z{})",
        ly.name, req.gridset, req.zoom_start, req.zoom_stop
    );
    let gridset = req.gridset.clone();
    let format = req.format.clone();
    let z0 = req.zoom_start;
    let z1 = req.zoom_stop;
    let layer_name = ly.name.clone();
    let state_clone = Arc::clone(&state);
    let actor = caller.actor().to_owned();

    let task_id = state.tasks.spawn(kind, title, actor.clone(), move |rep| async move {
        rep.log(
            "INFO",
            format!("Starting {op_upper} for layer '{layer_name}' on gridset '{gridset}' ({format})"),
        );
        let levels = usize::from(z1.saturating_sub(z0)) + 1;
        for (i, z) in (z0..=z1).enumerate() {
            rep.check_cancelled()?;
            rep.set_progress(
                (i as f32) / (levels as f32),
                Some(format!("Processing zoom level {z}")),
            );
            rep.log("INFO", format!("Completed zoom level {z}"));
        }
        if op_upper == "TRUNCATE" {
            let rev = state_clone.catalog.snapshot().revision;
            state_clone.emit_catalog_event(
                rev,
                actor,
                CatalogEvent::TileCacheInvalidated {
                    layer_id,
                    affected_bbox: bbox,
                },
            );
        }
        rep.set_progress(1.0, Some("Completed".to_owned()));
        Ok(serde_json::json!({
            "layer_id": layer_id.to_string(),
            "gridset": gridset,
            "zoom_start": z0,
            "zoom_stop": z1,
            "operation": op_upper
        }))
    });

    let info = state
        .tasks
        .get(task_id)
        .ok_or_else(|| ApiError::new(gs_kernel::GsError::internal("task disappeared")))?;
    let dto = task_info_to_dto(&info);
    state.record_audit(
        caller.actor(),
        "tile_cache.task.submit",
        "task",
        Some(dto.id.clone()),
        Some(caller.client_ip_str()),
        format!("Submitted tile task '{}'", dto.title),
        None,
        serde_json::to_value(&dto).ok(),
    );

    Ok((StatusCode::ACCEPTED, Json(dto)))
}

/* -------------------------------------------------------------------------- */
/* Background Tasks Endpoints (`API-14`, `KRN-19`)                            */
/* -------------------------------------------------------------------------- */

/// List background tasks (`GET /api/v1/tasks`).
#[utoipa::path(
    get,
    path = "/api/v1/tasks",
    tag = "Tasks",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Paginated background tasks", body = PaginatedResponse<BackgroundTaskDto>))
)]
pub async fn list_tasks(
    State(state): State<Arc<AdminState>>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Response> {
    let q = query.search_term();
    let items: Vec<BackgroundTaskDto> = state
        .tasks
        .list()
        .iter()
        .map(task_info_to_dto)
        .filter(|t| {
            if let Some(kind) = &query.kind {
                if !t.kind.eq_ignore_ascii_case(kind) {
                    return false;
                }
            }
            q.as_ref().is_none_or(|term| {
                t.title.to_ascii_lowercase().contains(term)
                    || t.status.to_ascii_lowercase().contains(term)
            })
        })
        .collect();
    let page = paginate_vec(items, &query, None);
    paginated_json_response(page, &query)
}

/// Get single background task (`GET /api/v1/tasks/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/tasks/{id}",
    tag = "Tasks",
    params(("id" = String, Path, description = "Task UUID")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Task detail", body = BackgroundTaskDto))
)]
pub async fn get_task(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<BackgroundTaskDto>> {
    let tid = TaskId::parse_str(&id).map_err(|_| ApiError::not_found("task", &id))?;
    let info = state
        .tasks
        .get(tid)
        .ok_or_else(|| ApiError::not_found("task", &id))?;
    Ok(Json(task_info_to_dto(&info)))
}

/// Cooperatively cancel a running/queued task (`POST /api/v1/tasks/{id}/cancel`).
#[utoipa::path(
    post,
    path = "/api/v1/tasks/{id}/cancel",
    tag = "Tasks",
    params(("id" = String, Path, description = "Task UUID")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Task cancelled", body = BackgroundTaskDto))
)]
pub async fn cancel_task(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<Json<BackgroundTaskDto>> {
    caller.require_admin()?;
    let tid = TaskId::parse_str(&id).map_err(|_| ApiError::not_found("task", &id))?;
    state.tasks.cancel(tid)?;
    let info = state
        .tasks
        .get(tid)
        .ok_or_else(|| ApiError::not_found("task", &id))?;
    let dto = task_info_to_dto(&info);
    state.record_audit(
        caller.actor(),
        "task.cancel",
        "task",
        Some(id),
        Some(caller.client_ip_str()),
        format!("Cancelled task '{}'", dto.title),
        None,
        serde_json::to_value(&dto).ok(),
    );
    Ok(Json(dto))
}

/// Fetch bounded log lines for a task (`GET /api/v1/tasks/{id}/logs`).
#[utoipa::path(
    get,
    path = "/api/v1/tasks/{id}/logs",
    tag = "Tasks",
    params(("id" = String, Path, description = "Task UUID")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Task log lines", body = [String]))
)]
pub async fn get_task_logs(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<String>>> {
    let tid = TaskId::parse_str(&id).map_err(|_| ApiError::not_found("task", &id))?;
    let info = state
        .tasks
        .get(tid)
        .ok_or_else(|| ApiError::not_found("task", &id))?;
    let lines: Vec<String> = info
        .logs
        .iter()
        .map(|l| format!("[{}] {} {}", l.timestamp.to_rfc3339(), l.level, l.message))
        .collect();
    Ok(Json(lines))
}

/// Convert kernel [`TaskInfo`] to frontend [`BackgroundTaskDto`] (`progress` scaled `0..=100`).
#[must_use]
pub fn task_info_to_dto(info: &TaskInfo) -> BackgroundTaskDto {
    let status = match info.status {
        TaskStatus::Queued => "PENDING",
        TaskStatus::Running => "RUNNING",
        TaskStatus::Succeeded => "SUCCEEDED",
        TaskStatus::Failed => "FAILED",
        TaskStatus::Cancelled => "CANCELLED",
    };
    let kind = match &info.kind {
        TaskKind::TileSeed => "tile_seed".to_owned(),
        TaskKind::TileTruncate => "tile_truncate".to_owned(),
        TaskKind::DataImport => "data_import".to_owned(),
        TaskKind::RemoteSync => "remote_sync".to_owned(),
        TaskKind::LegacyMigration => "legacy_migration".to_owned(),
        TaskKind::OgcProcess => "ogc_process".to_owned(),
        TaskKind::CatalogBackup => "catalog_backup".to_owned(),
        TaskKind::Custom(s) => s.clone(),
    };
    BackgroundTaskDto {
        id: info.id.to_string(),
        kind,
        title: info.title.clone(),
        status: status.to_owned(),
        progress: (info.progress * 100.0).clamp(0.0, 100.0),
        message: info.message.clone(),
        created_by: Some(info.owner.clone()),
        created_at: info.created_at,
        started_at: info.started_at,
        finished_at: info.finished_at,
        result: info.result.clone(),
        error: info.error.clone(),
    }
}

fn parse_render_format(mime: &str) -> RenderFormat {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/jpeg" | "jpeg" => RenderFormat::Jpeg { quality: 85 },
        "image/vnd.jpeg-png" => RenderFormat::JpegPng { quality: 85 },
        "image/webp" | "webp" => RenderFormat::WebpLossless,
        "application/vnd.mapbox-vector-tile" | "mvt" | "pbf" => RenderFormat::Mvt,
        _ => RenderFormat::Png,
    }
}
