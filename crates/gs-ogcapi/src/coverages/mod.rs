//! OGC API - Coverages handlers (`OACV-01`..`OACV-03`).
//!
//! Endpoints:
//! - `/`, `/conformance`, `/api`
//! - `/collections`, `/collections/{collectionId}`
//! - `/collections/{collectionId}/coverage` (`subset`, `scale-factor`, `scale-size`, `scale-axes`, `properties`, `bbox`, `datetime`, `crs`, `f`)
//! - `/collections/{collectionId}/coverage/domainset` (and `/collections/{collectionId}/domainset`)
//! - `/collections/{collectionId}/coverage/rangetype` (and `/collections/{collectionId}/rangetype`)

pub mod geotiff;

use crate::common::collections::{
    build_collection_info, list_visible_collections, resolve_collection, resolve_workspace_scope,
    CollectionsResponse,
};
use crate::common::crs::{
    content_crs_header_value, crs_to_ogc_uri, default_supported_crs_uris, parse_bbox_param,
    parse_crs_param, transform_bbox,
};
use crate::common::links::self_and_alternate_links;
use crate::common::negotiation::{negotiate_format, ResponseFormat};
use crate::common::problem::{OgcApiError, OgcApiResult, CONTENT_CRS_HEADER};
use crate::common::{
    api_root_href, build_request_context, build_response, handle_conformance, handle_landing_page,
    handle_openapi, html_response, json_response,
};
use crate::coverages::geotiff::{encode_coverage_json, encode_geotiff};
use crate::features::FormatQuery;
use crate::maps::render_fallback::encode_rgba_image;
use crate::state::OgcApiAppState;
use crate::OgcApiKind;
use axum::extract::{Extension, Path, Query, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use gs_catalog::ResourceKind;
use gs_kernel::{BBox2D, GsError, GsResult, Iso8601Temporal, RequestContext};
use gs_security::AccessMode;
use gs_store_api::{
    CoverageMetadata, DimensionSlice, DimensionValue, OverviewPolicy, RasterDataType,
    RasterReadPlan, RasterTileBuffer, ResamplingMethod, StoreHandle,
};
use image::{ImageBuffer, Rgba, RgbaImage};
use minijinja::context;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

/// Query parameters for `/collections/{id}/coverage` (`OACV-01`).
#[derive(Debug, Default, Deserialize)]
pub struct CoverageQuery {
    pub f: Option<String>,
    pub bbox: Option<String>,
    #[serde(rename = "bbox-crs")]
    pub bbox_crs: Option<String>,
    pub crs: Option<String>,
    pub datetime: Option<String>,
    pub subset: Option<String>,
    pub scale: Option<f64>,
    #[serde(rename = "scale-factor")]
    pub scale_factor: Option<f64>,
    #[serde(rename = "scale-size")]
    pub scale_size: Option<String>,
    #[serde(rename = "scale-axes")]
    pub scale_axes: Option<String>,
    pub properties: Option<String>,
    pub interpolation: Option<String>,
}

// ---------------------------------------------------------------------------
// Landing / Conformance / OpenAPI / Collections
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
        OgcApiKind::Coverages,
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
        OgcApiKind::Coverages,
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
        OgcApiKind::Coverages,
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
        OgcApiKind::Coverages,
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
        OgcApiKind::Coverages,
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
        OgcApiKind::Coverages,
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
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Coverages);

    let visible = list_visible_collections(
        state,
        &ctx,
        &snap,
        scope.as_deref(),
        Some(&[ResourceKind::Raster]),
        "ogcapi-coverages",
    );
    let collections: Vec<_> = visible
        .iter()
        .map(|c| build_collection_info(c, &root, OgcApiKind::Coverages, fmt))
        .collect();
    let links = self_and_alternate_links(
        &format!("{root}/collections"),
        &[],
        fmt,
        &[ResponseFormat::Json, ResponseFormat::Html],
        "Coverage Collections",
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
                page_title => "Coverage Collections",
                api_name => "OGC API - Coverages",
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
        "ogcapi-coverages",
        "collection",
        AccessMode::Read,
    )?;
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Coverages);
    let info = build_collection_info(&col, &root, OgcApiKind::Coverages, fmt);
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
                api_name => "OGC API - Coverages",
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
// `/domainset` & `/rangetype` (`OACV-02`)
// ---------------------------------------------------------------------------

pub async fn get_domainset_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_domainset_impl(
        &state,
        None,
        &collection_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_domainset_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_domainset_impl(
        &state,
        Some(&ws),
        &collection_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

async fn get_domainset_impl(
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
        "ogcapi-coverages",
        "domainset",
        AccessMode::Read,
    )?;
    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Raster(reader) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "domainset".to_owned(),
            message: format!(
                "collection '{}' is not a raster coverage",
                col.collection_id
            ),
        }));
    };

    let meta = reader.metadata();
    let doc = build_cis_domainset(meta);
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Coverages);

    if fmt == ResponseFormat::Html {
        let html = state.html.render_json_view(
            &format!("DomainSet — {}", col.collection_id),
            "OGC API - Coverages",
            &root,
            &doc,
            &[],
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &doc, state, &ctx, &[])
    }
}

pub async fn get_rangetype_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_rangetype_impl(
        &state,
        None,
        &collection_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_rangetype_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<FormatQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_rangetype_impl(
        &state,
        Some(&ws),
        &collection_id,
        &headers,
        q.f.as_deref(),
        ctx.map(|e| e.0),
    )
    .await
}

async fn get_rangetype_impl(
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
        "ogcapi-coverages",
        "rangetype",
        AccessMode::Read,
    )?;
    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Raster(reader) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "rangetype".to_owned(),
            message: format!(
                "collection '{}' is not a raster coverage",
                col.collection_id
            ),
        }));
    };

    let meta = reader.metadata();
    let doc = build_cis_rangetype(meta);
    let root = api_root_href(state, &ctx, ws, OgcApiKind::Coverages);

    if fmt == ResponseFormat::Html {
        let html = state.html.render_json_view(
            &format!("RangeType — {}", col.collection_id),
            "OGC API - Coverages",
            &root,
            &doc,
            &[],
        )?;
        Ok(html_response(html, state, &ctx, &[]))
    } else {
        json_response(StatusCode::OK, ResponseFormat::Json, &doc, state, &ctx, &[])
    }
}

/// Build CIS 1.1 JSON `DomainSet` descriptor from [`CoverageMetadata`].
#[must_use]
pub fn build_cis_domainset(meta: &CoverageMetadata) -> Value {
    let srs_uri = crs_to_ogc_uri(&meta.crs);
    let mut axes = vec![
        json!({
            "type": "RegularAxis",
            "axisLabel": "x",
            "lowerBound": meta.bounds.min_x,
            "upperBound": meta.bounds.max_x,
            "resolution": meta.pixel_size_x,
            "uomLabel": "unit"
        }),
        json!({
            "type": "RegularAxis",
            "axisLabel": "y",
            "lowerBound": meta.bounds.min_y,
            "upperBound": meta.bounds.max_y,
            "resolution": meta.pixel_size_y,
            "uomLabel": "unit"
        }),
    ];
    let mut axis_labels = vec!["x".to_owned(), "y".to_owned()];
    let mut grid_axes = vec![
        json!({
            "type": "IndexAxis",
            "axisLabel": "i",
            "lowerBound": 0,
            "upperBound": meta.width.saturating_sub(1)
        }),
        json!({
            "type": "IndexAxis",
            "axisLabel": "j",
            "lowerBound": 0,
            "upperBound": meta.height.saturating_sub(1)
        }),
    ];

    for dim in &meta.dimensions {
        axis_labels.push(dim.name.clone());
        axes.push(json!({
            "type": "IrregularAxis",
            "axisLabel": dim.name,
            "coordinate": dim.extent_values,
            "uomLabel": dim.units.clone().unwrap_or_else(|| "ISO8601".to_owned())
        }));
        grid_axes.push(json!({
            "type": "IndexAxis",
            "axisLabel": dim.name,
            "lowerBound": 0,
            "upperBound": dim.extent_values.len().saturating_sub(1)
        }));
    }

    json!({
        "type": "DomainSet",
        "generalGrid": {
            "type": "GeneralGridCoverage",
            "srsName": srs_uri,
            "axisLabels": axis_labels,
            "axis": axes,
            "gridLimits": {
                "type": "GridLimits",
                "srsName": "http://www.opengis.net/def/crs/OGC/0/Index2D",
                "axisLabels": ["i", "j"],
                "axis": grid_axes
            }
        }
    })
}

/// Build CIS 1.1 JSON `RangeType` (`DataRecord`) descriptor from [`CoverageMetadata`].
#[must_use]
pub fn build_cis_rangetype(meta: &CoverageMetadata) -> Value {
    let fields: Vec<Value> = meta
        .bands
        .iter()
        .map(|b| {
            let mut field = json!({
                "type": "Quantity",
                "id": b.name,
                "name": b.name,
                "definition": format!("http://www.opengis.net/def/dataType/OGC/0/{}", raster_dtype_uri_name(b.data_type)),
                "encodingInfo": {
                    "dataType": raster_dtype_uri_name(b.data_type)
                },
                "colorInterpretation": b.color_interpretation,
            });
            if let Some(nd) = b.nodata {
                field["nilValues"] = json!([{ "value": nd, "reason": "NoData" }]);
            }
            if b.min_value.is_some() || b.max_value.is_some() {
                field["constraint"] = json!({
                    "type": "AllowedValues",
                    "interval": [[b.min_value, b.max_value]]
                });
            }
            if let Some(sc) = b.scale {
                field["scale"] = json!(sc);
            }
            if let Some(off) = b.offset {
                field["offset"] = json!(off);
            }
            field
        })
        .collect();

    json!({
        "type": "DataRecord",
        "field": fields
    })
}

const fn raster_dtype_uri_name(dt: RasterDataType) -> &'static str {
    match dt {
        RasterDataType::UInt8 => "unsignedByte",
        RasterDataType::Int8 => "signedByte",
        RasterDataType::UInt16 => "unsignedShort",
        RasterDataType::Int16 => "signedShort",
        RasterDataType::UInt32 => "unsignedInt",
        RasterDataType::Int32 => "signedInt",
        RasterDataType::Float32 => "float32",
        RasterDataType::Float64 => "float64",
    }
}

// ---------------------------------------------------------------------------
// `/collections/{id}/coverage` (`OACV-01`, `OACV-03`)
// ---------------------------------------------------------------------------

pub async fn get_coverage_global(
    State(state): State<Arc<OgcApiAppState>>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    RawQuery(raw_q): RawQuery,
    Query(q): Query<CoverageQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_coverage_impl(
        &state,
        None,
        &collection_id,
        &headers,
        raw_q.as_deref(),
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

pub async fn get_coverage_ws(
    State(state): State<Arc<OgcApiAppState>>,
    Path((ws, collection_id)): Path<(String, String)>,
    headers: HeaderMap,
    RawQuery(raw_q): RawQuery,
    Query(q): Query<CoverageQuery>,
    ctx: Option<Extension<RequestContext>>,
) -> OgcApiResult<Response> {
    get_coverage_impl(
        &state,
        Some(&ws),
        &collection_id,
        &headers,
        raw_q.as_deref(),
        &q,
        ctx.map(|e| e.0),
    )
    .await
}

async fn get_coverage_impl(
    state: &OgcApiAppState,
    ws: Option<&str>,
    collection_id: &str,
    headers: &HeaderMap,
    raw_query: Option<&str>,
    q: &CoverageQuery,
    req_ctx: Option<RequestContext>,
) -> OgcApiResult<Response> {
    let fmt = negotiate_format(
        headers,
        q.f.as_deref(),
        &[
            ResponseFormat::GeoTiff,
            ResponseFormat::CoverageJson,
            ResponseFormat::Png,
            ResponseFormat::Json,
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
        "ogcapi-coverages",
        "coverage",
        AccessMode::Read,
    )?;

    let handle = state.stores.resolve_store(&ctx, &col.store).await?;
    let StoreHandle::Raster(reader) = handle else {
        return Err(OgcApiError::from(GsError::UnsupportedOperation {
            operation: "coverage".to_owned(),
            message: format!(
                "collection '{}' is not a raster coverage",
                col.collection_id
            ),
        }));
    };

    let meta = reader.metadata();
    let mut bbox = meta.bounds;
    let mut dimensions = DimensionSlice::default();

    // Parse optional `bbox`
    if let Some(raw_bbox) = q.bbox.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let bbox_crs = match q
            .bbox_crs
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(c) => parse_crs_param(c)?,
            None => meta.crs.clone(),
        };
        let parsed = parse_bbox_param(raw_bbox, Some(&bbox_crs), state.crs_registry.as_ref())?;
        let in_native = transform_bbox(parsed, &bbox_crs, &meta.crs, state.crs_registry.as_ref())?;
        bbox = bbox.intersection(&in_native).ok_or_else(|| {
            GsError::invalid_param("bbox", "requested bbox does not intersect coverage extent")
        })?;
    }

    // Parse optional `datetime`
    if let Some(raw_dt) = q
        .datetime
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parsed = Iso8601Temporal::parse(raw_dt)?;
        dimensions.time = Some(match parsed {
            Iso8601Temporal::Instant(dt) => DimensionValue::Instant(dt),
            Iso8601Temporal::Interval { start, end } => DimensionValue::TimeRange { start, end },
            Iso8601Temporal::Periodic { start, end, .. } => DimensionValue::TimeRange {
                start: Some(start),
                end: Some(end),
            },
        });
    }

    // Parse all `subset=` expressions (both repeatable and comma-separated)
    let subset_exprs = collect_subset_expressions(raw_query, q.subset.as_deref());
    for expr in subset_exprs {
        apply_subset_expression(&expr, &mut bbox, &mut dimensions)?;
    }

    // Compute natural output pixel dimensions for the subsetted bbox
    let nat_w = ((bbox.width() / meta.pixel_size_x.abs().max(1e-12)).round() as u32).max(1);
    let nat_h = ((bbox.height() / meta.pixel_size_y.abs().max(1e-12)).round() as u32).max(1);
    let (mut out_w, mut out_h) = (nat_w.min(meta.width.max(1)), nat_h.min(meta.height.max(1)));

    // Apply `scale-factor` / `scale`
    if let Some(sf) = q.scale_factor.or(q.scale) {
        if !sf.is_finite() || sf <= 0.0 {
            return Err(GsError::invalid_param(
                "scale-factor",
                "scale-factor must be a positive finite number",
            )
            .into());
        }
        out_w = ((f64::from(out_w) / sf).round() as u32).max(1);
        out_h = ((f64::from(out_h) / sf).round() as u32).max(1);
    }

    // Apply `scale-axes=x(2),y(2)`
    if let Some(ref sa) = q.scale_axes {
        for (axis, factor) in parse_axis_numbers(sa, "scale-axes")? {
            if factor <= 0.0 {
                return Err(
                    GsError::invalid_param("scale-axes", "scale factor must be > 0").into(),
                );
            }
            if is_x_axis(&axis) {
                out_w = ((f64::from(out_w) / factor).round() as u32).max(1);
            } else if is_y_axis(&axis) {
                out_h = ((f64::from(out_h) / factor).round() as u32).max(1);
            }
        }
    }

    // Apply `scale-size=x(256),y(256)`
    if let Some(ref ss) = q.scale_size {
        for (axis, size) in parse_axis_numbers(ss, "scale-size")? {
            if size < 1.0 {
                return Err(GsError::invalid_param("scale-size", "size must be >= 1").into());
            }
            if is_x_axis(&axis) {
                out_w = size.round() as u32;
            } else if is_y_axis(&axis) {
                out_h = size.round() as u32;
            }
        }
    }

    if out_w > state.config.max_map_width || out_h > state.config.max_map_height {
        return Err(GsError::invalid_param(
            "scale-size",
            format!(
                "requested coverage dimensions {out_w}x{out_h} exceed limit {}x{}",
                state.config.max_map_width, state.config.max_map_height
            ),
        )
        .into());
    }

    // Range subsetting (`properties`)
    let selected_bands = resolve_band_selection(meta, q.properties.as_deref())?;

    let target_crs = match q.crs.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(parse_crs_param(raw)?),
        None => None,
    };

    let resampling = match q
        .interpolation
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("bilinear") | Some("linear") => ResamplingMethod::Bilinear,
        Some("bicubic") | Some("cubic") => ResamplingMethod::Bicubic,
        _ => ResamplingMethod::Nearest,
    };

    let bytes_per_sample = meta.bands.first().map_or(4, |b| b.data_type.byte_size());
    let est_bytes = (out_w as usize)
        .saturating_mul(out_h as usize)
        .saturating_mul(selected_bands.len().max(1))
        .saturating_mul(bytes_per_sample);
    let _budget_guard = state.memory_budget.try_acquire(est_bytes)?;

    let mut plan = RasterReadPlan {
        bbox,
        target_crs: target_crs.clone(),
        out_width: out_w,
        out_height: out_h,
        bands: Some(selected_bands.clone()),
        overview_policy: OverviewPolicy::Auto,
        resampling,
        dimensions,
        acl_clip_geometry: col.acl_decision.allowed_area.clone(),
    };
    if let Some(ref acl_eng) = state.acl {
        if !acl_eng.rewrite_raster_plan(&col.acl_decision, &mut plan)? {
            return Err(GsError::Forbidden {
                message: "requested coverage subset lies outside ACL allowed area".to_owned(),
            }
            .into());
        }
    }

    let tile = reader.read_window(&ctx, &plan).await?;
    let out_crs = target_crs.unwrap_or_else(|| tile.crs.clone());
    let content_crs = (CONTENT_CRS_HEADER, content_crs_header_value(&out_crs));

    match fmt {
        ResponseFormat::GeoTiff => {
            let bytes = encode_geotiff(&tile)?;
            Ok(build_response(
                StatusCode::OK,
                ResponseFormat::GeoTiff.media_type(),
                bytes,
                state,
                &ctx,
                &[
                    content_crs,
                    (
                        "content-disposition",
                        format!("attachment; filename=\"{}.tif\"", col.layer.name),
                    ),
                ],
            ))
        }
        ResponseFormat::CoverageJson | ResponseFormat::Json => {
            let doc = encode_coverage_json(&tile, meta, &selected_bands);
            json_response(
                StatusCode::OK,
                ResponseFormat::CoverageJson,
                &doc,
                state,
                &ctx,
                &[content_crs],
            )
        }
        ResponseFormat::Png => {
            let png_bytes = encode_raster_png(&tile)?;
            Ok(build_response(
                StatusCode::OK,
                ResponseFormat::Png.media_type(),
                png_bytes,
                state,
                &ctx,
                &[content_crs],
            ))
        }
        other => Err(OgcApiError::not_acceptable(
            other.query_token(),
            "unsupported coverage output format",
        )),
    }
}

fn encode_raster_png(tile: &RasterTileBuffer) -> GsResult<Vec<u8>> {
    let mut img: RgbaImage = ImageBuffer::from_pixel(tile.width, tile.height, Rgba([0, 0, 0, 0]));
    let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
    if tile.band_count == 1 {
        for y in 0..tile.height {
            for x in 0..tile.width {
                if let Some(v) = tile.sample_as_f64(0, x, y) {
                    min_v = min_v.min(v);
                    max_v = max_v.max(v);
                }
            }
        }
    }
    let span = (max_v - min_v).abs().max(1e-9);
    for y in 0..tile.height {
        for x in 0..tile.width {
            let rgba = if tile.band_count >= 3 {
                let Some(r) = tile.sample_as_f64(0, x, y) else {
                    continue;
                };
                let g = tile.sample_as_f64(1, x, y).unwrap_or(r);
                let b = tile.sample_as_f64(2, x, y).unwrap_or(r);
                let a = if tile.band_count >= 4 {
                    tile.sample_as_f64(3, x, y).unwrap_or(255.0)
                } else {
                    255.0
                };
                [
                    r.clamp(0.0, 255.0) as u8,
                    g.clamp(0.0, 255.0) as u8,
                    b.clamp(0.0, 255.0) as u8,
                    a.clamp(0.0, 255.0) as u8,
                ]
            } else {
                let Some(v) = tile.sample_as_f64(0, x, y) else {
                    continue;
                };
                let n = if min_v.is_finite() && max_v > min_v {
                    ((v - min_v) / span * 255.0).clamp(0.0, 255.0) as u8
                } else {
                    v.clamp(0.0, 255.0) as u8
                };
                [n, n, n, 255]
            };
            img.put_pixel(x, y, Rgba(rgba));
        }
    }
    encode_rgba_image(&img, ResponseFormat::Png)
}

fn collect_subset_expressions(raw_query: Option<&str>, single: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(rq) = raw_query {
        for (k, v) in url::form_urlencoded::parse(rq.as_bytes()) {
            if k.eq_ignore_ascii_case("subset") {
                split_top_level_commas(&v, &mut out);
            }
        }
    } else if let Some(s) = single {
        split_top_level_commas(s, &mut out);
    }
    out
}

fn split_top_level_commas(input: &str, out: &mut Vec<String>) {
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, ch) in input.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let piece = input[start..i].trim();
                if !piece.is_empty() {
                    out.push(piece.to_owned());
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = input[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_owned());
    }
}

fn apply_subset_expression(
    expr: &str,
    bbox: &mut BBox2D,
    dimensions: &mut DimensionSlice,
) -> GsResult<()> {
    let open = expr.find('(').ok_or_else(|| {
        GsError::invalid_param("subset", format!("malformed subset expression '{expr}'"))
    })?;
    let close = expr.rfind(')').ok_or_else(|| {
        GsError::invalid_param("subset", format!("malformed subset expression '{expr}'"))
    })?;
    if close <= open {
        return Err(GsError::invalid_param(
            "subset",
            format!("malformed subset expression '{expr}'"),
        ));
    }
    let axis = expr[..open].trim();
    let inner = expr[open + 1..close].trim();

    if axis.eq_ignore_ascii_case("time") || axis.eq_ignore_ascii_case("t") {
        let cleaned = inner.replace('"', "");
        let temporal = if let Some((a, b)) = cleaned.split_once(':') {
            Iso8601Temporal::parse(&format!("{}/{}", a.trim(), b.trim()))?
        } else {
            Iso8601Temporal::parse(cleaned.trim())?
        };
        dimensions.time = Some(match temporal {
            Iso8601Temporal::Instant(dt) => DimensionValue::Instant(dt),
            Iso8601Temporal::Interval { start, end } => DimensionValue::TimeRange { start, end },
            Iso8601Temporal::Periodic { start, end, .. } => DimensionValue::TimeRange {
                start: Some(start),
                end: Some(end),
            },
        });
        return Ok(());
    }

    let (low, high) = if let Some((a, b)) = inner.split_once(':') {
        let lo = if a.trim() == "*" || a.trim().is_empty() {
            None
        } else {
            Some(a.trim().parse::<f64>().map_err(|_| {
                GsError::invalid_param("subset", format!("invalid subset lower bound '{a}'"))
            })?)
        };
        let hi = if b.trim() == "*" || b.trim().is_empty() {
            None
        } else {
            Some(b.trim().parse::<f64>().map_err(|_| {
                GsError::invalid_param("subset", format!("invalid subset upper bound '{b}'"))
            })?)
        };
        (lo, hi)
    } else {
        let v = inner.parse::<f64>().map_err(|_| {
            GsError::invalid_param("subset", format!("invalid subset value '{inner}'"))
        })?;
        (Some(v), Some(v))
    };

    if is_x_axis(axis) {
        let min_x = low.map_or(bbox.min_x, |v| bbox.min_x.max(v));
        let max_x = high.map_or(bbox.max_x, |v| bbox.max_x.min(v));
        *bbox = BBox2D::new(min_x, bbox.min_y, max_x, bbox.max_y).ok_or_else(|| {
            GsError::invalid_param("subset", format!("empty X subset range [{min_x}, {max_x}]"))
        })?;
    } else if is_y_axis(axis) {
        let min_y = low.map_or(bbox.min_y, |v| bbox.min_y.max(v));
        let max_y = high.map_or(bbox.max_y, |v| bbox.max_y.min(v));
        *bbox = BBox2D::new(bbox.min_x, min_y, bbox.max_x, max_y).ok_or_else(|| {
            GsError::invalid_param("subset", format!("empty Y subset range [{min_y}, {max_y}]"))
        })?;
    } else {
        dimensions.custom.insert(
            axis.to_owned(),
            DimensionValue::NumberRange {
                min: low,
                max: high,
            },
        );
    }
    Ok(())
}

fn parse_axis_numbers(raw: &str, param: &str) -> GsResult<Vec<(String, f64)>> {
    let mut parts = Vec::new();
    split_top_level_commas(raw, &mut parts);
    let mut out = Vec::new();
    for p in parts {
        let open = p
            .find('(')
            .ok_or_else(|| GsError::invalid_param(param, format!("malformed '{p}'")))?;
        let close = p
            .rfind(')')
            .ok_or_else(|| GsError::invalid_param(param, format!("malformed '{p}'")))?;
        let axis = p[..open].trim().to_owned();
        let num = p[open + 1..close]
            .trim()
            .parse::<f64>()
            .map_err(|_| GsError::invalid_param(param, format!("non-numeric value in '{p}'")))?;
        out.push((axis, num));
    }
    Ok(out)
}

fn resolve_band_selection(
    meta: &CoverageMetadata,
    properties: Option<&str>,
) -> GsResult<Vec<usize>> {
    let Some(raw) = properties.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((0..meta.bands.len().max(1)).collect());
    };
    let mut selected = Vec::new();
    for token in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(b) = meta
            .bands
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(token))
        {
            selected.push(b.index);
        } else if let Ok(idx) = token.parse::<usize>() {
            if idx < meta.bands.len() {
                selected.push(idx);
            } else {
                return Err(GsError::invalid_param(
                    "properties",
                    format!(
                        "band index {idx} out of range (coverage has {} bands)",
                        meta.bands.len()
                    ),
                ));
            }
        } else {
            return Err(GsError::invalid_param(
                "properties",
                format!("unknown coverage band/property '{token}'"),
            ));
        }
    }
    if selected.is_empty() {
        return Err(GsError::invalid_param(
            "properties",
            "properties parameter selected zero bands",
        ));
    }
    Ok(selected)
}

fn is_x_axis(axis: &str) -> bool {
    matches!(
        axis.to_ascii_lowercase().as_str(),
        "x" | "lon" | "long" | "longitude" | "e" | "easting"
    )
}

fn is_y_axis(axis: &str) -> bool {
    matches!(
        axis.to_ascii_lowercase().as_str(),
        "y" | "lat" | "latitude" | "n" | "northing"
    )
}
