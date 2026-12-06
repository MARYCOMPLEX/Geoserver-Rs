//! OGC WCS 2.0.1 protocol stack (`WCS-01`..`WCS-12`, strictly excluding WCS 1.0/1.1 per D-14).

pub mod capabilities;
pub mod describe;
pub mod get_coverage;

use crate::common::kvp::ParsedKvp;
use crate::common::PublicUrlBuilder;
use crate::state::{OwsAppState, OwsServiceConfig, ServiceProviderMetadata};
use crate::OwsRequest;
use axum::http::HeaderMap;
use axum::response::Response;
use gs_catalog::CatalogSnapshot;
use gs_kernel::{GsError, GsResult, RequestContext};

/// Unified WCS 2.0.1 operation dispatcher.
#[allow(clippy::too_many_arguments)]
pub async fn handle_wcs(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    all_kvp: &ParsedKvp,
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
        "describecoverage" => describe::handle_describe_coverage(state, snapshot, ctx, req).await,
        "getcoverage" => {
            get_coverage::handle_get_coverage(state, snapshot, ctx, req, all_kvp, svc_cfg).await
        }
        other => Err(GsError::UnsupportedOperation {
            operation: other.to_owned(),
            message: format!("unsupported WCS 2.0.1 operation '{}'", req.operation),
        }),
    }
}
