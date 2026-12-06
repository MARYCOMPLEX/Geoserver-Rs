//! WMTS 1.0.0 (KVP & REST `GetTile` / `GetFeatureInfo`), XYZ, TMS 1.0, and TileJSON 3.0 handlers
//! (`WMTS-02`..`WMTS-11`, `TILE-13`, `TILE-17`, `TILE-18`).

use crate::common::exception::{format_exception_response, ExceptionFormat};
use crate::common::kvp::{parse_dimensions, ParsedKvp};
use crate::common::router::{build_request_context, resolve_virtual_scope};
use crate::common::{
    enforce_layer_acl, layer_visible_in_capabilities, scoped_layer_name, PublicUrlBuilder,
};
use crate::state::OwsAppState;
use crate::wms::feature_info::format_feature_info_response;
use crate::wms::get_map::{
    expand_published_layer, parse_render_format, resolve_layer_style_with_compiler,
};
use crate::wmts::gridset::{find_tile_matrix, resolve_gridset, tile_bbox};
use crate::{OwsRequest, OwsServiceType};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use gs_catalog::{CatalogSnapshot, LayerInfo, ResourceKind};
use gs_kernel::{xml_escape, BBox2D, GsError, GsResult, RequestContext};
use gs_render::{FeatureInfoRequest, RenderFormat, RenderLayerSpec, RenderRequest};
use gs_security::AccessMode;
use gs_store_api::{DimensionSlice, TileCoord};
use gs_tilecache::{GridSet, TileCacheKey};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Handle WMTS 1.0.0 KVP `GetTile` (`WMTS-02`).
pub async fn handle_kvp_get_tile(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    headers: &HeaderMap,
) -> GsResult<Response> {
    let layer = req
        .kvp
        .get("LAYER")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| GsError::missing_param("LAYER", "LAYER is required for WMTS GetTile"))?;
    let style = req.kvp.get("STYLE").map(String::as_str);
    let tms = req
        .kvp
        .get("TILEMATRIXSET")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            GsError::missing_param(
                "TILEMATRIXSET",
                "TILEMATRIXSET is required for WMTS GetTile",
            )
        })?;
    let tm = req
        .kvp
        .get("TILEMATRIX")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            GsError::missing_param("TILEMATRIX", "TILEMATRIX is required for WMTS GetTile")
        })?;
    let row: u32 = req
        .kvp
        .get("TILEROW")
        .ok_or_else(|| GsError::missing_param("TILEROW", "TILEROW is required"))?
        .parse()
        .map_err(|_| GsError::invalid_param("TILEROW", "TILEROW must be a non-negative integer"))?;
    let col: u32 = req
        .kvp
        .get("TILECOL")
        .ok_or_else(|| GsError::missing_param("TILECOL", "TILECOL is required"))?
        .parse()
        .map_err(|_| GsError::invalid_param("TILECOL", "TILECOL must be a non-negative integer"))?;
    let format_raw = req
        .kvp
        .get("FORMAT")
        .map(String::as_str)
        .unwrap_or("image/png");
    let format = parse_render_format(format_raw, 85)?;
    let dims = parse_dimensions(&req.kvp)?;

    serve_tile_core(
        state, snapshot, ctx, headers, layer, style, tms, tm, col, row, format, &dims,
    )
    .await
}

/// Handle WMTS 1.0.0 KVP `GetFeatureInfo` (`WMTS-03`).
pub async fn handle_kvp_get_feature_info(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
) -> GsResult<Response> {
    let layer = req
        .kvp
        .get("LAYER")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| GsError::missing_param("LAYER", "LAYER is required"))?;
    let style = req.kvp.get("STYLE").map(String::as_str);
    let tms = req
        .kvp
        .get("TILEMATRIXSET")
        .ok_or_else(|| GsError::missing_param("TILEMATRIXSET", "TILEMATRIXSET is required"))?;
    let tm = req
        .kvp
        .get("TILEMATRIX")
        .ok_or_else(|| GsError::missing_param("TILEMATRIX", "TILEMATRIX is required"))?;
    let row: u32 = req
        .kvp
        .get("TILEROW")
        .ok_or_else(|| GsError::missing_param("TILEROW", "TILEROW is required"))?
        .parse()
        .map_err(|_| GsError::invalid_param("TILEROW", "invalid TILEROW"))?;
    let col: u32 = req
        .kvp
        .get("TILECOL")
        .ok_or_else(|| GsError::missing_param("TILECOL", "TILECOL is required"))?
        .parse()
        .map_err(|_| GsError::invalid_param("TILECOL", "invalid TILECOL"))?;
    let i_px: u32 = req
        .kvp
        .get("I")
        .ok_or_else(|| GsError::missing_param("I", "I pixel coordinate is required"))?
        .parse()
        .map_err(|_| GsError::invalid_param("I", "invalid I pixel coordinate"))?;
    let j_px: u32 = req
        .kvp
        .get("J")
        .ok_or_else(|| GsError::missing_param("J", "J pixel coordinate is required"))?
        .parse()
        .map_err(|_| GsError::invalid_param("J", "invalid J pixel coordinate"))?;
    let info_format = req
        .kvp
        .get("INFOFORMAT")
        .or_else(|| req.kvp.get("INFO_FORMAT"))
        .map(String::as_str)
        .unwrap_or("application/json");
    let dims = parse_dimensions(&req.kvp)?;

    serve_wmts_feature_info_core(
        state,
        snapshot,
        ctx,
        layer,
        style,
        tms,
        tm,
        col,
        row,
        i_px,
        j_px,
        info_format,
        &dims,
    )
    .await
}

/// RESTful WMTS GetTile (global).
pub async fn wmts_rest_get_tile_global(
    State(state): State<OwsAppState>,
    Path((layer, style, tms, tm, row, col)): Path<(String, String, String, String, u32, u32)>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    wmts_rest_get_tile_inner(
        state, None, layer, style, tms, tm, row, col, uri, headers, extensions,
    )
    .await
}

/// RESTful WMTS GetTile (workspace virtual service).
pub async fn wmts_rest_get_tile_ws(
    State(state): State<OwsAppState>,
    Path((workspace, layer, style, tms, tm, row, col)): Path<(
        String,
        String,
        String,
        String,
        String,
        u32,
        u32,
    )>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    wmts_rest_get_tile_inner(
        state,
        Some(workspace),
        layer,
        style,
        tms,
        tm,
        row,
        col,
        uri,
        headers,
        extensions,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn wmts_rest_get_tile_inner(
    state: OwsAppState,
    workspace: Option<String>,
    layer: String,
    style: String,
    tms: String,
    tm: String,
    row: u32,
    col: u32,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    let snapshot = state.snapshot();
    let kvp = ParsedKvp::from_query(uri.query());
    let scope = match resolve_virtual_scope(&snapshot, workspace.as_deref(), None) {
        Ok(s) => s,
        Err(err) => {
            return format_exception_response(
                &err,
                ExceptionFormat::Ows11,
                uuid::Uuid::now_v7(),
                true,
            );
        }
    };
    let (ctx, _guard) = build_request_context(
        &state,
        &headers,
        &extensions,
        scope,
        Some(OwsServiceType::Wmts),
        kvp.get("ENV"),
        &snapshot,
    );
    let format_raw = kvp.get("FORMAT").unwrap_or("image/png");
    let res = async {
        check_wmts_enabled(&state, scope.workspace_id())?;
        let fmt = parse_render_format(format_raw, 85)?;
        let dims = parse_dimensions(&kvp.single)?;
        let style_opt = if style.eq_ignore_ascii_case("default") || style.is_empty() {
            None
        } else {
            Some(style.as_str())
        };
        serve_tile_core(
            &state, &snapshot, &ctx, &headers, &layer, style_opt, &tms, &tm, col, row, fmt, &dims,
        )
        .await
    }
    .await;
    finalize_tile_response(res, ctx.request_id)
}

/// Path extractor tuple for global RESTful WMTS GetFeatureInfo.
pub type WmtsRestFiGlobalPath = (String, String, String, String, u32, u32, u32, u32);

/// Path extractor tuple for workspace-scoped RESTful WMTS GetFeatureInfo.
pub type WmtsRestFiWsPath = (String, String, String, String, String, u32, u32, u32, u32);

/// RESTful WMTS GetFeatureInfo (global).
pub async fn wmts_rest_feature_info_global(
    State(state): State<OwsAppState>,
    Path((layer, style, tms, tm, row, col, j, i)): Path<WmtsRestFiGlobalPath>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    wmts_rest_feature_info_inner(
        state, None, layer, style, tms, tm, row, col, j, i, uri, headers, extensions,
    )
    .await
}

/// RESTful WMTS GetFeatureInfo (workspace virtual service).
pub async fn wmts_rest_feature_info_ws(
    State(state): State<OwsAppState>,
    Path((workspace, layer, style, tms, tm, row, col, j, i)): Path<WmtsRestFiWsPath>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    wmts_rest_feature_info_inner(
        state,
        Some(workspace),
        layer,
        style,
        tms,
        tm,
        row,
        col,
        j,
        i,
        uri,
        headers,
        extensions,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn wmts_rest_feature_info_inner(
    state: OwsAppState,
    workspace: Option<String>,
    layer: String,
    style: String,
    tms: String,
    tm: String,
    row: u32,
    col: u32,
    j: u32,
    i: u32,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    let snapshot = state.snapshot();
    let kvp = ParsedKvp::from_query(uri.query());
    let scope = match resolve_virtual_scope(&snapshot, workspace.as_deref(), None) {
        Ok(s) => s,
        Err(err) => {
            return format_exception_response(
                &err,
                ExceptionFormat::Ows11,
                uuid::Uuid::now_v7(),
                true,
            );
        }
    };
    let (ctx, _guard) = build_request_context(
        &state,
        &headers,
        &extensions,
        scope,
        Some(OwsServiceType::Wmts),
        kvp.get("ENV"),
        &snapshot,
    );
    let info_format = kvp
        .get("FORMAT")
        .or_else(|| kvp.get("INFOFORMAT"))
        .unwrap_or("application/json");
    let res = async {
        check_wmts_enabled(&state, scope.workspace_id())?;
        let dims = parse_dimensions(&kvp.single)?;
        let style_opt = if style.eq_ignore_ascii_case("default") || style.is_empty() {
            None
        } else {
            Some(style.as_str())
        };
        serve_wmts_feature_info_core(
            &state,
            &snapshot,
            &ctx,
            &layer,
            style_opt,
            &tms,
            &tm,
            col,
            row,
            i,
            j,
            info_format,
            &dims,
        )
        .await
    }
    .await;
    finalize_tile_response(res, ctx.request_id)
}

/// XYZ tile endpoint `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` (`WMTS-05`).
pub async fn xyz_tile_global(
    State(state): State<OwsAppState>,
    Path((layer, z, x, y_ext)): Path<(String, u8, u32, String)>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    xyz_or_tms_tile_inner(
        state, None, layer, z, x, y_ext, false, uri, headers, extensions,
    )
    .await
}

/// Workspace-scoped XYZ tile endpoint `/geoserver/{workspace}/tiles/{layer}/{z}/{x}/{y}.{ext}`.
pub async fn xyz_tile_ws(
    State(state): State<OwsAppState>,
    Path((workspace, layer, z, x, y_ext)): Path<(String, String, u8, u32, String)>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    xyz_or_tms_tile_inner(
        state,
        Some(workspace),
        layer,
        z,
        x,
        y_ext,
        false,
        uri,
        headers,
        extensions,
    )
    .await
}

/// TMS 1.0 tile endpoint `/geoserver/gwc/service/tms/1.0.0/{layer}/{z}/{x}/{y}.{ext}` (`WMTS-06`).
pub async fn tms_tile_global(
    State(state): State<OwsAppState>,
    Path((layer, z, x, y_ext)): Path<(String, u8, u32, String)>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    xyz_or_tms_tile_inner(
        state, None, layer, z, x, y_ext, true, uri, headers, extensions,
    )
    .await
}

/// Workspace-scoped TMS 1.0 tile endpoint.
pub async fn tms_tile_ws(
    State(state): State<OwsAppState>,
    Path((workspace, layer, z, x, y_ext)): Path<(String, String, u8, u32, String)>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    xyz_or_tms_tile_inner(
        state,
        Some(workspace),
        layer,
        z,
        x,
        y_ext,
        true,
        uri,
        headers,
        extensions,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn xyz_or_tms_tile_inner(
    state: OwsAppState,
    workspace: Option<String>,
    layer: String,
    z: u8,
    x: u32,
    y_ext: String,
    is_tms_flip_y: bool,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    let snapshot = state.snapshot();
    let kvp = ParsedKvp::from_query(uri.query());
    let scope = match resolve_virtual_scope(&snapshot, workspace.as_deref(), None) {
        Ok(s) => s,
        Err(err) => {
            return format_exception_response(
                &err,
                ExceptionFormat::Json,
                uuid::Uuid::now_v7(),
                true,
            );
        }
    };
    let (ctx, _guard) = build_request_context(
        &state,
        &headers,
        &extensions,
        scope,
        Some(OwsServiceType::Wmts),
        kvp.get("ENV"),
        &snapshot,
    );
    let res = async {
        check_wmts_enabled(&state, scope.workspace_id())?;
        let (y_str, ext) = y_ext.rsplit_once('.').ok_or_else(|| {
            GsError::invalid_param("tile", format!("tile path '{y_ext}' must end with .ext"))
        })?;
        let raw_y: u32 = y_str
            .parse()
            .map_err(|_| GsError::invalid_param("y", format!("invalid tile y '{y_str}'")))?;
        let y = if is_tms_flip_y {
            TileCoord::new(z, x, raw_y).flip_y().y
        } else {
            raw_y
        };
        let format = parse_extension_format(ext)?;
        let gridset_name = kvp.get("GRIDSET").unwrap_or("WebMercatorQuad");
        let style = kvp.get("STYLE");
        let dims = parse_dimensions(&kvp.single)?;
        let tm = z.to_string();
        // Strip optional `@gridset@ext` suffix used by classic TMS layer identifiers (e.g. `ws:layer@EPSG:3857@png`)
        let clean_layer = layer.split('@').next().unwrap_or(&layer);
        serve_tile_core(
            &state,
            &snapshot,
            &ctx,
            &headers,
            clean_layer,
            style,
            gridset_name,
            &tm,
            x,
            y,
            format,
            &dims,
        )
        .await
    }
    .await;
    finalize_tile_response(res, ctx.request_id)
}

/// TMS 1.0 Service root document (`/geoserver/gwc/service/tms/1.0.0`, `WMTS-06`).
pub async fn tms_root_global(
    State(state): State<OwsAppState>,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    tms_root_inner(state, None, headers, extensions).await
}

/// Workspace-scoped TMS 1.0 Service root document.
pub async fn tms_root_ws(
    State(state): State<OwsAppState>,
    Path(workspace): Path<String>,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    tms_root_inner(state, Some(workspace), headers, extensions).await
}

async fn tms_root_inner(
    state: OwsAppState,
    workspace: Option<String>,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    let snapshot = state.snapshot();
    let scope = match resolve_virtual_scope(&snapshot, workspace.as_deref(), None) {
        Ok(s) => s,
        Err(err) => {
            return format_exception_response(
                &err,
                ExceptionFormat::Ows11,
                uuid::Uuid::now_v7(),
                true,
            );
        }
    };
    let (ctx, _guard) = build_request_context(
        &state,
        &headers,
        &extensions,
        scope,
        Some(OwsServiceType::Wmts),
        None,
        &snapshot,
    );
    let cfg = state.config.read().clone();
    let url_builder = PublicUrlBuilder::from_request(&cfg, &headers, scope, &snapshot);
    let tms_base = url_builder.service_url("gwc/service/tms/1.0.0");

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <TileMapService version=\"1.0.0\">\n  \
           <Title>GeoServer-RS Tile Map Service</Title>\n  \
           <TileMaps>\n",
    );
    let mut layers: Vec<(&LayerInfo, String)> = Vec::new();
    for layer in snapshot.layers_by_id.values() {
        let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) else {
            continue;
        };
        if layer_visible_in_capabilities(&state, &snapshot, &ctx, ws, layer, "WMTS") {
            layers.push((layer.as_ref(), scoped_layer_name(scope, ws, layer)));
        }
    }
    layers.sort_by(|a, b| a.1.cmp(&b.1));
    for (layer, pub_name) in layers {
        let title = layer.title.as_deref().unwrap_or(&pub_name);
        let href = format!("{tms_base}/{pub_name}");
        let _ = writeln!(
            xml,
            "    <TileMap title=\"{}\" srs=\"EPSG:3857\" profile=\"global-mercator\" href=\"{}\"/>",
            xml_escape(title),
            xml_escape(&href)
        );
    }
    xml.push_str("  </TileMaps>\n</TileMapService>\n");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response()
}

/// TMS 1.0 Layer description document (`/geoserver/gwc/service/tms/1.0.0/{layer}`, `WMTS-06`).
pub async fn tms_layer_global(
    State(state): State<OwsAppState>,
    Path(layer): Path<String>,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    tms_layer_inner(state, None, layer, headers, extensions).await
}

/// Workspace-scoped TMS 1.0 Layer description document.
pub async fn tms_layer_ws(
    State(state): State<OwsAppState>,
    Path((workspace, layer)): Path<(String, String)>,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    tms_layer_inner(state, Some(workspace), layer, headers, extensions).await
}

async fn tms_layer_inner(
    state: OwsAppState,
    workspace: Option<String>,
    layer_name: String,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    let snapshot = state.snapshot();
    let scope = match resolve_virtual_scope(&snapshot, workspace.as_deref(), None) {
        Ok(s) => s,
        Err(err) => {
            return format_exception_response(
                &err,
                ExceptionFormat::Ows11,
                uuid::Uuid::now_v7(),
                true,
            );
        }
    };
    let (ctx, _guard) = build_request_context(
        &state,
        &headers,
        &extensions,
        scope,
        Some(OwsServiceType::Wmts),
        None,
        &snapshot,
    );
    let clean_name = layer_name.split('@').next().unwrap_or(&layer_name);
    let expanded =
        match expand_published_layer(&snapshot, &ctx, clean_name, None, &mut BTreeSet::new()) {
            Ok(v) if !v.is_empty() => v,
            Ok(_) => {
                return format_exception_response(
                    &GsError::not_found("Layer", clean_name),
                    ExceptionFormat::Ows11,
                    ctx.request_id,
                    true,
                );
            }
            Err(err) => {
                return format_exception_response(
                    &err,
                    ExceptionFormat::Ows11,
                    ctx.request_id,
                    true,
                );
            }
        };
    let (layer_info, _, _) = expanded[0];
    let cfg = state.config.read().clone();
    let url_builder = PublicUrlBuilder::from_request(&cfg, &headers, scope, &snapshot);
    let tms_base = url_builder.service_url("gwc/service/tms/1.0.0");

    let gs = state
        .gridsets
        .read()
        .get("WebMercatorQuad")
        .cloned()
        .unwrap_or_else(crate::wmts::gridset::web_mercator_quad);
    let title = layer_info.title.as_deref().unwrap_or(clean_name);

    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <TileMap version=\"1.0.0\" tilemapservice=\"{}\">\n  \
           <Title>{}</Title>\n  \
           <SRS>{}</SRS>\n  \
           <BoundingBox minx=\"{}\" miny=\"{}\" maxx=\"{}\" maxy=\"{}\"/>\n  \
           <Origin x=\"{}\" y=\"{}\"/>\n  \
           <TileFormat width=\"{}\" height=\"{}\" mime-type=\"image/png\" extension=\"png\"/>\n  \
           <TileSets profile=\"global-mercator\">\n",
        xml_escape(&tms_base),
        xml_escape(title),
        xml_escape(&gs.crs.as_auth_code()),
        gs.extent.min_x,
        gs.extent.min_y,
        gs.extent.max_x,
        gs.extent.max_y,
        gs.extent.min_x,
        gs.extent.min_y,
        gs.tile_width,
        gs.tile_height,
    );
    for m in &gs.matrices {
        let _ = writeln!(
            xml,
            "    <TileSet href=\"{}/{}/{}\" units-per-pixel=\"{}\" order=\"{}\"/>",
            xml_escape(&tms_base),
            xml_escape(clean_name),
            m.zoom,
            m.resolution,
            m.zoom
        );
    }
    xml.push_str("  </TileSets>\n</TileMap>\n");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response()
}

/// TileJSON 3.0 descriptor endpoint `/geoserver/tiles/{layer}/tilejson.json` (`WMTS-07`).
pub async fn tilejson_global(
    State(state): State<OwsAppState>,
    Path(layer): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    tilejson_inner(state, None, layer, uri, headers, extensions).await
}

/// Workspace-scoped TileJSON 3.0 endpoint `/geoserver/{workspace}/tiles/{layer}/tilejson.json`.
pub async fn tilejson_ws(
    State(state): State<OwsAppState>,
    Path((workspace, layer)): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    tilejson_inner(state, Some(workspace), layer, uri, headers, extensions).await
}

async fn tilejson_inner(
    state: OwsAppState,
    workspace: Option<String>,
    layer_name: String,
    uri: Uri,
    headers: HeaderMap,
    extensions: http::Extensions,
) -> Response {
    let snapshot = state.snapshot();
    let kvp = ParsedKvp::from_query(uri.query());
    let scope = match resolve_virtual_scope(&snapshot, workspace.as_deref(), None) {
        Ok(s) => s,
        Err(err) => {
            return format_exception_response(
                &err,
                ExceptionFormat::Json,
                uuid::Uuid::now_v7(),
                true,
            );
        }
    };
    let (ctx, _guard) = build_request_context(
        &state,
        &headers,
        &extensions,
        scope,
        Some(OwsServiceType::Wmts),
        kvp.get("ENV"),
        &snapshot,
    );

    let res = async {
        check_wmts_enabled(&state, scope.workspace_id())?;
        let expanded =
            expand_published_layer(&snapshot, &ctx, &layer_name, None, &mut BTreeSet::new())?;
        let (layer_info, _, _) = expanded
            .first()
            .ok_or_else(|| GsError::not_found("Layer", &layer_name))?;
        let ws = snapshot
            .workspaces_by_id
            .get(&layer_info.workspace_id)
            .ok_or_else(|| GsError::not_found("Workspace", layer_info.workspace_id.to_string()))?;
        enforce_layer_acl(
            &state,
            &snapshot,
            &ctx,
            ws,
            layer_info,
            "WMTS",
            "TileJSON",
            AccessMode::Read,
        )?;
        let cfg = state.config.read().clone();
        let url_builder = PublicUrlBuilder::from_request(&cfg, &headers, scope, &snapshot);
        let pub_name = scoped_layer_name(scope, ws, layer_info);
        let resource = snapshot.resources_by_id.get(&layer_info.resource_id);
        let ext = kvp.get("EXT").unwrap_or_else(|| {
            if resource.is_some_and(|r| r.kind == ResourceKind::Vector) {
                "pbf"
            } else {
                "png"
            }
        });
        let tile_url = format!(
            "{}/tiles/{pub_name}/{{z}}/{{x}}/{{y}}.{ext}",
            url_builder.service_url("").trim_end_matches('/')
        );

        // If pre-tiled source exists, delegate directly to TileSource::tilejson
        if let Some(res_info) = resource {
            if res_info.kind == ResourceKind::Tile {
                if let Some(store) = snapshot.stores_by_id.get(&res_info.store_id) {
                    if let Ok(Some(tile_src)) =
                        state.data_provider.tile_source(&ctx, store, res_info).await
                    {
                        let doc = tile_src.tilejson(&tile_url);
                        return Ok((
                            StatusCode::OK,
                            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                            doc.to_string(),
                        )
                            .into_response());
                    }
                }
            }
        }

        let bounds = resource
            .and_then(|r| r.latlon_bbox)
            .unwrap_or_else(BBox2D::world_wgs84);
        let center = [
            (bounds.min_x + bounds.max_x) * 0.5,
            (bounds.min_y + bounds.max_y) * 0.5,
            4.0,
        ];
        let mut obj = serde_json::json!({
            "tilejson": "3.0.0",
            "name": layer_info.title.as_deref().unwrap_or(&pub_name),
            "description": layer_info.abstract_text.as_deref().unwrap_or(""),
            "scheme": "xyz",
            "tiles": [tile_url],
            "minzoom": 0,
            "maxzoom": 20,
            "bounds": bounds.to_array(),
            "center": center,
        });
        if resource.is_some_and(|r| r.kind == ResourceKind::Vector) {
            let mut fields = serde_json::Map::new();
            if let Some(res_info) = resource {
                if let Some(store) = snapshot.stores_by_id.get(&res_info.store_id) {
                    if let Ok(vs) = state.data_provider.vector_store(&ctx, store).await {
                        if let Ok(schema) = vs.schema(&ctx, &res_info.native_name).await {
                            for f in &schema.fields {
                                if !f.field_type.is_geometry() {
                                    fields.insert(
                                        f.name.clone(),
                                        serde_json::Value::String(format!("{:?}", f.field_type)),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            obj["vector_layers"] = serde_json::json!([{
                "id": layer_info.name,
                "description": layer_info.abstract_text.as_deref().unwrap_or(""),
                "minzoom": 0,
                "maxzoom": 20,
                "fields": fields,
            }]);
        }

        Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            obj.to_string(),
        )
            .into_response())
    }
    .await;

    finalize_tile_response(res, ctx.request_id)
}

#[allow(clippy::too_many_arguments)]
async fn serve_tile_core(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    headers: &HeaderMap,
    layer_name: &str,
    style_name: Option<&str>,
    gridset_name: &str,
    matrix_id: &str,
    col: u32,
    row: u32,
    format: RenderFormat,
    dimensions: &DimensionSlice,
) -> GsResult<Response> {
    let gridset: GridSet = {
        let gs_map = state.gridsets.read();
        resolve_gridset(&gs_map, gridset_name)
            .cloned()
            .ok_or_else(|| {
                GsError::invalid_param(
                    "TILEMATRIXSET",
                    format!("unknown TileMatrixSet '{gridset_name}'"),
                )
            })?
    };
    let matrix = find_tile_matrix(&gridset, matrix_id).ok_or_else(|| {
        GsError::invalid_param(
            "TILEMATRIX",
            format!("unknown TileMatrix '{matrix_id}' in '{}'", gridset.name),
        )
    })?;
    let coord = TileCoord::new(matrix.zoom, col, row);
    let bbox = tile_bbox(&gridset, coord)?;

    let expanded =
        expand_published_layer(snapshot, ctx, layer_name, style_name, &mut BTreeSet::new())?;
    if expanded.is_empty() {
        return Err(GsError::not_found("Layer", layer_name));
    }

    let mut render_layers = Vec::with_capacity(expanded.len());
    let mut has_acl_constraint = false;
    let mut primary_style_name = "default".to_owned();
    let primary_layer = expanded[0].0;

    for (idx, (layer_info, override_sid, req_style)) in expanded.iter().enumerate() {
        let ws = snapshot
            .workspaces_by_id
            .get(&layer_info.workspace_id)
            .ok_or_else(|| GsError::not_found("Workspace", layer_info.workspace_id.to_string()))?;
        let acl = enforce_layer_acl(
            state,
            snapshot,
            ctx,
            ws,
            layer_info,
            "WMTS",
            "GetTile",
            AccessMode::Read,
        )?;
        if acl.row_filter.is_some() || acl.allowed_area.is_some() {
            has_acl_constraint = true;
        }
        let (style_ir, sname) = resolve_layer_style_with_compiler(
            snapshot,
            layer_info,
            *override_sid,
            req_style.as_deref(),
            state.style_compiler.as_deref(),
        )?;
        if idx == 0 {
            primary_style_name = sname;
        }
        render_layers.push(RenderLayerSpec {
            layer_id: layer_info.id,
            style: style_ir,
            filter: acl.row_filter,
            dimensions: dimensions.clone(),
        });
    }

    let max_age = state.config.read().tile_cache_max_age_secs;

    // 1. Pre-tiled source zero-re-render fast path (TILE-17)
    if expanded.len() == 1 && !has_acl_constraint {
        if let Some(res_info) = snapshot.resources_by_id.get(&primary_layer.resource_id) {
            if res_info.kind == ResourceKind::Tile {
                if let Some(store) = snapshot.stores_by_id.get(&res_info.store_id) {
                    if let Ok(Some(tile_src)) =
                        state.data_provider.tile_source(ctx, store, res_info).await
                    {
                        if let Some(raw_bytes) = tile_src.get_tile(ctx, coord).await? {
                            let etag = compute_etag(&raw_bytes);
                            return Ok(tile_http_response(
                                headers,
                                raw_bytes,
                                tile_src.metadata().format.mime_type().to_owned(),
                                &etag,
                                max_age,
                                Some("PreTiledSource"),
                            ));
                        }
                    }
                }
            }
        }
    }

    // 2. Built-in TileCacheEngine path (TILE-05, TILE-18 role-partitioned hash)
    if expanded.len() == 1 {
        if let Some(ref cache) = state.tile_cache {
            let params_hash = compute_wmts_params_hash(ctx, dimensions, has_acl_constraint);
            let key = TileCacheKey {
                layer_id: primary_layer.id,
                style_name: primary_style_name.clone(),
                gridset_name: gridset.name.clone(),
                coord,
                format,
                params_hash,
            };
            if let Ok(tile) = cache.get_or_render_tile(ctx, &key).await {
                return Ok(tile_http_response(
                    headers,
                    tile.bytes,
                    tile.content_type,
                    &tile.etag,
                    max_age,
                    Some(&format!("{:?}", tile.cache_tier)),
                ));
            }
        }
    }

    // 3. Direct MapRenderer path (MVT or Raster)
    if format == RenderFormat::Mvt {
        let mvt_bytes = state
            .renderer
            .render_mvt(ctx, &render_layers, coord, bbox, &gridset.crs)
            .await?;
        let etag = compute_etag(&mvt_bytes);
        return Ok(tile_http_response(
            headers,
            mvt_bytes,
            RenderFormat::Mvt.mime_type().to_owned(),
            &etag,
            max_age,
            Some("RenderedMiss"),
        ));
    }

    let render_req = RenderRequest {
        layers: render_layers,
        bbox,
        crs: gridset.crs.clone(),
        width: matrix.tile_width,
        height: matrix.tile_height,
        dpi: 90.714_285_714_285_71,
        transparent: true,
        bg_color: [255, 255, 255, 0],
        antialias: true,
        format,
        buffer_px: 0,
        angle_deg: 0.0,
        format_options: BTreeMap::new(),
    };
    let rendered = state.renderer.render_map(ctx, &render_req).await?;
    let etag = compute_etag(&rendered.bytes);
    Ok(tile_http_response(
        headers,
        rendered.bytes,
        rendered.content_type,
        &etag,
        max_age,
        Some("RenderedMiss"),
    ))
}

#[allow(clippy::too_many_arguments)]
async fn serve_wmts_feature_info_core(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    layer_name: &str,
    style_name: Option<&str>,
    gridset_name: &str,
    matrix_id: &str,
    col: u32,
    row: u32,
    i_px: u32,
    j_px: u32,
    info_format: &str,
    dimensions: &DimensionSlice,
) -> GsResult<Response> {
    let gridset: GridSet = {
        let gs_map = state.gridsets.read();
        resolve_gridset(&gs_map, gridset_name)
            .cloned()
            .ok_or_else(|| {
                GsError::invalid_param(
                    "TILEMATRIXSET",
                    format!("unknown TileMatrixSet '{gridset_name}'"),
                )
            })?
    };
    let matrix = find_tile_matrix(&gridset, matrix_id).ok_or_else(|| {
        GsError::invalid_param(
            "TILEMATRIX",
            format!("unknown TileMatrix '{matrix_id}' in '{}'", gridset.name),
        )
    })?;
    if i_px >= matrix.tile_width || j_px >= matrix.tile_height {
        return Err(GsError::invalid_param(
            "I",
            format!(
                "point ({i_px}, {j_px}) out of tile bounds {}x{}",
                matrix.tile_width, matrix.tile_height
            ),
        ));
    }
    let coord = TileCoord::new(matrix.zoom, col, row);
    let bbox = tile_bbox(&gridset, coord)?;

    let expanded =
        expand_published_layer(snapshot, ctx, layer_name, style_name, &mut BTreeSet::new())?;
    let mut render_layers = Vec::with_capacity(expanded.len());
    for (layer_info, override_sid, req_style) in expanded {
        let ws = snapshot
            .workspaces_by_id
            .get(&layer_info.workspace_id)
            .ok_or_else(|| GsError::not_found("Workspace", layer_info.workspace_id.to_string()))?;
        let acl = enforce_layer_acl(
            state,
            snapshot,
            ctx,
            ws,
            layer_info,
            "WMTS",
            "GetFeatureInfo",
            AccessMode::Read,
        )?;
        let (style_ir, _) = resolve_layer_style_with_compiler(
            snapshot,
            layer_info,
            override_sid,
            req_style.as_deref(),
            state.style_compiler.as_deref(),
        )?;
        render_layers.push(RenderLayerSpec {
            layer_id: layer_info.id,
            style: style_ir,
            filter: acl.row_filter,
            dimensions: dimensions.clone(),
        });
    }

    let fi_req = FeatureInfoRequest {
        render: RenderRequest {
            layers: render_layers,
            bbox,
            crs: gridset.crs.clone(),
            width: matrix.tile_width,
            height: matrix.tile_height,
            dpi: 90.714_285_714_285_71,
            transparent: true,
            bg_color: [255, 255, 255, 0],
            antialias: true,
            format: RenderFormat::Png,
            buffer_px: 0,
            angle_deg: 0.0,
            format_options: BTreeMap::new(),
        },
        pixel_x: i_px,
        pixel_y: j_px,
        max_features: 10,
        buffer_px: Some(5),
    };
    let hits = state.renderer.get_feature_info(ctx, &fi_req).await?;
    format_feature_info_response(state, &hits, info_format)
}

/// Build HTTP tile response with `Cache-Control`, `ETag`, `If-None-Match` -> `304 Not Modified` (`WMTS-11`, `TILE-13`).
fn tile_http_response(
    headers: &HeaderMap,
    bytes: Bytes,
    content_type: String,
    etag: &str,
    max_age_secs: u64,
    cache_tier: Option<&str>,
) -> Response {
    let cache_ctrl = format!("public, max-age={max_age_secs}");
    if let Some(inm) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    {
        if inm
            .split(',')
            .any(|tag| tag.trim() == etag || tag.trim() == "*")
        {
            let mut resp = StatusCode::NOT_MODIFIED.into_response();
            if let Ok(hv) = HeaderValue::from_str(etag) {
                resp.headers_mut().insert(header::ETAG, hv);
            }
            if let Ok(hv) = HeaderValue::from_str(&cache_ctrl) {
                resp.headers_mut().insert(header::CACHE_CONTROL, hv);
            }
            return resp;
        }
    }
    let mut resp = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, content_type)],
        bytes,
    )
        .into_response();
    if let Ok(hv) = HeaderValue::from_str(etag) {
        resp.headers_mut().insert(header::ETAG, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(&cache_ctrl) {
        resp.headers_mut().insert(header::CACHE_CONTROL, hv);
    }
    if let Some(tier) = cache_tier {
        if let Ok(hv) = HeaderValue::from_str(tier) {
            resp.headers_mut().insert("x-geoserver-cache-tier", hv);
        }
        let standard_hdr = match tier {
            "L1Memory" => "HIT (L1)",
            "L2Storage" => "HIT (L2)",
            "PreTiledSource" => "HIT (PreTiled)",
            _ => "MISS",
        };
        if let Ok(hv) = HeaderValue::from_str(standard_hdr) {
            resp.headers_mut().insert("x-tile-cache", hv);
        }
    }
    resp
}

fn parse_extension_format(ext: &str) -> GsResult<RenderFormat> {
    match ext.trim().to_ascii_lowercase().as_str() {
        "png" => Ok(RenderFormat::Png),
        "png8" => Ok(RenderFormat::Png8),
        "jpg" | "jpeg" => Ok(RenderFormat::Jpeg { quality: 85 }),
        "webp" => Ok(RenderFormat::WebpLossless),
        "gif" => Ok(RenderFormat::Gif),
        "pbf" | "mvt" => Ok(RenderFormat::Mvt),
        other => Err(GsError::UnsupportedFormat {
            format: other.to_owned(),
            message: format!("unsupported tile extension '.{other}'"),
        }),
    }
}

fn compute_etag(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    format!("\"{}\"", &hex::encode(digest)[..24])
}

fn compute_wmts_params_hash(
    ctx: &RequestContext,
    dims: &DimensionSlice,
    acl_constrained: bool,
) -> String {
    let mut hasher = Sha256::new();
    if let Ok(dim_json) = serde_json::to_string(dims) {
        hasher.update(dim_json.as_bytes());
    }
    if acl_constrained {
        for role in &ctx.principal.roles {
            hasher.update(b"role:");
            hasher.update(role.as_bytes());
            hasher.update(b";");
        }
    }
    hex::encode(hasher.finalize())[..16].to_owned()
}

fn check_wmts_enabled(state: &OwsAppState, ws_id: Option<gs_kernel::WorkspaceId>) -> GsResult<()> {
    let cfg = state
        .config
        .read()
        .effective_service_config(ws_id, OwsServiceType::Wmts);
    if !cfg.enabled {
        return Err(GsError::UnsupportedOperation {
            operation: "WMTS".to_owned(),
            message: "WMTS service is disabled for this scope".to_owned(),
        });
    }
    Ok(())
}

fn finalize_tile_response(res: GsResult<Response>, req_id: uuid::Uuid) -> Response {
    let mut resp = match res {
        Ok(r) => r,
        Err(err) => format_exception_response(&err, ExceptionFormat::Ows11, req_id, true),
    };
    if let Ok(hv) = HeaderValue::from_str(&req_id.to_string()) {
        resp.headers_mut().insert("x-request-id", hv);
    }
    resp
}
