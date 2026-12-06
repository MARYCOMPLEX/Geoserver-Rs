//! System status, module registry, metrics, reload/reset, health probes, and Prometheus `/metrics`
//! (`API-17`, `API-18`, `OBS-04`, `OBS-09`, `OBS-10`).

use crate::dto::{
    ComponentHealthDto, HealthResponseDto, MetricsSummaryDto, ModuleStatusDto, ReloadResponseDto,
    SetLogLevelRequest, SystemCountsDto, SystemStatusDto,
};
use crate::error::ApiResult;
use crate::security::AdminCaller;
use crate::state::{module_status_to_dto, AdminState};
use axum::extract::{Extension, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use gs_kernel::{CatalogEvent, HealthStatus, RuntimeMode};
use std::fmt::Write as _;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Kubernetes liveness probe (`GET /healthz`, `OBS-09`).
#[utoipa::path(
    get,
    path = "/healthz",
    tag = "System",
    responses((status = 200, description = "Process alive", body = HealthResponseDto))
)]
pub async fn healthz(State(state): State<Arc<AdminState>>) -> Json<HealthResponseDto> {
    let report = state.health.report();
    Json(HealthResponseDto {
        status: health_status_str(report.status).to_owned(),
        components: report
            .components
            .into_iter()
            .map(|c| ComponentHealthDto {
                name: c.name,
                status: health_status_str(c.status).to_owned(),
                detail: c.detail,
            })
            .collect(),
    })
}

/// Kubernetes readiness probe (`GET /readyz`, `OBS-09`).
#[utoipa::path(
    get,
    path = "/readyz",
    tag = "System",
    responses(
        (status = 200, description = "Ready to accept traffic", body = HealthResponseDto),
        (status = 503, description = "Not ready or shutting down", body = HealthResponseDto)
    )
)]
pub async fn readyz(State(state): State<Arc<AdminState>>) -> Response {
    let report = state.health.report();
    let shutting_down = state.shutdown.is_shutting_down();
    let ready = !shutting_down && report.status != HealthStatus::Unhealthy;
    let status_code = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let mut components: Vec<ComponentHealthDto> = report
        .components
        .into_iter()
        .map(|c| ComponentHealthDto {
            name: c.name,
            status: health_status_str(c.status).to_owned(),
            detail: c.detail,
        })
        .collect();
    if shutting_down {
        components.push(ComponentHealthDto {
            name: "shutdown".to_owned(),
            status: "unhealthy".to_owned(),
            detail: Some("graceful shutdown in progress".to_owned()),
        });
    }
    let body = HealthResponseDto {
        status: if ready {
            health_status_str(report.status).to_owned()
        } else {
            "unhealthy".to_owned()
        },
        components,
    };
    (status_code, Json(body)).into_response()
}

/// Prometheus text exposition endpoint (`GET /metrics`, `OBS-04`).
#[utoipa::path(
    get,
    path = "/metrics",
    tag = "System",
    responses((status = 200, description = "Prometheus exposition metrics", content_type = "text/plain; version=0.0.4"))
)]
pub async fn prometheus_metrics(State(state): State<Arc<AdminState>>) -> Response {
    let snap = state.catalog.snapshot();
    let total_reqs = state.metrics.total_requests.load(Ordering::Relaxed);
    let total_errs = state.metrics.total_errors.load(Ordering::Relaxed);
    let total_bytes = state.metrics.total_response_bytes.load(Ordering::Relaxed);
    let p50 = state.metrics.percentile(0.50);
    let p95 = state.metrics.percentile(0.95);
    let p99 = state.metrics.percentile(0.99);
    let uptime = state.started_at.elapsed().as_secs();
    let in_flight = state.shutdown.in_flight_count();

    let mut out = String::with_capacity(1024);
    let _ = writeln!(
        out,
        "# HELP geoserver_rs_uptime_seconds Server uptime in seconds."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_uptime_seconds counter");
    let _ = writeln!(out, "geoserver_rs_uptime_seconds {uptime}");

    let _ = writeln!(
        out,
        "# HELP geoserver_rs_http_requests_total Total HTTP requests handled."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_http_requests_total counter");
    let _ = writeln!(out, "geoserver_rs_http_requests_total {total_reqs}");
    for entry in &state.metrics.protocol_counts {
        let _ = writeln!(
            out,
            "geoserver_rs_protocol_requests_total{{protocol=\"{}\"}} {}",
            entry.key(),
            *entry.value()
        );
    }

    let _ = writeln!(
        out,
        "# HELP geoserver_rs_http_errors_total Total HTTP 5xx responses."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_http_errors_total counter");
    let _ = writeln!(out, "geoserver_rs_http_errors_total {total_errs}");

    let _ = writeln!(
        out,
        "# HELP geoserver_rs_http_response_bytes_total Total HTTP response bytes."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_http_response_bytes_total counter");
    let _ = writeln!(out, "geoserver_rs_http_response_bytes_total {total_bytes}");

    let _ = writeln!(
        out,
        "# HELP geoserver_rs_http_request_duration_ms HTTP request latency percentiles in ms."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_http_request_duration_ms gauge");
    let _ = writeln!(
        out,
        "geoserver_rs_http_request_duration_ms{{quantile=\"0.5\"}} {p50:.3}"
    );
    let _ = writeln!(
        out,
        "geoserver_rs_http_request_duration_ms{{quantile=\"0.95\"}} {p95:.3}"
    );
    let _ = writeln!(
        out,
        "geoserver_rs_http_request_duration_ms{{quantile=\"0.99\"}} {p99:.3}"
    );

    let _ = writeln!(
        out,
        "# HELP geoserver_rs_active_requests In-flight requests."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_active_requests gauge");
    let _ = writeln!(out, "geoserver_rs_active_requests {in_flight}");

    let _ = writeln!(
        out,
        "# HELP geoserver_rs_catalog_revision Current monotonic catalog revision."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_catalog_revision gauge");
    let _ = writeln!(out, "geoserver_rs_catalog_revision {}", snap.revision);

    let _ = writeln!(
        out,
        "# HELP geoserver_rs_catalog_entities Catalog entity counts by type."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_catalog_entities gauge");
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"workspaces\"}} {}",
        snap.workspaces_by_id.len()
    );
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"stores\"}} {}",
        snap.stores_by_id.len()
    );
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"layers\"}} {}",
        snap.layers_by_id.len()
    );
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"layer_groups\"}} {}",
        snap.layer_groups_by_id.len()
    );
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"styles\"}} {}",
        snap.styles_by_id.len()
    );

    let mut resp = (StatusCode::OK, out).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );
    resp
}

/// System overview status (`GET /api/v1/system/status`, `API-17`).
#[utoipa::path(
    get,
    path = "/api/v1/system/status",
    tag = "System",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "System status", body = SystemStatusDto))
)]
pub async fn system_status(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> Json<SystemStatusDto> {
    let snap = state.catalog.snapshot();
    let acl_count = state.acl_rules.read().len();
    let mode_str = match state.config.mode {
        RuntimeMode::DesktopLocal => "desktop_local",
        RuntimeMode::ServerHeadless => "server_headless",
    };
    Json(SystemStatusDto {
        product: "GeoServer-RS".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        git_sha: option_env!("GEOSERVER_RS_GIT_SHA").map(ToOwned::to_owned),
        build_time: option_env!("GEOSERVER_RS_BUILD_TIME").map(ToOwned::to_owned),
        mode: mode_str.to_owned(),
        safe_mode: state.config.safe_mode,
        catalog_backend: state.config.catalog_backend.clone(),
        catalog_revision: snap.revision,
        uptime_secs: state.started_at.elapsed().as_secs(),
        memory_rss_bytes: 0,
        active_requests: state.shutdown.in_flight_count(),
        principal: Some(caller.ctx.principal.username.clone()),
        enabled_features: vec![
            "admin-api-v1".to_owned(),
            "openapi-3.1".to_owned(),
            "spatial-acl".to_owned(),
            "atomic-sync".to_owned(),
            "zero-copy-local-import".to_owned(),
        ],
        counts: SystemCountsDto {
            workspaces: snap.workspaces_by_id.len(),
            stores: snap.stores_by_id.len(),
            layers: snap.layers_by_id.len(),
            layer_groups: snap.layer_groups_by_id.len(),
            styles: snap.styles_by_id.len(),
            acl_rules: acl_count,
        },
    })
}

/// List registered server modules (`GET /api/v1/system/modules`, `API-17`).
#[utoipa::path(
    get,
    path = "/api/v1/system/modules",
    tag = "System",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Registered modules", body = [ModuleStatusDto]))
)]
pub async fn system_modules(State(state): State<Arc<AdminState>>) -> Json<Vec<ModuleStatusDto>> {
    let list = state
        .modules
        .list()
        .iter()
        .map(module_status_to_dto)
        .collect();
    Json(list)
}

/// JSON metrics summary (`GET /api/v1/system/metrics` and `/api/v1/system/metrics-summary`, `API-17`).
#[utoipa::path(
    get,
    path = "/api/v1/system/metrics-summary",
    tag = "System",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Runtime metrics summary", body = MetricsSummaryDto))
)]
pub async fn system_metrics(State(state): State<Arc<AdminState>>) -> Json<MetricsSummaryDto> {
    Json(state.metrics_summary())
}

/// Reload catalog snapshot from persistence repository (`POST /api/v1/system/reload`, `API-18`).
#[utoipa::path(
    post,
    path = "/api/v1/system/reload",
    tag = "System",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Catalog reloaded", body = ReloadResponseDto))
)]
pub async fn system_reload(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<ReloadResponseDto>> {
    caller.require_admin()?;
    let reloaded = state.catalog.repository().load_full_snapshot().await?;
    let rev = reloaded.revision;
    state.catalog.swap_snapshot(reloaded);
    state.sync_compiled_acl_index();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::CatalogReloaded { revision: rev },
    );
    state.record_audit(
        caller.actor(),
        "system.reload",
        "catalog",
        None,
        Some(caller.client_ip_str()),
        format!("Reloaded catalog snapshot at revision {rev}"),
        None,
        Some(serde_json::json!({ "revision": rev })),
    );
    state.emit_log(
        "INFO",
        "gs_admin_api::system",
        format!("Catalog reloaded at revision {rev}"),
    );
    Ok(Json(ReloadResponseDto { revision: rev }))
}

/// Reset runtime caches (`POST /api/v1/system/reset` and `/api/v1/system/reset-caches`, `API-18`).
#[utoipa::path(
    post,
    path = "/api/v1/system/reset",
    tag = "System",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "Caches reset"))
)]
pub async fn system_reset_caches(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<StatusCode> {
    caller.require_admin()?;
    state.idempotency.clear();
    if let Some(tile_cache) = &state.tile_cache {
        let snap = state.catalog.snapshot();
        for layer_id in snap.layers_by_id.keys() {
            let _ = tile_cache.invalidate_bbox(*layer_id, None).await;
        }
    }
    state.record_audit(
        caller.actor(),
        "system.reset_caches",
        "system",
        None,
        Some(caller.client_ip_str()),
        "Cleared runtime caches and invalidated tile caches",
        None,
        None,
    );
    state.emit_log("INFO", "gs_admin_api::system", "Runtime caches reset");
    Ok(StatusCode::NO_CONTENT)
}

/// Dynamically update runtime log filter level (`PUT /api/v1/system/log-level`, `API-17`, `CFG-09`).
#[utoipa::path(
    put,
    path = "/api/v1/system/log-level",
    tag = "System",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = SetLogLevelRequest,
    responses((status = 204, description = "Log level updated"))
)]
pub async fn set_log_level(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<SetLogLevelRequest>,
) -> ApiResult<StatusCode> {
    caller.require_admin()?;
    let filter = req.filter.trim();
    if filter.is_empty() || filter.len() > 256 {
        return Err(crate::error::ApiError::bad_request(
            "log filter must be 1..=256 characters",
        ));
    }
    let prev = {
        let mut guard = state.log_level.write();
        let old = guard.clone();
        *guard = filter.to_owned();
        old
    };
    state.record_audit(
        caller.actor(),
        "system.set_log_level",
        "settings",
        None,
        Some(caller.client_ip_str()),
        format!("Updated log level from '{prev}' to '{filter}'"),
        Some(serde_json::json!({ "filter": prev })),
        Some(serde_json::json!({ "filter": filter })),
    );
    state.emit_log(
        "INFO",
        "gs_admin_api::system",
        format!("Log filter updated to '{filter}'"),
    );
    Ok(StatusCode::NO_CONTENT)
}

fn health_status_str(status: HealthStatus) -> &'static str {
    match status {
        HealthStatus::Healthy => "healthy",
        HealthStatus::Degraded => "degraded",
        HealthStatus::Unhealthy => "unhealthy",
    }
}
