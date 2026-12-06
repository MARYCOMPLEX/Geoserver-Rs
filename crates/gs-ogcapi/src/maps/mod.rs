//! OGC API - Maps Part 1 handlers (`OAM-01`..`OAM-03`).
//!
//! Endpoints:
//! - `/`, `/conformance`, `/api`
//! - `/map` (multi-layer dataset map)
//! - `/collections`, `/collections/{collectionId}`
//! - `/collections/{collectionId}/map` (`bbox`, `width`, `height`, `crs`, `styles`, `datetime`, `bgcolor`, `transparent`, `f`)
//! - `/collections/{collectionId}/map/legend` (`OAM-03`)
//! - `/collections/{collectionId}/map/tiles/{tileMatrixSetId}/{z}/{y}/{x}` (`OAM-02`)

pub mod render_fallback;

use crate::common::collections::{
    build_collection_info, list_visible_collections, resolve_collection, resolve_workspace_scope,
    CollectionsResponse,
};
use crate::common::crs::{
    content_crs_header_value, default_supported_crs_uris, parse_bbox_param, parse_crs_param,
    transform_bbox,
};
use crate::common::links::self_and_alternate_links;
use crate::common::negotiation::{negotiate_format, ResponseFormat};
use crate::common::problem::{OgcApiResult, CONTENT_CRS_HEADER};
use crate::common::{
    api_root_href, build_request_context, build_response, handle_conformance, handle_landing_page,
    handle_openapi, html_response, json_response,
};
use crate::features::FormatQuery;
use crate::maps::render_fallback::{
    parse_bg_color, render_collections_fallback, render_legend_fallback,
};
use crate::state::{OgcApiAppState, ResolvedCollection};
use crate::tiles::{find_style_ir, get_tile_impl, resolve_layer_style, TileQuery};
use crate::OgcApiKind;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, Iso8601Temporal, RequestContext};
use gs_render::{LegendRequest, RenderFormat, RenderLayerSpec, RenderRequest};
use gs_security::AccessMode;
use gs_store_api::{DimensionSlice, DimensionValue};
use minijinja::context;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Query parameters for OGC API - Maps `/map` and `/collections/{id}/map` (`OAM-01`).
#[derive(Debug, Default, Deserialize)]
pub struct MapQuery {
    pub f: Option<String>,
    pub bbox: Option<String>,
    #[serde(rename = "bbox-crs")]
    pub bbox_crs: Option<String>,
    pub crs: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub styles: Option<String>,
    pub style: Option<String>,
    pub collections: Option<String>,
    pub datetime: Option<String>,
    pub bgcolor: Option<String>,
    pub transparent: Option<bool>,
    pub dpi: Option<f64>,
}

/// Query parameters for `/collections/{id}/map/legend` (`OAM-03`).
#[derive(Debug, Default, Deserialize)]
pub struct LegendQuery {
    pub f: Option<String>,
    pub style: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub scale: Option<f64>,
}

// ---------------------------------------------------------------------------
// Common API metadata endpoints for OGC API - Maps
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
        OgcApiKind::Maps,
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
        OgcApiKind::Maps,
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
        OgcApiKind::Maps,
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
        OgcApiKind::Maps,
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
        OgcApiKind::Maps,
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
        OgcApiKind::Maps,
    )
}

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
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Maps);

    let visible =
        list_visible_collections(state, &ctx, &snap, scope.as_deref(), None, "ogcapi-maps");
    let collections: Vec<_> = visible
        .iter()
        .map(|c| build_collection_info(c, &root, OgcApiKind::Maps, fmt))
        .collect();
    let links = self_and_alternate_links(
        &format!("{root}/collections"),
        &[],
        fmt,
        &[ResponseFormat::Json, ResponseFormat::Html],
        "Map Collections",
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
                page_title => "Map Collections",
                api_name => "OGC API - Maps",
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
        "ogcapi-maps",
        "collection",
        AccessMode::Read,
    )?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Maps);
    let info = build_collection_info(&col, &root, OgcApiKind::Maps, fmt);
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
                api_name => "OGC API - Maps",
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

// ---------------------------------------------------------------------------
// `/map` and `/collections/{id}/map` (`OAM-01`)
// ---------------------------------------------------------------------------

pub async fn get_dataset_map_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<MapQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    render_map_impl(&state, None, None, &headers, &q, ctx.map(|e| e.0)).await
}

pub async fn get_dataset_map_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<MapQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    render_map_impl(&state, Some(&ws), None, &headers, &q, ctx.map(|e| e.0)).await
}

pub async fn get_collection_map_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<MapQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    render_map_impl(
        &state,
        None,
        Some(&collection_id),
        &headers,
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_collection_map_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<MapQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    render_map_impl(
        &state,
        Some(&ws),
        Some(&collection_id),
        &headers,
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

async fn render_map_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: Option<&str>,
    headers: &HeaderMap,
    q: &MapQuery,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        q.f.as_deref(),
        &[
            ResponseFormat::Png,
            ResponseFormat::Jpeg,
            ResponseFormat::Webp,
            ResponseFormat::Svg,
        ],
    )?;

    let width = q.width.unwrap_or(512);
    let height = q.height.unwrap_or(512);
    if width == 0 || width > state.config.max_map_width {
        return Err(GsError::invalid_param(
            "width",
            format!("width must be between 1 and {}", state.config.max_map_width),
        )
        .into());
    }
    if height == 0 || height > state.config.max_map_height {
        return Err(GsError::invalid_param(
            "height",
            format!(
                "height must be between 1 and {}",
                state.config.max_map_height
            ),
        )
        .into());
    }

    // Reserve RGBA canvas bytes against global MemoryBudget (`KRN-17`).
    let canvas_bytes = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    let _budget_guard = state.memory_budget.try_acquire(canvas_bytes)?;

    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());

    let target_cols: Vec<ResolvedCollection> = if let Some(cid) = collection_id {
        vec![resolve_collection(
            state,
            &ctx,
            &snap,
            scope.as_deref(),
            cid,
            "ogcapi-maps",
            "map",
            AccessMode::Read,
        )?]
    } else if let Some(ref list) = q.collections {
        let mut resolved = Vec::new();
        for token in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            resolved.push(resolve_collection(
                state,
                &ctx,
                &snap,
                scope.as_deref(),
                token,
                "ogcapi-maps",
                "map",
                AccessMode::Read,
            )?);
        }
        resolved
    } else {
        list_visible_collections(state, &ctx, &snap, scope.as_deref(), None, "ogcapi-maps")
    };

    if target_cols.is_empty() {
        return Err(GsError::not_found("collection", "no map collections available").into());
    }

    let target_crs = match q.crs.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => parse_crs_param(raw)?,
        None => CrsRef::crs84(),
    };
    let bbox_crs = match q
        .bbox_crs
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => parse_crs_param(raw)?,
        None => target_crs.clone(),
    };

    let bbox = if let Some(raw_bbox) = q.bbox.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let parsed = parse_bbox_param(raw_bbox, Some(&bbox_crs), state.crs_registry.as_ref())?;
        transform_bbox(parsed, &bbox_crs, &target_crs, state.crs_registry.as_ref())?
    } else {
        let union = target_cols
            .iter()
            .filter_map(|c| c.resource.latlon_bbox.or(c.resource.native_bbox))
            .reduce(|a, b| a.union(&b))
            .unwrap_or_else(BBox2D::world_wgs84);
        transform_bbox(
            union,
            &CrsRef::crs84(),
            &target_crs,
            state.crs_registry.as_ref(),
        )
        .unwrap_or(union)
    };

    let dimensions = match q
        .datetime
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let parsed = Iso8601Temporal::parse(raw)?;
            let time = match parsed {
                Iso8601Temporal::Instant(dt) => DimensionValue::Instant(dt),
                Iso8601Temporal::Interval { start, end } => {
                    DimensionValue::TimeRange { start, end }
                }
                Iso8601Temporal::Periodic { start, end, .. } => DimensionValue::TimeRange {
                    start: Some(start),
                    end: Some(end),
                },
            };
            DimensionSlice {
                time: Some(time),
                ..Default::default()
            }
        }
        None => DimensionSlice::default(),
    };

    let transparent = q.transparent.unwrap_or(fmt != ResponseFormat::Jpeg);
    let bg_color = parse_bg_color(q.bgcolor.as_deref(), transparent)?;
    let requested_styles: Vec<Option<&str>> = q
        .styles
        .as_deref()
        .or(q.style.as_deref())
        .map(|s| {
            s.split(',')
                .map(|part| {
                    let t = part.trim();
                    if t.is_empty() {
                        None
                    } else {
                        Some(t)
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let render_format = match fmt {
        ResponseFormat::Jpeg => RenderFormat::Jpeg { quality: 85 },
        ResponseFormat::Webp => RenderFormat::WebpLossless,
        ResponseFormat::Svg => RenderFormat::Svg,
        _ => RenderFormat::Png,
    };

    let bytes = if let Some(ref renderer) = state.renderer {
        let specs: Vec<RenderLayerSpec> = target_cols
            .iter()
            .enumerate()
            .map(|(i, col)| {
                let st_name = requested_styles.get(i).copied().flatten();
                RenderLayerSpec {
                    layer_id: col.layer.id,
                    style: resolve_layer_style(
                        &snap,
                        col,
                        st_name,
                        state.style_compiler.as_deref(),
                    ),
                    filter: col.acl_decision.row_filter.clone(),
                    dimensions: dimensions.clone(),
                }
            })
            .collect();
        let req = RenderRequest {
            layers: specs,
            bbox,
            crs: target_crs.clone(),
            width,
            height,
            dpi: q.dpi.unwrap_or(90.714),
            transparent,
            bg_color,
            antialias: true,
            format: render_format,
            buffer_px: 0,
            angle_deg: 0.0,
            format_options: BTreeMap::new(),
        };
        renderer.render_map(&ctx, &req).await?.bytes.to_vec()
    } else {
        let mut store_specs = Vec::with_capacity(target_cols.len());
        for (i, col) in target_cols.iter().enumerate() {
            let handle = state.stores.resolve_store(&ctx, &col.store).await?;
            let storage_crs = col
                .resource
                .native_crs
                .clone()
                .unwrap_or_else(|| col.resource.declared_crs.clone());
            let st_name = requested_styles.get(i).copied().flatten();
            let style = find_style_ir(&snap, col, st_name, state.style_compiler.as_deref());
            store_specs.push((handle, col.resource.native_name.clone(), storage_crs, style));
        }
        render_collections_fallback(
            &ctx,
            &store_specs,
            bbox,
            &target_crs,
            width,
            height,
            bg_color,
            fmt,
            state.crs_registry.as_ref(),
        )
        .await?
    };

    Ok(build_response(
        StatusCode::OK,
        fmt.media_type(),
        bytes,
        state,
        &ctx,
        &[(CONTENT_CRS_HEADER, content_crs_header_value(&target_crs))],
    ))
}

// ---------------------------------------------------------------------------
// `/collections/{id}/map/legend` (`OAM-03`)
// ---------------------------------------------------------------------------

pub async fn get_legend_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<LegendQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_legend_impl(&state, None, &collection_id, &headers, &q, ctx.map(|e| e.0)).await
}

pub async fn get_legend_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<LegendQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_legend_impl(
        &state,
        Some(&ws),
        &collection_id,
        &headers,
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

async fn get_legend_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    headers: &HeaderMap,
    q: &LegendQuery,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        q.f.as_deref(),
        &[
            ResponseFormat::Png,
            ResponseFormat::Svg,
            ResponseFormat::Json,
            ResponseFormat::Jpeg,
        ],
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
        "ogcapi-maps",
        "legend",
        AccessMode::Read,
    )?;

    let width = q.width.unwrap_or(180).clamp(16, 1024);
    let height = q.height.unwrap_or(60).clamp(16, 1024);
    let title = col
        .layer
        .title
        .clone()
        .unwrap_or_else(|| col.collection_id.clone());

    let bytes = if let Some(ref renderer) = state.renderer {
        if fmt != ResponseFormat::Json {
            let style = resolve_layer_style(
                &snap,
                &col,
                q.style.as_deref(),
                state.style_compiler.as_deref(),
            );
            let req = LegendRequest {
                style,
                width,
                height,
                scale_denominator: q.scale,
                format: match fmt {
                    ResponseFormat::Svg => RenderFormat::Svg,
                    ResponseFormat::Jpeg => RenderFormat::Jpeg { quality: 85 },
                    _ => RenderFormat::Png,
                },
                show_labels: true,
            };
            renderer.render_legend(&ctx, &req).await?.bytes.to_vec()
        } else {
            let style = find_style_ir(
                &snap,
                &col,
                q.style.as_deref(),
                state.style_compiler.as_deref(),
            );
            render_legend_fallback(&title, style.as_ref(), width, height, fmt)?
        }
    } else {
        let style = find_style_ir(
            &snap,
            &col,
            q.style.as_deref(),
            state.style_compiler.as_deref(),
        );
        render_legend_fallback(&title, style.as_ref(), width, height, fmt)?
    };

    Ok(build_response(
        StatusCode::OK,
        fmt.media_type(),
        bytes,
        state,
        &ctx,
        &[],
    ))
}

// ---------------------------------------------------------------------------
// `/collections/{id}/map/tiles/{tmsId}/{z}/{y}/{x}` (`OAM-02`)
// ---------------------------------------------------------------------------

pub async fn get_map_tile_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path((collection_id, tms_id, z, y, x)): Path<(String, String, u8, u32, u32)>,
    headers: HeaderMap,
    Query(mut q): Query<TileQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    if q.f.is_none() {
        q.f = Some("png".to_owned());
    }
    get_tile_impl(
        &state,
        None,
        Some(&collection_id),
        &tms_id,
        z,
        y,
        x,
        &headers,
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_map_tile_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id, tms_id, z, y, x)): Path<(String, String, String, u8, u32, u32)>,
    headers: HeaderMap,
    Query(mut q): Query<TileQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    if q.f.is_none() {
        q.f = Some("png".to_owned());
    }
    get_tile_impl(
        &state,
        Some(&ws),
        Some(&collection_id),
        &tms_id,
        z,
        y,
        x,
        &headers,
        &q,
        ctx.map(|e| e.0),
    )
    .await
}
