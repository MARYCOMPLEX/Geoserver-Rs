//! OGC WMTS 1.0.0, XYZ, TMS 1.0, and TileJSON 3.0 stack (`WMTS-01`..`WMTS-11`).

pub mod capabilities;
pub mod gridset;
pub mod handlers;

use crate::common::PublicUrlBuilder;
use crate::state::{OwsAppState, OwsServiceConfig, ServiceProviderMetadata};
use crate::OwsRequest;
use axum::http::HeaderMap;
use axum::response::Response;
use gs_catalog::CatalogSnapshot;
use gs_kernel::{GsError, GsResult, RequestContext};

/// Unified WMTS 1.0.0 KVP operation dispatcher.
#[allow(clippy::too_many_arguments)]
pub async fn handle_wmts(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    headers: &HeaderMap,
    url_builder: &PublicUrlBuilder,
    svc_cfg: &OwsServiceConfig,
    provider: &ServiceProviderMetadata,
) -> GsResult<Response> {
    match req.operation.to_ascii_lowercase().as_str() {
        "getcapabilities" => capabilities::handle_get_capabilities(
            state,
            snapshot,
            ctx,
            req,
            headers,
            url_builder,
            svc_cfg,
            provider,
        ),
        "gettile" => handlers::handle_kvp_get_tile(state, snapshot, ctx, req, headers).await,
        "getfeatureinfo" => {
            handlers::handle_kvp_get_feature_info(state, snapshot, ctx, req).await
        }
        other => Err(GsError::UnsupportedOperation {
            operation: other.to_owned(),
            message: format!("unsupported WMTS operation '{}'", req.operation),
        }),
    }
}
