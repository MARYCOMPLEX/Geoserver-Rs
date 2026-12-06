//! OGC API - Features Part 1/2/3/4/5 handlers (`OAF-01`..`OAF-07`).
//!
//! Endpoints:
//! - `/`, `/conformance`, `/api`
//! - `/collections`, `/collections/{collectionId}`
//! - `/collections/{collectionId}/queryables`, `/sortables`, `/schema`
//! - `/collections/{collectionId}/items` (`GET`, `POST`)
//! - `/collections/{collectionId}/items/{featureId}` (`GET`, `PUT`, `PATCH`, `DELETE`)

pub mod encoding;

use crate::common::collections::{
    build_collection_info, build_part5_feature_schema, build_queryables_schema,
    build_sortables_schema, list_visible_collections, load_collection_schema, resolve_collection,
    resolve_workspace_scope, CollectionsResponse,
};
use crate::common::cql2::{evaluate_filter, parse_cql2_params};
use crate::common::crs::{
    content_crs_header_value, crs_to_ogc_uri, default_supported_crs_uris, parse_bbox_param,
    parse_crs_param, transform_bbox, transform_geometry,
};
use crate::common::links::{link, pagination_links, self_and_alternate_links};
use crate::common::negotiation::{negotiate_format, ResponseFormat};
use crate::common::problem::{OgcApiError, OgcApiResult, CONTENT_CRS_HEADER};
use crate::common::{
    api_root_href, build_request_context, build_response, compute_etag, handle_conformance,
    handle_landing_page, handle_openapi, html_response, json_response,
};
use crate::features::encoding::{
    build_svg_preview, collect_column_names, encode_features_csv, encode_features_flatgeobuf,
    feature_to_geojson, feature_to_jsonfg, features_to_geojson_collection,
    features_to_jsonfg_collection, parse_incoming_feature,
};
use crate::state::OgcApiAppState;
use crate::OgcApiKind;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use futures::StreamExt;
use geo::Intersects;
use gs_catalog::ResourceKind;
use gs_cql2::{BinaryOp, Expr, Literal};
use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::{CatalogEvent, EventEnvelope, GsError, Iso8601Temporal, RequestContext};
use gs_security::AccessMode;
use gs_store_api::{
    DimensionSlice, DimensionValue, Feature, PropertyValue, SortDirection, SortSpec, StoreHandle,
    TransactionOp, VectorQuery,
};
use minijinja::context;
use serde::Deserialize;
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Standard format query parameter shared by simple metadata endpoints.
#[derive(Debug, Default, Deserialize)]
pub struct FormatQuery {
    pub f: Option<String>,
}

/// OGC API - Features `/items` query parameters (`OAF-01`, `OAC-07`, `OAC-08`, `OAC-11`).
#[derive(Debug, Default, Deserialize)]
pub struct ItemsQuery {
    pub f: Option<String>,
    pub bbox: Option<String>,
    #[serde(rename = "bbox-crs")]
    pub bbox_crs: Option<String>,
    pub crs: Option<String>,
    pub datetime: Option<String>,
    pub limit: Option<u64>,
    pub offset: Option<u64>,
    pub properties: Option<String>,
    pub sortby: Option<String>,
    pub filter: Option<String>,
    #[serde(rename = "filter-lang")]
    pub filter_lang: Option<String>,
    #[serde(rename = "filter-crs")]
    pub filter_crs: Option<String>,
}

/// Query parameters for single-item `/items/{fid}` endpoint (`OAF-02`).
#[derive(Debug, Default, Deserialize)]
pub struct SingleItemQuery {
    pub f: Option<String>,
    pub crs: Option<String>,
    pub properties: Option<String>,
}

// ---------------------------------------------------------------------------
// Global & Workspace-scoped Axum Handler Entrypoints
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
        OgcApiKind::Features,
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
        OgcApiKind::Features,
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
        OgcApiKind::Features,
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
        OgcApiKind::Features,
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
        OgcApiKind::Features,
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
        OgcApiKind::Features,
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
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Features);

    let visible = list_visible_collections(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        Some(&[ResourceKind::Vector]),
        "ogcapi-features",
    );
    let collections: Vec<_> = visible
        .iter()
        .map(|c| build_collection_info(c, &root, OgcApiKind::Features, fmt))
        .collect();

    let links = self_and_alternate_links(
        &format!("{root}/collections"),
        &[],
        fmt,
        &[ResponseFormat::Json, ResponseFormat::Html],
        "Feature Collections",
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
                page_title => "Feature Collections",
                api_name => "OGC API - Features",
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
        "ogcapi-features",
        "collection",
        AccessMode::Read,
    )?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Features);
    let info = build_collection_info(&col, &root, OgcApiKind::Features, fmt);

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
                api_name => "OGC API - Features",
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

pub async fn get_queryables_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    schema_endpoint_impl(
        &state,
        None,
        &collection_id,
        SchemaKind::Queryables,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_queryables_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    schema_endpoint_impl(
        &state,
        Some(&ws),
        &collection_id,
        SchemaKind::Queryables,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_sortables_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    schema_endpoint_impl(
        &state,
        None,
        &collection_id,
        SchemaKind::Sortables,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_sortables_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    schema_endpoint_impl(
        &state,
        Some(&ws),
        &collection_id,
        SchemaKind::Sortables,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_schema_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    schema_endpoint_impl(
        &state,
        None,
        &collection_id,
        SchemaKind::Part5Schema,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_schema_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    schema_endpoint_impl(
        &state,
        Some(&ws),
        &collection_id,
        SchemaKind::Part5Schema,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

#[derive(Debug, Clone, Copy)]
enum SchemaKind {
    Queryables,
    Sortables,
    Part5Schema,
}

async fn schema_endpoint_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    kind: SchemaKind,
    headers: &HeaderMap,
    f_param: Option<&str>,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        f_param,
        &[
            ResponseFormat::SchemaJson,
            ResponseFormat::Json,
            ResponseFormat::Html,
        ],
    )?;
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let (op_name, path_suffix, title_prefix) = match kind {
        SchemaKind::Queryables => ("queryables", "queryables", "Queryables"),
        SchemaKind::Sortables => ("sortables", "sortables", "Sortables"),
        SchemaKind::Part5Schema => ("schema", "schema", "Feature Schema"),
    };
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-features",
        op_name,
        AccessMode::Read,
    )?;
    let schema = load_collection_schema(state, &ctx, &col).await?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Features);
    let href = format!("{root}/collections/{}/{path_suffix}", col.collection_id);

    let doc = match kind {
        SchemaKind::Queryables => build_queryables_schema(&col.collection_id, &href, &schema),
        SchemaKind::Sortables => build_sortables_schema(&col.collection_id, &href, &schema),
        SchemaKind::Part5Schema => build_part5_feature_schema(&col.collection_id, &href, &schema),
    };

    if fmt == ResponseFormat::Html {
        let links = self_and_alternate_links(
            &href,
            &[],
            ResponseFormat::Html,
            &[ResponseFormat::SchemaJson, ResponseFormat::Html],
            title_prefix,
        );
        let html = state.html.render_json_view(
            &format!("{title_prefix}: {}", col.collection_id),
            "OGC API - Features",
            &root,
            &doc,
            &links,
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(
            StatusCode::OK,
            ResponseFormat::SchemaJson,
            &doc,
            state,
            &ctx,
            &[],
        )
    }
}

// ---------------------------------------------------------------------------
// `/collections/{id}/items` (GET + POST)
// ---------------------------------------------------------------------------

pub async fn get_items_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<ItemsQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_items_impl(&state, None, &collection_id, &headers, &q, ctx.map(|e| e.0)).await
}

pub async fn get_items_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<ItemsQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_items_impl(
        &state,
        Some(&ws),
        &collection_id,
        &headers,
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

async fn get_items_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    headers: &HeaderMap,
    q: &ItemsQuery,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let supported = [
        ResponseFormat::GeoJson,
        ResponseFormat::JsonFg,
        ResponseFormat::Html,
        ResponseFormat::Csv,
        ResponseFormat::FlatGeobuf,
        ResponseFormat::Json,
    ];
    let negotiated = negotiate_format(headers, q.f.as_deref(), &supported)?;
    let fmt = if negotiated == ResponseFormat::Json {
        ResponseFormat::GeoJson
    } else {
        negotiated
    };

    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-features",
        "items",
        AccessMode::Read,
    )?;

    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Vector(vector_store) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "items".to_owned(),
            message: format!(
                "collection '{}' is not a vector feature collection",
                col.collection_id
            ),
        }));
    };

    let storage_crs = col
        .resource
        .native_crs
        .clone()
        .unwrap_or_else(|| col.resource.declared_crs.clone());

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
        None => CrsRef::crs84(),
    };

    let query_bbox_in_storage = match q.bbox.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let parsed = parse_bbox_param(raw, Some(&bbox_crs), state.crs_registry.as_ref())?;
            Some(transform_bbox(
                parsed,
                &bbox_crs,
                &storage_crs,
                state.crs_registry.as_ref(),
            )?)
        }
        None => None,
    };

    let parsed_temporal = match q
        .datetime
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(Iso8601Temporal::parse(raw)?),
        None => None,
    };

    let parsed_filter = parse_cql2_params(
        q.filter.as_deref(),
        q.filter_lang.as_deref(),
        q.filter_crs.as_deref(),
        state.filter_engine.as_ref(),
    )?;

    let limit = q
        .limit
        .unwrap_or(state.config.default_limit)
        .clamp(1, state.config.max_limit);
    let offset = q.offset.unwrap_or(0);

    let requested_props: Option<Vec<String>> = q
        .properties
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.split(',')
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty())
                .collect()
        });

    let sort_specs = parse_sortby_param(q.sortby.as_deref())?;

    let mut vq = VectorQuery::new(&col.resource.native_name);
    if let Some(b) = query_bbox_in_storage {
        vq = vq.with_bbox(b, Some(storage_crs.clone()));
    }
    if let Some(ref pf) = parsed_filter {
        vq = vq.with_filter(pf.expr.clone());
    }
    if let Some(ref props) = requested_props {
        vq.properties = Some(props.clone());
    }
    vq.sort_by = sort_specs.clone();
    if let Some(ref temporal) = parsed_temporal {
        vq.dimensions = temporal_to_dimension_slice(temporal);
    }

    // Apply ACL rewriting (row filter, allowed attributes, allowed spatial fence).
    let mut empty_by_acl = false;
    if let Some(ref acl_eng) = state.acl {
        if !acl_eng.rewrite_vector_query(&col.acl_decision, &mut vq)? {
            empty_by_acl = true;
        }
    } else {
        if let Some(ref row_f) = col.acl_decision.row_filter {
            vq.and_filter(row_f.clone());
        }
        if let Some(ref allowed) = col.acl_decision.allowed_attributes {
            vq.restrict_properties(allowed);
        }
        if let Some(ref area) = col.acl_decision.allowed_area {
            if let Some(fence_bbox) = gs_geo::geometry_bbox(area) {
                if !vq.intersect_bbox(fence_bbox) {
                    empty_by_acl = true;
                }
            }
            vq.clip_geometry = Some(area.clone());
        }
    }

    let caps = vector_store.capabilities();
    let schema = vector_store
        .schema(&ctx, &col.resource.native_name)
        .await
        .ok();

    // If store handles full pushdown cleanly and no extra in-memory temporal/filter/ACL clip is needed,
    // use pushdown pagination directly; otherwise stream and apply exact in-memory filtering/sorting/slicing.
    let need_mem_postprocess = parsed_temporal.is_some()
        || (parsed_filter.is_some() && !caps.filter_pushdown)
        || (query_bbox_in_storage.is_some() && !caps.spatial_filter_pushdown)
        || (!sort_specs.is_empty() && !caps.sort_pushdown)
        || !caps.pagination_pushdown
        || vq.clip_geometry.is_some();

    let (page_features, number_matched): (Vec<Feature>, Option<u64>) = if empty_by_acl {
        (Vec::new(), Some(0))
    } else if !need_mem_postprocess {
        let mut count_q = vq.clone();
        count_q.offset = None;
        count_q.limit = None;
        let matched = vector_store.count_features(&ctx, &count_q).await.ok();
        vq.offset = Some(offset);
        vq.limit = Some(limit);
        let features = collect_stream(vector_store.query_features(&ctx, &vq).await?).await?;
        (features, matched)
    } else {
        let mut scan_q = vq.clone();
        scan_q.offset = None;
        scan_q.limit = None;
        let mut all = collect_stream(vector_store.query_features(&ctx, &scan_q).await?).await?;

        // Apply bbox check if store didn't push down
        if let Some(ref bbox) = vq.bbox {
            let bbox_rect = geo_types::Geometry::Rect(geo_types::Rect::new(
                geo_types::coord! { x: bbox.min_x, y: bbox.min_y },
                geo_types::coord! { x: bbox.max_x, y: bbox.max_y },
            ));
            all.retain(|f| {
                f.geometry
                    .as_ref()
                    .is_some_and(|g| g.intersects(&bbox_rect))
            });
        }

        // Apply ACL spatial fence check
        if let Some(ref fence) = vq.clip_geometry {
            all.retain(|f| f.geometry.as_ref().is_some_and(|g| g.intersects(fence)));
        }

        // Apply temporal filter
        if let Some(ref temporal) = parsed_temporal {
            all.retain(|f| feature_matches_temporal(f, temporal));
        }

        // Apply CQL2 filter
        if let Some(ref pf) = parsed_filter {
            let mut filtered = Vec::with_capacity(all.len());
            for feat in all {
                if evaluate_filter(
                    &pf.expr,
                    &feat,
                    &storage_crs,
                    &pf.filter_crs,
                    state.filter_engine.as_ref(),
                    state.crs_registry.as_ref(),
                )? {
                    filtered.push(feat);
                }
            }
            all = filtered;
        }

        // Sort if requested
        if !sort_specs.is_empty() {
            all.sort_by(|a, b| compare_features(a, b, &sort_specs));
        }

        let matched = all.len() as u64;
        let sliced: Vec<Feature> = all
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        (sliced, Some(matched))
    };

    // Apply attribute projection and coordinate transformation to target CRS.
    let mut final_features = Vec::with_capacity(page_features.len());
    for mut feat in page_features {
        if let Some(ref allowed) = vq.properties {
            feat.retain_properties(allowed);
        }
        if let Some(ref g) = feat.geometry {
            if storage_crs != target_crs {
                feat.geometry = Some(transform_geometry(
                    g,
                    &storage_crs,
                    &target_crs,
                    state.crs_registry.as_ref(),
                )?);
            }
        }
        final_features.push(feat);
    }

    let root = api_root_href(state, &ctx, ws, OgcApiKind::Features);
    let items_href = format!("{root}/collections/{}/items", col.collection_id);
    let extra_query = collect_preserved_query(q);
    let mut links = self_and_alternate_links(
        &items_href,
        &extra_query,
        fmt,
        &[
            ResponseFormat::GeoJson,
            ResponseFormat::JsonFg,
            ResponseFormat::Html,
            ResponseFormat::Csv,
            ResponseFormat::FlatGeobuf,
        ],
        "Features",
    );
    links.extend(pagination_links(
        &items_href,
        &extra_query,
        fmt,
        offset,
        limit,
        final_features.len() as u64,
        number_matched,
    ));
    links.push(link(
        format!("{root}/collections/{}", col.collection_id),
        "collection",
        Some(ResponseFormat::Json.media_type()),
        Some("Parent collection"),
    ));

    let content_crs = (CONTENT_CRS_HEADER, content_crs_header_value(&target_crs));

    match fmt {
        ResponseFormat::GeoJson => {
            let doc = features_to_geojson_collection(&final_features, number_matched, &links);
            json_response(
                StatusCode::OK,
                ResponseFormat::GeoJson,
                &doc,
                state,
                &ctx,
                &[content_crs],
            )
        }
        ResponseFormat::JsonFg => {
            let doc = features_to_jsonfg_collection(
                &final_features,
                &col.collection_id,
                &target_crs,
                state.crs_registry.as_ref(),
                number_matched,
                &links,
            );
            json_response(
                StatusCode::OK,
                ResponseFormat::JsonFg,
                &doc,
                state,
                &ctx,
                &[content_crs],
            )
        }
        ResponseFormat::Csv => {
            let bytes = encode_features_csv(&final_features, schema.as_deref())?;
            Ok(build_response(
                StatusCode::OK,
                ResponseFormat::Csv.media_type(),
                bytes,
                state,
                &ctx,
                &[
                    content_crs,
                    (
                        "content-disposition",
                        format!("attachment; filename=\"{}.csv\"", col.layer.name),
                    ),
                ],
            ))
        }
        ResponseFormat::FlatGeobuf => {
            let bytes = encode_features_flatgeobuf(
                &col.layer.name,
                &final_features,
                schema.as_deref(),
                &target_crs,
            )?;
            Ok(build_response(
                StatusCode::OK,
                ResponseFormat::FlatGeobuf.media_type(),
                bytes,
                state,
                &ctx,
                &[
                    content_crs,
                    (
                        "content-disposition",
                        format!("attachment; filename=\"{}.fgb\"", col.layer.name),
                    ),
                ],
            ))
        }
        ResponseFormat::Html => {
            let columns = collect_column_names(&final_features, schema.as_deref());
            let svg_paths = build_svg_preview(&final_features);
            let rows: Vec<Value> = final_features
                .iter()
                .map(|f| {
                    let gtype = f
                        .geometry
                        .as_ref()
                        .map(|g| format!("{:?}", GeometryType::of_geometry(g)))
                        .unwrap_or_else(|| "None".to_owned());
                    let vals: Vec<String> = columns
                        .iter()
                        .map(|c| {
                            f.properties
                                .get(c)
                                .map(|v| match v {
                                    PropertyValue::Null => String::new(),
                                    PropertyValue::String(s) => s.clone(),
                                    other => other.to_json_value().to_string(),
                                })
                                .unwrap_or_default()
                        })
                        .collect();
                    json!({
                        "id": f.id,
                        "href": format!("{items_href}/{}?f=html", f.id),
                        "geom_type": gtype,
                        "values": vals,
                    })
                })
                .collect();

            let col_title = col
                .layer
                .title
                .clone()
                .unwrap_or_else(|| col.collection_id.clone());
            let html = state.html.render(
                "items.html",
                context! {
                    page_title => format!("{col_title} — Items"),
                    api_name => "OGC API - Features",
                    root_href => root,
                    collection_title => col_title,
                    number_returned => final_features.len(),
                    number_matched => number_matched,
                    crs_uri => crs_to_ogc_uri(&target_crs),
                    svg_paths => svg_paths,
                    columns => columns,
                    rows => rows,
                    links => links,
                },
            )?;
            Ok(html_response(html, state, &ctx, &[content_crs]))
        }
        _ => Err(OgcApiError::not_acceptable(
            fmt.query_token(),
            "unsupported items format",
        )),
    }
}

// ---------------------------------------------------------------------------
// `/collections/{id}/items/{fid}` (GET)
// ---------------------------------------------------------------------------

pub async fn get_item_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path((collection_id, feature_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<SingleItemQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_item_impl(
        &state,
        None,
        &collection_id,
        &feature_id,
        &headers,
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_item_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id, feature_id)): Path<(String, String, String)>,
    headers: HeaderMap,
    Query(q): Query<SingleItemQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_item_impl(
        &state,
        Some(&ws),
        &collection_id,
        &feature_id,
        &headers,
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

async fn get_item_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    feature_id: &str,
    headers: &HeaderMap,
    q: &SingleItemQuery,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let supported = [
        ResponseFormat::GeoJson,
        ResponseFormat::JsonFg,
        ResponseFormat::Html,
        ResponseFormat::Csv,
        ResponseFormat::FlatGeobuf,
        ResponseFormat::Json,
    ];
    let negotiated = negotiate_format(headers, q.f.as_deref(), &supported)?;
    let fmt = if negotiated == ResponseFormat::Json {
        ResponseFormat::GeoJson
    } else {
        negotiated
    };

    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-features",
        "item",
        AccessMode::Read,
    )?;

    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Vector(vector_store) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "item".to_owned(),
            message: format!(
                "collection '{}' is not a vector collection",
                col.collection_id
            ),
        }));
    };

    let storage_crs = col
        .resource
        .native_crs
        .clone()
        .unwrap_or_else(|| col.resource.declared_crs.clone());
    let target_crs = match q.crs.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => parse_crs_param(raw)?,
        None => CrsRef::crs84(),
    };

    let schema = vector_store
        .schema(&ctx, &col.resource.native_name)
        .await
        .ok();
    let all = collect_stream(
        vector_store
            .query_features(&ctx, &VectorQuery::new(&col.resource.native_name))
            .await?,
    )
    .await?;

    let mut feat = all
        .into_iter()
        .find(|f| f.id == feature_id)
        .ok_or_else(|| GsError::not_found("feature", feature_id))?;

    if let Some(ref allowed) = col.acl_decision.allowed_attributes {
        feat.retain_properties(allowed);
    }
    if let Some(ref props_raw) = q.properties {
        let wanted: Vec<String> = props_raw
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        if !wanted.is_empty() {
            feat.retain_properties(&wanted);
        }
    }
    if let Some(ref g) = feat.geometry {
        if storage_crs != target_crs {
            feat.geometry = Some(transform_geometry(
                g,
                &storage_crs,
                &target_crs,
                state.crs_registry.as_ref(),
            )?);
        }
    }

    let root = api_root_href(state, &ctx, ws, OgcApiKind::Features);
    let item_href = format!(
        "{root}/collections/{}/items/{feature_id}",
        col.collection_id
    );
    let mut links = self_and_alternate_links(
        &item_href,
        &[],
        fmt,
        &[
            ResponseFormat::GeoJson,
            ResponseFormat::JsonFg,
            ResponseFormat::Html,
            ResponseFormat::Csv,
            ResponseFormat::FlatGeobuf,
        ],
        &format!("Feature {feature_id}"),
    );
    links.push(link(
        format!("{root}/collections/{}", col.collection_id),
        "collection",
        Some(ResponseFormat::Json.media_type()),
        Some("Parent collection"),
    ));

    let content_crs = (CONTENT_CRS_HEADER, content_crs_header_value(&target_crs));
    let gj_val = feature_to_geojson(&feat, Some(&links));
    let etag = compute_etag(&serde_json::to_vec(&gj_val).unwrap_or_default());

    match fmt {
        ResponseFormat::GeoJson => json_response(
            StatusCode::OK,
            ResponseFormat::GeoJson,
            &gj_val,
            state,
            &ctx,
            &[content_crs, ("etag", etag)],
        ),
        ResponseFormat::JsonFg => {
            let doc = feature_to_jsonfg(
                &feat,
                &col.collection_id,
                &target_crs,
                state.crs_registry.as_ref(),
                Some(&links),
            );
            json_response(
                StatusCode::OK,
                ResponseFormat::JsonFg,
                &doc,
                state,
                &ctx,
                &[content_crs, ("etag", etag)],
            )
        }
        ResponseFormat::Csv => {
            let bytes = encode_features_csv(std::slice::from_ref(&feat), schema.as_deref())?;
            Ok(build_response(
                StatusCode::OK,
                ResponseFormat::Csv.media_type(),
                bytes,
                state,
                &ctx,
                &[content_crs, ("etag", etag)],
            ))
        }
        ResponseFormat::FlatGeobuf => {
            let bytes = encode_features_flatgeobuf(
                &col.layer.name,
                std::slice::from_ref(&feat),
                schema.as_deref(),
                &target_crs,
            )?;
            Ok(build_response(
                StatusCode::OK,
                ResponseFormat::FlatGeobuf.media_type(),
                bytes,
                state,
                &ctx,
                &[content_crs, ("etag", etag)],
            ))
        }
        ResponseFormat::Html => {
            let properties: Vec<Value> = feat
                .properties
                .iter()
                .map(|(k, v)| json!({ "key": k, "value": v.to_json_value().to_string() }))
                .collect();
            let pretty_json = serde_json::to_string_pretty(&gj_val).unwrap_or_default();
            let html = state.html.render(
                "item.html",
                context! {
                    page_title => format!("Feature {feature_id}"),
                    api_name => "OGC API - Features",
                    root_href => root,
                    feature_id => feature_id,
                    collection_id => col.collection_id,
                    crs_uri => crs_to_ogc_uri(&target_crs),
                    properties => properties,
                    pretty_json => pretty_json,
                    links => links,
                },
            )?;
            Ok(html_response(
                html,
                state,
                &ctx,
                &[content_crs, ("etag", etag)],
            ))
        }
        _ => Err(OgcApiError::not_acceptable(
            fmt.query_token(),
            "unsupported item format",
        )),
    }
}

// ---------------------------------------------------------------------------
// Part 4 Transactional CRUD: POST / PUT / PATCH / DELETE (`OAF-05`)
// ---------------------------------------------------------------------------

pub async fn create_item_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    ctx: Option<Extension<RequestContext>>,
    axum::Json(body): axum::Json<Value>,
) -> OgcApiResult<Response> {
    create_item_impl(&state, None, &collection_id, body, ctx.map(|e| e.0)).await
}

pub async fn create_item_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    ctx: Option<Extension<RequestContext>>,
    axum::Json(body): axum::Json<Value>,
) -> OgcApiResult<Response> {
    create_item_impl(&state, Some(&ws), &collection_id, body, ctx.map(|e| e.0)).await
}

async fn create_item_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    body: Value,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-features",
        "create_item",
        AccessMode::Write,
    )?;

    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Vector(vector_store) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "create_item".to_owned(),
            message: "target collection is not a vector store".to_owned(),
        }));
    };
    let tx = vector_store
        .transaction_cap()
        .ok_or_else(|| GsError::UnsupportedOperation {
            operation: "create_item".to_owned(),
            message: format!(
                "store '{}' does not support Part 4 transactions",
                col.store.name
            ),
        })?;

    let feature = parse_incoming_feature(&body, None)?;
    let fallback_fid = feature.id.clone();
    let res = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Insert {
                native_name: col.resource.native_name.clone(),
                features: vec![feature],
            }],
        )
        .await?;

    let created_id = res.inserted_fids.first().cloned().unwrap_or(fallback_fid);

    publish_mutation_event(state, &snap, &ctx, &col, res.affected_bbox);

    let root = api_root_href(state, &ctx, ws, OgcApiKind::Features);
    let location = format!(
        "{root}/collections/{}/items/{created_id}",
        col.collection_id
    );
    let resp_body = json!({
        "id": created_id,
        "links": [link(location.clone(), "self", Some(ResponseFormat::GeoJson.media_type()), Some("Created feature"))]
    });
    json_response(
        StatusCode::CREATED,
        ResponseFormat::GeoJson,
        &resp_body,
        state,
        &ctx,
        &[("location", location)],
    )
}

pub async fn replace_item_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path((collection_id, feature_id)): Path<(String, String)>,
    ctx: Option<Extension<RequestContext>>,
    axum::Json(body): axum::Json<Value>,
) -> OgcApiResult<Response> {
    replace_item_impl(
        &state,
        None,
        &collection_id,
        &feature_id,
        body,
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn replace_item_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id, feature_id)): Path<(String, String, String)>,
    ctx: Option<Extension<RequestContext>>,
    axum::Json(body): axum::Json<Value>,
) -> OgcApiResult<Response> {
    replace_item_impl(
        &state,
        Some(&ws),
        &collection_id,
        &feature_id,
        body,
        ctx.map(|e| e.0),
    )
    .await
}

async fn replace_item_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    feature_id: &str,
    body: Value,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-features",
        "replace_item",
        AccessMode::Write,
    )?;

    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Vector(vector_store) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "replace_item".to_owned(),
            message: "target collection is not a vector store".to_owned(),
        }));
    };
    let tx = vector_store
        .transaction_cap()
        .ok_or_else(|| GsError::UnsupportedOperation {
            operation: "replace_item".to_owned(),
            message: format!(
                "store '{}' does not support Part 4 transactions",
                col.store.name
            ),
        })?;

    let feature = parse_incoming_feature(&body, Some(feature_id))?;
    let res = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Replace {
                native_name: col.resource.native_name.clone(),
                fid: feature_id.to_owned(),
                feature,
            }],
        )
        .await?;

    if res.replaced_count == 0 {
        return Err(OgcApiError::from(GsError::not_found("feature", feature_id)));
    }
    publish_mutation_event(state, &snap, &ctx, &col, res.affected_bbox);

    Ok(build_response(
        StatusCode::NO_CONTENT,
        ResponseFormat::GeoJson.media_type(),
        Vec::new(),
        state,
        &ctx,
        &[],
    ))
}

pub async fn patch_item_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path((collection_id, feature_id)): Path<(String, String)>,
    ctx: Option<Extension<RequestContext>>,
    axum::Json(body): axum::Json<Value>,
) -> OgcApiResult<Response> {
    patch_item_impl(
        &state,
        None,
        &collection_id,
        &feature_id,
        body,
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn patch_item_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id, feature_id)): Path<(String, String, String)>,
    ctx: Option<Extension<RequestContext>>,
    axum::Json(body): axum::Json<Value>,
) -> OgcApiResult<Response> {
    patch_item_impl(
        &state,
        Some(&ws),
        &collection_id,
        &feature_id,
        body,
        ctx.map(|e| e.0),
    )
    .await
}

async fn patch_item_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    feature_id: &str,
    body: Value,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-features",
        "patch_item",
        AccessMode::Write,
    )?;

    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Vector(vector_store) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "patch_item".to_owned(),
            message: "target collection is not a vector store".to_owned(),
        }));
    };
    let tx = vector_store
        .transaction_cap()
        .ok_or_else(|| GsError::UnsupportedOperation {
            operation: "patch_item".to_owned(),
            message: format!(
                "store '{}' does not support Part 4 transactions",
                col.store.name
            ),
        })?;

    let patch_obj = body
        .as_object()
        .ok_or_else(|| GsError::invalid_param("body", "PATCH body must be a JSON object"))?;

    let mut properties = BTreeMap::new();
    if let Some(Value::Object(props)) = patch_obj.get("properties") {
        for (k, v) in props {
            properties.insert(k.clone(), encoding::json_value_to_property(v));
        }
    }
    let geometry = match patch_obj.get("geometry").filter(|v| !v.is_null()) {
        Some(gv) => Some(encoding::geojson_value_to_geometry(gv)?),
        None => None,
    };

    let filter = Expr::Binary {
        op: BinaryOp::Eq,
        left: Box::new(Expr::Property("id".to_owned())),
        right: Box::new(Expr::Literal(Literal::String(feature_id.to_owned()))),
    };

    let res = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Update {
                native_name: col.resource.native_name.clone(),
                filter: Some(filter),
                properties,
                geometry,
            }],
        )
        .await?;

    if res.updated_count == 0 {
        return Err(OgcApiError::from(GsError::not_found("feature", feature_id)));
    }
    publish_mutation_event(state, &snap, &ctx, &col, res.affected_bbox);

    Ok(build_response(
        StatusCode::NO_CONTENT,
        ResponseFormat::GeoJson.media_type(),
        Vec::new(),
        state,
        &ctx,
        &[],
    ))
}

pub async fn delete_item_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path((collection_id, feature_id)): Path<(String, String)>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    delete_item_impl(&state, None, &collection_id, &feature_id, ctx.map(|e| e.0)).await
}

pub async fn delete_item_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id, feature_id)): Path<(String, String, String)>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    delete_item_impl(
        &state,
        Some(&ws),
        &collection_id,
        &feature_id,
        ctx.map(|e| e.0),
    )
    .await
}

async fn delete_item_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    feature_id: &str,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let snap = state.catalog.snapshot();
    let scope = resolve_workspace_scope(&snap, ws)?;
    let ctx = build_request_context(req_ctx, scope.as_deref());
    let col = resolve_collection(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        collection_id,
        "ogcapi-features",
        "delete_item",
        AccessMode::Write,
    )?;

    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Vector(vector_store) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "delete_item".to_owned(),
            message: "target collection is not a vector store".to_owned(),
        }));
    };
    let tx = vector_store
        .transaction_cap()
        .ok_or_else(|| GsError::UnsupportedOperation {
            operation: "delete_item".to_owned(),
            message: format!(
                "store '{}' does not support Part 4 transactions",
                col.store.name
            ),
        })?;

    let res = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Delete {
                native_name: col.resource.native_name.clone(),
                filter: None,
                fids: vec![feature_id.to_owned()],
            }],
        )
        .await?;

    if res.deleted_count == 0 {
        return Err(OgcApiError::from(GsError::not_found("feature", feature_id)));
    }
    publish_mutation_event(state, &snap, &ctx, &col, res.affected_bbox);

    Ok(build_response(
        StatusCode::NO_CONTENT,
        ResponseFormat::GeoJson.media_type(),
        Vec::new(),
        state,
        &ctx,
        &[],
    ))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn publish_mutation_event(
    state: &OgcApiAppState,
    snap: &gs_catalog::CatalogSnapshot,
    ctx: &RequestContext,
    col: &crate::state::ResolvedCollection,
    affected_bbox: Option<gs_kernel::BBox2D>,
) {
    state.catalog.events().publish(EventEnvelope::new(
        snap.revision,
        ctx.principal.username.clone(),
        CatalogEvent::FeaturesMutated {
            workspace_id: col.workspace.id,
            layer_id: col.layer.id,
            affected_bbox,
            crs_code: Some(col.resource.declared_crs.as_auth_code()),
        },
    ));
}

async fn collect_stream(
    mut stream: gs_store_api::FeatureStream,
) -> gs_kernel::GsResult<Vec<Feature>> {
    let mut out = Vec::new();
    while let Some(batch) = stream.next().await {
        out.extend(batch?.features);
    }
    Ok(out)
}

fn parse_sortby_param(raw: Option<&str>) -> gs_kernel::GsResult<Vec<SortSpec>> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut specs = Vec::new();
    for token in s.split(',') {
        let t = token.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(field) = t.strip_prefix('-') {
            specs.push(SortSpec::desc(field.trim()));
        } else if let Some(field) = t.strip_prefix('+') {
            specs.push(SortSpec::asc(field.trim()));
        } else {
            specs.push(SortSpec::asc(t));
        }
    }
    Ok(specs)
}

fn temporal_to_dimension_slice(temporal: &Iso8601Temporal) -> DimensionSlice {
    let val = match *temporal {
        Iso8601Temporal::Instant(dt) => DimensionValue::Instant(dt),
        Iso8601Temporal::Interval { start, end } => DimensionValue::TimeRange { start, end },
        Iso8601Temporal::Periodic { start, end, .. } => DimensionValue::TimeRange {
            start: Some(start),
            end: Some(end),
        },
    };
    DimensionSlice {
        time: Some(val),
        ..Default::default()
    }
}

fn feature_matches_temporal(feature: &Feature, temporal: &Iso8601Temporal) -> bool {
    let mut found_temporal_field = false;
    for (k, v) in &feature.properties {
        match v {
            PropertyValue::DateTime(dt) => {
                found_temporal_field = true;
                if temporal.contains(*dt) {
                    return true;
                }
            }
            PropertyValue::Date(d) => {
                found_temporal_field = true;
                if let Some(naive_dt) = d.and_hms_opt(0, 0, 0) {
                    let dt = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(
                        naive_dt,
                        chrono::Utc,
                    );
                    if temporal.contains(dt) {
                        return true;
                    }
                }
            }
            PropertyValue::String(s)
                if k.to_ascii_lowercase().contains("time")
                    || k.to_ascii_lowercase().contains("date") =>
            {
                if let Ok(dt) = gs_kernel::parse_iso8601_instant(s) {
                    found_temporal_field = true;
                    if temporal.contains(dt) {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    !found_temporal_field
}

fn compare_features(a: &Feature, b: &Feature, specs: &[SortSpec]) -> Ordering {
    for spec in specs {
        let ord = if spec.field == "id" {
            a.id.cmp(&b.id)
        } else {
            compare_opt_props(a.properties.get(&spec.field), b.properties.get(&spec.field))
        };
        let directed = match spec.direction {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        };
        if directed != Ordering::Equal {
            return directed;
        }
    }
    a.id.cmp(&b.id)
}

fn compare_opt_props(a: Option<&PropertyValue>, b: Option<&PropertyValue>) -> Ordering {
    match (a, b) {
        (None, None) | (Some(PropertyValue::Null), Some(PropertyValue::Null)) => Ordering::Equal,
        (None | Some(PropertyValue::Null), Some(_)) => Ordering::Greater,
        (Some(_), None | Some(PropertyValue::Null)) => Ordering::Less,
        (Some(va), Some(vb)) => match (va, vb) {
            (PropertyValue::Int(x), PropertyValue::Int(y)) => x.cmp(y),
            (PropertyValue::Float(x), PropertyValue::Float(y)) => x.total_cmp(y),
            (PropertyValue::Int(x), PropertyValue::Float(y)) => (*x as f64).total_cmp(y),
            (PropertyValue::Float(x), PropertyValue::Int(y)) => x.total_cmp(&(*y as f64)),
            (PropertyValue::String(x), PropertyValue::String(y)) => x.cmp(y),
            (PropertyValue::DateTime(x), PropertyValue::DateTime(y)) => x.cmp(y),
            (PropertyValue::Date(x), PropertyValue::Date(y)) => x.cmp(y),
            (PropertyValue::Bool(x), PropertyValue::Bool(y)) => x.cmp(y),
            _ => va
                .to_json_value()
                .to_string()
                .cmp(&vb.to_json_value().to_string()),
        },
    }
}

fn collect_preserved_query(q: &ItemsQuery) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    if let Some(ref v) = q.bbox {
        pairs.push(("bbox".to_owned(), v.clone()));
    }
    if let Some(ref v) = q.bbox_crs {
        pairs.push(("bbox-crs".to_owned(), v.clone()));
    }
    if let Some(ref v) = q.crs {
        pairs.push(("crs".to_owned(), v.clone()));
    }
    if let Some(ref v) = q.datetime {
        pairs.push(("datetime".to_owned(), v.clone()));
    }
    if let Some(ref v) = q.properties {
        pairs.push(("properties".to_owned(), v.clone()));
    }
    if let Some(ref v) = q.sortby {
        pairs.push(("sortby".to_owned(), v.clone()));
    }
    if let Some(ref v) = q.filter {
        pairs.push(("filter".to_owned(), v.clone()));
    }
    if let Some(ref v) = q.filter_lang {
        pairs.push(("filter-lang".to_owned(), v.clone()));
    }
    if let Some(ref v) = q.filter_crs {
        pairs.push(("filter-crs".to_owned(), v.clone()));
    }
    pairs
}
