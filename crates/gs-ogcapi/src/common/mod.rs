//! OGC API Common Part 1 & Part 2 shared infrastructure (`OAC-01`..`OAC-13`).

pub mod collections;
pub mod cql2;
pub mod crs;
pub mod html;
pub mod links;
pub mod negotiation;
pub mod openapi;
pub mod problem;

use crate::common::collections::{ConformanceDeclaration, LandingPage};
use crate::common::links::{link, self_and_alternate_links};
use crate::common::negotiation::{negotiate_format, ResponseFormat};
use crate::common::openapi::{
    api_display_name, api_slug, build_merged_openapi_document, build_openapi_document,
    summarize_openapi_endpoints,
};
use crate::common::problem::{OgcApiError, OgcApiResult, API_VERSION_HEADER};
use crate::state::OgcApiAppState;
use crate::OgcApiKind;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_catalog::WorkspaceInfo;
use gs_kernel::{RequestContext, RuntimeMode, VirtualServiceScope};
use minijinja::context;
use serde::Serialize;

/// Standard OGC API Conformance Class URIs.
pub mod conformance {
    pub const COMMON_CORE: &str = "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core";
    pub const COMMON_LANDING: &str =
        "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/landing-page";
    pub const COMMON_JSON: &str = "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/json";
    pub const COMMON_HTML: &str = "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/html";
    pub const COMMON_OAS31: &str = "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/oas30";
    pub const COMMON_COLLECTIONS: &str =
        "http://www.opengis.net/spec/ogcapi-common-2/1.0/conf/collections";

    pub const FEATURES_CORE: &str = "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/core";
    pub const FEATURES_OAS30: &str = "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/oas30";
    pub const FEATURES_HTML: &str = "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/html";
    pub const FEATURES_GEOJSON: &str =
        "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/geojson";
    pub const FEATURES_CRS: &str = "http://www.opengis.net/spec/ogcapi-features-2/1.0/conf/crs";
    pub const FEATURES_FILTER: &str =
        "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/features-filter";
    pub const FEATURES_QUERYABLES: &str =
        "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/queryables";
    pub const CQL2_TEXT: &str = "http://www.opengis.net/spec/cql2/1.0/conf/cql2-text";
    pub const CQL2_JSON: &str = "http://www.opengis.net/spec/cql2/1.0/conf/cql2-json";
    pub const CQL2_BASIC_SPATIAL: &str =
        "http://www.opengis.net/spec/cql2/1.0/conf/basic-spatial-operators";
    pub const FEATURES_CREATE_REPLACE_DELETE: &str =
        "http://www.opengis.net/spec/ogcapi-features-4/1.0/conf/create-replace-delete";
    pub const FEATURES_SCHEMAS: &str =
        "http://www.opengis.net/spec/ogcapi-features-5/1.0/conf/schemas";
    pub const JSON_FG_CORE: &str = "http://www.opengis.net/spec/json-fg-1/0.2/conf/core";

    pub const TILES_CORE: &str = "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/core";
    pub const TILES_TILESET: &str = "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/tileset";
    pub const TILES_TILESETS_LIST: &str =
        "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/tilesets-list";
    pub const TILES_DATASET: &str =
        "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/dataset-tilesets";
    pub const TILES_GEODATA: &str =
        "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/geodata-tilesets";
    pub const TILES_MVT: &str = "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/mvt";
    pub const TILES_PNG: &str = "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/png";
    pub const TMS_CORE: &str = "http://www.opengis.net/spec/tms/2.0/conf/tilematrixset";

    pub const MAPS_CORE: &str = "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/core";
    pub const MAPS_SCALING: &str = "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/scaling";
    pub const MAPS_SPATIAL_SUBSETTING: &str =
        "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/spatial-subsetting";
    pub const MAPS_CRS: &str = "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/crs";
    pub const MAPS_BACKGROUND: &str =
        "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/background";
    pub const MAPS_PNG: &str = "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/png";
    pub const MAPS_JPEG: &str = "http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/jpeg";

    pub const STYLES_CORE: &str = "http://www.opengis.net/spec/ogcapi-styles-1/0.0/conf/core";
    pub const STYLES_MANAGE: &str =
        "http://www.opengis.net/spec/ogcapi-styles-1/0.0/conf/manage-styles";
    pub const STYLES_VALIDATION: &str =
        "http://www.opengis.net/spec/ogcapi-styles-1/0.0/conf/style-validation";
    pub const STYLES_SLD10: &str = "http://www.opengis.net/spec/ogcapi-styles-1/0.0/conf/sld-10";
    pub const STYLES_SLD11: &str = "http://www.opengis.net/spec/ogcapi-styles-1/0.0/conf/sld-11";
    pub const STYLES_MAPBOX: &str =
        "http://www.opengis.net/spec/ogcapi-styles-1/0.0/conf/mapbox-styles";

    pub const COVERAGES_CORE: &str = "http://www.opengis.net/spec/ogcapi-coverages-1/1.0/conf/core";
    pub const COVERAGES_SCALING: &str =
        "http://www.opengis.net/spec/ogcapi-coverages-1/1.0/conf/scaling";
    pub const COVERAGES_SUBSETTING: &str =
        "http://www.opengis.net/spec/ogcapi-coverages-1/1.0/conf/subsetting";
    pub const COVERAGES_FIELD_SELECTION: &str =
        "http://www.opengis.net/spec/ogcapi-coverages-1/1.0/conf/fieldselection";
    pub const COVERAGES_GEOTIFF: &str =
        "http://www.opengis.net/spec/ogcapi-coverages-1/1.0/conf/geotiff";
    pub const COVERAGES_COVJSON: &str =
        "http://www.opengis.net/spec/ogcapi-coverages-1/1.0/conf/coveragejson";

    pub const PROCESSES_CORE: &str = "http://www.opengis.net/spec/ogcapi-processes-1/1.0/conf/core";
    pub const PROCESSES_JSON: &str = "http://www.opengis.net/spec/ogcapi-processes-1/1.0/conf/json";
    pub const PROCESSES_HTML: &str = "http://www.opengis.net/spec/ogcapi-processes-1/1.0/conf/html";
    pub const PROCESSES_JOB_LIST: &str =
        "http://www.opengis.net/spec/ogcapi-processes-1/1.0/conf/job-list";
    pub const PROCESSES_DISMISS: &str =
        "http://www.opengis.net/spec/ogcapi-processes-1/1.0/conf/dismiss";
}

/// Return the conformance URIs declared by a given [`OgcApiKind`].
#[must_use]
pub fn conformance_uris_for(kind: OgcApiKind) -> Vec<String> {
    let mut uris = vec![
        conformance::COMMON_CORE.to_owned(),
        conformance::COMMON_LANDING.to_owned(),
        conformance::COMMON_JSON.to_owned(),
        conformance::COMMON_HTML.to_owned(),
        conformance::COMMON_OAS31.to_owned(),
    ];
    match kind {
        OgcApiKind::Features => {
            uris.extend(
                [
                    conformance::COMMON_COLLECTIONS,
                    conformance::FEATURES_CORE,
                    conformance::FEATURES_OAS30,
                    conformance::FEATURES_HTML,
                    conformance::FEATURES_GEOJSON,
                    conformance::FEATURES_CRS,
                    conformance::FEATURES_FILTER,
                    conformance::FEATURES_QUERYABLES,
                    conformance::CQL2_TEXT,
                    conformance::CQL2_JSON,
                    conformance::CQL2_BASIC_SPATIAL,
                    conformance::FEATURES_CREATE_REPLACE_DELETE,
                    conformance::FEATURES_SCHEMAS,
                    conformance::JSON_FG_CORE,
                ]
                .into_iter()
                .map(ToOwned::to_owned),
            );
        }
        OgcApiKind::Tiles => {
            uris.extend(
                [
                    conformance::COMMON_COLLECTIONS,
                    conformance::TILES_CORE,
                    conformance::TILES_TILESET,
                    conformance::TILES_TILESETS_LIST,
                    conformance::TILES_DATASET,
                    conformance::TILES_GEODATA,
                    conformance::TILES_MVT,
                    conformance::TILES_PNG,
                    conformance::TMS_CORE,
                ]
                .into_iter()
                .map(ToOwned::to_owned),
            );
        }
        OgcApiKind::Maps => {
            uris.extend(
                [
                    conformance::COMMON_COLLECTIONS,
                    conformance::MAPS_CORE,
                    conformance::MAPS_SCALING,
                    conformance::MAPS_SPATIAL_SUBSETTING,
                    conformance::MAPS_CRS,
                    conformance::MAPS_BACKGROUND,
                    conformance::MAPS_PNG,
                    conformance::MAPS_JPEG,
                ]
                .into_iter()
                .map(ToOwned::to_owned),
            );
        }
        OgcApiKind::Styles => {
            uris.extend(
                [
                    conformance::COMMON_COLLECTIONS,
                    conformance::STYLES_CORE,
                    conformance::STYLES_MANAGE,
                    conformance::STYLES_VALIDATION,
                    conformance::STYLES_SLD10,
                    conformance::STYLES_SLD11,
                    conformance::STYLES_MAPBOX,
                ]
                .into_iter()
                .map(ToOwned::to_owned),
            );
        }
        OgcApiKind::Coverages => {
            uris.extend(
                [
                    conformance::COMMON_COLLECTIONS,
                    conformance::COVERAGES_CORE,
                    conformance::COVERAGES_SCALING,
                    conformance::COVERAGES_SUBSETTING,
                    conformance::COVERAGES_FIELD_SELECTION,
                    conformance::COVERAGES_GEOTIFF,
                    conformance::COVERAGES_COVJSON,
                ]
                .into_iter()
                .map(ToOwned::to_owned),
            );
        }
        OgcApiKind::Processes => {
            uris.extend(
                [
                    conformance::PROCESSES_CORE,
                    conformance::PROCESSES_JSON,
                    conformance::PROCESSES_HTML,
                    conformance::PROCESSES_JOB_LIST,
                    conformance::PROCESSES_DISMISS,
                ]
                .into_iter()
                .map(ToOwned::to_owned),
            );
        }
    }
    uris
}

/// Build the root path prefix for a specific OGC API and optional workspace scope.
///
/// Examples:
/// - Global: `/geoserver/ogc/features/v1`
/// - Workspace: `/geoserver/topp/ogc/features/v1`
#[must_use]
pub fn api_root_href(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    workspace: Option<&str>,
    kind: OgcApiKind,
) -> String {
    let base = ctx
        .base_url
        .as_deref()
        .or(state.config.base_url.as_deref())
        .unwrap_or("")
        .trim_end_matches('/');
    let slug = api_slug(kind);
    match workspace {
        Some(ws) => format!("{base}/geoserver/{ws}/ogc/{slug}/v1"),
        None => format!("{base}/geoserver/ogc/{slug}/v1"),
    }
}

/// Build the unified `/geoserver/[{ws}/]ogc/v1` base path.
#[must_use]
pub fn unified_ogc_root_href(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    workspace: Option<&str>,
) -> String {
    let base = ctx
        .base_url
        .as_deref()
        .or(state.config.base_url.as_deref())
        .unwrap_or("")
        .trim_end_matches('/');
    match workspace {
        Some(ws) => format!("{base}/geoserver/{ws}/ogc/v1"),
        None => format!("{base}/geoserver/ogc/v1"),
    }
}

/// Construct a [`RequestContext`] from optional extension plus resolved workspace virtual service scope.
#[must_use]
pub fn build_request_context(
    existing: Option<RequestContext>,
    scope_ws: Option<&WorkspaceInfo>,
) -> RequestContext {
    let mut ctx =
        existing.unwrap_or_else(|| RequestContext::anonymous(RuntimeMode::ServerHeadless));
    if let Some(ws) = scope_ws {
        ctx = ctx.with_virtual_scope(VirtualServiceScope::Workspace {
            workspace_id: ws.id,
        });
    }
    ctx
}

/// Attach standard OGC API response headers (`Content-Type`, `API-Version`, `X-Request-Id`, `Vary`).
pub fn build_response(
    status: StatusCode,
    content_type: &str,
    body: Vec<u8>,
    state: &OgcApiAppState,
    ctx: &RequestContext,
    extra_headers: &[(&str, String)],
) -> Response {
    let mut resp = (status, body).into_response();
    let headers = resp.headers_mut();
    if let Ok(ct) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, ct);
    }
    if let Ok(ver) = HeaderValue::from_str(&state.config.api_version) {
        headers.insert(
            HeaderName::from_lowercase(API_VERSION_HEADER.to_ascii_lowercase().as_bytes())
                .expect("valid header name"),
            ver,
        );
    }
    if let Ok(rid) = HeaderValue::from_str(&ctx.request_id.to_string()) {
        headers.insert(HeaderName::from_static("x-request-id"), rid);
    }
    headers.insert(header::VARY, HeaderValue::from_static("Accept"));
    for (k, v) in extra_headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            headers.insert(name, val);
        }
    }
    resp
}

/// Serialize a JSON response with standard OGC API headers.
pub fn json_response<T: Serialize>(
    status: StatusCode,
    format: ResponseFormat,
    payload: &T,
    state: &OgcApiAppState,
    ctx: &RequestContext,
    extra_headers: &[(&str, String)],
) -> OgcApiResult<Response> {
    let body = serde_json::to_vec(payload).map_err(|e| {
        OgcApiError::new(gs_kernel::GsError::internal(format!(
            "JSON serialization error: {e}"
        )))
    })?;
    Ok(build_response(
        status,
        format.media_type(),
        body,
        state,
        ctx,
        extra_headers,
    ))
}

/// Return an HTML response with standard OGC API headers.
pub fn html_response(
    html: String,
    state: &OgcApiAppState,
    ctx: &RequestContext,
    extra_headers: &[(&str, String)],
) -> Response {
    build_response(
        StatusCode::OK,
        ResponseFormat::Html.media_type(),
        html.into_bytes(),
        state,
        ctx,
        extra_headers,
    )
}

/// Shared landing page handler for any [`OgcApiKind`].
pub fn handle_landing_page(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    headers: &HeaderMap,
    f_param: Option<&str>,
    workspace: Option<&str>,
    kind: OgcApiKind,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[ResponseFormat::Json, ResponseFormat::Html],
    )?;
    let root = api_root_href(state, ctx, workspace, kind);
    let title = match workspace {
        Some(ws) => format!(
            "{} ({ws}) — {}",
            state.config.service_title,
            api_display_name(kind)
        ),
        None => format!(
            "{} — {}",
            state.config.service_title,
            api_display_name(kind)
        ),
    };

    let mut links = self_and_alternate_links(
        &root,
        &[],
        fmt,
        &[ResponseFormat::Json, ResponseFormat::Html],
        "Landing page",
    );
    links.push(link(
        format!("{root}/api?f=openapi"),
        "service-desc",
        Some(ResponseFormat::OpenApiJson.media_type()),
        Some("OpenAPI 3.1 API definition"),
    ));
    links.push(link(
        format!("{root}/api?f=html"),
        "service-doc",
        Some(ResponseFormat::Html.media_type()),
        Some("API documentation (HTML)"),
    ));
    links.push(link(
        format!("{root}/conformance?f=json"),
        "conformance",
        Some(ResponseFormat::Json.media_type()),
        Some("Conformance declaration"),
    ));

    match kind {
        OgcApiKind::Features | OgcApiKind::Coverages => {
            links.push(link(
                format!("{root}/collections?f=json"),
                "data",
                Some(ResponseFormat::Json.media_type()),
                Some("Collections"),
            ));
        }
        OgcApiKind::Tiles => {
            links.push(link(
                format!("{root}/collections?f=json"),
                "data",
                Some(ResponseFormat::Json.media_type()),
                Some("Tiled collections"),
            ));
            links.push(link(
                format!("{root}/tiles?f=json"),
                "http://www.opengis.net/def/rel/ogc/1.0/tilesets-vector",
                Some(ResponseFormat::Json.media_type()),
                Some("Dataset tilesets"),
            ));
            links.push(link(
                format!("{root}/tileMatrixSets?f=json"),
                "http://www.opengis.net/def/rel/ogc/1.0/tiling-schemes",
                Some(ResponseFormat::Json.media_type()),
                Some("Tile Matrix Sets"),
            ));
        }
        OgcApiKind::Maps => {
            links.push(link(
                format!("{root}/collections?f=json"),
                "data",
                Some(ResponseFormat::Json.media_type()),
                Some("Map collections"),
            ));
            links.push(link(
                format!("{root}/map?f=png"),
                "http://www.opengis.net/def/rel/ogc/1.0/map",
                Some(ResponseFormat::Png.media_type()),
                Some("Dataset map (PNG)"),
            ));
        }
        OgcApiKind::Styles => {
            links.push(link(
                format!("{root}/styles?f=json"),
                "http://www.opengis.net/def/rel/ogc/1.0/styles",
                Some(ResponseFormat::Json.media_type()),
                Some("Styles"),
            ));
            links.push(link(
                format!("{root}/collections?f=json"),
                "data",
                Some(ResponseFormat::Json.media_type()),
                Some("Collections"),
            ));
        }
        OgcApiKind::Processes => {
            links.push(link(
                format!("{root}/processes?f=json"),
                "http://www.opengis.net/def/rel/ogc/1.0/processes",
                Some(ResponseFormat::Json.media_type()),
                Some("Available spatial processes"),
            ));
            links.push(link(
                format!("{root}/jobs?f=json"),
                "http://www.opengis.net/def/rel/ogc/1.0/job-list",
                Some(ResponseFormat::Json.media_type()),
                Some("Execution jobs"),
            ));
        }
    }

    let page = LandingPage {
        title: title.clone(),
        description: Some(state.config.service_description.clone()),
        links,
    };

    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "landing.html",
            context! {
                page_title => page.title,
                api_name => api_display_name(kind),
                root_href => root,
                title => title,
                description => page.description,
                links => page.links,
            },
        )?;
        Ok(html_response(html, state, ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &page, state, ctx, &[])
    }
}

/// Shared `/conformance` handler for any [`OgcApiKind`].
pub fn handle_conformance(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    headers: &HeaderMap,
    f_param: Option<&str>,
    workspace: Option<&str>,
    kind: OgcApiKind,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[ResponseFormat::Json, ResponseFormat::Html],
    )?;
    let root = api_root_href(state, ctx, workspace, kind);
    let decl = ConformanceDeclaration {
        conforms_to: conformance_uris_for(kind),
    };
    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "conformance.html",
            context! {
                page_title => "Conformance",
                api_name => api_display_name(kind),
                root_href => root,
                conforms_to => decl.conforms_to,
            },
        )?;
        Ok(html_response(html, state, ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &decl, state, ctx, &[])
    }
}

/// Shared `/api` (OpenAPI 3.1) handler for any [`OgcApiKind`].
pub fn handle_openapi(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    headers: &HeaderMap,
    f_param: Option<&str>,
    workspace: Option<&str>,
    kind: OgcApiKind,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[
            ResponseFormat::OpenApiJson,
            ResponseFormat::Json,
            ResponseFormat::Html,
        ],
    )?;
    let root = api_root_href(state, ctx, workspace, kind);
    let doc = build_openapi_document(
        kind,
        &root,
        &state.config.service_title,
        &state.config.service_description,
        &state.config.api_version,
    );
    if fmt == ResponseFormat::Html {
        let endpoints = summarize_openapi_endpoints(&doc);
        let pretty_json = serde_json::to_string_pretty(&doc).unwrap_or_default();
        let html = state.html.render(
            "openapi.html",
            context! {
                page_title => "OpenAPI 3.1 Specification",
                api_name => api_display_name(kind),
                root_href => root,
                title => api_display_name(kind),
                openapi_version => "3.1.0",
                description => state.config.service_description,
                endpoints => endpoints,
                pretty_json => pretty_json,
            },
        )?;
        Ok(html_response(html, state, ctx, &[]))
    } else {
        json_response(
            StatusCode::OK,
            ResponseFormat::OpenApiJson,
            &doc,
            state,
            ctx,
            &[],
        )
    }
}

/// Unified root `/geoserver/[{ws}/]ogc/v1` landing page linking all 6 OGC APIs.
pub fn handle_unified_landing(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    headers: &HeaderMap,
    f_param: Option<&str>,
    workspace: Option<&str>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[ResponseFormat::Json, ResponseFormat::Html],
    )?;
    let root = unified_ogc_root_href(state, ctx, workspace);
    let mut links = self_and_alternate_links(
        &root,
        &[],
        fmt,
        &[ResponseFormat::Json, ResponseFormat::Html],
        "OGC API Suite Root",
    );
    links.push(link(
        format!("{root}/api?f=openapi"),
        "service-desc",
        Some(ResponseFormat::OpenApiJson.media_type()),
        Some("Merged OpenAPI 3.1 specification"),
    ));
    links.push(link(
        format!("{root}/conformance?f=json"),
        "conformance",
        Some(ResponseFormat::Json.media_type()),
        Some("All OGC API conformance classes"),
    ));
    for kind in [
        OgcApiKind::Features,
        OgcApiKind::Tiles,
        OgcApiKind::Maps,
        OgcApiKind::Styles,
        OgcApiKind::Coverages,
        OgcApiKind::Processes,
    ] {
        links.push(link(
            api_root_href(state, ctx, workspace, kind),
            "child",
            Some(ResponseFormat::Json.media_type()),
            Some(api_display_name(kind)),
        ));
    }

    let page = LandingPage {
        title: format!("{} — OGC API Suite", state.config.service_title),
        description: Some(state.config.service_description.clone()),
        links,
    };

    if fmt == ResponseFormat::Html {
        let html = state.html.render(
            "landing.html",
            context! {
                page_title => page.title,
                api_name => "OGC API Suite",
                root_href => root,
                title => page.title,
                description => page.description,
                links => page.links,
            },
        )?;
        Ok(html_response(html, state, ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &page, state, ctx, &[])
    }
}

/// Unified merged OpenAPI 3.1 handler at `/geoserver/[{ws}/]ogc/v1/api` (`OAC-12`).
pub fn handle_unified_openapi(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    headers: &HeaderMap,
    f_param: Option<&str>,
    workspace: Option<&str>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[
            ResponseFormat::OpenApiJson,
            ResponseFormat::Json,
            ResponseFormat::Html,
        ],
    )?;
    let root = unified_ogc_root_href(state, ctx, workspace);
    let base_ogc = root.trim_end_matches("/v1");
    let doc = build_merged_openapi_document(
        base_ogc,
        &state.config.service_title,
        &state.config.service_description,
        &state.config.api_version,
    );
    if fmt == ResponseFormat::Html {
        let endpoints = summarize_openapi_endpoints(&doc);
        let pretty_json = serde_json::to_string_pretty(&doc).unwrap_or_default();
        let html = state.html.render(
            "openapi.html",
            context! {
                page_title => "Merged OpenAPI 3.1 Specification",
                api_name => "OGC API Suite",
                root_href => root,
                title => "GeoServer-RS Unified OGC API Suite",
                openapi_version => "3.1.0",
                description => state.config.service_description,
                endpoints => endpoints,
                pretty_json => pretty_json,
            },
        )?;
        Ok(html_response(html, state, ctx, &[]))
    } else {
        json_response(
            StatusCode::OK,
            ResponseFormat::OpenApiJson,
            &doc,
            state,
            ctx,
            &[],
        )
    }
}

/// Compute a strong quoted ETag from bytes using SHA-256.
#[must_use]
pub fn compute_etag(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(bytes);
    format!("\"{}\"", hex::encode(&hash[..16]))
}
