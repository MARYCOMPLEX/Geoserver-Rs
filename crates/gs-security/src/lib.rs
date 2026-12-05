//! GeoServer-RS Security, Authentication & Streaming Spatial ACL Engine (`gs-security`).
//!
//! Clean-room implementation (`Apache-2.0 OR MIT`) covering:
//! - Dual-posture authentication chain (`DesktopLocal` header-only session token + strict
//!   `Host`/`Origin` anti-CSRF/anti-DNS-rebinding guard vs `ServerHeadless` zero-trust
//!   Argon2id/JWT/API-Key/Basic/OIDC-PKCE-JWKS/TrustedProxy + brute-force lockout) (`AUTH-01`..`AUTH-16`, `B3`)
//! - GeoFence-grade stream-level spatial/data ACL engine (`AclEngine`, `CompiledAclIndex`,
//!   `QueryRewriter`, role hierarchy, WorkspaceAdmin, CatalogMode, row CQL2, column whitelist,
//!   WKT/GeoJSON `AllowedArea` vector clip & raster mask, ACL rule tester) (`ACL-01`..`ACL-15`, `API-12`, `TILE-18`)
//! - Web security hardening (`OutboundUrlGuard` SSRF + per-hop redirect check, security headers
//!   Tower layer, anchored `SqlViewParamValidator`, `LogRedactor`, `LocalPathGuard`, parser limits) (`SEC-01`..`SEC-12`, `R14`, `R16`)
//! - QoS Tower layers (global cap, 6 isolated workload semaphore pools, per-IP/user token buckets,
//!   IP allow/deny lists, queue timeout -> `429`/`503`) (`QOS-01`..`QOS-09`)
//! - Structured `AuditLogger` & `AuditRecord` with automatic secret redaction (`AUD-01`..`AUD-05`).

pub mod acl;
pub mod audit;
pub mod auth;
pub mod hardening;
pub mod qos;

use async_trait::async_trait;
use geo_types::Geometry;
use gs_cql2::Expr;
use gs_crs::CrsRef;
use gs_kernel::{GsResult, RequestContext, RuleId, SecurityPrincipal};
use gs_store_api::{RasterReadPlan, VectorQuery};
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use url::Url;

pub use acl::{
    apply_allowed_area_mask, builtin_roles, clip_geometry_to_allowed_area, compute_acl_cache_key,
    decision_to_access_error, evaluate_boolean_expr, geometry_within_allowed_area,
    intersect_allowed_areas, parse_allowed_area, parse_cql2_filter, rasterize_allowed_area_mask,
    reproject_area_if_needed, visible_in_capabilities, AclRuleTrace, AclTestReport, AdminPathAcl,
    AdminPathDecision, AdminPathRule, AnonymousPolicy, DefaultAclEngine, GroupDefinition,
    QueryRewriter, RoleDefinition, RoleHierarchy,
};
pub use audit::{
    AuditCategory, AuditLogger, AuditOutcome, AuditQueryFilter, AuditRecord, AuditRetentionPolicy,
    AuditSink, InMemoryAuditSink, TracingAuditSink,
};
pub use auth::{
    classify_endpoint, compute_pkce_s256, generate_bootstrap_admin_password,
    generate_default_bootstrap_admin_password, generate_desktop_session_token,
    is_known_weak_password, ApiKeyAuthProvider, ApiKeyRecord, ApiKeyStore, AuthChain,
    AuthChainConfig, AuthChainLayer, AuthChainService, BootstrapAdminResult, BruteForceConfig,
    BruteForceProtector, BruteForceStatus, ClientPeerIp, CookieSameSite, CreateApiKeyRequest,
    CsrfTokenManager, DesktopSessionAuthProvider, EndpointKind, HostOriginConfig, HostOriginGuard,
    HostOriginLayer, HostOriginService, HostOriginVerdict, HttpBasicAuthProvider, JwksCache,
    JwtBearerAuthProvider, JwtClaims, JwtConfig, JwtKeyEntry, JwtKeyRing, JwtService, JwtTokenType,
    LocalUserStore, OgcCorsConfig, OidcBearerAuthProvider, OidcConfig, OidcPkceFlow,
    PasswordHasher, PasswordPolicy, PkceAuthRequest, SessionCookiePolicy, TokenPair,
    TokenRevocationList, TrustedProxyAuthProvider, TrustedProxyConfig, UserRecord, API_KEY_HEADER,
    DESKTOP_SESSION_HEADER, URL_AUTHKEY_PARAM,
};
pub use hardening::{
    apply_security_headers, is_forbidden_ip, validate_json_depth, validate_upload_metadata,
    validate_xml_payload_safe, DefaultOutboundUrlGuard, HstsConfig, LocalPathGuard,
    LocalPathGuardConfig, LogRedactor, ParserLimitsConfig, SecurityHeadersConfig,
    SecurityHeadersLayer, SecurityHeadersService, SqlViewParamSpec, SqlViewParamValidator,
    SsrfConfig, ValidatedSqlViewParams,
};
pub use qos::{
    classify_qos_pool, IpAccessList, QosConfig, QosGovernor, QosLayer, QosMetricsSnapshot,
    QosPermitGuard, QosPool, QosRejection, QosService, TokenBucketConfig, TokenBucketLimiter,
};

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
    pub fn compile(
        mut rules: Vec<AclRule>,
        default_allow: bool,
        default_catalog_mode: CatalogMode,
    ) -> Self {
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
