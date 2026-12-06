//! GeoServer-RS Classic OGC Web Services Stack (`gs-ows`).
//!
//! Clean-room implementation based on:
//! - OGC Web Services Common 1.1.0 / 2.0.0 (`OWS-01`..`OWS-15`)
//! - OGC WMS 1.1.1 & 1.3.0 (`WMS-01`..`WMS-19`)
//! - OGC WFS 1.1.0 & 2.0.0 + WFS-T (`WFS-01`..`WFS-14`, `WFST-01`..`WFST-10`)
//! - OGC WMTS 1.0.0, XYZ, TMS 1.0, TileJSON 3.0 (`WMTS-01`..`WMTS-11`)
//! - OGC WCS 2.0.1 (`WCS-01`..`WCS-13`)
//!
//! Explicitly excludes CSW 2.0.2, XML WPS 1.0/2.0, and WCS 1.0/1.1 per Decision D-14.

pub mod axis;
pub mod common;
pub mod state;
pub mod wcs;
pub mod wfs;
pub mod wms;
pub mod wmts;

use async_trait::async_trait;
use axum::Router;
use gs_kernel::{GsResult, ModuleCategory, ModuleStatus, RequestContext};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use common::{build_ows_router, ExceptionFormat, InjectedPrincipal, PublicUrlBuilder};
pub use state::{
    BasicAclEngine, CatalogSnapshotProvider, OwsAppState, OwsDataProvider, OwsGlobalConfig,
    OwsServiceConfig, ServiceProviderMetadata, StaticCatalogProvider, StoredQueryDefinition,
    StoredQueryParameter, StoredQueryRegistry, TransactionHook, DEFAULT_FEATURE_INFO_HTML_TEMPLATE,
    STORED_QUERY_GET_FEATURE_BY_ID,
};

/// Classic OGC service family handled by `gs-ows`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum OwsServiceType {
    Wms,
    Wfs,
    Wmts,
    Wcs,
}

/// Normalized OWS request envelope parsed from KVP query strings or POST XML (`OWS-02`, `OWS-03`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwsRequest {
    pub service: OwsServiceType,
    pub version: Option<String>,
    pub operation: String,
    /// Case-normalized (UPPERCASE key) KVP parameters.
    pub kvp: BTreeMap<String, String>,
    pub xml_body: Option<String>,
}

/// Lifecycle callback extension point for OWS request interception (`EXT-03`).
#[async_trait]
pub trait DispatcherCallback: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    async fn on_init(&self, _ctx: &RequestContext) -> GsResult<()> {
        Ok(())
    }
    async fn on_dispatched(&self, _ctx: &RequestContext, _req: &OwsRequest) -> GsResult<()> {
        Ok(())
    }
    async fn on_finished(&self, _ctx: &RequestContext, _req: &OwsRequest, _status: u16) {}
}

/// Build the complete Axum router exposing all global and virtual-service OWS endpoints.
pub fn ows_router(state: OwsAppState) -> Router {
    common::build_ows_router(state)
}

/// Return module status descriptor for `gs-ows` (`KRN-23`).
#[must_use]
pub fn module_status() -> ModuleStatus {
    ModuleStatus {
        id: "gs-ows".to_owned(),
        name: "GeoServer-RS Classic OGC Web Services".to_owned(),
        component: "gs-ows".to_owned(),
        category: ModuleCategory::Protocol,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        is_available: true,
        is_enabled: true,
        message: Some(
            "Clean-room OWS Common, WMS 1.1.1/1.3.0, WFS 1.1/2.0 + WFS-T, WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1"
                .to_owned(),
        ),
        standards: vec![
            "OGC OWS Common 1.1.0 / 2.0.0".to_owned(),
            "OGC WMS 1.1.1 / 1.3.0".to_owned(),
            "OGC WFS 1.1.0 / 2.0.0 + WFS-T".to_owned(),
            "OGC WMTS 1.0.0 / TMS 1.0 / TileJSON 3.0".to_owned(),
            "OGC WCS 2.0.1".to_owned(),
        ],
    }
}
