//! OGC API - Tiles Part 1 handlers (`OAT-01`..`OAT-06`).
//!
//! Endpoints:
//! - `/`, `/conformance`, `/api`
//! - `/tileMatrixSets`, `/tileMatrixSets/{tileMatrixSetId}`
//! - `/tiles`, `/tiles/{tileMatrixSetId}`, `/tiles/{tileMatrixSetId}/{z}/{y}/{x}` (multi-layer dataset tiles)
//! - `/collections`, `/collections/{collectionId}`
//! - `/collections/{collectionId}/tiles`, `/collections/{collectionId}/tiles/{tileMatrixSetId}`
//! - `/collections/{collectionId}/tiles/{tileMatrixSetId}/{z}/{y}/{x}` (vector MVT & map raster tiles)

pub mod gridset;

pub use gridset::{
    build_cgcs2000_quad, build_web_mercator_quad, build_world_crs84_quad, compute_tile_bbox,
    serialize_tile_matrix_set, GridSetRegistry,
};

use crate::common::collections::{
    build_collection_info, list_visible_collections, resolve_collection, resolve_workspace_scope,
    CollectionsResponse,
};
use crate::common::crs::{crs_to_ogc_uri, default_supported_crs_uris, transform_geometry};
use crate::common::links::{link, self_and_alternate_links};
use crate::common::negotiation::{negotiate_format, ResponseFormat};
use crate::common::problem::OgcApiResult;
use crate::common::{
    api_root_href, build_request_context, build_response, compute_etag, handle_conformance,
    handle_landing_page, handle_openapi, html_response, json_response,
};
use crate::features::FormatQuery;
use crate::maps::render_fallback::{encode_minimal_mvt, render_collections_fallback};
use crate::state::{OgcApiAppState, ResolvedCollection};
use crate::OgcApiKind;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use futures::StreamExt;
use gs_catalog::ResourceKind;
use gs_kernel::{GsError, RequestContext};
use gs_render::{RenderFormat, RenderLayerSpec, RenderRequest};
use gs_security::AccessMode;
use gs_store_api::{DimensionSlice, StoreHandle, TileCoord, VectorQuery};
use gs_style::{StyleCompiler, StyleIR, UnifiedStyleCompiler};
use gs_tilecache::{GridSet, TileCacheKey};
use minijinja::context;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Tile fetch query parameters (`?f=mvt|png|jpeg|webp`, `?style=`).
#[derive(Debug, Default, Deserialize)]
pub struct TileQuery {
    pub f: Option<String>,
    pub style: Option<String>,
}

// ---------------------------------------------------------------------------
// Common API metadata endpoints for OGC API - Tiles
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
        OgcApiKind::Tiles,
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
        OgcApiKind::Tiles,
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
        OgcApiKind::Tiles,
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
        OgcApiKind::Tiles,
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
        OgcApiKind::Tiles,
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
        OgcApiKind::Tiles,
    )
}

// ---------------------------------------------------------------------------
// `/tileMatrixSets` & `/tileMatrixSets/{tmsId}` (`OAT-01`)
// ---------------------------------------------------------------------------

pub async fn list_tms_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_tms_impl(&state, None, &headers, q.f.as_deref(), ctx.map(|e| e.0))
}

pub async fn list_tms_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_tms_impl(
        &state,
        Some(&ws),
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn list_tms_impl(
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
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Tiles);

    let items: Vec<Value> = state
        .gridsets
        .list()
        .into_iter()
        .map(|gs| {
            let href = format!("{root}/tileMatrixSets/{}", gs.name);
            json!({
                "id": gs.name,
                "title": gs.name,
                "uri": format!("http://www.opengis.net/def/tilematrixset/OGC/1.0/{}", gs.name),
                "links": [
                    link(format!("{href}?f=json"), "http://www.opengis.net/def/rel/ogc/1.0/tiling-scheme", Some(ResponseFormat::Json.media_type()), Some(format!("{} (JSON)", gs.name))),
                    link(format!("{href}?f=html"), "http://www.opengis.net/def/rel/ogc/1.0/tiling-scheme", Some(ResponseFormat::Html.media_type()), Some(format!("{} (HTML)", gs.name))),
                ]
            })
        })
        .collect();

    let payload = json!({
        "tileMatrixSets": items,
        "links": self_and_alternate_links(
            &format!("{root}/tileMatrixSets"),
            &[],
            fmt,
            &[ResponseFormat::Json, ResponseFormat::Html],
            "Tile Matrix Sets"
        )
    });

    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "tms_list.html",
            context! {
                page_title => "Tile Matrix Sets",
                api_name => "OGC API - Tiles",
                root_href => root,
                tile_matrix_sets => items,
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

pub async fn get_tms_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(tms_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_tms_impl(
        &state,
        None,
        &tms_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_tms_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, tms_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_tms_impl(
        &state,
        Some(&ws),
        &tms_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn get_tms_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    tms_id: &str,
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
    let gs = state
        .gridsets
        .get(tms_id)
        .ok_or_else(|| GsError::not_found("tileMatrixSet", tms_id))?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Tiles);
    let self_href = format!("{root}/tileMatrixSets/{}", gs.name);
    let doc = serialize_tile_matrix_set(&gs, &self_href);

    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "tms_detail.html",
            context! {
                page_title => format!("TileMatrixSet: {}", gs.name),
                api_name => "OGC API - Tiles",
                root_href => root,
                id => gs.name,
                title => gs.name,
                crs => crs_to_ogc_uri(&gs.crs),
                matrices => doc["tileMatrices"],
            },
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &doc, state, &ctx, &[])
    }
}

// ---------------------------------------------------------------------------
// Collections endpoints under Tiles API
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
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Tiles);

    let visible =
        list_visible_collections(state, &ctx, &snap, scope.as_deref(), None, "ogcapi-tiles");
    let collections: Vec<_> = visible
        .iter()
        .map(|c| build_collection_info(c, &root, OgcApiKind::Tiles, fmt))
        .collect();
    let links = self_and_alternate_links(
        &format!("{root}/collections"),
        &[],
        fmt,
        &[ResponseFormat::Json, ResponseFormat::Html],
        "Tiled Collections",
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
                page_title => "Tiled Collections",
                api_name => "OGC API - Tiles",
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
        "ogcapi-tiles",
        "collection",
        AccessMode::Read,
    )?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Tiles);
    let info = build_collection_info(&col, &root, OgcApiKind::Tiles, fmt);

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
                api_name => "OGC API - Tiles",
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
// Dataset multi-layer `/tiles` (`OAT-03`) & Collection `/collections/{id}/tiles` (`OAT-04`)
// ---------------------------------------------------------------------------

pub async fn list_dataset_tilesets_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_tilesets_impl(
        &state,
        None,
        None,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn list_dataset_tilesets_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_tilesets_impl(
        &state,
        Some(&ws),
        None,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn list_collection_tilesets_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_tilesets_impl(
        &state,
        None,
        Some(&collection_id),
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn list_collection_tilesets_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    list_tilesets_impl(
        &state,
        Some(&ws),
        Some(&collection_id),
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn list_tilesets_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: Option<&str>,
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
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Tiles);

    let (base_tiles_href, data_type, heading, layers): (
        String,
        &str,
        String,
        Vec<ResolvedCollection>,
    ) = if let Some(cid) = collection_id {
        let col = resolve_collection(
            state,
            &ctx,
            &snap,
            scope.as_deref(),
            cid,
            "ogcapi-tiles",
            "tilesets",
            AccessMode::Read,
        )?;
        let dt = if col.resource.kind == ResourceKind::Vector {
            "vector"
        } else {
            "map"
        };
        (
            format!("{root}/collections/{}/tiles", col.collection_id),
            dt,
            format!("Tilesets for {}", col.collection_id),
            vec![col],
        )
    } else {
        let cols =
            list_visible_collections(state, &ctx, &snap, scope.as_deref(), None, "ogcapi-tiles");
        (
            format!("{root}/tiles"),
            "vector",
            "Dataset Tilesets".to_owned(),
            cols,
        )
    };

    let tilesets: Vec<Value> = state
        .gridsets
        .list()
        .iter()
        .map(|gs| build_tileset_metadata(&root, &base_tiles_href, gs, data_type, &layers))
        .collect();

    let payload = json!({
        "tilesets": tilesets,
        "links": self_and_alternate_links(
            &base_tiles_href,
            &[],
            fmt,
            &[ResponseFormat::Json, ResponseFormat::Html],
            &heading
        )
    });

    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "tilesets.html",
            context! {
                page_title => heading,
                api_name => "OGC API - Tiles",
                root_href => root,
                heading => heading,
                tilesets => tilesets,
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

pub async fn get_dataset_tileset_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(tms_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_tileset_impl(
        &state,
        None,
        None,
        &tms_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_dataset_tileset_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, tms_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_tileset_impl(
        &state,
        Some(&ws),
        None,
        &tms_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_collection_tileset_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path((collection_id, tms_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_tileset_impl(
        &state,
        None,
        Some(&collection_id),
        &tms_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

pub async fn get_collection_tileset_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id, tms_id)): Path<(String, String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_tileset_impl(
        &state,
        Some(&ws),
        Some(&collection_id),
        &tms_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn get_tileset_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: Option<&str>,
    tms_id: &str,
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
    let gs = state
        .gridsets
        .get(tms_id)
        .ok_or_else(|| GsError::not_found("tileMatrixSet", tms_id))?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Tiles);

    let (base_tiles_href, data_type, layers) = if let Some(cid) = collection_id {
        let col = resolve_collection(
            state,
            &ctx,
            &snap,
            scope.as_deref(),
            cid,
            "ogcapi-tiles",
            "tileset",
            AccessMode::Read,
        )?;
        let dt = if col.resource.kind == ResourceKind::Vector {
            "vector"
        } else {
            "map"
        };
        (
            format!("{root}/collections/{}/tiles", col.collection_id),
            dt,
            vec![col],
        )
    } else {
        let cols =
            list_visible_collections(state, &ctx, &snap, scope.as_deref(), None, "ogcapi-tiles");
        (format!("{root}/tiles"), "vector", cols)
    };

    let doc = build_tileset_metadata(&root, &base_tiles_href, &gs, data_type, &layers);
    if fmt == ResponseFormat::Html {
        let links = self_and_alternate_links(
            &format!("{base_tiles_href}/{}", gs.name),
            &[],
            ResponseFormat::Html,
            &[ResponseFormat::Json, ResponseFormat::Html],
            &format!("Tileset {}", gs.name),
        );
        let html = state.html.render_json_view(
            &format!("Tileset — {}", gs.name),
            "OGC API - Tiles",
            &root,
            &doc,
            &links,
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &doc, state, &ctx, &[])
    }
}

fn build_tileset_metadata(
    root: &str,
    base_tiles_href: &str,
    gs: &GridSet,
    data_type: &str,
    layers: &[ResolvedCollection],
) -> Value {
    let crs_uri = crs_to_ogc_uri(&gs.crs);
    let ts_href = format!("{base_tiles_href}/{}", gs.name);
    let tms_href = format!("{root}/tileMatrixSets/{}", gs.name);

    let mut links = vec![
        link(
            &ts_href,
            "self",
            Some(ResponseFormat::Json.media_type()),
            Some(format!("{} tileset", gs.name)),
        ),
        link(
            &tms_href,
            "http://www.opengis.net/def/rel/ogc/1.0/tiling-scheme",
            Some(ResponseFormat::Json.media_type()),
            Some(format!("TileMatrixSet {}", gs.name)),
        ),
        json_link_templated(
            format!("{ts_href}/{{tileMatrix}}/{{tileRow}}/{{tileCol}}?f=png"),
            "item",
            ResponseFormat::Png.media_type(),
            "Map tile (PNG)",
        ),
    ];
    if data_type == "vector" {
        links.push(json_link_templated(
            format!("{ts_href}/{{tileMatrix}}/{{tileRow}}/{{tileCol}}?f=mvt"),
            "item",
            ResponseFormat::Mvt.media_type(),
            "Vector tile (MVT)",
        ));
    }

    let layer_entries: Vec<Value> = layers
        .iter()
        .map(|l| {
            json!({
                "id": l.collection_id,
                "title": l.layer.title.clone().unwrap_or_else(|| l.collection_id.clone()),
                "dataType": if l.resource.kind == ResourceKind::Vector { "vector" } else { "map" },
            })
        })
        .collect();

    json!({
        "title": format!("Tileset ({})", gs.name),
        "tileMatrixSetId": gs.name,
        "tileMatrixSetURI": format!("http://www.opengis.net/def/tilematrixset/OGC/1.0/{}", gs.name),
        "dataType": data_type,
        "crs": crs_uri,
        "boundingBox": {
            "lowerLeft": [gs.extent.min_x, gs.extent.min_y],
            "upperRight": [gs.extent.max_x, gs.extent.max_y],
            "crs": crs_uri
        },
        "layers": layer_entries,
        "links": links,
    })
}

fn json_link_templated(href: String, rel: &str, media_type: &str, title: &str) -> crate::OgcLink {
    link(href, rel, Some(media_type), Some(title))
}

// ---------------------------------------------------------------------------
// Tile Fetch Endpoints: `{tmsId}/{z}/{y}/{x}` (`OAT-01`, `OAT-02`, `OAT-03`, `OAT-05`)
// ---------------------------------------------------------------------------

pub async fn get_dataset_tile_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path((tms_id, z, y, x)): Path<(String, u8, u32, u32)>,
    headers: HeaderMap,
    Query(q): Query<TileQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_tile_impl(
        &state,
        None,
        None,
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

pub async fn get_dataset_tile_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, tms_id, z, y, x)): Path<(String, String, u8, u32, u32)>,
    headers: HeaderMap,
    Query(q): Query<TileQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_tile_impl(
        &state,
        Some(&ws),
        None,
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

pub async fn get_collection_tile_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path((collection_id, tms_id, z, y, x)): Path<(String, String, u8, u32, u32)>,
    headers: HeaderMap,
    Query(q): Query<TileQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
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

pub async fn get_collection_tile_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id, tms_id, z, y, x)): Path<(String, String, String, u8, u32, u32)>,
    headers: HeaderMap,
    Query(q): Query<TileQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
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

/// Shared tile retrieval handler used by both OGC API - Tiles and OGC API - Maps (`OAM-02`).
#[allow(clippy::too_many_arguments)]
pub async fn get_tile_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: Option<&str>,
    tms_id: &str,
    z: u8,
    y: u32,
    x: u32,
    headers: &HeaderMap,
    q: &TileQuery,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let gs = state
        .gridsets
        .get(tms_id)
        .ok_or_else(|| GsError::not_found("tileMatrixSet", tms_id))?;
    let tile_bbox = compute_tile_bbox(&gs, z, y, x)?;
    let coord = TileCoord::new(z, x, y);

    let target_cols: Vec<ResolvedCollection> = if let Some(cid) = collection_id {
        vec![resolve_collection(
            state,
            &ctx,
            &snap,
            scope.as_deref(),
            cid,
            "ogcapi-tiles",
            "tile",
            AccessMode::Read,
        )?]
    } else {
        list_visible_collections(state, &ctx, &snap, scope.as_deref(), None, "ogcapi-tiles")
    };

    let default_is_vector = target_cols
        .first()
        .is_some_and(|c| c.resource.kind == ResourceKind::Vector);

    let supported = if default_is_vector {
        [
            ResponseFormat::Mvt,
            ResponseFormat::Png,
            ResponseFormat::Jpeg,
            ResponseFormat::Webp,
        ]
    } else {
        [
            ResponseFormat::Png,
            ResponseFormat::Jpeg,
            ResponseFormat::Webp,
            ResponseFormat::Mvt,
        ]
    };

    let fmt = negotiate_format(headers, q.f.as_deref(), &supported)?;
    let render_format = match fmt {
        ResponseFormat::Mvt => RenderFormat::Mvt,
        ResponseFormat::Jpeg => RenderFormat::Jpeg { quality: 85 },
        ResponseFormat::Webp => RenderFormat::WebpLossless,
        _ => RenderFormat::Png,
    };

    // 1. Single-collection shared TileCacheEngine fast path (`OAT-05`).
    if target_cols.len() == 1 {
        let col = &target_cols[0];
        if let Some(ref cache) = state.tile_cache {
            let key = TileCacheKey {
                layer_id: col.layer.id,
                style_name: q.style.clone().unwrap_or_else(|| "default".to_owned()),
                gridset_name: gs.name.clone(),
                coord,
                format: render_format,
                params_hash: String::new(),
            };
            let hit = cache.get_or_render_tile(&ctx, &key).await?;
            return finalize_tile_response(
                headers,
                &hit.content_type,
                hit.bytes.to_vec(),
                &hit.etag,
                state,
                &ctx,
            );
        }

        // 2. Direct pre-tiled TileSource fast path (`TILE-17`).
        if let Ok(StoreHandle::Tile(tile_src)) = state.stores.resolve_store(&ctx, &col.store).await
        {
            let bytes = tile_src
                .get_tile(&ctx, coord)
                .await?
                .map(|b| b.to_vec())
                .unwrap_or_default();
            let etag = compute_etag(&bytes);
            let ct = tile_src.metadata().format.mime_type();
            return finalize_tile_response(headers, ct, bytes, &etag, state, &ctx);
        }
    }

    // 3. External MapRenderer path when wired.
    if let Some(ref renderer) = state.renderer {
        let specs: Vec<RenderLayerSpec> = target_cols
            .iter()
            .map(|c| {
                let style = resolve_layer_style(
                    &snap,
                    c,
                    q.style.as_deref(),
                    state.style_compiler.as_deref(),
                );
                RenderLayerSpec {
                    layer_id: c.layer.id,
                    style,
                    filter: c.acl_decision.row_filter.clone(),
                    dimensions: DimensionSlice::default(),
                }
            })
            .collect();
        if fmt == ResponseFormat::Mvt {
            let bytes = renderer
                .render_mvt(&ctx, &specs, coord, tile_bbox, &gs.crs)
                .await?;
            let etag = compute_etag(&bytes);
            return finalize_tile_response(
                headers,
                ResponseFormat::Mvt.media_type(),
                bytes.to_vec(),
                &etag,
                state,
                &ctx,
            );
        } else {
            let req = RenderRequest {
                layers: specs,
                bbox: tile_bbox,
                crs: gs.crs.clone(),
                width: gs.tile_width,
                height: gs.tile_height,
                dpi: 90.714,
                transparent: fmt != ResponseFormat::Jpeg,
                bg_color: [
                    255,
                    255,
                    255,
                    if fmt == ResponseFormat::Jpeg { 255 } else { 0 },
                ],
                antialias: true,
                format: render_format,
                buffer_px: 0,
                angle_deg: 0.0,
                format_options: BTreeMap::new(),
            };
            let rendered = renderer.render_map(&ctx, &req).await?;
            let etag = compute_etag(&rendered.bytes);
            return finalize_tile_response(
                headers,
                &rendered.content_type,
                rendered.bytes.to_vec(),
                &etag,
                state,
                &ctx,
            );
        }
    }

    // 4. Clean-room standalone fallback MVT / raster tile rendering.
    let bytes = if fmt == ResponseFormat::Mvt {
        let mut combined_mvt = Vec::new();
        for col in &target_cols {
            if let Ok(StoreHandle::Vector(vs)) = state.stores.resolve_store(&ctx, &col.store).await
            {
                let storage_crs = col
                    .resource
                    .native_crs
                    .clone()
                    .unwrap_or_else(|| col.resource.declared_crs.clone());
                let mut stream = vs
                    .query_features(&ctx, &VectorQuery::new(&col.resource.native_name))
                    .await?;
                let mut feats = Vec::new();
                while let Some(batch) = stream.next().await {
                    for mut f in batch?.features {
                        if let Some(ref g) = f.geometry {
                            if storage_crs != gs.crs {
                                if let Ok(proj) = transform_geometry(
                                    g,
                                    &storage_crs,
                                    &gs.crs,
                                    state.crs_registry.as_ref(),
                                ) {
                                    f.geometry = Some(proj);
                                }
                            }
                        }
                        feats.push(f);
                    }
                }
                combined_mvt.extend_from_slice(&encode_minimal_mvt(
                    &col.layer.name,
                    &feats,
                    tile_bbox,
                    4096,
                ));
            }
        }
        combined_mvt
    } else {
        let mut store_specs = Vec::new();
        for col in &target_cols {
            if let Ok(handle) = state.stores.resolve_store(&ctx, &col.store).await {
                let storage_crs = col
                    .resource
                    .native_crs
                    .clone()
                    .unwrap_or_else(|| col.resource.declared_crs.clone());
                let style = find_style_ir(
                    &snap,
                    col,
                    q.style.as_deref(),
                    state.style_compiler.as_deref(),
                );
                store_specs.push((handle, col.resource.native_name.clone(), storage_crs, style));
            }
        }
        let bg = [
            255,
            255,
            255,
            if fmt == ResponseFormat::Jpeg { 255 } else { 0 },
        ];
        render_collections_fallback(
            &ctx,
            &store_specs,
            tile_bbox,
            &gs.crs,
            gs.tile_width,
            gs.tile_height,
            bg,
            fmt,
            state.crs_registry.as_ref(),
        )
        .await?
    };

    let etag = compute_etag(&bytes);
    finalize_tile_response(headers, fmt.media_type(), bytes, &etag, state, &ctx)
}

fn finalize_tile_response(
    req_headers: &HeaderMap,
    content_type: &str,
    bytes: Vec<u8>,
    etag: &str,
    state: &OgcApiAppState,
    ctx: &RequestContext,
) -> OgcApiResult<Response> {
    if let Some(inm) = req_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    {
        if inm.trim() == etag {
            return Ok(build_response(
                StatusCode::NOT_MODIFIED,
                content_type,
                Vec::new(),
                state,
                ctx,
                &[
                    ("etag", etag.to_owned()),
                    ("cache-control", "public, max-age=3600".to_owned()),
                ],
            ));
        }
    }
    Ok(build_response(
        StatusCode::OK,
        content_type,
        bytes,
        state,
        ctx,
        &[
            ("etag", etag.to_owned()),
            ("cache-control", "public, max-age=3600".to_owned()),
        ],
    ))
}

fn compile_style_info_ir(
    style: &gs_catalog::StyleInfo,
    compiler: Option<&dyn StyleCompiler>,
) -> Option<StyleIR> {
    if let Some(ref ir) = style.compiled_ir {
        return Some(ir.clone());
    }
    if style.raw_content.trim().is_empty() {
        return None;
    }
    if let Some(comp) = compiler {
        if let Ok((ir, _)) = comp.parse(style.format, &style.raw_content) {
            return Some(ir);
        }
    } else if let Ok((ir, _)) = UnifiedStyleCompiler::new().parse(style.format, &style.raw_content)
    {
        return Some(ir);
    }
    None
}

pub(crate) fn find_style_ir(
    snap: &gs_catalog::CatalogSnapshot,
    col: &ResolvedCollection,
    requested_style: Option<&str>,
    compiler: Option<&dyn StyleCompiler>,
) -> Option<StyleIR> {
    if let Some(name) = requested_style.map(str::trim).filter(|s| !s.is_empty()) {
        let matched = if let Some((ws_prefix, local_name)) = name.split_once(':') {
            let ws_id = snap.workspaces_by_name.get(ws_prefix).copied();
            snap.styles_by_id
                .values()
                .find(|st| st.name == local_name && st.workspace_id == ws_id)
                .or_else(|| {
                    snap.styles_by_id.values().find(|st| {
                        st.name == local_name
                            && (st.workspace_id.is_none()
                                || st.workspace_id == Some(col.layer.workspace_id))
                    })
                })
        } else {
            snap.styles_by_id
                .values()
                .find(|st| st.name == name && st.workspace_id == Some(col.layer.workspace_id))
                .or_else(|| {
                    snap.styles_by_id
                        .values()
                        .find(|st| st.name == name && st.workspace_id.is_none())
                })
        };
        if let Some(st) = matched {
            if let Some(ir) = compile_style_info_ir(st, compiler) {
                return Some(ir);
            }
        }
    }
    col.layer
        .default_style_id
        .and_then(|sid| snap.styles_by_id.get(&sid))
        .and_then(|s| compile_style_info_ir(s, compiler))
}

pub(crate) fn resolve_layer_style(
    snap: &gs_catalog::CatalogSnapshot,
    col: &ResolvedCollection,
    requested_style: Option<&str>,
    compiler: Option<&dyn StyleCompiler>,
) -> StyleIR {
    find_style_ir(snap, col, requested_style, compiler).unwrap_or_else(|| StyleIR {
        name: "default".to_owned(),
        title: Some(col.collection_id.clone()),
        abstract_text: None,
        feature_type_styles: Vec::new(),
        metadata: BTreeMap::new(),
    })
}
