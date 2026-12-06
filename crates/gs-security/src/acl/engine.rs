//! GeoFence-grade stream-level [`DefaultAclEngine`], [`AdminPathAcl`], [`QueryRewriter`],
//! and ACL rule tester with match explanation (`ACL-03`..`ACL-15`, `API-12`, `TILE-18`).

use crate::acl::area::{
    apply_allowed_area_mask, clip_geometry_to_allowed_area, geometry_within_allowed_area,
    intersect_allowed_areas, reproject_area_if_needed,
};
use crate::acl::cql_parser::{evaluate_boolean_expr, parse_cql2_filter};
use crate::acl::roles::{builtin_roles, RoleHierarchy};
use crate::{
    AccessMode, AclDecision, AclEffect, AclEngine, AclRule, AclTarget, CatalogMode,
    CompiledAclIndex,
};
use dashmap::DashMap;
use geo_types::Geometry;
use gs_cql2::{Expr, FilterDialect, FilterEngine};
use gs_crs::{CrsRef, CrsRegistry};
use gs_geo::{geometry_bbox, to_wkt};
use gs_kernel::{GsError, GsResult, RequestContext, RuleId, SecurityPrincipal, WorkspaceId};
use gs_store_api::{Feature, PropertyValue, RasterReadPlan, RasterTileBuffer, VectorQuery};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

/// Anonymous access policy (`ACL-13`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnonymousPolicy {
    /// Anonymous callers are evaluated strictly against ACL rules (matching `ROLE_ANONYMOUS` or `*`).
    #[default]
    EvaluateRules,
    /// Unconditionally deny all anonymous requests regardless of default_allow.
    DenyAll,
    /// Allow anonymous read-only access unless an explicit Deny rule matches.
    AllowReadUnlessDenied,
}

/// Administrative REST API path-level permission rule (`ACL-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminPathRule {
    pub id: RuleId,
    pub priority: i32,
    pub effect: AclEffect,
    /// Path prefix or glob pattern (e.g. `"/api/v1/workspaces/*"`, `"/api/v1/security/**"`).
    pub path_pattern: String,
    /// HTTP methods matched (empty or `["*"]` matches all methods).
    pub methods: Vec<String>,
    /// Roles matched (empty or `["*"]` matches any authenticated role).
    pub roles: BTreeSet<String>,
    /// If `true`, a `WorkspaceAdmin` of the targeted workspace is granted access.
    pub allow_workspace_admin: bool,
}

/// Evaluation result for an administrative path ACL check (`ACL-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminPathDecision {
    pub allowed: bool,
    pub matched_rule_id: Option<RuleId>,
    pub reason: String,
}

/// Ordered administrative path ACL evaluator for `/api/v1/*` (`ACL-04`).
#[derive(Debug, Clone, Default)]
pub struct AdminPathAcl {
    rules: Vec<AdminPathRule>,
}

impl AdminPathAcl {
    #[must_use]
    pub fn compile(mut rules: Vec<AdminPathRule>) -> Self {
        rules.sort_by_key(|r| r.priority);
        Self { rules }
    }

    /// Standard hardened default admin path rules:
    /// - Global `ROLE_ADMINISTRATOR` has full access everywhere.
    /// - `/api/v1/security/**` and `/api/v1/settings/**` require `ROLE_ADMINISTRATOR`.
    /// - `/api/v1/workspaces/*` permits `WorkspaceAdmin` of that workspace.
    #[must_use]
    pub fn default_hardened() -> Self {
        let mut admin_only = BTreeSet::new();
        admin_only.insert(builtin_roles::ADMINISTRATOR.to_owned());

        let mut ws_roles = BTreeSet::new();
        ws_roles.insert(builtin_roles::ADMINISTRATOR.to_owned());
        ws_roles.insert(builtin_roles::WORKSPACE_ADMIN.to_owned());

        Self::compile(vec![
            AdminPathRule {
                id: RuleId::new(),
                priority: 10,
                effect: AclEffect::Allow,
                path_pattern: "/api/v1/security/**".to_owned(),
                methods: vec!["*".to_owned()],
                roles: admin_only.clone(),
                allow_workspace_admin: false,
            },
            AdminPathRule {
                id: RuleId::new(),
                priority: 15,
                effect: AclEffect::Deny,
                path_pattern: "/api/v1/security/**".to_owned(),
                methods: vec!["*".to_owned()],
                roles: BTreeSet::new(),
                allow_workspace_admin: false,
            },
            AdminPathRule {
                id: RuleId::new(),
                priority: 20,
                effect: AclEffect::Allow,
                path_pattern: "/api/v1/workspaces/**".to_owned(),
                methods: vec!["*".to_owned()],
                roles: ws_roles,
                allow_workspace_admin: true,
            },
            AdminPathRule {
                id: RuleId::new(),
                priority: 100,
                effect: AclEffect::Allow,
                path_pattern: "/api/v1/**".to_owned(),
                methods: vec!["*".to_owned()],
                roles: admin_only,
                allow_workspace_admin: false,
            },
        ])
    }

    /// Evaluate whether `principal` may call `method` on `path` (optionally scoped to `workspace_id`).
    #[must_use]
    pub fn evaluate(
        &self,
        principal: &SecurityPrincipal,
        hierarchy: &RoleHierarchy,
        method: &str,
        path: &str,
        workspace_id: Option<WorkspaceId>,
    ) -> AdminPathDecision {
        if principal.is_anonymous() {
            return AdminPathDecision {
                allowed: false,
                matched_rule_id: None,
                reason: "anonymous principals cannot access management API".to_owned(),
            };
        }
        let effective_roles = hierarchy.effective_roles(principal);
        if effective_roles.contains(builtin_roles::ADMINISTRATOR) {
            return AdminPathDecision {
                allowed: true,
                matched_rule_id: None,
                reason: "granted by ROLE_ADMINISTRATOR".to_owned(),
            };
        }

        for rule in &self.rules {
            if !path_matches(&rule.path_pattern, path) {
                continue;
            }
            if !rule.methods.is_empty()
                && !rule
                    .methods
                    .iter()
                    .any(|m| m == "*" || m.eq_ignore_ascii_case(method))
            {
                continue;
            }

            let ws_admin_ok = rule.allow_workspace_admin
                && workspace_id.is_some_and(|wid| principal.is_workspace_admin(wid));
            let role_ok = rule.roles.is_empty()
                || rule.roles.contains("*")
                || rule.roles.iter().any(|r| effective_roles.contains(r));

            if rule.effect == AclEffect::Deny && role_ok {
                return AdminPathDecision {
                    allowed: false,
                    matched_rule_id: Some(rule.id),
                    reason: format!(
                        "denied by admin path rule {} ({})",
                        rule.id, rule.path_pattern
                    ),
                };
            }
            if rule.effect == AclEffect::Allow {
                if rule.allow_workspace_admin && workspace_id.is_some() {
                    if ws_admin_ok {
                        return AdminPathDecision {
                            allowed: true,
                            matched_rule_id: Some(rule.id),
                            reason: format!(
                                "allowed by admin path rule {} via WorkspaceAdmin scope",
                                rule.id
                            ),
                        };
                    }
                    continue;
                }
                if role_ok {
                    return AdminPathDecision {
                        allowed: true,
                        matched_rule_id: Some(rule.id),
                        reason: format!(
                            "allowed by admin path rule {} ({})",
                            rule.id, rule.path_pattern
                        ),
                    };
                }
            }
        }

        AdminPathDecision {
            allowed: false,
            matched_rule_id: None,
            reason: "denied by default admin path policy".to_owned(),
        }
    }
}

/// Trace entry explaining why an individual [`AclRule`] matched or did not match (`API-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclRuleTrace {
    pub rule_id: RuleId,
    pub priority: i32,
    pub effect: AclEffect,
    pub matched: bool,
    pub reason: String,
}

/// Full explanation returned by the ACL rule tester (`API-12`).
#[derive(Debug, Clone, PartialEq)]
pub struct AclTestReport {
    pub decision: AclDecision,
    pub effective_roles: BTreeSet<String>,
    pub bypassed_as_admin: bool,
    pub bypassed_as_workspace_admin: bool,
    pub default_policy_applied: bool,
    pub trace: Vec<AclRuleTrace>,
    /// Deterministic fingerprint of active row/column/spatial constraints for role-isolated tile caching (`TILE-18`).
    pub cache_key_hash: String,
}

/// Query and raster plan rewriter applying [`AclDecision`] constraints (`ACL-07`..`ACL-12`).
pub struct QueryRewriter {
    crs_registry: Option<Arc<dyn CrsRegistry>>,
    filter_engine: Option<Arc<dyn FilterEngine>>,
}

impl fmt::Debug for QueryRewriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueryRewriter")
            .field("has_crs_registry", &self.crs_registry.is_some())
            .field("has_filter_engine", &self.filter_engine.is_some())
            .finish()
    }
}

impl Default for QueryRewriter {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl QueryRewriter {
    #[must_use]
    pub fn new(
        crs_registry: Option<Arc<dyn CrsRegistry>>,
        filter_engine: Option<Arc<dyn FilterEngine>>,
    ) -> Self {
        Self {
            crs_registry,
            filter_engine,
        }
    }

    /// Apply row filter, column allowlist, and spatial fence onto a [`VectorQuery`] (`ACL-07`..`ACL-09`).
    ///
    /// Returns `Ok(false)` when access is denied or when the request BBOX is completely disjoint
    /// from the authorized `AllowedArea` (short-circuiting downstream store queries to zero rows).
    pub fn rewrite_vector_query(
        &self,
        decision: &AclDecision,
        query: &mut VectorQuery,
    ) -> GsResult<bool> {
        if !decision.allowed {
            return Ok(false);
        }

        if let Some(ref row_filter) = decision.row_filter {
            query.and_filter(row_filter.clone());
        }

        if let Some(ref allowed_attrs) = decision.allowed_attributes {
            query.restrict_properties(allowed_attrs);
        }

        if let Some(ref area) = decision.allowed_area {
            let query_crs = query.bbox_crs.as_ref().or(query.target_crs.as_ref());
            let projected_area = reproject_area_if_needed(
                area,
                decision.allowed_area_crs.as_ref(),
                query_crs,
                self.crs_registry.as_deref(),
            )?;

            if geometry_bbox(&projected_area).is_some_and(|b| !query.intersect_bbox(b)) {
                return Ok(false);
            }

            query.clip_geometry = match query.clip_geometry.take() {
                Some(existing) => {
                    let Some(combined) = intersect_allowed_areas(&existing, &projected_area)?
                    else {
                        return Ok(false);
                    };
                    Some(combined)
                }
                None => Some(projected_area),
            };
        }

        Ok(true)
    }

    /// Apply spatial fence onto a [`RasterReadPlan`] (`ACL-09`, `RRND-11`).
    ///
    /// Returns `Ok(false)` when access is denied or when the requested raster window is completely
    /// outside the authorized `AllowedArea`.
    pub fn rewrite_raster_plan(
        &self,
        decision: &AclDecision,
        plan: &mut RasterReadPlan,
    ) -> GsResult<bool> {
        if !decision.allowed {
            return Ok(false);
        }

        if let Some(ref area) = decision.allowed_area {
            let projected_area = reproject_area_if_needed(
                area,
                decision.allowed_area_crs.as_ref(),
                plan.target_crs.as_ref(),
                self.crs_registry.as_deref(),
            )?;

            if let Some(fence_bbox) = geometry_bbox(&projected_area) {
                match plan.bbox.intersection(&fence_bbox) {
                    Some(shrunk) => {
                        plan.bbox = shrunk;
                    }
                    None => return Ok(false),
                }
            }

            plan.acl_clip_geometry = match plan.acl_clip_geometry.take() {
                Some(existing) => {
                    let Some(combined) = intersect_allowed_areas(&existing, &projected_area)?
                    else {
                        return Ok(false);
                    };
                    Some(combined)
                }
                None => Some(projected_area),
            };
        }

        Ok(true)
    }

    /// Apply column projection whitelist and spatial polygon clipping onto a streamed [`Feature`] (`ACL-08`, `ACL-09`).
    ///
    /// Returns `Ok(false)` if the feature lies entirely outside the spatial fence and should be dropped.
    pub fn filter_and_clip_feature(
        &self,
        decision: &AclDecision,
        feature: &mut Feature,
        feature_crs: Option<&CrsRef>,
    ) -> GsResult<bool> {
        if !decision.allowed {
            return Ok(false);
        }

        if let Some(ref allowed_attrs) = decision.allowed_attributes {
            let allowed_set: BTreeSet<&str> = allowed_attrs.iter().map(String::as_str).collect();
            feature
                .properties
                .retain(|k, _| allowed_set.contains(k.as_str()));
        }

        if let Some(ref area) = decision.allowed_area {
            let projected_area = reproject_area_if_needed(
                area,
                decision.allowed_area_crs.as_ref(),
                feature_crs,
                self.crs_registry.as_deref(),
            )?;
            if let Some(ref geom) = feature.geometry {
                match clip_geometry_to_allowed_area(geom, &projected_area)? {
                    Some(clipped) => {
                        feature.geometry = Some(clipped);
                    }
                    None => return Ok(false),
                }
            }
        }

        Ok(true)
    }

    /// Validate a candidate write feature (WFS-T Insert/Update/Replace) against a `Write` [`AclDecision`]
    /// (`ACL-07`, `ACL-08`, `WFST-09`).
    pub fn validate_write_feature(
        &self,
        decision: &AclDecision,
        properties: &BTreeMap<String, PropertyValue>,
        geometry: Option<&Geometry<f64>>,
        feature_crs: Option<&CrsRef>,
    ) -> GsResult<()> {
        if !decision.allowed {
            return Err(GsError::Forbidden {
                message: "write access denied by ACL".to_owned(),
            });
        }

        if let Some(ref allowed_attrs) = decision.allowed_attributes {
            let allowed_set: BTreeSet<&str> = allowed_attrs.iter().map(String::as_str).collect();
            for key in properties.keys() {
                if !allowed_set.contains(key.as_str()) {
                    return Err(GsError::Forbidden {
                        message: format!(
                            "attribute '{key}' is not in the writable attribute whitelist"
                        ),
                    });
                }
            }
        }

        if let Some(ref row_filter) = decision.row_filter {
            let ok = if let Some(ref engine) = self.filter_engine {
                let lit_map: BTreeMap<String, gs_cql2::Literal> = properties
                    .iter()
                    .map(|(k, v)| (k.clone(), v.to_cql_literal()))
                    .collect();
                matches!(
                    engine.evaluate(row_filter, &lit_map, geometry)?,
                    gs_cql2::Literal::Bool(true)
                )
            } else {
                evaluate_boolean_expr(row_filter, properties)?
            };
            if !ok {
                return Err(GsError::Forbidden {
                    message: "write payload violates row-level ACL CQL2 write filter".to_owned(),
                });
            }
        }

        if let (Some(ref area), Some(geom)) = (&decision.allowed_area, geometry) {
            let projected_area = reproject_area_if_needed(
                area,
                decision.allowed_area_crs.as_ref(),
                feature_crs,
                self.crs_registry.as_deref(),
            )?;
            if !geometry_within_allowed_area(geom, &projected_area) {
                return Err(GsError::Forbidden {
                    message: "feature geometry extends outside authorized write AllowedArea"
                        .to_owned(),
                });
            }
        }

        Ok(())
    }

    /// Apply the [`AclDecision`]'s `AllowedArea` spatial fence as an Alpha/NoData mask on a [`RasterTileBuffer`].
    pub fn apply_raster_mask(
        &self,
        decision: &AclDecision,
        buffer: &mut RasterTileBuffer,
    ) -> GsResult<()> {
        if !decision.allowed {
            buffer.alpha_mask = Some(vec![
                0u8;
                (buffer.width as usize)
                    .saturating_mul(buffer.height as usize)
            ]);
            return Ok(());
        }
        if let Some(ref area) = decision.allowed_area {
            let projected = reproject_area_if_needed(
                area,
                decision.allowed_area_crs.as_ref(),
                Some(&buffer.crs),
                self.crs_registry.as_deref(),
            )?;
            apply_allowed_area_mask(buffer, &projected)?;
        }
        Ok(())
    }
}

/// GeoFence-grade stream-level [`AclEngine`] implementation (`ACL-01`..`ACL-15`, `API-12`).
pub struct DefaultAclEngine {
    hierarchy: Arc<RoleHierarchy>,
    anonymous_policy: AnonymousPolicy,
    admin_path_acl: AdminPathAcl,
    workspace_ids_by_name: HashMap<String, WorkspaceId>,
    filter_engine: Option<Arc<dyn FilterEngine>>,
    rewriter: QueryRewriter,
    /// Bounded cache of parsed CQL2 filter ASTs keyed by raw filter string (`ACL-11`).
    parsed_cql_cache: DashMap<String, Expr>,
}

const MAX_PARSED_CQL_CACHE_ENTRIES: usize = 2048;

impl fmt::Debug for DefaultAclEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DefaultAclEngine")
            .field("anonymous_policy", &self.anonymous_policy)
            .field("workspace_bindings", &self.workspace_ids_by_name.len())
            .field("has_filter_engine", &self.filter_engine.is_some())
            .field("rewriter", &self.rewriter)
            .finish()
    }
}

impl Default for DefaultAclEngine {
    fn default() -> Self {
        Self::new(Arc::new(RoleHierarchy::with_builtins()))
    }
}

impl DefaultAclEngine {
    #[must_use]
    pub fn new(hierarchy: Arc<RoleHierarchy>) -> Self {
        Self {
            hierarchy,
            anonymous_policy: AnonymousPolicy::EvaluateRules,
            admin_path_acl: AdminPathAcl::default_hardened(),
            workspace_ids_by_name: HashMap::new(),
            filter_engine: None,
            rewriter: QueryRewriter::default(),
            parsed_cql_cache: DashMap::new(),
        }
    }

    #[must_use]
    pub fn with_anonymous_policy(mut self, policy: AnonymousPolicy) -> Self {
        self.anonymous_policy = policy;
        self
    }

    #[must_use]
    pub fn with_admin_path_acl(mut self, admin_acl: AdminPathAcl) -> Self {
        self.admin_path_acl = admin_acl;
        self
    }

    #[must_use]
    pub fn with_workspace_id(mut self, workspace_name: impl Into<String>, id: WorkspaceId) -> Self {
        self.workspace_ids_by_name.insert(workspace_name.into(), id);
        self
    }

    #[must_use]
    pub fn with_filter_engine(mut self, engine: Arc<dyn FilterEngine>) -> Self {
        self.rewriter = QueryRewriter::new(
            self.rewriter.crs_registry.clone(),
            Some(Arc::clone(&engine)),
        );
        self.filter_engine = Some(engine);
        self
    }

    #[must_use]
    pub fn with_crs_registry(mut self, registry: Arc<dyn CrsRegistry>) -> Self {
        self.rewriter = QueryRewriter::new(Some(registry), self.filter_engine.clone());
        self
    }

    #[must_use]
    pub fn hierarchy(&self) -> &Arc<RoleHierarchy> {
        &self.hierarchy
    }

    #[must_use]
    pub fn rewriter(&self) -> &QueryRewriter {
        &self.rewriter
    }

    /// Evaluate administrative REST API path permissions (`ACL-04`).
    #[must_use]
    pub fn evaluate_admin_path(
        &self,
        principal: &SecurityPrincipal,
        method: &str,
        path: &str,
        workspace_id: Option<WorkspaceId>,
    ) -> AdminPathDecision {
        self.admin_path_acl
            .evaluate(principal, &self.hierarchy, method, path, workspace_id)
    }

    /// Evaluate ACL rules and produce a detailed explanation for the ACL rule tester (`API-12`).
    pub fn evaluate_with_explanation(
        &self,
        index: &CompiledAclIndex,
        ctx: &RequestContext,
        target: &AclTarget,
        mode: AccessMode,
    ) -> GsResult<AclTestReport> {
        let principal = ctx.principal.as_ref();
        let effective_roles = self.hierarchy.effective_roles(principal);

        // 1. Global administrator bypasses data ACLs.
        if effective_roles.contains(builtin_roles::ADMINISTRATOR) {
            let decision = AclDecision::allow_all();
            return Ok(AclTestReport {
                cache_key_hash: compute_acl_cache_key(&decision),
                decision,
                effective_roles,
                bypassed_as_admin: true,
                bypassed_as_workspace_admin: false,
                default_policy_applied: false,
                trace: Vec::new(),
            });
        }

        // 2. WorkspaceAdmin of the target workspace gets full access to their workspace (`ACL-02`).
        let target_ws_id = self
            .workspace_ids_by_name
            .get(&target.workspace)
            .copied()
            .or_else(|| ctx.virtual_scope.workspace_id());
        if target_ws_id.is_some_and(|ws_id| principal.is_workspace_admin(ws_id)) {
            let decision = AclDecision::allow_all();
            return Ok(AclTestReport {
                cache_key_hash: compute_acl_cache_key(&decision),
                decision,
                effective_roles,
                bypassed_as_admin: false,
                bypassed_as_workspace_admin: true,
                default_policy_applied: false,
                trace: Vec::new(),
            });
        }

        // 3. Enforce AnonymousPolicy::DenyAll early (`ACL-13`).
        if principal.is_anonymous() && self.anonymous_policy == AnonymousPolicy::DenyAll {
            let decision = AclDecision::deny(index.default_catalog_mode, None);
            return Ok(AclTestReport {
                cache_key_hash: compute_acl_cache_key(&decision),
                decision,
                effective_roles,
                bypassed_as_admin: false,
                bypassed_as_workspace_admin: false,
                default_policy_applied: true,
                trace: Vec::new(),
            });
        }

        // 4. Priority-ordered rule evaluation (lowest priority integer first).
        let mut trace = Vec::with_capacity(index.rules.len());
        let mut sorted_indices: Vec<usize> = (0..index.rules.len()).collect();
        sorted_indices.sort_by_key(|&i| index.rules[i].priority);

        for idx in sorted_indices {
            let rule = &index.rules[idx];
            match check_rule_match(rule, ctx, &effective_roles, target, mode) {
                Ok(()) => {
                    trace.push(AclRuleTrace {
                        rule_id: rule.id,
                        priority: rule.priority,
                        effect: rule.effect,
                        matched: true,
                        reason: "matched all rule criteria".to_owned(),
                    });
                    let decision = match rule.effect {
                        AclEffect::Deny => AclDecision::deny(rule.catalog_mode, Some(rule.id)),
                        AclEffect::Allow => {
                            let row_filter = match &rule.cql2_filter {
                                Some(raw) if !raw.trim().is_empty() => {
                                    Some(self.parse_cached_cql2(raw)?)
                                }
                                _ => None,
                            };
                            AclDecision {
                                allowed: true,
                                catalog_mode: rule.catalog_mode,
                                matched_rule_id: Some(rule.id),
                                row_filter,
                                allowed_attributes: rule.allowed_attributes.clone(),
                                allowed_area: rule.allowed_area.clone(),
                                allowed_area_crs: rule.allowed_area_crs.clone(),
                            }
                        }
                    };
                    return Ok(AclTestReport {
                        cache_key_hash: compute_acl_cache_key(&decision),
                        decision,
                        effective_roles,
                        bypassed_as_admin: false,
                        bypassed_as_workspace_admin: false,
                        default_policy_applied: false,
                        trace,
                    });
                }
                Err(reason) => {
                    trace.push(AclRuleTrace {
                        rule_id: rule.id,
                        priority: rule.priority,
                        effect: rule.effect,
                        matched: false,
                        reason,
                    });
                }
            }
        }

        // 5. Fallback default policy (`ACL-13`, `ACL-14`).
        let default_allow = if principal.is_anonymous()
            && self.anonymous_policy == AnonymousPolicy::AllowReadUnlessDenied
            && mode == AccessMode::Read
        {
            true
        } else {
            index.default_allow && mode != AccessMode::Admin
        };

        let decision = if default_allow {
            AclDecision {
                allowed: true,
                catalog_mode: index.default_catalog_mode,
                matched_rule_id: None,
                row_filter: None,
                allowed_attributes: None,
                allowed_area: None,
                allowed_area_crs: None,
            }
        } else {
            AclDecision::deny(index.default_catalog_mode, None)
        };

        Ok(AclTestReport {
            cache_key_hash: compute_acl_cache_key(&decision),
            decision,
            effective_roles,
            bypassed_as_admin: false,
            bypassed_as_workspace_admin: false,
            default_policy_applied: true,
            trace,
        })
    }

    fn parse_cached_cql2(&self, raw: &str) -> GsResult<Expr> {
        let key = raw.trim().to_owned();
        if let Some(cached) = self.parsed_cql_cache.get(&key) {
            return Ok(cached.clone());
        }
        let parsed = if let Some(ref engine) = self.filter_engine {
            engine.parse(FilterDialect::Cql2Text, &key)?
        } else {
            parse_cql2_filter(&key)?
        };
        if self.parsed_cql_cache.len() >= MAX_PARSED_CQL_CACHE_ENTRIES {
            self.parsed_cql_cache.clear();
        }
        self.parsed_cql_cache.insert(key, parsed.clone());
        Ok(parsed)
    }
}

impl AclEngine for DefaultAclEngine {
    fn evaluate(
        &self,
        index: &CompiledAclIndex,
        ctx: &RequestContext,
        target: &AclTarget,
        mode: AccessMode,
    ) -> GsResult<AclDecision> {
        Ok(self
            .evaluate_with_explanation(index, ctx, target, mode)?
            .decision)
    }

    fn rewrite_vector_query(
        &self,
        decision: &AclDecision,
        query: &mut VectorQuery,
    ) -> GsResult<bool> {
        self.rewriter.rewrite_vector_query(decision, query)
    }

    fn rewrite_raster_plan(
        &self,
        decision: &AclDecision,
        plan: &mut RasterReadPlan,
    ) -> GsResult<bool> {
        self.rewriter.rewrite_raster_plan(decision, plan)
    }
}

/// Convert a denied [`AclDecision`] into the protocol-appropriate [`GsError`] based on [`CatalogMode`] (`ACL-05`).
///
/// - `CatalogMode::Hide` -> `404 NotFound` (pretend resource does not exist)
/// - `CatalogMode::Mixed` | `CatalogMode::Challenge` -> `401 Unauthorized` if anonymous, else `403 Forbidden`.
#[must_use]
pub fn decision_to_access_error(
    decision: &AclDecision,
    principal: &SecurityPrincipal,
    resource_name: &str,
) -> GsError {
    match decision.catalog_mode {
        CatalogMode::Hide => GsError::not_found("layer", resource_name),
        CatalogMode::Mixed | CatalogMode::Challenge => {
            if principal.is_anonymous() {
                GsError::Unauthorized {
                    message: format!("authentication required to access '{resource_name}'"),
                }
            } else {
                GsError::Forbidden {
                    message: format!("access denied to '{resource_name}'"),
                }
            }
        }
    }
}

/// Whether a layer should be advertised in `GetCapabilities` / `/collections` under [`CatalogMode`] (`ACL-05`).
#[must_use]
pub const fn visible_in_capabilities(decision: &AclDecision) -> bool {
    if decision.allowed {
        return true;
    }
    matches!(decision.catalog_mode, CatalogMode::Challenge)
}

/// Compute a deterministic SHA-256 policy hash for role/constraint-isolated tile caching (`TILE-18`).
///
/// Unrestricted allow decisions share a single canonical hash `"unrestricted"`, while decisions
/// carrying row filters, column whitelists, or spatial fences produce distinct cache partitions.
#[must_use]
pub fn compute_acl_cache_key(decision: &AclDecision) -> String {
    if !decision.allowed {
        return "denied".to_owned();
    }
    if decision.row_filter.is_none()
        && decision.allowed_attributes.is_none()
        && decision.allowed_area.is_none()
    {
        return "unrestricted".to_owned();
    }
    let mut hasher = Sha256::new();
    if let Some(json) = decision
        .row_filter
        .as_ref()
        .and_then(|expr| serde_json::to_string(expr).ok())
    {
        hasher.update(b"row:");
        hasher.update(json.as_bytes());
    }
    if let Some(ref attrs) = decision.allowed_attributes {
        let mut sorted = attrs.clone();
        sorted.sort();
        hasher.update(b"|cols:");
        hasher.update(sorted.join(",").as_bytes());
    }
    if let Some(ref area) = decision.allowed_area {
        hasher.update(b"|area:");
        hasher.update(to_wkt(area).as_bytes());
    }
    if let Some(ref crs) = decision.allowed_area_crs {
        hasher.update(b"|crs:");
        hasher.update(crs.as_auth_code().as_bytes());
    }
    hex::encode(hasher.finalize())
}

fn check_rule_match(
    rule: &AclRule,
    ctx: &RequestContext,
    effective_roles: &BTreeSet<String>,
    target: &AclTarget,
    mode: AccessMode,
) -> Result<(), String> {
    // Access mode match:
    // - Exact match always matches (keeps Read & Write row/col rules cleanly separated).
    // - A `Deny` on `Read` also blocks `Write`/`Admin` unless overridden by higher priority.
    // - An `Allow` on `Admin` covers `Admin` (and `Write`/`Read` if no more specific rule exists).
    let mode_matches = rule.access_mode == mode
        || (rule.effect == AclEffect::Deny && rule.access_mode == AccessMode::Read)
        || (rule.effect == AclEffect::Allow && rule.access_mode == AccessMode::Admin);
    if !mode_matches {
        return Err(format!(
            "access_mode mismatch (rule={:?}, request={:?})",
            rule.access_mode, mode
        ));
    }

    if let Some(user_pat) = rule
        .user_match
        .as_deref()
        .filter(|pat| !wildcard_match_ci(pat, &ctx.principal.username))
    {
        return Err(format!(
            "user mismatch (rule='{user_pat}', caller='{}')",
            ctx.principal.username
        ));
    }

    if let Some(role_pat) = rule
        .role_match
        .as_deref()
        .filter(|&pat| pat != "*" && !effective_roles.iter().any(|r| wildcard_match_ci(pat, r)))
    {
        return Err(format!("role mismatch (rule='{role_pat}')"));
    }

    if let Some(cidr) = rule.ip_range {
        let ip = normalize_ip(ctx.client_ip);
        if !cidr.contains(&ip) {
            return Err(format!("ip_range mismatch (rule='{cidr}', client='{ip}')"));
        }
    }

    if let Some(svc_pat) = rule
        .service_match
        .as_deref()
        .filter(|pat| !wildcard_match_ci(pat, &target.service))
    {
        return Err(format!(
            "service mismatch (rule='{svc_pat}', target='{}')",
            target.service
        ));
    }

    if let Some(op_pat) = rule
        .operation_match
        .as_deref()
        .filter(|pat| !wildcard_match_ci(pat, &target.operation))
    {
        return Err(format!(
            "operation mismatch (rule='{op_pat}', target='{}')",
            target.operation
        ));
    }

    if let Some(ws_pat) = rule
        .workspace_match
        .as_deref()
        .filter(|pat| !wildcard_match_ci(pat, &target.workspace))
    {
        return Err(format!(
            "workspace mismatch (rule='{ws_pat}', target='{}')",
            target.workspace
        ));
    }

    if let Some(layer_pat) = rule
        .layer_match
        .as_deref()
        .filter(|pat| !wildcard_match_ci(pat, &target.layer))
    {
        return Err(format!(
            "layer mismatch (rule='{layer_pat}', target='{}')",
            target.layer
        ));
    }

    Ok(())
}

fn normalize_ip(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip {
        std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => std::net::IpAddr::V4(v4),
            None => std::net::IpAddr::V6(v6),
        },
        other => other,
    }
}

fn wildcard_match_ci(pattern: &str, candidate: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = candidate.to_ascii_lowercase().chars().collect();
    let mut dp = vec![false; p.len() + 1];
    dp[0] = true;
    for (j, &ch) in p.iter().enumerate() {
        if ch == '*' {
            dp[j + 1] = dp[j];
        }
    }
    for &tc in &t {
        let mut next = vec![false; p.len() + 1];
        for (j, &pc) in p.iter().enumerate() {
            next[j + 1] = match pc {
                '*' => next[j] || dp[j + 1],
                '?' => dp[j],
                c => dp[j] && c == tc,
            };
        }
        dp = next;
    }
    dp[p.len()]
}

fn path_matches(pattern: &str, path: &str) -> bool {
    let pat = pattern.trim_end_matches('/');
    let p = path.trim_end_matches('/');
    if let Some(prefix) = pat.strip_suffix("/**") {
        p == prefix || p.starts_with(&format!("{prefix}/"))
    } else if let Some(prefix) = pat.strip_suffix("/*") {
        if let Some(rest) = p.strip_prefix(&format!("{prefix}/")) {
            !rest.is_empty() && !rest.contains('/')
        } else {
            false
        }
    } else {
        wildcard_match_ci(pat, p)
    }
}
