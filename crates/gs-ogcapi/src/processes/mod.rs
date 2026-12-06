//! OGC API - Processes Part 1 registry, job lifecycle, resource limits, and HTTP handlers (`OAP-01`..`OAP-08`).
//!
//! Endpoints:
//! - `/`, `/conformance`, `/api`
//! - `/processes` (`GET`)
//! - `/processes/{processId}` (`GET`)
//! - `/processes/{processId}/execution` (`POST`, sync + async via `BackgroundTaskRegistry`)
//! - `/jobs` (`GET`)
//! - `/jobs/{jobId}` (`GET`, `DELETE` dismiss)
//! - `/jobs/{jobId}/results` (`GET`)

pub mod builtins;
pub mod input_resolver;

use crate::common::collections::resolve_workspace_scope;
use crate::common::links::{link, pagination_links, self_and_alternate_links};
use crate::common::negotiation::{negotiate_format, ResponseFormat};
use crate::common::problem::{OgcApiError, OgcApiResult};
use crate::common::{
    api_root_href, build_request_context, handle_conformance, handle_landing_page, handle_openapi,
    html_response, json_response,
};
use crate::features::FormatQuery;
use crate::processes::builtins::build_builtin_processes;
use crate::processes::input_resolver::ProcessRuntimeEnv;
use crate::state::{OgcApiAppState, StoreResolver};
use crate::{OgcApiKind, OgcProcess, ProcessDescriptor};
use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use dashmap::DashMap;
use gs_catalog::CatalogEngine;
use gs_crs::CrsRegistry;
use gs_kernel::{
    BackgroundTaskRegistry, GsError, RequestContext, TaskId, TaskInfo, TaskKind, TaskStatus,
};
use minijinja::context;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// Configurable resource limits for OGC API - Processes execution (`OAP-06`, `OAP-07`).
#[derive(Debug, Clone)]
pub struct ProcessLimits {
    /// Maximum incoming execution JSON request body size in bytes.
    pub max_input_bytes: usize,
    /// Maximum number of vector features accepted per process input.
    pub max_features: usize,
    /// Maximum number of raster pixels accepted per process input.
    pub max_raster_pixels: usize,
    /// Maximum wall-clock execution duration per process invocation.
    pub max_execution_secs: u64,
    /// Maximum concurrent sync + async process executions.
    pub max_concurrent_jobs: usize,
    /// Completed job result TTL in seconds before eligible for expiration pruning (`OAP-07`).
    pub result_ttl_secs: u64,
}

impl Default for ProcessLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 16 * 1024 * 1024,
            max_features: 100_000,
            max_raster_pixels: 16_000_000,
            max_execution_secs: 300,
            max_concurrent_jobs: 16,
            result_ttl_secs: 3600,
        }
    }
}

/// Additional OGC API Processes metadata associated with a [`TaskId`] in [`BackgroundTaskRegistry`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessJobMeta {
    pub job_id: TaskId,
    pub process_id: String,
    pub owner: String,
    pub dismissed: bool,
    pub expires_at: DateTime<Utc>,
}

/// Pluggable registry of [`OgcProcess`] operators with concurrency control and job tracking (`OAP-06`..`OAP-08`).
pub struct ProcessRegistry {
    processes: DashMap<String, Arc<dyn OgcProcess>>,
    jobs: DashMap<TaskId, ProcessJobMeta>,
    concurrency: Arc<Semaphore>,
    limits: ProcessLimits,
}

impl std::fmt::Debug for ProcessRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut ids: Vec<String> = self.processes.iter().map(|e| e.key().clone()).collect();
        ids.sort();
        f.debug_struct("ProcessRegistry")
            .field("processes", &ids)
            .field("tracked_jobs", &self.jobs.len())
            .field("limits", &self.limits)
            .finish()
    }
}

impl ProcessRegistry {
    /// Construct an empty registry with custom [`ProcessLimits`].
    #[must_use]
    pub fn new(limits: ProcessLimits) -> Self {
        let permits = limits.max_concurrent_jobs.max(1);
        Self {
            processes: DashMap::new(),
            jobs: DashMap::new(),
            concurrency: Arc::new(Semaphore::new(permits)),
            limits,
        }
    }

    /// Construct a registry pre-populated with all 12 built-in spatial processes (`OAP-04`).
    #[must_use]
    pub fn with_builtin_processes(
        limits: ProcessLimits,
        catalog: Arc<CatalogEngine>,
        stores: Arc<dyn StoreResolver>,
        crs_registry: Option<Arc<dyn CrsRegistry>>,
    ) -> Self {
        let reg = Self::new(limits.clone());
        let env = ProcessRuntimeEnv {
            catalog,
            stores,
            crs_registry,
            max_features: limits.max_features,
            max_raster_pixels: limits.max_raster_pixels,
        };
        for proc in build_builtin_processes(env) {
            reg.register(proc);
        }
        reg
    }

    /// Register or replace a pluggable [`OgcProcess`] implementation (`OAP-08`).
    pub fn register(&self, process: Arc<dyn OgcProcess>) {
        let id = process.descriptor().id;
        self.processes.insert(id, process);
    }

    /// Look up a registered process by ID.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Arc<dyn OgcProcess>> {
        self.processes.get(id).map(|e| Arc::clone(e.value()))
    }

    /// List all registered process descriptors sorted by `id`.
    #[must_use]
    pub fn list_descriptors(&self) -> Vec<ProcessDescriptor> {
        let mut out: Vec<ProcessDescriptor> = self
            .processes
            .iter()
            .map(|e| e.value().descriptor())
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Borrow configured [`ProcessLimits`].
    #[must_use]
    pub fn limits(&self) -> &ProcessLimits {
        &self.limits
    }

    /// Prune expired completed/dismissed jobs older than their TTL (`OAP-07`).
    pub fn prune_expired(&self, tasks: &BackgroundTaskRegistry) -> usize {
        let now = Utc::now();
        let expired: Vec<TaskId> = self
            .jobs
            .iter()
            .filter_map(|entry| {
                let meta = entry.value();
                if meta.expires_at <= now {
                    if let Some(info) = tasks.get(meta.job_id) {
                        if info.status.is_terminal() {
                            return Some(meta.job_id);
                        }
                    } else {
                        return Some(meta.job_id);
                    }
                }
                None
            })
            .collect();
        let count = expired.len();
        for id in expired {
            self.jobs.remove(&id);
        }
        let cutoff = now - ChronoDuration::seconds(self.limits.result_ttl_secs as i64);
        tasks.prune_completed_before(cutoff);
        count
    }
}

/// Query parameters for `/processes/{id}/execution`.
#[derive(Debug, Default, Deserialize)]
pub struct ExecuteQuery {
    pub mode: Option<String>,
    pub f: Option<String>,
}

/// Query parameters for `/jobs` listing.
#[derive(Debug, Default, Deserialize)]
pub struct JobsQuery {
    pub f: Option<String>,
    pub limit: Option<u64>,
    pub offset: Option<u64>,
    #[serde(rename = "processID")]
    pub process_id: Option<String>,
    pub status: Option<String>,
}

// ---------------------------------------------------------------------------
// Landing / Conformance / OpenAPI
// ---------------------------------------------------------------------------

pub async fn landing_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let ctx = build_request_context(ctx.map(|e| e.0), None);
    handle_landing_page(
        &state,
        &ctx,
        &headers,
        q.f.as_deref(),
        None,
        OgcApiKind::Processes,
    )
}

pub async fn landing_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, Some(&ws))?;
    let ctx = build_request_context(ctx.map(|e| e.0), scope.as_deref());
    handle_landing_page(
        &state,
        &ctx,
        &headers,
        q.f.as_deref(),
        Some(&ws),
        OgcApiKind::Processes,
    )
}

pub async fn conformance_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let ctx = build_request_context(ctx.map(|e| e.0), None);
    handle_conformance(
        &state,
        &ctx,
        &headers,
        q.f.as_deref(),
        None,
        OgcApiKind::Processes,
    )
}

pub async fn conformance_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, Some(&ws))?;
    let ctx = build_request_context(ctx.map(|e| e.0), scope.as_deref());
    handle_conformance(
        &state,
        &ctx,
        &headers,
        q.f.as_deref(),
        Some(&ws),
        OgcApiKind::Processes,
    )
}

pub async fn openapi_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let ctx = build_request_context(ctx.map(|e| e.0), None);
    handle_openapi(
        &state,
        &ctx,
        &headers,
        q.f.as_deref(),
        None,
        OgcApiKind::Processes,
    )
}

pub async fn openapi_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, Some(&ws))?;
    let ctx = build_request_context(ctx.map(|e| e.0), scope.as_deref());
    handle_openapi(
        &state,
        &ctx,
        &headers,
        q.f.as_deref(),
        Some(&ws),
        OgcApiKind::Processes,
    )
}

// ---------------------------------------------------------------------------
// `/processes` & `/processes/{processId}` (`OAP-01`)
// ---------------------------------------------------------------------------

pub async fn list_processes_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_processes_impl(&state, None, &headers, q.f.as_deref(), ctx.map(|e| e.0))
}

pub async fn list_processes_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_processes_impl(
        &state,
        Some(&ws),
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn list_processes_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    headers: &HeaderMap,
    f_param: Option<&str>,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[ResponseFormat::Json, ResponseFormat::Html],
    )?;
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Processes);

    let summaries: Vec<Value> = state
        .processes
        .list_descriptors()
        .into_iter()
        .map(|d| serialize_process_summary(&root, &d))
        .collect();

    let payload = json!({
        "processes": summaries,
        "links": self_and_alternate_links(
            &format!("{root}/processes"),
            &[],
            fmt,
            &[ResponseFormat::Json, ResponseFormat::Html],
            "Spatial Processes"
        )
    });

    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "processes.html",
            context! {
                page_title => "Spatial Processes",
                api_name => "OGC API - Processes",
                root_href => root,
                processes => summaries,
            },
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(
            StatusCode::OK,
            ResponseFormat::Json,
            &payload,
            state,
            &ctx,
            &[],
        )
    }
}

pub async fn get_process_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(process_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_process_impl(
        &state,
        None,
        &process_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_process_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, process_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_process_impl(
        &state,
        Some(&ws),
        &process_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn get_process_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    process_id: &str,
    headers: &HeaderMap,
    f_param: Option<&str>,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[ResponseFormat::Json, ResponseFormat::Html],
    )?;
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let proc = state
        .processes
        .get(process_id)
        .ok_or_else(|| GsError::not_found("process", process_id))?;
    let desc = proc.descriptor();
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Processes);
    let doc = serialize_process_description(&root, &desc);

    if fmt == ResponseFormat::Html {
        let pretty_json = serde_json::to_string_pretty(&doc).unwrap_or_default();
        let html = state.html.render(
            "process_detail.html",
            context! {
                page_title => format!("Process: {}", desc.title),
                api_name => "OGC API - Processes",
                root_href => root,
                id => desc.id,
                title => desc.title,
                version => desc.version,
                description => desc.description,
                pretty_json => pretty_json,
            },
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &doc, state, &ctx, &[])
    }
}

fn serialize_process_summary(root: &str, desc: &ProcessDescriptor) -> Value {
    let href = format!("{root}/processes/{}", desc.id);
    let mut job_control = vec!["sync-execute"];
    if desc.supports_async {
        job_control.push("async-execute");
        job_control.push("dismiss");
    }
    json!({
        "id": desc.id,
        "version": desc.version,
        "title": desc.title,
        "description": desc.description,
        "jobControlOptions": job_control,
        "outputTransmission": ["value"],
        "links": [
            link(format!("{href}?f=json"), "self", Some(ResponseFormat::Json.media_type()), Some(&desc.title)),
            link(format!("{href}?f=html"), "alternate", Some(ResponseFormat::Html.media_type()), Some(format!("{} (HTML)", desc.title))),
            link(format!("{href}/execution"), "http://www.opengis.net/def/rel/ogc/1.0/execute", Some(ResponseFormat::Json.media_type()), Some("Execute process")),
        ]
    })
}

fn serialize_process_description(root: &str, desc: &ProcessDescriptor) -> Value {
    let mut doc = serialize_process_summary(root, desc);
    doc["inputs"] = desc.inputs_schema.clone();
    doc["outputs"] = desc.outputs_schema.clone();
    doc
}

// ---------------------------------------------------------------------------
// `POST /processes/{processId}/execution` (Sync & Async) (`OAP-02`, `OAP-06`)
// ---------------------------------------------------------------------------

pub async fn execute_process_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(process_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<ExecuteQuery>,
    ctx: Option<Extension<RequestContext>>,
    body: Bytes,
) -> OgcApiResult<Response> {
    execute_process_impl(
        &state,
        None,
        &process_id,
        &headers,
        &q,
        body,
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn execute_process_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, process_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<ExecuteQuery>,
    ctx: Option<Extension<RequestContext>>,
    body: Bytes,
) -> OgcApiResult<Response> {
    execute_process_impl(
        &state,
        Some(&ws),
        &process_id,
        &headers,
        &q,
        body,
        ctx.map(|e| e.0),
    )
    .await
}

async fn execute_process_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    process_id: &str,
    headers: &HeaderMap,
    q: &ExecuteQuery,
    body: Bytes,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    // Enforce input payload byte ceiling (`OAP-06`).
    let max_bytes = state.processes.limits().max_input_bytes;
    if body.len() > max_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_bytes as u64,
        }
        .into());
    }

    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());

    let proc = state
        .processes
        .get(process_id)
        .ok_or_else(|| GsError::not_found("process", process_id))?;
    let desc = proc.descriptor();

    let payload: Value = if body.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&body).map_err(|e| {
            GsError::invalid_param("body", format!("invalid JSON execution request: {e}"))
        })?
    };

    let inputs = payload
        .get("inputs")
        .cloned()
        .unwrap_or_else(|| payload.clone());

    let prefer_async = headers
        .get("prefer")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|p| p.to_ascii_lowercase().contains("respond-async"))
        || q.mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("async"))
        || payload
            .get("mode")
            .and_then(Value::as_str)
            .is_some_and(|m| m.eq_ignore_ascii_case("async"));

    // Acquire bounded concurrency permit (`OAP-06`).
    let permit = Arc::clone(&state.processes.concurrency)
        .try_acquire_owned()
        .map_err(|_| GsError::RateLimited {
            message: format!(
                "maximum concurrent process executions ({}) reached",
                state.processes.limits().max_concurrent_jobs
            ),
        })?;

    let timeout = Duration::from_secs(state.processes.limits().max_execution_secs.max(1));

    if prefer_async && desc.supports_async {
        let root = api_root_href(state, &ctx, ws, OgcApiKind::Processes);
        let owner = ctx.principal.username.clone();
        let pid_owned = desc.id.clone();
        let proc_clone = Arc::clone(&proc);
        let ctx_clone = ctx.clone();

        let job_id = state.tasks.spawn(
            TaskKind::OgcProcess,
            format!("OGC Process: {}", desc.id),
            owner.clone(),
            move |reporter| async move {
                let _permit = permit;
                reporter.log("INFO", format!("starting process '{}'", pid_owned));
                reporter.set_progress(0.1, Some("executing".to_owned()));

                let exec_ctx = ctx_clone.with_cancel_token(reporter.cancel_token().clone());
                let res = tokio::time::timeout(timeout, proc_clone.execute(&exec_ctx, inputs))
                    .await
                    .map_err(|_| GsError::Timeout {
                        message: format!(
                            "process '{}' exceeded timeout of {}s",
                            pid_owned,
                            timeout.as_secs()
                        ),
                    })??;

                reporter.check_cancelled()?;
                reporter.set_progress(1.0, Some("completed".to_owned()));
                reporter.log("INFO", format!("process '{}' completed", pid_owned));
                Ok(res)
            },
        );

        let ttl = ChronoDuration::seconds(state.processes.limits().result_ttl_secs as i64);
        let meta = ProcessJobMeta {
            job_id,
            process_id: desc.id.clone(),
            owner,
            dismissed: false,
            expires_at: Utc::now() + ttl,
        };
        state.processes.jobs.insert(job_id, meta.clone());

        let status_info = match state.tasks.get(job_id) {
            Some(task) => build_status_info(&root, &task, &meta),
            None => json!({
                "jobID": job_id.to_string(),
                "processID": desc.id,
                "type": "process",
                "status": "accepted",
                "progress": 0,
                "created": Utc::now().to_rfc3339(),
                "links": [
                    link(format!("{root}/jobs/{job_id}"), "self", Some(ResponseFormat::Json.media_type()), Some("Job status"))
                ]
            }),
        };

        let location = format!("{root}/jobs/{job_id}");
        return json_response(
            StatusCode::CREATED,
            ResponseFormat::Json,
            &status_info,
            state,
            &ctx,
            &[
                ("location", location),
                ("preference-applied", "respond-async".to_owned()),
            ],
        );
    }

    // Synchronous execution (`OAP-02`)
    let result = tokio::time::timeout(timeout, proc.execute(&ctx, inputs))
        .await
        .map_err(|_| GsError::Timeout {
            message: format!(
                "process '{}' exceeded timeout of {}s",
                desc.id,
                timeout.as_secs()
            ),
        })??;
    drop(permit);

    json_response(
        StatusCode::OK,
        ResponseFormat::Json,
        &result,
        state,
        &ctx,
        &[],
    )
}

// ---------------------------------------------------------------------------
// `/jobs`, `/jobs/{jobId}`, `/jobs/{jobId}/results`, `DELETE /jobs/{jobId}` (`OAP-02`)
// ---------------------------------------------------------------------------

pub async fn list_jobs_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<JobsQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_jobs_impl(&state, None, &headers, &q, ctx.map(|e| e.0))
}

pub async fn list_jobs_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<JobsQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_jobs_impl(&state, Some(&ws), &headers, &q, ctx.map(|e| e.0))
}

fn list_jobs_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    headers: &HeaderMap,
    q: &JobsQuery,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        q.f.as_deref(),
        &[ResponseFormat::Json, ResponseFormat::Html],
    )?;
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Processes);

    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    let offset = q.offset.unwrap_or(0);

    let mut items = Vec::new();
    for task in state.tasks.list() {
        if task.kind != TaskKind::OgcProcess {
            continue;
        }
        let Some(meta) = state
            .processes
            .jobs
            .get(&task.id)
            .map(|e| e.value().clone())
        else {
            continue;
        };
        if let Some(ref pid_filter) = q.process_id {
            if &meta.process_id != pid_filter {
                continue;
            }
        }
        let status_str = ogc_job_status(&task, &meta);
        if let Some(ref st_filter) = q.status {
            if !status_str.eq_ignore_ascii_case(st_filter) {
                continue;
            }
        }
        items.push(build_status_info(&root, &task, &meta));
    }

    let total = items.len() as u64;
    let page: Vec<Value> = items
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect();

    let jobs_href = format!("{root}/jobs");
    let mut links = self_and_alternate_links(
        &jobs_href,
        &[],
        fmt,
        &[ResponseFormat::Json, ResponseFormat::Html],
        "Jobs",
    );
    links.extend(pagination_links(
        &jobs_href,
        &[],
        fmt,
        offset,
        limit,
        page.len() as u64,
        Some(total),
    ));

    let payload = json!({
        "jobs": page,
        "links": links,
    });

    if fmt == ResponseFormat::Html {
        let rows: Vec<Value> = page
            .iter()
            .map(|j| {
                let id = j["jobID"].as_str().unwrap_or("");
                json!({
                    "jobID": id,
                    "href": format!("{jobs_href}/{id}?f=html"),
                    "processID": j["processID"],
                    "status": j["status"],
                    "progress": j["progress"],
                    "created": j["created"],
                })
            })
            .collect();
        let html = state.html.render(
            "jobs.html",
            context! {
                page_title => "Process Jobs",
                api_name => "OGC API - Processes",
                root_href => root,
                jobs => rows,
            },
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(
            StatusCode::OK,
            ResponseFormat::Json,
            &payload,
            state,
            &ctx,
            &[],
        )
    }
}

pub async fn get_job_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_job_impl(
        &state,
        None,
        &job_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_job_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, job_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_job_impl(
        &state,
        Some(&ws),
        &job_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn get_job_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    job_id_raw: &str,
    headers: &HeaderMap,
    f_param: Option<&str>,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[ResponseFormat::Json, ResponseFormat::Html],
    )?;
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());

    let task_id =
        TaskId::parse_str(job_id_raw).map_err(|_| GsError::not_found("job", job_id_raw))?;
    let meta = state
        .processes
        .jobs
        .get(&task_id)
        .map(|e| e.value().clone())
        .ok_or_else(|| GsError::not_found("job", job_id_raw))?;
    let task = state
        .tasks
        .get(task_id)
        .ok_or_else(|| GsError::not_found("job", job_id_raw))?;

    let root = api_root_href(state, &ctx, ws, OgcApiKind::Processes);
    let doc = build_status_info(&root, &task, &meta);

    if fmt == ResponseFormat::Html {
        let pretty_json = serde_json::to_string_pretty(&doc).unwrap_or_default();
        let html = state.html.render(
            "job_detail.html",
            context! {
                page_title => format!("Job {job_id_raw}"),
                api_name => "OGC API - Processes",
                root_href => root,
                job_id => job_id_raw,
                process_id => meta.process_id,
                status => ogc_job_status(&task, &meta),
                progress => (task.progress * 100.0).round() as u32,
                pretty_json => pretty_json,
                links => doc["links"],
            },
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &doc, state, &ctx, &[])
    }
}

pub async fn get_job_results_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(job_id): Path<String>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_job_results_impl(&state, None, &job_id, ctx.map(|e| e.0))
}

pub async fn get_job_results_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, job_id)): Path<(String, String)>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_job_results_impl(&state, Some(&ws), &job_id, ctx.map(|e| e.0))
}

fn get_job_results_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    job_id_raw: &str,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());

    let task_id =
        TaskId::parse_str(job_id_raw).map_err(|_| GsError::not_found("job", job_id_raw))?;
    let meta = state
        .processes
        .jobs
        .get(&task_id)
        .map(|e| e.value().clone())
        .ok_or_else(|| GsError::not_found("job", job_id_raw))?;
    let task = state
        .tasks
        .get(task_id)
        .ok_or_else(|| GsError::not_found("job", job_id_raw))?;

    if meta.dismissed || task.status == TaskStatus::Cancelled {
        return Err(GsError::not_found("job_results", job_id_raw).into());
    }
    match task.status {
        TaskStatus::Succeeded => {
            let res = task.result.unwrap_or(Value::Null);
            json_response(StatusCode::OK, ResponseFormat::Json, &res, state, &ctx, &[])
        }
        TaskStatus::Failed => Err(OgcApiError::new(GsError::internal(
            task.error
                .unwrap_or_else(|| "process execution failed".to_owned()),
        ))),
        TaskStatus::Queued | TaskStatus::Running => Err(OgcApiError::new(GsError::not_found(
            "job_results",
            format!("results for job '{job_id_raw}' are not ready yet"),
        ))),
        TaskStatus::Cancelled => Err(GsError::not_found("job_results", job_id_raw).into()),
    }
}

pub async fn dismiss_job_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(job_id): Path<String>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    dismiss_job_impl(&state, None, &job_id, ctx.map(|e| e.0))
}

pub async fn dismiss_job_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, job_id)): Path<(String, String)>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    dismiss_job_impl(&state, Some(&ws), &job_id, ctx.map(|e| e.0))
}

fn dismiss_job_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    job_id_raw: &str,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());

    let task_id =
        TaskId::parse_str(job_id_raw).map_err(|_| GsError::not_found("job", job_id_raw))?;
    let mut meta_entry = state
        .processes
        .jobs
        .get_mut(&task_id)
        .ok_or_else(|| GsError::not_found("job", job_id_raw))?;
    meta_entry.dismissed = true;
    let meta = meta_entry.clone();
    drop(meta_entry);

    let _ = state.tasks.cancel(task_id);
    let task = state
        .tasks
        .get(task_id)
        .ok_or_else(|| GsError::not_found("job", job_id_raw))?;

    let root = api_root_href(state, &ctx, ws, OgcApiKind::Processes);
    let doc = build_status_info(&root, &task, &meta);
    json_response(StatusCode::OK, ResponseFormat::Json, &doc, state, &ctx, &[])
}

fn ogc_job_status(task: &TaskInfo, meta: &ProcessJobMeta) -> &'static str {
    if meta.dismissed || task.status == TaskStatus::Cancelled {
        return "dismissed";
    }
    match task.status {
        TaskStatus::Queued => "accepted",
        TaskStatus::Running => "running",
        TaskStatus::Succeeded => "successful",
        TaskStatus::Failed => "failed",
        TaskStatus::Cancelled => "dismissed",
    }
}

fn build_status_info(root: &str, task: &TaskInfo, meta: &ProcessJobMeta) -> Value {
    let status = ogc_job_status(task, meta);
    let job_href = format!("{root}/jobs/{}", task.id);
    let mut links = vec![link(
        &job_href,
        "self",
        Some(ResponseFormat::Json.media_type()),
        Some("Job status"),
    )];
    if status == "successful" {
        links.push(link(
            format!("{job_href}/results"),
            "http://www.opengis.net/def/rel/ogc/1.0/results",
            Some(ResponseFormat::Json.media_type()),
            Some("Job results"),
        ));
    }

    let mut obj = json!({
        "jobID": task.id.to_string(),
        "processID": meta.process_id,
        "type": "process",
        "status": status,
        "message": task.error.clone().or_else(|| task.message.clone()),
        "created": task.created_at.to_rfc3339(),
        "progress": (task.progress.clamp(0.0, 1.0) * 100.0).round() as u32,
        "links": links,
    });
    if let Some(started) = task.started_at {
        obj["started"] = json!(started.to_rfc3339());
    }
    if let Some(finished) = task.finished_at {
        obj["finished"] = json!(finished.to_rfc3339());
    }
    obj
}
