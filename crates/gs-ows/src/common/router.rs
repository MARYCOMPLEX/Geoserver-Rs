//! Axum OWS router, virtual service path resolution, and unified dispatcher pipeline
//! (`OWS-01`, `OWS-06`, `OWS-11`, `OWS-14`, `EXT-03`).

use crate::common::exception::{format_exception_response, ExceptionFormat};
use crate::common::kvp::{parse_env_param, ParsedKvp};
use crate::common::url_builder::PublicUrlBuilder;
use crate::common::version::negotiate_version;
use crate::common::xml::{parse_service_name, parse_xml_post_envelope};
use crate::state::OwsAppState;
use crate::{wcs, wfs, wms, wmts, OwsRequest, OwsServiceType};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use compact_str::CompactString;
use gs_catalog::{CatalogSnapshot, PublishedRef};
use gs_kernel::{
    GsError, GsResult, RequestCancelPair, RequestContext, SecurityPrincipal, VirtualServiceScope,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Build the complete Axum router for the classic OGC Web Services stack (`OWS-01`).
///
/// Mounts:
/// - Global: `/geoserver/{ows|wms|wfs|wcs|gwc/service/wmts}`
/// - Workspace virtual service: `/geoserver/{workspace}/{ows|wms|wfs|wcs|gwc/service/wmts}`
/// - Layer virtual service: `/geoserver/{workspace}/{layer}/{ows|wms|wfs|wcs}`
/// - WMTS REST, XYZ, TMS 1.0, TileJSON 3.0 (global + workspace scoped)
/// - Local OGC XSD schemas (`/geoserver/schemas/{*path}`, `OWS-14`)
pub fn build_ows_router(state: OwsAppState) -> Router {
    Router::new()
        // Local offline OGC schema definitions (OWS-14)
        .route("/geoserver/schemas/{*path}", get(serve_local_schema))
        // Global OWS endpoints
        .route("/geoserver/ows", get(global_ows).post(global_ows))
        .route("/geoserver/wms", get(global_wms).post(global_wms))
        .route("/geoserver/wfs", get(global_wfs).post(global_wfs))
        .route("/geoserver/wcs", get(global_wcs).post(global_wcs))
        .route(
            "/geoserver/gwc/service/wmts",
            get(global_wmts).post(global_wmts),
        )
        // Global WMTS REST (GetTile & GetFeatureInfo)
        .route(
            "/geoserver/gwc/service/wmts/rest/{layer}/{style}/{tilematrixset}/{tilematrix}/{tilerow}/{tilecol}",
            get(wmts::handlers::wmts_rest_get_tile_global),
        )
        .route(
            "/geoserver/gwc/service/wmts/rest/{layer}/{style}/{tilematrixset}/{tilematrix}/{tilerow}/{tilecol}/{j}/{i}",
            get(wmts::handlers::wmts_rest_feature_info_global),
        )
        // Global XYZ & TileJSON 3.0
        .route(
            "/geoserver/tiles/{layer}/tilejson.json",
            get(wmts::handlers::tilejson_global),
        )
        .route(
            "/geoserver/tiles/{layer}/{z}/{x}/{y_ext}",
            get(wmts::handlers::xyz_tile_global),
        )
        // Global TMS 1.0
        .route(
            "/geoserver/gwc/service/tms/1.0.0",
            get(wmts::handlers::tms_root_global),
        )
        .route(
            "/geoserver/gwc/service/tms/1.0.0/{layer}",
            get(wmts::handlers::tms_layer_global),
        )
        .route(
            "/geoserver/gwc/service/tms/1.0.0/{layer}/{z}/{x}/{y_ext}",
            get(wmts::handlers::tms_tile_global),
        )
        // Workspace virtual service endpoints
        .route("/geoserver/{workspace}/ows", get(ws_ows).post(ws_ows))
        .route("/geoserver/{workspace}/wms", get(ws_wms).post(ws_wms))
        .route("/geoserver/{workspace}/wfs", get(ws_wfs).post(ws_wfs))
        .route("/geoserver/{workspace}/wcs", get(ws_wcs).post(ws_wcs))
        .route(
            "/geoserver/{workspace}/gwc/service/wmts",
            get(ws_wmts).post(ws_wmts),
        )
        // Workspace WMTS REST / XYZ / TileJSON / TMS
        .route(
            "/geoserver/{workspace}/gwc/service/wmts/rest/{layer}/{style}/{tilematrixset}/{tilematrix}/{tilerow}/{tilecol}",
            get(wmts::handlers::wmts_rest_get_tile_ws),
        )
        .route(
            "/geoserver/{workspace}/gwc/service/wmts/rest/{layer}/{style}/{tilematrixset}/{tilematrix}/{tilerow}/{tilecol}/{j}/{i}",
            get(wmts::handlers::wmts_rest_feature_info_ws),
        )
        .route(
            "/geoserver/{workspace}/tiles/{layer}/tilejson.json",
            get(wmts::handlers::tilejson_ws),
        )
        .route(
            "/geoserver/{workspace}/tiles/{layer}/{z}/{x}/{y_ext}",
            get(wmts::handlers::xyz_tile_ws),
        )
        .route(
            "/geoserver/{workspace}/gwc/service/tms/1.0.0",
            get(wmts::handlers::tms_root_ws),
        )
        .route(
            "/geoserver/{workspace}/gwc/service/tms/1.0.0/{layer}",
            get(wmts::handlers::tms_layer_ws),
        )
        .route(
            "/geoserver/{workspace}/gwc/service/tms/1.0.0/{layer}/{z}/{x}/{y_ext}",
            get(wmts::handlers::tms_tile_ws),
        )
        // Layer-level virtual service endpoints
        .route(
            "/geoserver/{workspace}/{layer}/ows",
            get(layer_ows).post(layer_ows),
        )
        .route(
            "/geoserver/{workspace}/{layer}/wms",
            get(layer_wms).post(layer_wms),
        )
        .route(
            "/geoserver/{workspace}/{layer}/wfs",
            get(layer_wfs).post(layer_wfs),
        )
        .route(
            "/geoserver/{workspace}/{layer}/wcs",
            get(layer_wcs).post(layer_wcs),
        )
        .with_state(state)
}

/// Optional authenticated principal injected into Axum request extensions by upstream auth middleware.
#[derive(Debug, Clone)]
pub struct InjectedPrincipal(pub Arc<SecurityPrincipal>);

/// Resolve [`VirtualServiceScope`] from optional workspace/layer path segments.
pub fn resolve_virtual_scope(
    snapshot: &CatalogSnapshot,
    workspace: Option<&str>,
    layer: Option<&str>,
) -> GsResult<VirtualServiceScope> {
    let Some(ws_name) = workspace else {
        return Ok(VirtualServiceScope::Global);
    };
    let ws_id = *snapshot
        .workspaces_by_name
        .get(ws_name)
        .ok_or_else(|| GsError::not_found("Workspace", ws_name))?;
    if let Some(layer_name) = layer {
        let published = snapshot
            .published_by_qname
            .get(&(ws_id, CompactString::new(layer_name)))
            .copied()
            .ok_or_else(|| GsError::not_found("Layer", format!("{ws_name}:{layer_name}")))?;
        match published {
            PublishedRef::Layer(layer_id) => Ok(VirtualServiceScope::Layer {
                workspace_id: ws_id,
                layer_id,
            }),
            PublishedRef::LayerGroup(_) => Ok(VirtualServiceScope::Workspace {
                workspace_id: ws_id,
            }),
        }
    } else {
        Ok(VirtualServiceScope::Workspace {
            workspace_id: ws_id,
        })
    }
}

/// Construct a request-scoped [`RequestContext`] paired with its RAII cancellation [`RequestCancelPair`].
pub fn build_request_context(
    state: &OwsAppState,
    headers: &HeaderMap,
    extensions: &http::Extensions,
    scope: VirtualServiceScope,
    service_for_env: Option<OwsServiceType>,
    kvp_env: Option<&str>,
    snapshot: &CatalogSnapshot,
) -> (RequestContext, RequestCancelPair) {
    let cfg = state.config.read();
    let cancel_pair = RequestCancelPair::new();

    let principal = if let Some(existing) = extensions.get::<Arc<RequestContext>>() {
        Arc::clone(&existing.principal)
    } else if let Some(injected) = extensions.get::<InjectedPrincipal>() {
        Arc::clone(&injected.0)
    } else {
        Arc::new(SecurityPrincipal::anonymous())
    };

    let mut env_vars: HashMap<String, serde_json::Value> = HashMap::new();
    if let Some(svc) = service_for_env {
        let svc_cfg = cfg.effective_service_config(scope.workspace_id(), svc);
        for (k, v) in svc_cfg.default_env_vars {
            env_vars.insert(k, v);
        }
    }
    if let Some(raw_env) = kvp_env {
        for (k, v) in parse_env_param(raw_env) {
            env_vars.insert(k, v);
        }
    }

    let url_builder = PublicUrlBuilder::from_request(&cfg, headers, scope, snapshot);
    let mut ctx = RequestContext::new(cfg.runtime_mode, (*principal).clone())
        .with_virtual_scope(scope)
        .with_cancel_token(cancel_pair.token.clone())
        .with_env_vars(env_vars)
        .with_base_url(url_builder.geoserver_base);

    if let Some(lang) = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
    {
        ctx = ctx.with_language(lang.to_owned());
    }
    (ctx, cancel_pair)
}

async fn global_ows(
    State(state): State<OwsAppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state, None, None, None, method, uri, headers, extensions, body,
    )
    .await
}

async fn global_wms(
    State(state): State<OwsAppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wms),
        None,
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn global_wfs(
    State(state): State<OwsAppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wfs),
        None,
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn global_wcs(
    State(state): State<OwsAppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wcs),
        None,
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn global_wmts(
    State(state): State<OwsAppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wmts),
        None,
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn ws_ows(
    State(state): State<OwsAppState>,
    Path(workspace): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        None,
        Some(workspace),
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn ws_wms(
    State(state): State<OwsAppState>,
    Path(workspace): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wms),
        Some(workspace),
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn ws_wfs(
    State(state): State<OwsAppState>,
    Path(workspace): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wfs),
        Some(workspace),
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn ws_wcs(
    State(state): State<OwsAppState>,
    Path(workspace): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wcs),
        Some(workspace),
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn ws_wmts(
    State(state): State<OwsAppState>,
    Path(workspace): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wmts),
        Some(workspace),
        None,
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn layer_ows(
    State(state): State<OwsAppState>,
    Path((workspace, layer)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        None,
        Some(workspace),
        Some(layer),
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn layer_wms(
    State(state): State<OwsAppState>,
    Path((workspace, layer)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wms),
        Some(workspace),
        Some(layer),
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn layer_wfs(
    State(state): State<OwsAppState>,
    Path((workspace, layer)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wfs),
        Some(workspace),
        Some(layer),
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

async fn layer_wcs(
    State(state): State<OwsAppState>,
    Path((workspace, layer)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    dispatch_ows(
        state,
        Some(OwsServiceType::Wcs),
        Some(workspace),
        Some(layer),
        method,
        uri,
        headers,
        extensions,
        body,
    )
    .await
}

/// Core OWS dispatcher shared across all GET/POST and global/virtual-service endpoints.
#[allow(clippy::too_many_arguments)]
async fn dispatch_ows(
    state: OwsAppState,
    route_service: Option<OwsServiceType>,
    workspace_path: Option<String>,
    layer_path: Option<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
    body: Bytes,
) -> Response {
    let snapshot = state.snapshot();
    let parsed_kvp = ParsedKvp::from_query(uri.query());
    let fallback_service = route_service.unwrap_or(OwsServiceType::Wms);

    // 1. Resolve virtual service scope
    let scope =
        match resolve_virtual_scope(&snapshot, workspace_path.as_deref(), layer_path.as_deref()) {
            Ok(s) => s,
            Err(err) => {
                let req_id = uuid::Uuid::now_v7();
                let fmt = ExceptionFormat::resolve(
                    fallback_service,
                    parsed_kvp.get("VERSION"),
                    parsed_kvp.get("EXCEPTIONS"),
                    None,
                    None,
                );
                return format_exception_response(&err, fmt, req_id, true);
            }
        };

    // 2. Parse request envelope (GET KVP / POST form / POST XML)
    let (max_xml_bytes, max_xml_depth, cite_strict, cfg_snapshot) = {
        let cfg = state.config.read();
        (
            cfg.max_xml_body_bytes,
            cfg.max_xml_depth,
            cfg.cite_strict,
            cfg.clone(),
        )
    };

    let parsed_req_res = parse_incoming_request(
        route_service,
        &method,
        &headers,
        &parsed_kvp,
        &body,
        max_xml_bytes,
        max_xml_depth,
    );

    let (ows_req, effective_kvp) = match parsed_req_res {
        Ok(v) => v,
        Err(err) => {
            let req_id = uuid::Uuid::now_v7();
            let fmt = ExceptionFormat::resolve(
                fallback_service,
                parsed_kvp.get("VERSION"),
                parsed_kvp.get("EXCEPTIONS"),
                parsed_kvp.get("WIDTH").and_then(|s| s.parse().ok()),
                parsed_kvp.get("HEIGHT").and_then(|s| s.parse().ok()),
            );
            return format_exception_response(&err, fmt, req_id, true);
        }
    };

    // 3. Build immutable RequestContext + DropGuard cancellation pair
    let (ctx, cancel_guard) = build_request_context(
        &state,
        &headers,
        &extensions,
        scope,
        Some(ows_req.service),
        ows_req.kvp.get("ENV").map(String::as_str),
        &snapshot,
    );
    let svc_cfg = cfg_snapshot.effective_service_config(scope.workspace_id(), ows_req.service);
    let url_builder = PublicUrlBuilder::from_request(&cfg_snapshot, &headers, scope, &snapshot);

    let exc_format = ExceptionFormat::resolve(
        ows_req.service,
        ows_req.version.as_deref(),
        ows_req.kvp.get("EXCEPTIONS").map(String::as_str),
        ows_req.kvp.get("WIDTH").and_then(|s| s.parse().ok()),
        ows_req.kvp.get("HEIGHT").and_then(|s| s.parse().ok()),
    );

    // 4. DispatcherCallback::on_init
    let callbacks: Vec<Arc<dyn crate::DispatcherCallback>> = state.callbacks.read().clone();
    for cb in &callbacks {
        if let Err(err) = cb.on_init(&ctx).await {
            return format_exception_response(
                &err,
                exc_format,
                ctx.request_id,
                svc_cfg.verbose_exceptions,
            );
        }
    }

    // 5. Check service enabled/disabled (OWS-06)
    if !svc_cfg.enabled {
        let err = GsError::UnsupportedOperation {
            operation: format!("{:?}", ows_req.service),
            message: format!("service {:?} is disabled for this scope", ows_req.service),
        };
        let resp =
            format_exception_response(&err, exc_format, ctx.request_id, svc_cfg.verbose_exceptions);
        for cb in &callbacks {
            cb.on_finished(&ctx, &ows_req, resp.status().as_u16()).await;
        }
        return resp;
    }

    // 6. Version negotiation (OWS-04) + CITE strictness (OWS-12)
    let negotiated_version = match negotiate_version(
        ows_req.service,
        &ows_req.operation,
        ows_req.version.as_deref(),
        ows_req.kvp.get("ACCEPTVERSIONS").map(String::as_str),
        cite_strict,
    ) {
        Ok(v) => v,
        Err(err) => {
            let resp = format_exception_response(
                &err,
                exc_format,
                ctx.request_id,
                svc_cfg.verbose_exceptions,
            );
            for cb in &callbacks {
                cb.on_finished(&ctx, &ows_req, resp.status().as_u16()).await;
            }
            return resp;
        }
    };

    let mut dispatched_req = ows_req;
    dispatched_req.version = Some(negotiated_version.clone());

    // Recompute exception format now that version is negotiated!
    let exc_format = ExceptionFormat::resolve(
        dispatched_req.service,
        Some(&negotiated_version),
        dispatched_req.kvp.get("EXCEPTIONS").map(String::as_str),
        dispatched_req.kvp.get("WIDTH").and_then(|s| s.parse().ok()),
        dispatched_req
            .kvp
            .get("HEIGHT")
            .and_then(|s| s.parse().ok()),
    );

    // 7. DispatcherCallback::on_dispatched
    for cb in &callbacks {
        if let Err(err) = cb.on_dispatched(&ctx, &dispatched_req).await {
            let resp = format_exception_response(
                &err,
                exc_format,
                ctx.request_id,
                svc_cfg.verbose_exceptions,
            );
            for c2 in &callbacks {
                c2.on_finished(&ctx, &dispatched_req, resp.status().as_u16())
                    .await;
            }
            return resp;
        }
    }

    // 8. Dispatch to protocol module
    let result = match dispatched_req.service {
        OwsServiceType::Wms => {
            wms::handle_wms(
                &state,
                &snapshot,
                &ctx,
                &dispatched_req,
                &headers,
                &url_builder,
                &svc_cfg,
                &cfg_snapshot.provider,
            )
            .await
        }
        OwsServiceType::Wfs => {
            wfs::handle_wfs(
                &state,
                &snapshot,
                &ctx,
                &dispatched_req,
                &effective_kvp,
                &headers,
                &url_builder,
                &svc_cfg,
                &cfg_snapshot.provider,
            )
            .await
        }
        OwsServiceType::Wmts => {
            wmts::handle_wmts(
                &state,
                &snapshot,
                &ctx,
                &dispatched_req,
                &headers,
                &url_builder,
                &svc_cfg,
                &cfg_snapshot.provider,
            )
            .await
        }
        OwsServiceType::Wcs => {
            wcs::handle_wcs(
                &state,
                &snapshot,
                &ctx,
                &dispatched_req,
                &effective_kvp,
                &headers,
                &url_builder,
                &svc_cfg,
                &cfg_snapshot.provider,
            )
            .await
        }
    };

    let mut resp = match result {
        Ok(r) => r,
        Err(err) => {
            format_exception_response(&err, exc_format, ctx.request_id, svc_cfg.verbose_exceptions)
        }
    };

    if let Ok(hv) = HeaderValue::from_str(&ctx.request_id.to_string()) {
        resp.headers_mut().insert("x-request-id", hv);
    }

    // 9. DispatcherCallback::on_finished
    let status_u16 = resp.status().as_u16();
    for cb in &callbacks {
        cb.on_finished(&ctx, &dispatched_req, status_u16).await;
    }

    // Disarm the request-handler DropGuard before returning the response so spawned
    // streaming WFS/WCS bodies stay alive until the client finishes polling (or drops
    // the body, which terminates producers via channel close).
    let _ = cancel_guard.guard.disarm();
    resp
}

fn parse_incoming_request(
    route_service: Option<OwsServiceType>,
    method: &Method,
    headers: &HeaderMap,
    query_kvp: &ParsedKvp,
    body: &Bytes,
    max_xml_bytes: usize,
    max_xml_depth: usize,
) -> GsResult<(OwsRequest, ParsedKvp)> {
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    // POST XML
    if *method == Method::POST && !body.is_empty() && !ct.contains("x-www-form-urlencoded") {
        let xml_str = std::str::from_utf8(body).map_err(|_| GsError::InvalidParameter {
            locator: "xml".to_owned(),
            message: "POST XML body must be valid UTF-8".to_owned(),
        })?;
        let trimmed = xml_str.trim();
        if trimmed.starts_with('<') {
            let env =
                parse_xml_post_envelope(trimmed, route_service, max_xml_bytes, max_xml_depth)?;
            let mut merged_kvp = query_kvp.clone();
            for (k, v) in env.kvp {
                merged_kvp
                    .single
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
                merged_kvp.multi.entry(k).or_default().push(v);
            }
            let version = env
                .version
                .or_else(|| merged_kvp.get("VERSION").map(ToOwned::to_owned));
            let req = OwsRequest {
                service: env.service,
                version,
                operation: env.operation,
                kvp: merged_kvp.single.clone(),
                xml_body: Some(trimmed.to_owned()),
            };
            return Ok((req, merged_kvp));
        }
    }

    // POST form-urlencoded merges with query params
    let mut kvp = query_kvp.clone();
    if *method == Method::POST && !body.is_empty() && ct.contains("x-www-form-urlencoded") {
        if let Ok(form_str) = std::str::from_utf8(body) {
            let form_kvp = ParsedKvp::from_query(Some(form_str));
            for (k, v) in form_kvp.single {
                kvp.single.insert(k, v);
            }
            for (k, vals) in form_kvp.multi {
                kvp.multi.entry(k).or_default().extend(vals);
            }
        }
    }

    // Determine SERVICE
    let service = if let Some(raw_svc) = kvp.get("SERVICE") {
        parse_service_name(raw_svc)?
    } else if let Some(rs) = route_service {
        rs
    } else {
        return Err(GsError::MissingParameter {
            locator: "SERVICE".to_owned(),
            message: "SERVICE parameter is required on /ows endpoint".to_owned(),
        });
    };

    // Determine REQUEST / operation
    let operation = kvp
        .get("REQUEST")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| GsError::MissingParameter {
            locator: "REQUEST".to_owned(),
            message: "REQUEST parameter is required".to_owned(),
        })?;

    let version = kvp
        .get("VERSION")
        .or_else(|| kvp.get("WMTVER"))
        .map(ToOwned::to_owned);

    let req = OwsRequest {
        service,
        version,
        operation,
        kvp: kvp.single.clone(),
        xml_body: None,
    };
    Ok((req, kvp))
}

/// Serve bundled offline OGC XML Schema definitions at `/geoserver/schemas/{*path}` (`OWS-14`).
async fn serve_local_schema(Path(path): Path<String>) -> Response {
    let clean = path.trim_start_matches('/');
    if clean.contains("..") || clean.contains('\\') {
        return (StatusCode::BAD_REQUEST, "invalid schema path").into_response();
    }
    let body = match clean {
        "wms/1.3.0/capabilities_1_3_0.xsd" => Some(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="http://www.opengis.net/wms" elementFormDefault="qualified">
  <xs:element name="WMS_Capabilities" type="xs:anyType"/>
</xs:schema>"#,
        ),
        "wfs/2.0/wfs.xsd" => Some(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="http://www.opengis.net/wfs/2.0" elementFormDefault="qualified">
  <xs:element name="WFS_Capabilities" type="xs:anyType"/>
  <xs:element name="FeatureCollection" type="xs:anyType"/>
</xs:schema>"#,
        ),
        "wcs/2.0/wcsAll.xsd" => Some(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="http://www.opengis.net/wcs/2.0" elementFormDefault="qualified">
  <xs:element name="Capabilities" type="xs:anyType"/>
  <xs:element name="CoverageDescriptions" type="xs:anyType"/>
</xs:schema>"#,
        ),
        "wmts/1.0/wmtsGetCapabilities_response.xsd" => Some(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="http://www.opengis.net/wmts/1.0" elementFormDefault="qualified">
  <xs:element name="Capabilities" type="xs:anyType"/>
</xs:schema>"#,
        ),
        _ => None,
    };

    match body {
        Some(xsd) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
            xsd,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "schema not found").into_response(),
    }
}
