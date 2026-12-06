//! Unified Axum router builder mounting all 6 OGC APIs under both global
//! (`/geoserver/ogc/{api}/v1`) and workspace virtual-service (`/geoserver/{workspace}/ogc/{api}/v1`)
//! prefixes (`OAC-01`, `OAC-12`).

use crate::common::collections::{resolve_workspace_scope, ConformanceDeclaration};
use crate::common::negotiation::{negotiate_format, ResponseFormat};
use crate::common::problem::OgcApiResult;
use crate::common::{
    build_request_context, conformance_uris_for, handle_unified_landing, handle_unified_openapi,
    html_response, json_response, unified_ogc_root_href,
};
use crate::coverages;
use crate::features::{self, FormatQuery};
use crate::maps;
use crate::processes;
use crate::state::OgcApiAppState;
use crate::styles;
use crate::tiles;
use crate::OgcApiKind;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use gs_kernel::RequestContext;
use minijinja::context;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Build the complete GeoServer-RS OGC API Axum [`Router`] mounting all 6 OGC APIs
/// under both global (`/geoserver/ogc/{api}/v1`) and workspace-scoped
/// (`/geoserver/{workspace}/ogc/{api}/v1`) paths, plus the unified `/geoserver/[{workspace}/]ogc/v1` root.
pub fn ogcapi_router(state: Arc<OgcApiAppState>) -> Router {
    Router::new()
        .merge(unified_root_router())
        .merge(features_router())
        .merge(tiles_router())
        .merge(maps_router())
        .merge(styles_router())
        .merge(coverages_router())
        .merge(processes_router())
        .with_state(state)
}

fn unified_root_router() -> Router<Arc<OgcApiAppState>> {
    Router::new()
        .route("/geoserver/ogc/v1", get(unified_landing_global))
        .route("/geoserver/ogc/v1/", get(unified_landing_global))
        .route(
            "/geoserver/ogc/v1/conformance",
            get(unified_conformance_global),
        )
        .route("/geoserver/ogc/v1/api", get(unified_openapi_global))
        .route("/geoserver/ogc/v1/openapi", get(unified_openapi_global))
        .route("/geoserver/{workspace}/ogc/v1", get(unified_landing_ws))
        .route("/geoserver/{workspace}/ogc/v1/", get(unified_landing_ws))
        .route(
            "/geoserver/{workspace}/ogc/v1/conformance",
            get(unified_conformance_ws),
        )
        .route("/geoserver/{workspace}/ogc/v1/api", get(unified_openapi_ws))
        .route(
            "/geoserver/{workspace}/ogc/v1/openapi",
            get(unified_openapi_ws),
        )
}

/// Sub-router for OGC API - Features Part 1/2/3/4/5.
pub fn features_router() -> Router<Arc<OgcApiAppState>> {
    Router::new()
        // Global
        .route("/geoserver/ogc/features/v1", get(features::landing_global))
        .route("/geoserver/ogc/features/v1/", get(features::landing_global))
        .route(
            "/geoserver/ogc/features/v1/conformance",
            get(features::conformance_global),
        )
        .route("/geoserver/ogc/features/v1/api", get(features::openapi_global))
        .route(
            "/geoserver/ogc/features/v1/openapi",
            get(features::openapi_global),
        )
        .route(
            "/geoserver/ogc/features/v1/collections",
            get(features::list_collections_global),
        )
        .route(
            "/geoserver/ogc/features/v1/collections/{collectionId}",
            get(features::get_collection_global),
        )
        .route(
            "/geoserver/ogc/features/v1/collections/{collectionId}/queryables",
            get(features::get_queryables_global),
        )
        .route(
            "/geoserver/ogc/features/v1/collections/{collectionId}/sortables",
            get(features::get_sortables_global),
        )
        .route(
            "/geoserver/ogc/features/v1/collections/{collectionId}/schema",
            get(features::get_schema_global),
        )
        .route(
            "/geoserver/ogc/features/v1/collections/{collectionId}/items",
            get(features::get_items_global).post(features::create_item_global),
        )
        .route(
            "/geoserver/ogc/features/v1/collections/{collectionId}/items/{featureId}",
            get(features::get_item_global)
                .put(features::replace_item_global)
                .patch(features::patch_item_global)
                .delete(features::delete_item_global),
        )
        // Workspace virtual service
        .route(
            "/geoserver/{workspace}/ogc/features/v1",
            get(features::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/",
            get(features::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/conformance",
            get(features::conformance_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/api",
            get(features::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/openapi",
            get(features::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/collections",
            get(features::list_collections_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/collections/{collectionId}",
            get(features::get_collection_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/collections/{collectionId}/queryables",
            get(features::get_queryables_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/collections/{collectionId}/sortables",
            get(features::get_sortables_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/collections/{collectionId}/schema",
            get(features::get_schema_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/collections/{collectionId}/items",
            get(features::get_items_ws).post(features::create_item_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/features/v1/collections/{collectionId}/items/{featureId}",
            get(features::get_item_ws)
                .put(features::replace_item_ws)
                .patch(features::patch_item_ws)
                .delete(features::delete_item_ws),
        )
}

/// Sub-router for OGC API - Tiles Part 1.
pub fn tiles_router() -> Router<Arc<OgcApiAppState>> {
    Router::new()
        // Global
        .route("/geoserver/ogc/tiles/v1", get(tiles::landing_global))
        .route("/geoserver/ogc/tiles/v1/", get(tiles::landing_global))
        .route(
            "/geoserver/ogc/tiles/v1/conformance",
            get(tiles::conformance_global),
        )
        .route("/geoserver/ogc/tiles/v1/api", get(tiles::openapi_global))
        .route("/geoserver/ogc/tiles/v1/openapi", get(tiles::openapi_global))
        .route(
            "/geoserver/ogc/tiles/v1/tileMatrixSets",
            get(tiles::list_tms_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/tileMatrixSets/{tileMatrixSetId}",
            get(tiles::get_tms_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/tiles",
            get(tiles::list_dataset_tilesets_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/tiles/{tileMatrixSetId}",
            get(tiles::get_dataset_tileset_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/tiles/{tileMatrixSetId}/{z}/{y}/{x}",
            get(tiles::get_dataset_tile_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/collections",
            get(tiles::list_collections_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/collections/{collectionId}",
            get(tiles::get_collection_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/collections/{collectionId}/tiles",
            get(tiles::list_collection_tilesets_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/collections/{collectionId}/tiles/{tileMatrixSetId}",
            get(tiles::get_collection_tileset_global),
        )
        .route(
            "/geoserver/ogc/tiles/v1/collections/{collectionId}/tiles/{tileMatrixSetId}/{z}/{y}/{x}",
            get(tiles::get_collection_tile_global),
        )
        // Workspace virtual service
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1",
            get(tiles::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/",
            get(tiles::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/conformance",
            get(tiles::conformance_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/api",
            get(tiles::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/openapi",
            get(tiles::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/tileMatrixSets",
            get(tiles::list_tms_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/tileMatrixSets/{tileMatrixSetId}",
            get(tiles::get_tms_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/tiles",
            get(tiles::list_dataset_tilesets_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/tiles/{tileMatrixSetId}",
            get(tiles::get_dataset_tileset_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/tiles/{tileMatrixSetId}/{z}/{y}/{x}",
            get(tiles::get_dataset_tile_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/collections",
            get(tiles::list_collections_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/collections/{collectionId}",
            get(tiles::get_collection_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/collections/{collectionId}/tiles",
            get(tiles::list_collection_tilesets_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/collections/{collectionId}/tiles/{tileMatrixSetId}",
            get(tiles::get_collection_tileset_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/tiles/v1/collections/{collectionId}/tiles/{tileMatrixSetId}/{z}/{y}/{x}",
            get(tiles::get_collection_tile_ws),
        )
}

/// Sub-router for OGC API - Maps Part 1.
pub fn maps_router() -> Router<Arc<OgcApiAppState>> {
    Router::new()
        // Global
        .route("/geoserver/ogc/maps/v1", get(maps::landing_global))
        .route("/geoserver/ogc/maps/v1/", get(maps::landing_global))
        .route(
            "/geoserver/ogc/maps/v1/conformance",
            get(maps::conformance_global),
        )
        .route("/geoserver/ogc/maps/v1/api", get(maps::openapi_global))
        .route("/geoserver/ogc/maps/v1/openapi", get(maps::openapi_global))
        .route("/geoserver/ogc/maps/v1/map", get(maps::get_dataset_map_global))
        .route(
            "/geoserver/ogc/maps/v1/collections",
            get(maps::list_collections_global),
        )
        .route(
            "/geoserver/ogc/maps/v1/collections/{collectionId}",
            get(maps::get_collection_global),
        )
        .route(
            "/geoserver/ogc/maps/v1/collections/{collectionId}/map",
            get(maps::get_collection_map_global),
        )
        .route(
            "/geoserver/ogc/maps/v1/collections/{collectionId}/map/legend",
            get(maps::get_legend_global),
        )
        .route(
            "/geoserver/ogc/maps/v1/collections/{collectionId}/map/tiles/{tileMatrixSetId}/{z}/{y}/{x}",
            get(maps::get_map_tile_global),
        )
        // Workspace virtual service
        .route("/geoserver/{workspace}/ogc/maps/v1", get(maps::landing_ws))
        .route("/geoserver/{workspace}/ogc/maps/v1/", get(maps::landing_ws))
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/conformance",
            get(maps::conformance_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/api",
            get(maps::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/openapi",
            get(maps::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/map",
            get(maps::get_dataset_map_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/collections",
            get(maps::list_collections_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/collections/{collectionId}",
            get(maps::get_collection_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/collections/{collectionId}/map",
            get(maps::get_collection_map_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/collections/{collectionId}/map/legend",
            get(maps::get_legend_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/maps/v1/collections/{collectionId}/map/tiles/{tileMatrixSetId}/{z}/{y}/{x}",
            get(maps::get_map_tile_ws),
        )
}

/// Sub-router for OGC API - Styles.
pub fn styles_router() -> Router<Arc<OgcApiAppState>> {
    Router::new()
        // Global
        .route("/geoserver/ogc/styles/v1", get(styles::landing_global))
        .route("/geoserver/ogc/styles/v1/", get(styles::landing_global))
        .route(
            "/geoserver/ogc/styles/v1/conformance",
            get(styles::conformance_global),
        )
        .route("/geoserver/ogc/styles/v1/api", get(styles::openapi_global))
        .route("/geoserver/ogc/styles/v1/openapi", get(styles::openapi_global))
        .route(
            "/geoserver/ogc/styles/v1/styles",
            get(styles::list_styles_global).post(styles::create_style_global),
        )
        .route(
            "/geoserver/ogc/styles/v1/styles/{styleId}",
            get(styles::get_style_global)
                .put(styles::replace_style_global)
                .delete(styles::delete_style_global),
        )
        .route(
            "/geoserver/ogc/styles/v1/styles/{styleId}/metadata",
            get(styles::get_style_metadata_global)
                .put(styles::update_style_metadata_global)
                .patch(styles::update_style_metadata_global),
        )
        .route(
            "/geoserver/ogc/styles/v1/collections",
            get(styles::list_collections_global),
        )
        .route(
            "/geoserver/ogc/styles/v1/collections/{collectionId}",
            get(styles::get_collection_global),
        )
        .route(
            "/geoserver/ogc/styles/v1/collections/{collectionId}/styles",
            get(styles::list_collection_styles_global),
        )
        // Workspace virtual service
        .route(
            "/geoserver/{workspace}/ogc/styles/v1",
            get(styles::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/",
            get(styles::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/conformance",
            get(styles::conformance_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/api",
            get(styles::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/openapi",
            get(styles::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/styles",
            get(styles::list_styles_ws).post(styles::create_style_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/styles/{styleId}",
            get(styles::get_style_ws)
                .put(styles::replace_style_ws)
                .delete(styles::delete_style_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/styles/{styleId}/metadata",
            get(styles::get_style_metadata_ws)
                .put(styles::update_style_metadata_ws)
                .patch(styles::update_style_metadata_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/collections",
            get(styles::list_collections_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/collections/{collectionId}",
            get(styles::get_collection_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/styles/v1/collections/{collectionId}/styles",
            get(styles::list_collection_styles_ws),
        )
}

/// Sub-router for OGC API - Coverages.
pub fn coverages_router() -> Router<Arc<OgcApiAppState>> {
    Router::new()
        // Global
        .route("/geoserver/ogc/coverages/v1", get(coverages::landing_global))
        .route("/geoserver/ogc/coverages/v1/", get(coverages::landing_global))
        .route(
            "/geoserver/ogc/coverages/v1/conformance",
            get(coverages::conformance_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/api",
            get(coverages::openapi_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/openapi",
            get(coverages::openapi_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/collections",
            get(coverages::list_collections_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/collections/{collectionId}",
            get(coverages::get_collection_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/collections/{collectionId}/coverage",
            get(coverages::get_coverage_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/collections/{collectionId}/coverage/domainset",
            get(coverages::get_domainset_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/collections/{collectionId}/domainset",
            get(coverages::get_domainset_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/collections/{collectionId}/coverage/rangetype",
            get(coverages::get_rangetype_global),
        )
        .route(
            "/geoserver/ogc/coverages/v1/collections/{collectionId}/rangetype",
            get(coverages::get_rangetype_global),
        )
        // Workspace virtual service
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1",
            get(coverages::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/",
            get(coverages::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/conformance",
            get(coverages::conformance_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/api",
            get(coverages::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/openapi",
            get(coverages::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/collections",
            get(coverages::list_collections_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/collections/{collectionId}",
            get(coverages::get_collection_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/collections/{collectionId}/coverage",
            get(coverages::get_coverage_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/collections/{collectionId}/coverage/domainset",
            get(coverages::get_domainset_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/collections/{collectionId}/domainset",
            get(coverages::get_domainset_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/collections/{collectionId}/coverage/rangetype",
            get(coverages::get_rangetype_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/coverages/v1/collections/{collectionId}/rangetype",
            get(coverages::get_rangetype_ws),
        )
}

/// Sub-router for OGC API - Processes Part 1.
pub fn processes_router() -> Router<Arc<OgcApiAppState>> {
    Router::new()
        // Global
        .route("/geoserver/ogc/processes/v1", get(processes::landing_global))
        .route("/geoserver/ogc/processes/v1/", get(processes::landing_global))
        .route(
            "/geoserver/ogc/processes/v1/conformance",
            get(processes::conformance_global),
        )
        .route(
            "/geoserver/ogc/processes/v1/api",
            get(processes::openapi_global),
        )
        .route(
            "/geoserver/ogc/processes/v1/openapi",
            get(processes::openapi_global),
        )
        .route(
            "/geoserver/ogc/processes/v1/processes",
            get(processes::list_processes_global),
        )
        .route(
            "/geoserver/ogc/processes/v1/processes/{processId}",
            get(processes::get_process_global),
        )
        .route(
            "/geoserver/ogc/processes/v1/processes/{processId}/execution",
            post(processes::execute_process_global),
        )
        .route(
            "/geoserver/ogc/processes/v1/jobs",
            get(processes::list_jobs_global),
        )
        .route(
            "/geoserver/ogc/processes/v1/jobs/{jobId}",
            get(processes::get_job_global).delete(processes::dismiss_job_global),
        )
        .route(
            "/geoserver/ogc/processes/v1/jobs/{jobId}/results",
            get(processes::get_job_results_global),
        )
        // Workspace virtual service
        .route(
            "/geoserver/{workspace}/ogc/processes/v1",
            get(processes::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/",
            get(processes::landing_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/conformance",
            get(processes::conformance_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/api",
            get(processes::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/openapi",
            get(processes::openapi_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/processes",
            get(processes::list_processes_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/processes/{processId}",
            get(processes::get_process_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/processes/{processId}/execution",
            post(processes::execute_process_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/jobs",
            get(processes::list_jobs_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/jobs/{jobId}",
            get(processes::get_job_ws).delete(processes::dismiss_job_ws),
        )
        .route(
            "/geoserver/{workspace}/ogc/processes/v1/jobs/{jobId}/results",
            get(processes::get_job_results_ws),
        )
}

async fn unified_landing_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let ctx = build_request_context(ctx.map(|e| e.0), None);
    handle_unified_landing(&state, &ctx, &headers, q.f.as_deref(), None)
}

async fn unified_landing_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, Some(&ws))?;
    let ctx = build_request_context(ctx.map(|e| e.0), scope.as_deref());
    handle_unified_landing(&state, &ctx, &headers, q.f.as_deref(), Some(&ws))
}

async fn unified_openapi_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let ctx = build_request_context(ctx.map(|e| e.0), None);
    handle_unified_openapi(&state, &ctx, &headers, q.f.as_deref(), None)
}

async fn unified_openapi_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, Some(&ws))?;
    let ctx = build_request_context(ctx.map(|e| e.0), scope.as_deref());
    handle_unified_openapi(&state, &ctx, &headers, q.f.as_deref(), Some(&ws))
}

async fn unified_conformance_global(
    State(state): State<Arc<OgcApiAppState>>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    unified_conformance_impl(&state, None, &headers, q.f.as_deref(), ctx.map(|e| e.0))
}

async fn unified_conformance_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    unified_conformance_impl(
        &state,
        Some(&ws),
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
}

fn unified_conformance_impl(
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

    let mut set = BTreeSet::new();
    for kind in [
        OgcApiKind::Features,
        OgcApiKind::Tiles,
        OgcApiKind::Maps,
        OgcApiKind::Styles,
        OgcApiKind::Coverages,
        OgcApiKind::Processes,
    ] {
        for uri in conformance_uris_for(kind) {
            set.insert(uri);
        }
    }
    let decl = ConformanceDeclaration {
        conforms_to: set.into_iter().collect(),
    };
    let root = unified_ogc_root_href(state, &ctx, ws);
    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "conformance.html",
            context! {
                page_title => "Unified OGC API Conformance",
                api_name => "OGC API Suite",
                root_href => root,
                conforms_to => decl.conforms_to,
            },
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(
            StatusCode::OK,
            ResponseFormat::Json,
            &decl,
            state,
            &ctx,
            &[],
        )
    }
}
