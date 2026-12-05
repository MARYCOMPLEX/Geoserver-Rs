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

use async_trait::async_trait;
use gs_kernel::{GsResult, RequestContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
