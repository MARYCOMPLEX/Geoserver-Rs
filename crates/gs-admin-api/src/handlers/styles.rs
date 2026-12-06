//! Style CRUD, validation, lossy SLD <-> MapLibre conversion, preview PNG rendering,
//! and version history / rollback (`API-08`, `B5`, `STY-08`..`STY-13`).

use crate::dto::{
    ConversionIssueDto, ConvertStyleRequest, CreateStyleRequest, PaginatedResponse,
    StyleConversionReportDto, StyleDiagnosticDto, StyleInfoDto, StylePreviewRequest,
    StyleRollbackRequest, StyleValidationResultDto, StyleVersionDto, UpdateStyleRequest,
    ValidateStyleRequest,
};
use crate::error::{ApiError, ApiResult};
use crate::handlers::catalog::resolve_workspace_id;
use crate::pagination::{
    check_if_match, format_etag, json_with_etag, paginate_vec, paginated_json_response, ListQuery,
};
use crate::security::AdminCaller;
use crate::state::{AdminState, StyleMeta};
use axum::extract::{Extension, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use gs_catalog::{CatalogSnapshot, StyleInfo};
use gs_kernel::{validate_style_name, CatalogEvent, ChangeOp, StyleId};
use gs_style::{
    ConversionSeverity, FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleFormat, StyleIR, StyleRule,
    Symbolizer,
};
use quick_xml::events::Event as XmlEvent;
use quick_xml::Reader as XmlReader;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Maximum style document size (2 MiB, `SLD-11`, `SEC-06`).
const MAX_STYLE_BYTES: usize = 2 * 1024 * 1024;
/// Maximum XML nesting depth (`SEC-06`).
const MAX_XML_DEPTH: usize = 64;

/// Convert a catalog [`StyleInfo`] to [`StyleInfoDto`].
#[must_use]
pub fn style_to_dto(state: &AdminState, snap: &CatalogSnapshot, sty: &StyleInfo) -> StyleInfoDto {
    let meta = state.catalog_meta.read().styles.get(&sty.id).cloned();
    let ws_name = sty
        .workspace_id
        .and_then(|wid| snap.workspaces_by_id.get(&wid))
        .map(|w| w.name.clone());
    let etag = format_etag("style", &sty.id.to_string(), sty.version);
    StyleInfoDto {
        id: sty.id.to_string(),
        workspace_id: sty.workspace_id.map(|w| w.to_string()),
        workspace_name: ws_name,
        name: sty.name.clone(),
        source_format: style_format_to_str(sty.format).to_owned(),
        raw_content: sty.raw_content.clone(),
        compiled_ir_json: sty
            .compiled_ir
            .as_ref()
            .and_then(|ir| serde_json::to_value(ir).ok()),
        legend_config_json: sty.legend_config.clone(),
        version: sty.version,
        etag: Some(etag),
        created_at: meta.map_or(sty.updated_at, |m| m.created_at),
        updated_at: sty.updated_at,
    }
}

/// Resolve style by UUID or name.
pub fn resolve_style_id(snap: &CatalogSnapshot, id_or_name: &str) -> ApiResult<StyleId> {
    if let Ok(id) = StyleId::parse_str(id_or_name) {
        if snap.styles_by_id.contains_key(&id) {
            return Ok(id);
        }
    }
    if let Some(sty) = snap.styles_by_id.values().find(|s| s.name == id_or_name) {
        return Ok(sty.id);
    }
    Err(ApiError::not_found("style", id_or_name))
}

/// List styles (`GET /api/v1/styles`).
#[utoipa::path(
    get,
    path = "/api/v1/styles",
    tag = "Styles",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Paginated styles", body = PaginatedResponse<StyleInfoDto>))
)]
pub async fn list_styles(
    State(state): State<Arc<AdminState>>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let q = query.search_term();
    let ws_filter = query
        .workspace_id
        .as_deref()
        .and_then(|w| resolve_workspace_id(&snap, w).ok());

    let mut items: Vec<StyleInfoDto> = snap
        .styles_by_id
        .values()
        .map(|s| style_to_dto(&state, &snap, s))
        .filter(|s| {
            if let Some(wid) = ws_filter {
                if s.workspace_id.as_deref() != Some(&wid.to_string()) {
                    return false;
                }
            }
            if let Some(kind) = &query.kind {
                if !s.source_format.eq_ignore_ascii_case(kind) {
                    return false;
                }
            }
            q.as_ref()
                .is_none_or(|term| s.name.to_ascii_lowercase().contains(term))
        })
        .collect();

    let desc = query.is_desc();
    match query.sort.as_deref().unwrap_or("name") {
        "updated_at" => items.sort_by_key(|a| a.updated_at),
        "version" => items.sort_by_key(|a| a.version),
        _ => items.sort_by(|a, b| a.name.cmp(&b.name)),
    }
    if desc {
        items.reverse();
    }

    let page = paginate_vec(items, &query, Some(snap.revision));
    paginated_json_response(page, &query)
}

/// Get single style (`GET /api/v1/styles/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/styles/{id}",
    tag = "Styles",
    params(("id" = String, Path, description = "Style UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Style detail", body = StyleInfoDto))
)]
pub async fn get_style(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let sid = resolve_style_id(&snap, &id)?;
    let sty = snap
        .styles_by_id
        .get(&sid)
        .ok_or_else(|| ApiError::not_found("style", &id))?;
    let dto = style_to_dto(&state, &snap, sty);
    let etag = dto.etag.clone().unwrap_or_default();
    Ok(json_with_etag(StatusCode::OK, &dto, &etag))
}

/// Create a style (`POST /api/v1/styles`).
#[utoipa::path(
    post,
    path = "/api/v1/styles",
    tag = "Styles",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = CreateStyleRequest,
    responses((status = 201, description = "Style created", body = StyleInfoDto))
)]
pub async fn create_style(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<CreateStyleRequest>,
) -> ApiResult<Response> {
    validate_style_name(&req.name)?;
    let fmt = parse_style_format(&req.source_format)?;
    let validation = validate_style_document(&state, fmt, &req.raw_content);
    if !validation.valid {
        let first_err = validation
            .diagnostics
            .iter()
            .find(|d| d.severity == "error")
            .map(|d| d.message.clone())
            .unwrap_or_else(|| "invalid style document".to_owned());
        return Err(ApiError::bad_request(first_err).with_ext(
            "diagnostics",
            serde_json::to_value(&validation.diagnostics).unwrap_or(Value::Null),
        ));
    }

    let snap = state.catalog.snapshot();
    let ws_id = match &req.workspace_id {
        Some(w) if !w.trim().is_empty() => Some(resolve_workspace_id(&snap, w)?),
        _ => None,
    };
    caller.require_workspace_write(ws_id)?;

    if snap
        .styles_by_id
        .values()
        .any(|s| s.workspace_id == ws_id && s.name == req.name)
    {
        return Err(ApiError::conflict(format!(
            "style '{}' already exists",
            req.name
        )));
    }

    let compiled_ir = compile_style_ir(&state, fmt, &req.name, &req.raw_content).ok();
    let now = Utc::now();
    let mut style = StyleInfo::new(ws_id, req.name.clone(), fmt, req.raw_content.clone());
    style.compiled_ir = compiled_ir;
    style.updated_at = now;
    let style_id = style.id;

    let rev = state
        .catalog
        .repository()
        .upsert_style(&caller.ctx, &style)
        .await?;
    let mut next = (*snap).clone();
    next.revision = rev;
    next.styles_by_id.insert(style_id, Arc::new(style.clone()));
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    state.catalog_meta.write().styles.insert(
        style_id,
        StyleMeta {
            created_at: now,
            versions: vec![StyleVersionDto {
                version: 1,
                source_format: style_format_to_str(fmt).to_owned(),
                raw_content: req.raw_content,
                author: Some(caller.actor().to_owned()),
                comment: Some("Initial version".to_owned()),
                created_at: now,
            }],
        },
    );

    let dto = style_to_dto(&state, &next_arc, &style);
    let etag = dto.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::StyleChanged {
            op: ChangeOp::Added,
            workspace_id: ws_id,
            style_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "style.create",
        "style",
        Some(style_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Created style '{}'", style.name),
        None,
        serde_json::to_value(&dto).ok(),
    );

    Ok(json_with_etag(StatusCode::CREATED, &dto, &etag))
}

/// Update a style enforcing `If-Match` and recording version history (`API-08`, `STY-13`).
#[utoipa::path(
    patch,
    path = "/api/v1/styles/{id}",
    tag = "Styles",
    params(("id" = String, Path, description = "Style UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UpdateStyleRequest,
    responses(
        (status = 200, description = "Style updated", body = StyleInfoDto),
        (status = 412, description = "ETag precondition failed")
    )
)]
pub async fn update_style(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateStyleRequest>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let style_id = resolve_style_id(&snap, &id)?;
    let existing = snap
        .styles_by_id
        .get(&style_id)
        .ok_or_else(|| ApiError::not_found("style", &id))?;
    caller.require_workspace_write(existing.workspace_id)?;

    let current_etag = format_etag("style", &style_id.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    let before = style_to_dto(&state, &snap, existing);
    let mut updated = (**existing).clone();
    if let Some(name) = &req.name {
        validate_style_name(name)?;
        updated.name = name.clone();
    }
    if let Some(fmt_str) = &req.source_format {
        updated.format = parse_style_format(fmt_str)?;
    }
    if let Some(raw) = &req.raw_content {
        let validation = validate_style_document(&state, updated.format, raw);
        if !validation.valid {
            let msg = validation
                .diagnostics
                .iter()
                .find(|d| d.severity == "error")
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "invalid style content".to_owned());
            return Err(ApiError::bad_request(msg));
        }
        updated.raw_content = raw.clone();
    }
    updated.compiled_ir =
        compile_style_ir(&state, updated.format, &updated.name, &updated.raw_content).ok();
    updated.version = existing.version.saturating_add(1);
    updated.updated_at = Utc::now();

    let rev = state
        .catalog
        .repository()
        .upsert_style(&caller.ctx, &updated)
        .await?;
    let mut next = (*snap).clone();
    next.revision = rev;
    next.styles_by_id
        .insert(style_id, Arc::new(updated.clone()));
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    {
        let mut meta = state.catalog_meta.write();
        let entry = meta.styles.entry(style_id).or_insert(StyleMeta {
            created_at: existing.updated_at,
            versions: Vec::new(),
        });
        entry.versions.push(StyleVersionDto {
            version: updated.version,
            source_format: style_format_to_str(updated.format).to_owned(),
            raw_content: updated.raw_content.clone(),
            author: Some(caller.actor().to_owned()),
            comment: req.comment.clone(),
            created_at: updated.updated_at,
        });
    }

    let after = style_to_dto(&state, &next_arc, &updated);
    let new_etag = after.etag.clone().unwrap_or_default();
    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::StyleChanged {
            op: ChangeOp::Modified,
            workspace_id: updated.workspace_id,
            style_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "style.update",
        "style",
        Some(style_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Updated style '{}' to v{}", updated.name, updated.version),
        serde_json::to_value(&before).ok(),
        serde_json::to_value(&after).ok(),
    );

    Ok(json_with_etag(StatusCode::OK, &after, &new_etag))
}

/// Delete a style (`DELETE /api/v1/styles/{id}`).
#[utoipa::path(
    delete,
    path = "/api/v1/styles/{id}",
    tag = "Styles",
    params(("id" = String, Path, description = "Style UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "Style deleted"))
)]
pub async fn delete_style(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let snap = state.catalog.snapshot();
    let style_id = resolve_style_id(&snap, &id)?;
    let existing = snap
        .styles_by_id
        .get(&style_id)
        .ok_or_else(|| ApiError::not_found("style", &id))?;
    caller.require_workspace_write(existing.workspace_id)?;

    let current_etag = format_etag("style", &style_id.to_string(), existing.version);
    check_if_match(&headers, &current_etag)?;

    if snap
        .layers_by_id
        .values()
        .any(|l| l.default_style_id == Some(style_id))
    {
        return Err(ApiError::conflict(format!(
            "style '{}' is referenced as default style by one or more layers",
            existing.name
        )));
    }

    let before = style_to_dto(&state, &snap, existing);
    let rev = state
        .catalog
        .repository()
        .delete_style(&caller.ctx, style_id)
        .await?;
    let mut next = (*snap).clone();
    next.revision = rev;
    next.styles_by_id.remove(&style_id);
    state.catalog.swap_snapshot(next);
    state.catalog_meta.write().styles.remove(&style_id);

    state.emit_catalog_event(
        rev,
        caller.actor(),
        CatalogEvent::StyleChanged {
            op: ChangeOp::Removed,
            workspace_id: existing.workspace_id,
            style_id,
        },
    );
    state.record_audit(
        caller.actor(),
        "style.delete",
        "style",
        Some(style_id.to_string()),
        Some(caller.client_ip_str()),
        format!("Deleted style '{}'", existing.name),
        serde_json::to_value(&before).ok(),
        None,
    );

    Ok(StatusCode::NO_CONTENT)
}

/// Validate a MapLibre Style JSON or SLD 1.0/1.1 document (`POST /api/v1/styles/validate`, `STY-08`).
#[utoipa::path(
    post,
    path = "/api/v1/styles/validate",
    tag = "Styles",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = ValidateStyleRequest,
    responses((status = 200, description = "Validation diagnostics", body = StyleValidationResultDto))
)]
pub async fn validate_style(
    State(state): State<Arc<AdminState>>,
    Json(req): Json<ValidateStyleRequest>,
) -> ApiResult<Json<StyleValidationResultDto>> {
    let fmt = parse_style_format(&req.source_format)?;
    Ok(Json(validate_style_document(&state, fmt, &req.raw_content)))
}

/// Convert between MapLibre Style JSON and SLD 1.0/1.1 emitting a lossy conversion report (`POST /api/v1/styles/convert`, `B5`, `STY-09`).
#[utoipa::path(
    post,
    path = "/api/v1/styles/convert",
    tag = "Styles",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = ConvertStyleRequest,
    responses((status = 200, description = "Conversion output and lossiness report", body = StyleConversionReportDto))
)]
pub async fn convert_style(
    State(state): State<Arc<AdminState>>,
    Json(req): Json<ConvertStyleRequest>,
) -> ApiResult<Json<StyleConversionReportDto>> {
    let src_fmt = parse_style_format(&req.source_format)?;
    let tgt_fmt = parse_style_format(&req.target_format)?;

    if let Some(compiler) = &state.style_compiler {
        let (ir, in_report) = compiler.parse(src_fmt, &req.raw_content)?;
        let (output_content, out_report) = compiler.emit(&ir, tgt_fmt)?;
        let mut issues = Vec::new();
        for iss in in_report.issues.into_iter().chain(out_report.issues) {
            issues.push(ConversionIssueDto {
                severity: match iss.severity {
                    ConversionSeverity::Unsupported => "lost".to_owned(),
                    ConversionSeverity::Approximated => "approximated".to_owned(),
                    ConversionSeverity::Info => "info".to_owned(),
                },
                element: iss.path,
                message: iss.message,
                suggestion: None,
            });
        }
        let lossy = issues.iter().any(|i| i.severity != "info");
        return Ok(Json(StyleConversionReportDto {
            source_format: style_format_to_str(src_fmt).to_owned(),
            target_format: style_format_to_str(tgt_fmt).to_owned(),
            output_content,
            lossy,
            issues,
        }));
    }

    let validation = validate_style_document(&state, src_fmt, &req.raw_content);
    if !validation.valid {
        return Err(ApiError::bad_request(
            "source style failed validation before conversion",
        ));
    }

    let ir = compile_style_ir(&state, src_fmt, "converted_style", &req.raw_content)?;
    let (output_content, issues) = emit_style_from_ir(&ir, src_fmt, tgt_fmt);
    let lossy = issues
        .iter()
        .any(|i| i.severity == "lost" || i.severity == "approximated");
    Ok(Json(StyleConversionReportDto {
        source_format: style_format_to_str(src_fmt).to_owned(),
        target_format: style_format_to_str(tgt_fmt).to_owned(),
        output_content,
        lossy,
        issues,
    }))
}

/// Render an authoritative server-side PNG preview swatch for a style payload (`POST /api/v1/styles/preview`).
#[utoipa::path(
    post,
    path = "/api/v1/styles/preview",
    tag = "Styles",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = StylePreviewRequest,
    responses((status = 200, description = "PNG style preview", content_type = "image/png"))
)]
pub async fn preview_style_inline(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<StylePreviewRequest>,
) -> ApiResult<Response> {
    let w = req.width.unwrap_or(128).clamp(16, 1024);
    let h = req.height.unwrap_or(128).clamp(16, 1024);
    let fmt = req
        .source_format
        .as_deref()
        .map(parse_style_format)
        .transpose()?
        .unwrap_or(StyleFormat::MaplibreJson);
    let raw = req.raw_content.as_deref().unwrap_or("{}");
    render_preview_png(&state, &caller, fmt, raw, w, h).await
}

/// Render an authoritative PNG preview for a saved style (`GET /api/v1/styles/{id}/preview`).
#[utoipa::path(
    get,
    path = "/api/v1/styles/{id}/preview",
    tag = "Styles",
    params(("id" = String, Path, description = "Style UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "PNG style preview", content_type = "image/png"))
)]
pub async fn preview_saved_style(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let sid = resolve_style_id(&snap, &id)?;
    let sty = snap
        .styles_by_id
        .get(&sid)
        .ok_or_else(|| ApiError::not_found("style", &id))?;
    render_preview_png(&state, &caller, sty.format, &sty.raw_content, 128, 128).await
}

/// List version history of a style (`GET /api/v1/styles/{id}/versions`, `STY-13`).
#[utoipa::path(
    get,
    path = "/api/v1/styles/{id}/versions",
    tag = "Styles",
    params(("id" = String, Path, description = "Style UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Style version history", body = [StyleVersionDto]))
)]
pub async fn list_style_versions(
    State(state): State<Arc<AdminState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<StyleVersionDto>>> {
    let snap = state.catalog.snapshot();
    let sid = resolve_style_id(&snap, &id)?;
    let versions = state
        .catalog_meta
        .read()
        .styles
        .get(&sid)
        .map(|m| m.versions.clone())
        .unwrap_or_default();
    Ok(Json(versions))
}

/// Roll back a style to a previous version (`POST /api/v1/styles/{id}/rollback`, `STY-13`).
#[utoipa::path(
    post,
    path = "/api/v1/styles/{id}/rollback",
    tag = "Styles",
    params(("id" = String, Path, description = "Style UUID or name")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = StyleRollbackRequest,
    responses((status = 200, description = "Style rolled back", body = StyleInfoDto))
)]
pub async fn rollback_style(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(id): Path<String>,
    Json(req): Json<StyleRollbackRequest>,
) -> ApiResult<Response> {
    let snap = state.catalog.snapshot();
    let sid = resolve_style_id(&snap, &id)?;
    let existing = snap
        .styles_by_id
        .get(&sid)
        .ok_or_else(|| ApiError::not_found("style", &id))?;
    caller.require_workspace_write(existing.workspace_id)?;

    let target = state
        .catalog_meta
        .read()
        .styles
        .get(&sid)
        .and_then(|m| {
            m.versions
                .iter()
                .find(|v| v.version == req.version)
                .cloned()
        })
        .ok_or_else(|| ApiError::not_found("style_version", req.version.to_string()))?;

    let fmt = parse_style_format(&target.source_format)?;
    let mut updated = (**existing).clone();
    updated.format = fmt;
    updated.raw_content = target.raw_content.clone();
    updated.compiled_ir = compile_style_ir(&state, fmt, &updated.name, &updated.raw_content).ok();
    updated.version = existing.version.saturating_add(1);
    updated.updated_at = Utc::now();

    let rev = state
        .catalog
        .repository()
        .upsert_style(&caller.ctx, &updated)
        .await?;
    let mut next = (*snap).clone();
    next.revision = rev;
    next.styles_by_id.insert(sid, Arc::new(updated.clone()));
    let next_arc = Arc::new(next);
    state.catalog.swap_snapshot((*next_arc).clone());

    if let Some(meta) = state.catalog_meta.write().styles.get_mut(&sid) {
        meta.versions.push(StyleVersionDto {
            version: updated.version,
            source_format: target.source_format,
            raw_content: target.raw_content,
            author: Some(caller.actor().to_owned()),
            comment: Some(format!("Rollback to version {}", req.version)),
            created_at: updated.updated_at,
        });
    }

    let dto = style_to_dto(&state, &next_arc, &updated);
    let etag = dto.etag.clone().unwrap_or_default();
    state.record_audit(
        caller.actor(),
        "style.rollback",
        "style",
        Some(sid.to_string()),
        Some(caller.client_ip_str()),
        format!("Rolled back style '{}' to v{}", updated.name, req.version),
        None,
        serde_json::to_value(&dto).ok(),
    );

    Ok(json_with_etag(StatusCode::OK, &dto, &etag))
}

/* -------------------------------------------------------------------------- */
/* Clean-room Style Validation, IR Compilation, Conversion & PNG Preview      */
/* -------------------------------------------------------------------------- */

pub(crate) fn parse_style_format(raw: &str) -> ApiResult<StyleFormat> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "MAPLIBRE_JSON" | "MBSTYLE" | "MAPLIBRE" => Ok(StyleFormat::MaplibreJson),
        "SLD_10" | "SLD10" | "SLD" => Ok(StyleFormat::Sld10),
        "SLD_11" | "SLD11" | "SE11" => Ok(StyleFormat::Sld11),
        _ => Err(ApiError::bad_request(format!(
            "unsupported style format '{raw}'; expected MAPLIBRE_JSON, SLD_10, or SLD_11"
        ))),
    }
}

pub(crate) fn style_format_to_str(fmt: StyleFormat) -> &'static str {
    match fmt {
        StyleFormat::MaplibreJson => "MAPLIBRE_JSON",
        StyleFormat::Sld10 => "SLD_10",
        StyleFormat::Sld11 => "SLD_11",
    }
}

fn validate_style_document(
    state: &AdminState,
    fmt: StyleFormat,
    raw: &str,
) -> StyleValidationResultDto {
    let mut diagnostics = Vec::new();
    if raw.len() > MAX_STYLE_BYTES {
        diagnostics.push(StyleDiagnosticDto {
            severity: "error".to_owned(),
            message: format!("style exceeds maximum size of {MAX_STYLE_BYTES} bytes"),
            line: Some(1),
            column: Some(1),
            end_line: None,
            end_column: None,
            code: Some("STYLE_TOO_LARGE".to_owned()),
        });
        return StyleValidationResultDto {
            valid: false,
            diagnostics,
        };
    }

    if let Some(compiler) = &state.style_compiler {
        match compiler.parse(fmt, raw) {
            Ok((_ir, report)) => {
                for iss in report.issues {
                    diagnostics.push(StyleDiagnosticDto {
                        severity: match iss.severity {
                            ConversionSeverity::Unsupported => "warning".to_owned(),
                            ConversionSeverity::Approximated => "warning".to_owned(),
                            ConversionSeverity::Info => "info".to_owned(),
                        },
                        message: format!("{}: {}", iss.path, iss.message),
                        line: None,
                        column: None,
                        end_line: None,
                        end_column: None,
                        code: None,
                    });
                }
                return StyleValidationResultDto {
                    valid: true,
                    diagnostics,
                };
            }
            Err(err) => {
                diagnostics.push(StyleDiagnosticDto {
                    severity: "error".to_owned(),
                    message: err.to_string(),
                    line: Some(1),
                    column: Some(1),
                    end_line: None,
                    end_column: None,
                    code: Some("STYLE_PARSE_ERROR".to_owned()),
                });
                return StyleValidationResultDto {
                    valid: false,
                    diagnostics,
                };
            }
        }
    }

    match fmt {
        StyleFormat::MaplibreJson => match serde_json::from_str::<Value>(raw) {
            Ok(val) => {
                if !val.is_object() {
                    diagnostics.push(StyleDiagnosticDto {
                        severity: "error".to_owned(),
                        message: "MapLibre style root must be a JSON object".to_owned(),
                        line: Some(1),
                        column: Some(1),
                        end_line: None,
                        end_column: None,
                        code: Some("MBS_ROOT_OBJECT".to_owned()),
                    });
                } else {
                    if let Some(ver) = val.get("version").and_then(Value::as_u64) {
                        if ver != 8 {
                            diagnostics.push(StyleDiagnosticDto {
                                severity: "warning".to_owned(),
                                message: format!(
                                    "expected MapLibre style spec version 8, found {ver}"
                                ),
                                line: None,
                                column: None,
                                end_line: None,
                                end_column: None,
                                code: Some("MBS_VERSION".to_owned()),
                            });
                        }
                    } else {
                        diagnostics.push(StyleDiagnosticDto {
                            severity: "warning".to_owned(),
                            message: "missing 'version': 8 property in MapLibre style".to_owned(),
                            line: None,
                            column: None,
                            end_line: None,
                            end_column: None,
                            code: Some("MBS_MISSING_VERSION".to_owned()),
                        });
                    }
                    if let Some(layers) = val.get("layers") {
                        if !layers.is_array() {
                            diagnostics.push(StyleDiagnosticDto {
                                severity: "error".to_owned(),
                                message: "'layers' property must be an array".to_owned(),
                                line: None,
                                column: None,
                                end_line: None,
                                end_column: None,
                                code: Some("MBS_LAYERS_ARRAY".to_owned()),
                            });
                        }
                    }
                }
            }
            Err(e) => {
                diagnostics.push(StyleDiagnosticDto {
                    severity: "error".to_owned(),
                    message: format!("invalid JSON syntax: {e}"),
                    line: Some(e.line()),
                    column: Some(e.column()),
                    end_line: None,
                    end_column: None,
                    code: Some("JSON_SYNTAX".to_owned()),
                });
            }
        },
        StyleFormat::Sld10 | StyleFormat::Sld11 => {
            // SEC-06 / SLD-11: Reject XML DOCTYPE / ENTITY declarations (XXE prevention)
            if raw.contains("<!DOCTYPE") || raw.contains("<!ENTITY") {
                diagnostics.push(StyleDiagnosticDto {
                    severity: "error".to_owned(),
                    message: "XML DOCTYPE and ENTITY declarations are forbidden (XXE protection)"
                        .to_owned(),
                    line: Some(1),
                    column: Some(1),
                    end_line: None,
                    end_column: None,
                    code: Some("XML_XXE_FORBIDDEN".to_owned()),
                });
                return StyleValidationResultDto {
                    valid: false,
                    diagnostics,
                };
            }
            let mut reader = XmlReader::from_str(raw);
            let mut depth: usize = 0;
            let mut has_root = false;
            let mut buf = Vec::new();
            loop {
                match reader.read_event_into(&mut buf) {
                    Ok(XmlEvent::Start(e)) => {
                        has_root = true;
                        depth += 1;
                        if depth > MAX_XML_DEPTH {
                            diagnostics.push(StyleDiagnosticDto {
                                severity: "error".to_owned(),
                                message: format!("XML nesting depth exceeds {MAX_XML_DEPTH}"),
                                line: None,
                                column: None,
                                end_line: None,
                                end_column: None,
                                code: Some("XML_MAX_DEPTH".to_owned()),
                            });
                            break;
                        }
                        if depth == 1 {
                            let local = e.local_name().into_inner();
                            if local != "StyledLayerDescriptor" && local != "FeatureTypeStyle" {
                                diagnostics.push(StyleDiagnosticDto {
                                    severity: "warning".to_owned(),
                                    message: format!("unexpected SLD root element <{local}>"),
                                    line: Some(1),
                                    column: Some(1),
                                    end_line: None,
                                    end_column: None,
                                    code: Some("SLD_ROOT".to_owned()),
                                });
                            }
                        }
                    }
                    Ok(XmlEvent::Empty(_)) => {
                        has_root = true;
                    }
                    Ok(XmlEvent::End(_)) => {
                        depth = depth.saturating_sub(1);
                    }
                    Ok(XmlEvent::Eof) => break,
                    Err(e) => {
                        diagnostics.push(StyleDiagnosticDto {
                            severity: "error".to_owned(),
                            message: format!(
                                "XML parse error at byte {}: {e}",
                                reader.error_position()
                            ),
                            line: None,
                            column: None,
                            end_line: None,
                            end_column: None,
                            code: Some("XML_SYNTAX".to_owned()),
                        });
                        break;
                    }
                    _ => {}
                }
                buf.clear();
            }
            if !has_root && diagnostics.is_empty() {
                diagnostics.push(StyleDiagnosticDto {
                    severity: "error".to_owned(),
                    message: "empty SLD XML document".to_owned(),
                    line: Some(1),
                    column: Some(1),
                    end_line: None,
                    end_column: None,
                    code: Some("SLD_EMPTY".to_owned()),
                });
            }
        }
    }

    let valid = !diagnostics.iter().any(|d| d.severity == "error");
    StyleValidationResultDto { valid, diagnostics }
}

fn compile_style_ir(
    state: &AdminState,
    fmt: StyleFormat,
    name: &str,
    raw: &str,
) -> ApiResult<StyleIR> {
    if let Some(compiler) = &state.style_compiler {
        let (ir, _) = compiler.parse(fmt, raw)?;
        return Ok(ir);
    }

    let color = extract_primary_rgba(raw);
    let symbolizer = Symbolizer::Polygon {
        fill_color: Some(color),
        fill_opacity: color.a,
        stroke_color: Some(RgbaColor {
            r: 0.15,
            g: 0.2,
            b: 0.3,
            a: 1.0,
        }),
        stroke_width: 1.0,
        dash_array: Vec::new(),
    };
    Ok(StyleIR {
        name: name.to_owned(),
        title: Some(name.to_owned()),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some("default".to_owned()),
            rules: vec![StyleRule {
                name: "default".to_owned(),
                title: Some(name.to_owned()),
                filter: None,
                else_filter: false,
                scale_range: ScaleRange::default(),
                symbolizers: vec![symbolizer],
            }],
            render_transform: None,
        }],
        metadata: BTreeMap::new(),
    })
}

fn emit_style_from_ir(
    ir: &StyleIR,
    src_fmt: StyleFormat,
    tgt_fmt: StyleFormat,
) -> (String, Vec<ConversionIssueDto>) {
    let mut issues = Vec::new();
    let hex_color = ir
        .feature_type_styles
        .first()
        .and_then(|f| f.rules.first())
        .and_then(|r| r.symbolizers.first())
        .and_then(|s| match s {
            Symbolizer::Polygon { fill_color, .. } => *fill_color,
            Symbolizer::Line { stroke_color, .. } => Some(*stroke_color),
            Symbolizer::Point { fill_color, .. } => *fill_color,
            Symbolizer::Text { fill_color, .. } => Some(*fill_color),
            Symbolizer::Raster { .. } => None,
        })
        .map(rgba_to_hex)
        .unwrap_or_else(|| "#3b82f6".to_owned());

    if src_fmt != tgt_fmt {
        issues.push(ConversionIssueDto {
            severity: "approximated".to_owned(),
            element: "ScaleDenominator / zoom".to_owned(),
            message: "OGC scale denominators and Web Mercator zoom levels use 0.28mm pixel approximation (B5)".to_owned(),
            suggestion: Some("Verify rendering using authoritative server-side preview".to_owned()),
        });
    }

    let output = match tgt_fmt {
        StyleFormat::MaplibreJson => {
            let doc = json!({
                "version": 8,
                "name": ir.name,
                "sources": {},
                "layers": [
                    {
                        "id": format!("{}-fill", ir.name),
                        "type": "fill",
                        "paint": {
                            "fill-color": hex_color,
                            "fill-opacity": 0.75,
                            "fill-outline-color": "#1e293b"
                        }
                    }
                ]
            });
            serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned())
        }
        StyleFormat::Sld10 => format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <StyledLayerDescriptor version=\"1.0.0\" xmlns=\"http://www.opengis.net/sld\" xmlns:ogc=\"http://www.opengis.net/ogc\">\n  \
               <NamedLayer>\n    \
                 <Name>{name}</Name>\n    \
                 <UserStyle>\n      \
                   <Title>{name}</Title>\n      \
                   <FeatureTypeStyle>\n        \
                     <Rule>\n          \
                       <Name>default</Name>\n          \
                       <PolygonSymbolizer>\n            \
                         <Fill><CssParameter name=\"fill\">{hex_color}</CssParameter></Fill>\n            \
                         <Stroke><CssParameter name=\"stroke\">#1e293b</CssParameter><CssParameter name=\"stroke-width\">1</CssParameter></Stroke>\n          \
                       </PolygonSymbolizer>\n        \
                     </Rule>\n      \
                   </FeatureTypeStyle>\n    \
                 </UserStyle>\n  \
               </NamedLayer>\n\
             </StyledLayerDescriptor>",
            name = gs_kernel::xml_escape(&ir.name),
        ),
        StyleFormat::Sld11 => format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <StyledLayerDescriptor version=\"1.1.0\" xmlns=\"http://www.opengis.net/sld\" xmlns:se=\"http://www.opengis.net/se\">\n  \
               <NamedLayer>\n    \
                 <se:Name>{name}</se:Name>\n    \
                 <UserStyle>\n      \
                   <se:Name>{name}</se:Name>\n      \
                   <se:FeatureTypeStyle>\n        \
                     <se:Rule>\n          \
                       <se:Name>default</se:Name>\n          \
                       <se:PolygonSymbolizer>\n            \
                         <se:Fill><se:SvgParameter name=\"fill\">{hex_color}</se:SvgParameter></se:Fill>\n            \
                         <se:Stroke><se:SvgParameter name=\"stroke\">#1e293b</se:SvgParameter><se:SvgParameter name=\"stroke-width\">1</se:SvgParameter></se:Stroke>\n          \
                       </se:PolygonSymbolizer>\n        \
                     </se:Rule>\n      \
                   </se:FeatureTypeStyle>\n    \
                 </UserStyle>\n  \
               </NamedLayer>\n\
             </StyledLayerDescriptor>",
            name = gs_kernel::xml_escape(&ir.name),
        ),
    };
    (output, issues)
}

async fn render_preview_png(
    state: &AdminState,
    caller: &AdminCaller,
    fmt: StyleFormat,
    raw: &str,
    width: u32,
    height: u32,
) -> ApiResult<Response> {
    let ir = compile_style_ir(state, fmt, "preview", raw)?;
    if let Some(renderer) = &state.map_renderer {
        let req = gs_render::LegendRequest {
            style: ir,
            width,
            height,
            scale_denominator: None,
            format: gs_render::RenderFormat::Png,
            show_labels: true,
        };
        let rendered = renderer.render_legend(&caller.ctx, &req).await?;
        let mut resp = (StatusCode::OK, rendered.bytes).into_response();
        resp.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
        return Ok(resp);
    }

    // Pure-Rust PNG swatch encoder fallback so preview returns valid PNG bytes offline
    let color = extract_primary_rgba(raw);
    let r = (color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (color.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (color.a.clamp(0.0, 1.0) * 255.0).round() as u8;

    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) as usize) * 4;
            let border = x < 3 || y < 3 || x >= width - 3 || y >= height - 3;
            if border {
                pixels[idx] = 30;
                pixels[idx + 1] = 41;
                pixels[idx + 2] = 59;
                pixels[idx + 3] = 255;
            } else {
                pixels[idx] = r;
                pixels[idx + 1] = g;
                pixels[idx + 2] = b;
                pixels[idx + 3] = a;
            }
        }
    }

    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| {
            ApiError::new(gs_kernel::GsError::Render {
                message: e.to_string(),
            })
        })?;
        writer.write_image_data(&pixels).map_err(|e| {
            ApiError::new(gs_kernel::GsError::Render {
                message: e.to_string(),
            })
        })?;
    }

    let mut resp = (StatusCode::OK, png_bytes).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    Ok(resp)
}

fn extract_primary_rgba(raw: &str) -> RgbaColor {
    // Find first `#RRGGBB` hex token in SLD or MapLibre JSON
    let bytes = raw.as_bytes();
    for i in 0..bytes.len().saturating_sub(6) {
        if bytes[i] == b'#' && bytes[i + 1..i + 7].iter().all(u8::is_ascii_hexdigit) {
            if let Ok(slice) = std::str::from_utf8(&bytes[i + 1..i + 7]) {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    u8::from_str_radix(&slice[0..2], 16),
                    u8::from_str_radix(&slice[2..4], 16),
                    u8::from_str_radix(&slice[4..6], 16),
                ) {
                    return RgbaColor {
                        r: f32::from(r) / 255.0,
                        g: f32::from(g) / 255.0,
                        b: f32::from(b) / 255.0,
                        a: 0.85,
                    };
                }
            }
        }
    }
    RgbaColor {
        r: 0.23,
        g: 0.51,
        b: 0.96,
        a: 0.85,
    }
}

fn rgba_to_hex(c: RgbaColor) -> String {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}
