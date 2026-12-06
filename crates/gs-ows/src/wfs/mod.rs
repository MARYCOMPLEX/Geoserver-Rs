//! OGC WFS 1.1.0 & 2.0.0 + WFS-T protocol stack (`WFS-01`..`WFS-14`, `WFST-01`..`WFST-10`).

pub mod capabilities;
pub mod describe;
pub mod formats;
pub mod get_feature;
pub mod stored_query;
pub mod transaction;

use crate::common::kvp::ParsedKvp;
use crate::common::PublicUrlBuilder;
use crate::state::{OwsAppState, OwsServiceConfig, ServiceProviderMetadata};
use crate::OwsRequest;
use axum::http::HeaderMap;
use axum::response::Response;
use gs_catalog::CatalogSnapshot;
use gs_kernel::{GsError, GsResult, RequestContext};

/// Unified WFS 1.1.0 / 2.0.0 + WFS-T operation dispatcher.
#[allow(clippy::too_many_arguments)]
pub async fn handle_wfs(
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
        "describefeaturetype" => {
            describe::handle_describe_feature_type(state, snapshot, ctx, req).await
        }
        "getfeature" => {
            get_feature::handle_get_feature(
                state,
                snapshot,
                ctx,
                req,
                all_kvp,
                url_builder,
                svc_cfg,
            )
            .await
        }
        "getpropertyvalue" => {
            get_feature::handle_get_property_value(state, snapshot, ctx, req, svc_cfg).await
        }
        "liststoredqueries" => stored_query::handle_list_stored_queries(state),
        "describestoredqueries" => stored_query::handle_describe_stored_queries(state, req),
        "createstoredquery" => stored_query::handle_create_stored_query(state, req),
        "dropstoredquery" => stored_query::handle_drop_stored_query(state, req),
        "transaction" => {
            transaction::handle_transaction(state, snapshot, ctx, req, svc_cfg).await
        }
        "lockfeature" | "getfeaturewithlock" => Err(GsError::UnsupportedOperation {
            operation: req.operation.clone(),
            message: "WFS Locking is not enabled (ImplementsLockingWFS=FALSE)".to_owned(),
        }),
        other => Err(GsError::UnsupportedOperation {
            operation: other.to_owned(),
            message: format!("unsupported WFS operation '{}'", req.operation),
        }),
    }
}
