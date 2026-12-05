//! GeoServer-RS Security, Authentication & Streaming Spatial ACL Engine (`gs-security`).
//!
//! Clean-room implementation covering dual-mode auth (DesktopLocal session token + Host/Origin
//! guard vs ServerHeadless zero-trust JWT/API-Key/Basic/OIDC), RBAC, streaming spatial ACL
//! query/raster plan rewriting (`ACL-01`..`ACL-15`), and SSRF protection (`SEC-05`).

use async_trait::async_trait;
use geo_types::Geometry;
use gs_cql2::Expr;
use gs_crs::CrsRef;
use gs_kernel::{GsResult, RequestContext, RuleId, SecurityPrincipal};
use gs_store_api::{RasterReadPlan, VectorQuery};
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use url::Url;

/// Access mode checked against ACL rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessMode {
    Read,
    Write,
    Admin,
}

/// Catalog visibility strategy when a caller lacks access (`ACL-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CatalogMode {
    /// Pretend denied layers do not exist (404 / omitted from Capabilities).
    #[default]
    Hide,
    /// Hide from Capabilities, but challenge direct requests with 401/403.
    Mixed,
    /// Always respond with 401/403 challenge.
    Challenge,
}

/// Decision effect of an ACL rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AclEffect {
    Allow,
    Deny,
}

/// Persisted and compiled spatial/data ACL rule (`ACL-06`..`ACL-10`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AclRule {
    pub id: RuleId,
    pub priority: i32,
    pub effect: AclEffect,
    pub role_match: Option<String>,
    pub user_match: Option<String>,
    pub ip_range: Option<IpNet>,
    pub workspace_match: Option<String>,
    pub layer_match: Option<String>,
    pub service_match: Option<String>,
    pub operation_match: Option<String>,
    pub access_mode: AccessMode,
    pub catalog_mode: CatalogMode,
    /// Optional CQL2 row-level filter injected into queries (`ACL-07`).
    pub cql2_filter: Option<String>,
    /// Optional readable/writable attribute whitelist (`ACL-08`).
    pub allowed_attributes: Option<Vec<String>>,
    /// Optional allowed spatial fence polygon (`ACL-09`).
    pub allowed_area: Option<Geometry<f64>>,
    pub allowed_area_crs: Option<CrsRef>,
}

/// Target resource descriptor evaluated by the ACL engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AclTarget {
    pub workspace: String,
    pub layer: String,
    pub service: String,
    pub operation: String,
}

/// Result of evaluating ACL rules for a caller and target resource.
#[derive(Debug, Clone, PartialEq)]
pub struct AclDecision {
    pub allowed: bool,
    pub catalog_mode: CatalogMode,
    pub matched_rule_id: Option<RuleId>,
    pub row_filter: Option<Expr>,
    pub allowed_attributes: Option<Vec<String>>,
    pub allowed_area: Option<Geometry<f64>>,
    pub allowed_area_crs: Option<CrsRef>,
}

impl AclDecision {
    /// Unrestricted allow decision (e.g. administrators or permissive default).
    #[must_use]
    pub fn allow_all() -> Self {
        Self {
            allowed: true,
            catalog_mode: CatalogMode::Hide,
            matched_rule_id: None,
            row_filter: None,
            allowed_attributes: None,
            allowed_area: None,
            allowed_area_crs: None,
        }
    }

    /// Deny decision with the specified [`CatalogMode`].
    #[must_use]
    pub fn deny(catalog_mode: CatalogMode, matched_rule_id: Option<RuleId>) -> Self {
        Self {
            allowed: false,
            catalog_mode,
            matched_rule_id,
            row_filter: None,
            allowed_attributes: None,
            allowed_area: None,
            allowed_area_crs: None,
        }
    }
}

/// Immutable compiled ACL index stored inside `CatalogSnapshot` for O(1)/fast rule evaluation (`ACL-11`).
#[derive(Debug, Clone, Default)]
pub struct CompiledAclIndex {
    pub rules: Vec<AclRule>,
    pub default_allow: bool,
    pub default_catalog_mode: CatalogMode,
}

impl CompiledAclIndex {
    #[must_use]
    pub fn compile(mut rules: Vec<AclRule>, default_allow: bool, default_catalog_mode: CatalogMode) -> Self {
        rules.sort_by_key(|r| r.priority);
        Self {
            rules,
            default_allow,
            default_catalog_mode,
        }
    }
}

/// Contract for evaluating spatial ACL rules and rewriting vector/raster plans (`ACL-12`).
pub trait AclEngine: Send + Sync {
    fn evaluate(
        &self,
        index: &CompiledAclIndex,
        ctx: &RequestContext,
        target: &AclTarget,
        mode: AccessMode,
    ) -> GsResult<AclDecision>;

    fn rewrite_vector_query(
        &self,
        decision: &AclDecision,
        query: &mut VectorQuery,
    ) -> GsResult<bool>;

    fn rewrite_raster_plan(
        &self,
        decision: &AclDecision,
        plan: &mut RasterReadPlan,
    ) -> GsResult<bool>;
}

/// Authentication provider contract for pluggable auth middleware (`AUTH-01`).
#[async_trait]
pub trait AuthProvider: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    async fn authenticate(
        &self,
        headers: &http::HeaderMap,
        query_string: Option<&str>,
    ) -> GsResult<Option<SecurityPrincipal>>;
}

/// Outbound URL SSRF validator contract (`SEC-05`).
pub trait OutboundUrlGuard: Send + Sync {
    fn validate_url(&self, url: &Url) -> GsResult<()>;
}
