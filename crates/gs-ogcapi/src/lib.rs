//! GeoServer-RS Modern OGC API Suite (`gs-ogcapi`).
//!
//! Clean-room implementation based on:
//! - OGC API - Common Part 1 & 2 (`OAC-01`..`OAC-13`)
//! - OGC API - Features Part 1/2/3/4/5 (`OAF-01`..`OAF-07`)
//! - OGC API - Tiles Part 1 (`OAT-01`..`OAT-06`)
//! - OGC API - Maps Part 1 (`OAM-01`..`OAM-03`)
//! - OGC API - Styles (`OAS-01`..`OAS-04`)
//! - OGC API - Coverages (`OACV-01`..`OACV-03`)
//! - OGC API - Processes Part 1 (`OAP-01`..`OAP-08`)

pub mod common;
pub mod coverages;
pub mod features;
pub mod maps;
pub mod processes;
pub mod router;
pub mod state;
pub mod styles;
pub mod tiles;

use async_trait::async_trait;
use gs_kernel::{GsResult, ModuleCategory, ModuleStatus, RequestContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use common::html::HtmlRenderer;
pub use common::negotiation::{negotiate_format, ResponseFormat};
pub use common::openapi::{build_merged_openapi_document, build_openapi_document};
pub use common::problem::{OgcApiError, OgcApiResult};
pub use processes::{ProcessLimits, ProcessRegistry};
pub use router::{
    coverages_router, features_router, maps_router, ogcapi_router, processes_router, styles_router,
    tiles_router,
};
pub use state::{
    FactoryStoreResolver, InMemoryStoreResolver, OgcApiAppState, OgcApiAppStateBuilder,
    OgcApiConfig, ResolvedCollection, StoreResolver,
};
pub use tiles::GridSetRegistry;

/// OGC API module identifier mounted under `/geoserver/[{ws}/]ogc/{api}/v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OgcApiKind {
    Features,
    Tiles,
    Maps,
    Styles,
    Coverages,
    Processes,
}

/// Standard RFC 8288 / OGC API hypermedia link object (`OAC-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OgcLink {
    pub href: String,
    pub rel: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hreflang: Option<String>,
}

/// OGC API - Processes process description metadata (`OAP-01`, `OAP-08`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessDescriptor {
    pub id: String,
    pub version: String,
    pub title: String,
    pub description: Option<String>,
    pub inputs_schema: Value,
    pub outputs_schema: Value,
    pub supports_async: bool,
}

/// Pluggable spatial processing operator trait for OGC API - Processes (`OAP-08`).
#[async_trait]
pub trait OgcProcess: Send + Sync + 'static {
    fn descriptor(&self) -> ProcessDescriptor;
    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value>;
}

/// Return the runtime module descriptor for `gs-ogcapi` (`KRN-23`).
#[must_use]
pub fn module_status() -> ModuleStatus {
    ModuleStatus {
        id: "gs-ogcapi".to_owned(),
        name: "GeoServer-RS OGC API Suite".to_owned(),
        component: "gs-ogcapi".to_owned(),
        category: ModuleCategory::Protocol,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        is_available: true,
        is_enabled: true,
        message: Some(
            "OGC API Common, Features (Parts 1-5), Tiles, Maps, Styles, Coverages, and Processes"
                .to_owned(),
        ),
        standards: vec![
            "OGC API - Common 1.0".to_owned(),
            "OGC API - Features 1.0 (Parts 1-5) + JSON-FG".to_owned(),
            "OGC API - Tiles 1.0 + 2D TMS 2.0".to_owned(),
            "OGC API - Maps 1.0".to_owned(),
            "OGC API - Styles".to_owned(),
            "OGC API - Coverages 1.0 (CIS 1.1)".to_owned(),
            "OGC API - Processes 1.0".to_owned(),
            "OpenAPI 3.1.0".to_owned(),
            "RFC 7807 Problem Details".to_owned(),
        ],
    }
}
