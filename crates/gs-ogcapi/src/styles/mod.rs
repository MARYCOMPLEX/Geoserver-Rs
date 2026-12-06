//! OGC API - Styles handlers (`OAS-01`..`OAS-04`).
//!
//! Endpoints:
//! - `/`, `/conformance`, `/api`
//! - `/styles` (`GET`, `POST`)
//! - `/styles/{styleId}` (`GET` with SLD 1.0 / SE 1.1 / MapLibre JSON negotiation, `PUT`, `DELETE`)
//! - `/styles/{styleId}/metadata` (`GET`, `PUT`, `PATCH`)
//! - `/collections`, `/collections/{collectionId}`, `/collections/{collectionId}/styles`

use crate::common::collections::{
    build_collection_info, list_visible_collections, resolve_collection, resolve_workspace_scope,
    CollectionsResponse,
};
use crate::common::crs::default_supported_crs_uris;
use crate::common::links::{link, self_and_alternate_links};
use crate::common::negotiation::{negotiate_format, ResponseFormat};
use crate::common::problem::{OgcApiError, OgcApiResult};
use crate::common::{
    api_root_href, build_request_context, build_response, handle_conformance, handle_landing_page,
    handle_openapi, html_response, json_response,
};
use crate::features::FormatQuery;
use crate::state::OgcApiAppState;
use crate::OgcApiKind;
use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use chrono::Utc;
use gs_catalog::{CatalogSnapshot, StyleInfo, WorkspaceInfo};
use gs_kernel::{
    validate_style_name, xml_escape, CatalogEvent, ChangeOp, EventEnvelope, GsError, GsResult,
    RequestContext, StyleId,
};
use gs_security::AccessMode;
use gs_style::{
    FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleCompiler, StyleFormat, StyleIR, StyleRule,
    Symbolizer, UnifiedStyleCompiler,
};
use minijinja::context;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Query parameters for `POST /styles`.
#[derive(Debug, Default, Deserialize)]
pub struct CreateStyleQuery {
    pub name: Option<String>,
    pub f: Option<String>,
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
        OgcApiKind::Styles,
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
        OgcApiKind::Styles,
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
        OgcApiKind::Styles,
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
        OgcApiKind::Styles,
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
        OgcApiKind::Styles,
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
        OgcApiKind::Styles,
    )
}

// ---------------------------------------------------------------------------
// `/styles` (GET, POST)
// ---------------------------------------------------------------------------

pub async fn list_styles_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_styles_impl(&state, None, &headers, q.f.as_deref(), ctx.map(|e| e.0))
}

pub async fn list_styles_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_styles_impl(
        &state,
        Some(&ws),
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn list_styles_impl(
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
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Styles);

    let mut matching: Vec<Arc<StyleInfo>> = snap
        .styles_by_id
        .values()
        .filter(|s| match scope.as_deref() {
            Some(w) => s.workspace_id == Some(w.id) || s.workspace_id.is_none(),
            None => true,
        })
        .cloned()
        .collect();
    matching.sort_by(|a, b| a.name.cmp(&b.name));

    let styles: Vec<Value> = matching
        .iter()
        .map(|s| serialize_style_summary(&root, s))
        .collect();

    let payload = json!({
        "styles": styles,
        "links": self_and_alternate_links(
            &format!("{root}/styles"),
            &[],
            fmt,
            &[ResponseFormat::Json, ResponseFormat::Html],
            "Styles"
        )
    });

    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "styles.html",
            context! {
                page_title => "Styles",
                api_name => "OGC API - Styles",
                root_href => root,
                heading => "Available Styles",
                styles => styles,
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

pub async fn create_style_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<CreateStyleQuery>,
    ctx: Option<Extension<RequestContext>>,
    body: Bytes,
) -> OgcApiResult<Response> {
    create_style_impl(&state, None, &headers, &q, body, ctx.map(|e| e.0)).await
}

pub async fn create_style_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<CreateStyleQuery>,
    ctx: Option<Extension<RequestContext>>,
    body: Bytes,
) -> OgcApiResult<Response> {
    create_style_impl(&state, Some(&ws), &headers, &q, body, ctx.map(|e| e.0)).await
}

async fn create_style_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    headers: &HeaderMap,
    q: &CreateStyleQuery,
    body: Bytes,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());

    let ws_name = scope.as_deref().map_or("*", |w| w.name.as_str());
    let decision = state.evaluate_acl(
        &ctx,
        &snap,
        ws_name,
        "*",
        "ogcapi-styles",
        "create_style",
        AccessMode::Write,
    )?;
    state.enforce_acl(&ctx, &decision, "styles", ws_name)?;

    let raw = String::from_utf8(body.to_vec())
        .map_err(|_| GsError::invalid_param("body", "style payload must be valid UTF-8"))?;
    if raw.trim().is_empty() {
        return Err(GsError::invalid_param("body", "style body must not be empty").into());
    }

    let format = detect_incoming_style_format(headers, q.f.as_deref(), &raw)?;
    let ir = compile_style_ir(state, format, &raw)?;
    let name = q
        .name
        .clone()
        .or_else(|| (!ir.name.is_empty()).then(|| ir.name.clone()))
        .unwrap_or_else(|| format!("style_{}", &uuid::Uuid::now_v7().simple().to_string()[..8]));
    validate_style_name(&name)?;

    // Check duplicate name in same workspace scope
    let target_ws_id = scope.as_deref().map(|w| w.id);
    if snap
        .styles_by_id
        .values()
        .any(|s| s.name == name && s.workspace_id == target_ws_id)
    {
        return Err(GsError::Conflict {
            message: format!("style '{name}' already exists"),
        }
        .into());
    }

    let mut style = StyleInfo::new(target_ws_id, name.clone(), format, raw);
    style.description = ir.abstract_text.clone();
    style.compiled_ir = Some(ir);

    let new_rev = state
        .catalog
        .repository()
        .upsert_style(&ctx, &style)
        .await?;
    let mut next_snap = (*snap).clone();
    next_snap.revision = new_rev;
    next_snap
        .styles_by_id
        .insert(style.id, Arc::new(style.clone()));
    state.catalog.swap_snapshot(next_snap);
    state.catalog.events().publish(EventEnvelope::new(
        new_rev,
        ctx.principal.username.clone(),
        CatalogEvent::StyleChanged {
            op: ChangeOp::Added,
            workspace_id: target_ws_id,
            style_id: style.id,
        },
    ));

    let root = api_root_href(state, &ctx, ws, OgcApiKind::Styles);
    let location = format!("{root}/styles/{name}");
    let resp = json!({
        "id": name,
        "links": [link(location.clone(), "self", Some(style_format_to_response_format(format).media_type()), Some("Created style"))]
    });
    json_response(
        StatusCode::CREATED,
        ResponseFormat::Json,
        &resp,
        state,
        &ctx,
        &[("location", location)],
    )
}

// ---------------------------------------------------------------------------
// `/styles/{styleId}` (GET, PUT, DELETE)
// ---------------------------------------------------------------------------

pub async fn get_style_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(style_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_style_impl(
        &state,
        None,
        &style_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_style_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, style_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_style_impl(
        &state,
        Some(&ws),
        &style_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn get_style_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    style_id: &str,
    headers: &HeaderMap,
    f_param: Option<&str>,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let style = find_style_by_id_or_name(&snap, scope.as_deref(), style_id)?;

    let native_fmt = style_format_to_response_format(style.format);
    let mut supported = vec![native_fmt];
    for f in [
        ResponseFormat::MaplibreJson,
        ResponseFormat::Sld10,
        ResponseFormat::Sld11,
        ResponseFormat::Html,
    ] {
        if !supported.contains(&f) {
            supported.push(f);
        }
    }

    let fmt = negotiate_format(headers, f_param, &supported)?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Styles);

    if fmt == ResponseFormat::Html {
        let style_href = format!("{root}/styles/{}", style.name);
        let mut links = self_and_alternate_links(
            &style_href,
            &[],
            ResponseFormat::Html,
            &[
                ResponseFormat::MaplibreJson,
                ResponseFormat::Sld10,
                ResponseFormat::Sld11,
                ResponseFormat::Html,
            ],
            &style.name,
        );
        links.push(link(
            format!("{style_href}/metadata"),
            "describedby",
            Some(ResponseFormat::Json.media_type()),
            Some("Style metadata"),
        ));
        let html = state.html.render(
            "style_detail.html",
            context! {
                page_title => format!("Style: {}", style.name),
                api_name => "OGC API - Styles",
                root_href => root,
                style_id => style.name,
                format_label => native_fmt.label(),
                raw_content => style.raw_content,
                links => links,
            },
        )?;
        return Ok(html_response(html, state, &ctx, &[]));
    }

    let target_style_fmt = match fmt {
        ResponseFormat::Sld10 => StyleFormat::Sld10,
        ResponseFormat::Sld11 => StyleFormat::Sld11,
        _ => StyleFormat::MaplibreJson,
    };

    let payload = if target_style_fmt == style.format {
        style.raw_content.clone()
    } else {
        let ir = match &style.compiled_ir {
            Some(ir) => ir.clone(),
            None => compile_style_ir(state, style.format, &style.raw_content)?,
        };
        emit_style_format(state, &ir, target_style_fmt)?
    };

    Ok(build_response(
        StatusCode::OK,
        fmt.media_type(),
        payload.into_bytes(),
        state,
        &ctx,
        &[],
    ))
}

pub async fn replace_style_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(style_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
    body: Bytes,
) -> OgcApiResult<Response> {
    replace_style_impl(
        &state,
        None,
        &style_id,
        &headers,
        q.f.as_deref(),
        body,
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn replace_style_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, style_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
    body: Bytes,
) -> OgcApiResult<Response> {
    replace_style_impl(
        &state,
        Some(&ws),
        &style_id,
        &headers,
        q.f.as_deref(),
        body,
        ctx.map(|e| e.0),
    )
    .await
}

async fn replace_style_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    style_id: &str,
    headers: &HeaderMap,
    f_param: Option<&str>,
    body: Bytes,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());

    let ws_name = scope.as_deref().map_or("*", |w| w.name.as_str());
    let decision = state.evaluate_acl(
        &ctx,
        &snap,
        ws_name,
        style_id,
        "ogcapi-styles",
        "replace_style",
        AccessMode::Write,
    )?;
    state.enforce_acl(&ctx, &decision, "style", style_id)?;

    let existing = find_style_by_id_or_name(&snap, scope.as_deref(), style_id)?;
    let raw = String::from_utf8(body.to_vec())
        .map_err(|_| GsError::invalid_param("body", "style payload must be valid UTF-8"))?;
    let format = detect_incoming_style_format(headers, f_param, &raw)?;
    let ir = compile_style_ir(state, format, &raw)?;

    let mut updated = (*existing).clone();
    updated.format = format;
    updated.raw_content = raw;
    updated.compiled_ir = Some(ir);
    updated.version = updated.version.saturating_add(1);
    updated.updated_at = Utc::now();

    let new_rev = state
        .catalog
        .repository()
        .upsert_style(&ctx, &updated)
        .await?;
    let mut next_snap = (*snap).clone();
    next_snap.revision = new_rev;
    next_snap
        .styles_by_id
        .insert(updated.id, Arc::new(updated.clone()));
    state.catalog.swap_snapshot(next_snap);
    state.catalog.events().publish(EventEnvelope::new(
        new_rev,
        ctx.principal.username.clone(),
        CatalogEvent::StyleChanged {
            op: ChangeOp::Modified,
            workspace_id: updated.workspace_id,
            style_id: updated.id,
        },
    ));

    Ok(build_response(
        StatusCode::NO_CONTENT,
        ResponseFormat::Json.media_type(),
        Vec::new(),
        state,
        &ctx,
        &[],
    ))
}

pub async fn delete_style_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(style_id): Path<String>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    delete_style_impl(&state, None, &style_id, ctx.map(|e| e.0)).await
}

pub async fn delete_style_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, style_id)): Path<(String, String)>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    delete_style_impl(&state, Some(&ws), &style_id, ctx.map(|e| e.0)).await
}

async fn delete_style_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    style_id: &str,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());

    let ws_name = scope.as_deref().map_or("*", |w| w.name.as_str());
    let decision = state.evaluate_acl(
        &ctx,
        &snap,
        ws_name,
        style_id,
        "ogcapi-styles",
        "delete_style",
        AccessMode::Write,
    )?;
    state.enforce_acl(&ctx, &decision, "style", style_id)?;

    let existing = find_style_by_id_or_name(&snap, scope.as_deref(), style_id)?;
    let new_rev = state
        .catalog
        .repository()
        .delete_style(&ctx, existing.id)
        .await?;
    let mut next_snap = (*snap).clone();
    next_snap.revision = new_rev;
    next_snap.styles_by_id.remove(&existing.id);
    state.catalog.swap_snapshot(next_snap);
    state.catalog.events().publish(EventEnvelope::new(
        new_rev,
        ctx.principal.username.clone(),
        CatalogEvent::StyleChanged {
            op: ChangeOp::Removed,
            workspace_id: existing.workspace_id,
            style_id: existing.id,
        },
    ));

    Ok(build_response(
        StatusCode::NO_CONTENT,
        ResponseFormat::Json.media_type(),
        Vec::new(),
        state,
        &ctx,
        &[],
    ))
}

// ---------------------------------------------------------------------------
// `/styles/{styleId}/metadata` (`OAS-02`)
// ---------------------------------------------------------------------------

pub async fn get_style_metadata_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(style_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_style_metadata_impl(
        &state,
        None,
        &style_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_style_metadata_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, style_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_style_metadata_impl(
        &state,
        Some(&ws),
        &style_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn get_style_metadata_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    style_id: &str,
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
    let style = find_style_by_id_or_name(&snap, scope.as_deref(), style_id)?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Styles);
    let style_href = format!("{root}/styles/{}", style.name);

    let referencing_layers: Vec<Value> = snap
        .layers_by_id
        .values()
        .filter(|l| {
            l.default_style_id == Some(style.id) || l.alternate_style_ids.contains(&style.id)
        })
        .map(|l| json!({ "id": l.name, "type": "geometry" }))
        .collect();

    let compiled_ir = style.compiled_ir.clone().or_else(|| {
        if style.raw_content.trim().is_empty() {
            return None;
        }
        if let Some(ref compiler) = state.style_compiler {
            compiler
                .parse(style.format, &style.raw_content)
                .ok()
                .map(|(ir, _)| ir)
        } else {
            UnifiedStyleCompiler::new()
                .parse(style.format, &style.raw_content)
                .ok()
                .map(|(ir, _)| ir)
        }
    });
    let title = compiled_ir
        .as_ref()
        .and_then(|ir| ir.title.clone())
        .unwrap_or_else(|| style.name.clone());
    let description = compiled_ir
        .as_ref()
        .and_then(|ir| ir.abstract_text.clone())
        .or_else(|| style.description.clone());

    let meta = json!({
        "id": style.name,
        "title": title,
        "description": description,
        "scope": "style",
        "version": style.version.to_string(),
        "dates": {
            "revision": style.updated_at.to_rfc3339()
        },
        "stylesheets": [
            {
                "title": "MapLibre Style JSON",
                "version": "8",
                "specification": "https://maplibre.org/maplibre-style-spec/",
                "native": style.format == StyleFormat::MaplibreJson,
                "link": link(format!("{style_href}?f=mbstyle"), "stylesheet", Some(ResponseFormat::MaplibreJson.media_type()), Some("MapLibre Style JSON"))
            },
            {
                "title": "OGC SLD 1.0",
                "version": "1.0",
                "specification": "http://www.opengis.net/spec/sld/1.0",
                "native": style.format == StyleFormat::Sld10,
                "link": link(format!("{style_href}?f=sld10"), "stylesheet", Some(ResponseFormat::Sld10.media_type()), Some("OGC SLD 1.0"))
            },
            {
                "title": "OGC SE / SLD 1.1",
                "version": "1.1",
                "specification": "http://www.opengis.net/spec/sld/1.1",
                "native": style.format == StyleFormat::Sld11,
                "link": link(format!("{style_href}?f=sld11"), "stylesheet", Some(ResponseFormat::Sld11.media_type()), Some("OGC SLD 1.1"))
            }
        ],
        "layers": referencing_layers,
        "links": self_and_alternate_links(
            &format!("{style_href}/metadata"),
            &[],
            fmt,
            &[ResponseFormat::Json, ResponseFormat::Html],
            "Style Metadata"
        )
    });

    if fmt == ResponseFormat::Html {
        let html = state.html.render_json_view(
            &format!("Style Metadata: {}", style.name),
            "OGC API - Styles",
            &root,
            &meta,
            &[],
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(
            StatusCode::OK,
            ResponseFormat::Json,
            &meta,
            state,
            &ctx,
            &[],
        )
    }
}

pub async fn update_style_metadata_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(style_id): Path<String>,
    ctx: Option<Extension<RequestContext>>,
    axum::Json(body): axum::Json<Value>,
) -> OgcApiResult<Response> {
    update_style_metadata_impl(&state, None, &style_id, body, ctx.map(|e| e.0)).await
}

pub async fn update_style_metadata_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, style_id)): Path<(String, String)>,
    ctx: Option<Extension<RequestContext>>,
    axum::Json(body): axum::Json<Value>,
) -> OgcApiResult<Response> {
    update_style_metadata_impl(&state, Some(&ws), &style_id, body, ctx.map(|e| e.0)).await
}

async fn update_style_metadata_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    style_id: &str,
    body: Value,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let ws_name = scope.as_deref().map_or("*", |w| w.name.as_str());
    let decision = state.evaluate_acl(
        &ctx,
        &snap,
        ws_name,
        style_id,
        "ogcapi-styles",
        "update_metadata",
        AccessMode::Write,
    )?;
    state.enforce_acl(&ctx, &decision, "style", style_id)?;

    let existing = find_style_by_id_or_name(&snap, scope.as_deref(), style_id)?;
    let mut updated = (*existing).clone();
    let mut ir = updated.compiled_ir.clone().unwrap_or_else(|| StyleIR {
        name: updated.name.clone(),
        title: None,
        abstract_text: None,
        feature_type_styles: Vec::new(),
        metadata: BTreeMap::new(),
    });
    if let Some(title) = body.get("title").and_then(Value::as_str) {
        ir.title = Some(title.to_owned());
    }
    if let Some(desc) = body.get("description").and_then(Value::as_str) {
        ir.abstract_text = Some(desc.to_owned());
        updated.description = Some(desc.to_owned());
    }
    updated.compiled_ir = Some(ir);
    updated.version = updated.version.saturating_add(1);
    updated.updated_at = Utc::now();

    let new_rev = state
        .catalog
        .repository()
        .upsert_style(&ctx, &updated)
        .await?;
    let mut next_snap = (*snap).clone();
    next_snap.revision = new_rev;
    next_snap.styles_by_id.insert(updated.id, Arc::new(updated));
    state.catalog.swap_snapshot(next_snap);

    Ok(build_response(
        StatusCode::NO_CONTENT,
        ResponseFormat::Json.media_type(),
        Vec::new(),
        state,
        &ctx,
        &[],
    ))
}

// ---------------------------------------------------------------------------
// Collections & `/collections/{id}/styles` (`OAS-04`)
// ---------------------------------------------------------------------------

pub async fn list_collections_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_collections_impl(&state, None, &headers, q.f.as_deref(), ctx.map(|e| e.0))
}

pub async fn list_collections_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_collections_impl(
        &state,
        Some(&ws),
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn list_collections_impl(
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
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Styles);

    let visible =
        list_visible_collections(state, &ctx, &snap, scope.as_deref(), None, "ogcapi-styles");
    let collections: Vec<_> = visible
        .iter()
        .map(|c| build_collection_info(c, &root, OgcApiKind::Styles, fmt))
        .collect();
    let links = self_and_alternate_links(
        &format!("{root}/collections"),
        &[],
        fmt,
        &[ResponseFormat::Json, ResponseFormat::Html],
        "Styled Collections",
    );
    let payload = CollectionsResponse {
        links: links.clone(),
        collections: collections.clone(),
        crs: default_supported_crs_uris(None),
    };
    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "collections.html",
            context! {
                page_title => "Styled Collections",
                api_name => "OGC API - Styles",
                root_href => root,
                collections => collections,
                links => links,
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

pub async fn get_collection_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_collection_impl(
        &state,
        None,
        &collection_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_collection_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_collection_impl(
        &state,
        Some(&ws),
        &collection_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn get_collection_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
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
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-styles",
        "collection",
        AccessMode::Read,
    )?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Styles);
    let info = build_collection_info(&col, &root, OgcApiKind::Styles, fmt);
    if fmt == ResponseFormat::Html {
        let extent_json = info
            .extent
            .as_ref()
            .and_then(|e| serde_json::to_string_pretty(e).ok())
            .unwrap_or_default();
        let html = state.html.render(
            "collection.html",
            context! {
                page_title => info.title.clone().unwrap_or_else(|| info.id.clone()),
                api_name => "OGC API - Styles",
                root_href => root,
                collection => info,
                extent_json => extent_json,
            },
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(
            StatusCode::OK,
            ResponseFormat::Json,
            &info,
            state,
            &ctx,
            &[],
        )
    }
}

pub async fn list_collection_styles_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_collection_styles_impl(
        &state,
        None,
        &collection_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn list_collection_styles_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_collection_styles_impl(
        &state,
        Some(&ws),
        &collection_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn list_collection_styles_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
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
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-styles",
        "collection_styles",
        AccessMode::Read,
    )?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Styles);

    let mut style_ids = Vec::new();
    let mut default_style_name = None;
    if let Some(def_id) = col.layer.default_style_id {
        style_ids.push(def_id);
        if let Some(st) = snap.styles_by_id.get(&def_id) {
            default_style_name = Some(st.name.clone());
        }
    }
    for alt_id in &col.layer.alternate_style_ids {
        if !style_ids.contains(alt_id) {
            style_ids.push(*alt_id);
        }
    }

    let styles: Vec<Value> = style_ids
        .into_iter()
        .filter_map(|sid| snap.styles_by_id.get(&sid))
        .map(|st| serialize_style_summary(&root, st))
        .collect();

    let payload = json!({
        "default": default_style_name,
        "styles": styles,
        "links": self_and_alternate_links(
            &format!("{root}/collections/{}/styles", col.collection_id),
            &[],
            fmt,
            &[ResponseFormat::Json, ResponseFormat::Html],
            &format!("Styles for {}", col.collection_id)
        )
    });

    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "styles.html",
            context! {
                page_title => format!("Styles — {}", col.collection_id),
                api_name => "OGC API - Styles",
                root_href => root,
                heading => format!("Styles for {}", col.collection_id),
                styles => styles,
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

// ---------------------------------------------------------------------------
// Style Lookup, Compilation & Fallback Format Conversion Helpers
// ---------------------------------------------------------------------------

fn find_style_by_id_or_name(
    snap: &CatalogSnapshot,
    scope: Option<&WorkspaceInfo>,
    raw: &str,
) -> GsResult<Arc<StyleInfo>> {
    if let Ok(sid) = StyleId::parse_str(raw) {
        if let Some(st) = snap.styles_by_id.get(&sid) {
            return Ok(Arc::clone(st));
        }
    }
    // Prefer workspace-scoped match first, then global style.
    if let Some(ws) = scope {
        for st in snap.styles_by_id.values() {
            if st.name == raw && st.workspace_id == Some(ws.id) {
                return Ok(Arc::clone(st));
            }
        }
    }
    for st in snap.styles_by_id.values() {
        if st.name == raw && st.workspace_id.is_none() {
            return Ok(Arc::clone(st));
        }
    }
    for st in snap.styles_by_id.values() {
        if st.name == raw {
            return Ok(Arc::clone(st));
        }
    }
    Err(GsError::not_found("style", raw))
}

fn serialize_style_summary(root: &str, style: &StyleInfo) -> Value {
    let href = format!("{root}/styles/{}", style.name);
    let title = style
        .compiled_ir
        .as_ref()
        .and_then(|ir| ir.title.clone())
        .or_else(|| {
            (!style.raw_content.trim().is_empty())
                .then(|| {
                    UnifiedStyleCompiler::new()
                        .parse(style.format, &style.raw_content)
                        .ok()
                        .and_then(|(ir, _)| ir.title)
                })
                .flatten()
        })
        .unwrap_or_else(|| style.name.clone());
    json!({
        "id": style.name,
        "title": title,
        "links": [
            link(format!("{href}?f=mbstyle"), "stylesheet", Some(ResponseFormat::MaplibreJson.media_type()), Some("MapLibre Style JSON")),
            link(format!("{href}?f=sld10"), "stylesheet", Some(ResponseFormat::Sld10.media_type()), Some("OGC SLD 1.0")),
            link(format!("{href}?f=sld11"), "stylesheet", Some(ResponseFormat::Sld11.media_type()), Some("OGC SE / SLD 1.1")),
            link(format!("{href}/metadata"), "describedby", Some(ResponseFormat::Json.media_type()), Some("Metadata")),
            link(format!("{href}?f=html"), "alternate", Some(ResponseFormat::Html.media_type()), Some("HTML View")),
        ]
    })
}

fn style_format_to_response_format(fmt: StyleFormat) -> ResponseFormat {
    match fmt {
        StyleFormat::MaplibreJson => ResponseFormat::MaplibreJson,
        StyleFormat::Sld10 => ResponseFormat::Sld10,
        StyleFormat::Sld11 => ResponseFormat::Sld11,
    }
}

fn detect_incoming_style_format(
    headers: &HeaderMap,
    f_param: Option<&str>,
    raw: &str,
) -> OgcApiResult<StyleFormat> {
    if let Some(f) = f_param.and_then(ResponseFormat::parse_token) {
        return match f {
            ResponseFormat::MaplibreJson | ResponseFormat::Json => Ok(StyleFormat::MaplibreJson),
            ResponseFormat::Sld10 => Ok(StyleFormat::Sld10),
            ResponseFormat::Sld11 => Ok(StyleFormat::Sld11),
            other => Err(OgcApiError::unsupported_media_type(
                other.query_token(),
                "unsupported style encoding",
            )),
        };
    }
    if let Some(ct) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    {
        let lc = ct.to_ascii_lowercase();
        if lc.contains("mapbox") || lc.contains("json") {
            return Ok(StyleFormat::MaplibreJson);
        }
        if lc.contains("sld") || lc.contains("xml") {
            return if lc.contains("1.1")
                || raw.contains("version=\"1.1")
                || raw.contains("se:FeatureTypeStyle")
            {
                Ok(StyleFormat::Sld11)
            } else {
                Ok(StyleFormat::Sld10)
            };
        }
    }
    let trimmed = raw.trim_start();
    if trimmed.starts_with('{') {
        Ok(StyleFormat::MaplibreJson)
    } else if trimmed.starts_with('<') {
        if raw.contains("version=\"1.1") || raw.contains("se:FeatureTypeStyle") {
            Ok(StyleFormat::Sld11)
        } else {
            Ok(StyleFormat::Sld10)
        }
    } else {
        Err(OgcApiError::unsupported_media_type(
            "unknown",
            "unable to determine style format (expected MapLibre JSON or SLD XML)",
        ))
    }
}

fn compile_style_ir(state: &OgcApiAppState, format: StyleFormat, raw: &str) -> GsResult<StyleIR> {
    if let Some(ref compiler) = state.style_compiler {
        return compiler.parse(format, raw).map(|(ir, _report)| ir);
    }
    match format {
        StyleFormat::MaplibreJson => {
            let val: Value = serde_json::from_str(raw).map_err(|e| GsError::Style {
                message: format!("invalid MapLibre Style JSON: {e}"),
            })?;
            let name = val
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("unnamed")
                .to_owned();
            Ok(StyleIR {
                name: name.clone(),
                title: Some(name),
                abstract_text: None,
                feature_type_styles: vec![FeatureTypeStyleIr {
                    name: Some("default".to_owned()),
                    rules: vec![StyleRule {
                        name: "default".to_owned(),
                        title: Some("Default".to_owned()),
                        filter: None,
                        else_filter: false,
                        scale_range: ScaleRange::default(),
                        symbolizers: vec![Symbolizer::Polygon {
                            fill_color: Some(RgbaColor {
                                r: 0.22,
                                g: 0.74,
                                b: 0.97,
                                a: 0.65,
                            }),
                            fill_opacity: 0.65,
                            stroke_color: Some(RgbaColor {
                                r: 0.01,
                                g: 0.41,
                                b: 0.63,
                                a: 1.0,
                            }),
                            stroke_width: 1.5,
                            dash_array: Vec::new(),
                        }],
                    }],
                    render_transform: None,
                }],
                metadata: BTreeMap::new(),
            })
        }
        StyleFormat::Sld10 | StyleFormat::Sld11 => {
            if !raw.contains('<') || !raw.contains("StyledLayerDescriptor") {
                return Err(GsError::Style {
                    message: "invalid SLD XML: missing StyledLayerDescriptor root element"
                        .to_owned(),
                });
            }
            Ok(StyleIR {
                name: "sld_style".to_owned(),
                title: Some("SLD Style".to_owned()),
                abstract_text: None,
                feature_type_styles: Vec::new(),
                metadata: BTreeMap::new(),
            })
        }
    }
}

fn emit_style_format(
    state: &OgcApiAppState,
    ir: &StyleIR,
    target: StyleFormat,
) -> GsResult<String> {
    if let Some(ref compiler) = state.style_compiler {
        return compiler.emit(ir, target).map(|(raw, _report)| raw);
    }
    match target {
        StyleFormat::MaplibreJson => {
            let doc = json!({
                "version": 8,
                "name": ir.name,
                "sources": {},
                "layers": [
                    {
                        "id": format!("{}-fill", ir.name),
                        "type": "fill",
                        "source": ir.name,
                        "paint": {
                            "fill-color": "#38bdf8",
                            "fill-opacity": 0.65,
                            "fill-outline-color": "#0369a1"
                        }
                    }
                ]
            });
            serde_json::to_string_pretty(&doc).map_err(|e| GsError::internal(e.to_string()))
        }
        StyleFormat::Sld10 => Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <StyledLayerDescriptor version=\"1.0.0\" xmlns=\"http://www.opengis.net/sld\" xmlns:ogc=\"http://www.opengis.net/ogc\">\n  \
               <NamedLayer>\n    \
                 <Name>{name}</Name>\n    \
                 <UserStyle>\n      \
                   <Title>{title}</Title>\n      \
                   <FeatureTypeStyle>\n        \
                     <Rule>\n          \
                       <Name>default</Name>\n          \
                       <PolygonSymbolizer>\n            \
                         <Fill><CssParameter name=\"fill\">#38bdf8</CssParameter><CssParameter name=\"fill-opacity\">0.65</CssParameter></Fill>\n            \
                         <Stroke><CssParameter name=\"stroke\">#0369a1</CssParameter><CssParameter name=\"stroke-width\">1.5</CssParameter></Stroke>\n          \
                       </PolygonSymbolizer>\n        \
                     </Rule>\n      \
                   </FeatureTypeStyle>\n    \
                 </UserStyle>\n  \
               </NamedLayer>\n\
             </StyledLayerDescriptor>",
            name = xml_escape(&ir.name),
            title = xml_escape(ir.title.as_deref().unwrap_or(&ir.name))
        )),
        StyleFormat::Sld11 => Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <StyledLayerDescriptor version=\"1.1.0\" xmlns=\"http://www.opengis.net/sld\" xmlns:se=\"http://www.opengis.net/se\">\n  \
               <NamedLayer>\n    \
                 <se:Name>{name}</se:Name>\n    \
                 <UserStyle>\n      \
                   <se:Name>{name}</se:Name>\n      \
                   <se:Description><se:Title>{title}</se:Title></se:Description>\n      \
                   <se:FeatureTypeStyle>\n        \
                     <se:Rule>\n          \
                       <se:Name>default</se:Name>\n          \
                       <se:PolygonSymbolizer>\n            \
                         <se:Fill><se:SvgParameter name=\"fill\">#38bdf8</se:SvgParameter></se:Fill>\n            \
                         <se:Stroke><se:SvgParameter name=\"stroke\">#0369a1</se:SvgParameter></se:Stroke>\n          \
                       </se:PolygonSymbolizer>\n        \
                     </se:Rule>\n      \
                   </se:FeatureTypeStyle>\n    \
                 </UserStyle>\n  \
               </NamedLayer>\n\
             </StyledLayerDescriptor>",
            name = xml_escape(&ir.name),
            title = xml_escape(ir.title.as_deref().unwrap_or(&ir.name))
        )),
    }
}
