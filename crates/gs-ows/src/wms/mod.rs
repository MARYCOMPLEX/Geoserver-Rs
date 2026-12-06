//! OGC WMS 1.1.1 & 1.3.0 protocol stack (`WMS-01`..`WMS-18`).

pub mod capabilities;
pub mod feature_info;
pub mod get_map;
pub mod legend;

use crate::common::PublicUrlBuilder;
use crate::state::{OwsAppState, OwsServiceConfig, ServiceProviderMetadata};
use crate::OwsRequest;
use axum::http::HeaderMap;
use axum::response::Response;
use gs_catalog::CatalogSnapshot;
use gs_kernel::{GsError, GsResult, RequestContext};

/// Unified WMS 1.1.1 / 1.3.0 operation dispatcher.
#[allow(clippy::too_many_arguments)]
pub async fn handle_wms(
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
        "getcapabilities" | "capabilities" => capabilities::handle_get_capabilities(
            state,
            snapshot,
            ctx,
            req,
            headers,
            url_builder,
            svc_cfg,
            provider,
        ),
        "getmap" | "map" => get_map::handle_get_map(state, snapshot, ctx, req, svc_cfg).await,
        "getfeatureinfo" => {
            feature_info::handle_get_feature_info(state, snapshot, ctx, req, svc_cfg).await
        }
        "getlegendgraphic" => legend::handle_get_legend_graphic(state, snapshot, ctx, req).await,
        "describelayer" => legend::handle_describe_layer(state, snapshot, ctx, req, url_builder),
        "getstyles" => legend::handle_get_styles(state, snapshot, ctx, req),
        other => Err(GsError::UnsupportedOperation {
            operation: other.to_owned(),
            message: format!("unsupported WMS operation '{}'", req.operation),
        }),
    }
}
