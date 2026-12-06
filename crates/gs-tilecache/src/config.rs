//! Tile layer configuration, parameter filter whitelists, cache key hashing,
//! and ACL-aware role partitioning / bypass rules (`TILE-03`, `TILE-04`, `TILE-05`, `TILE-18`).

use gs_kernel::{GsError, GsResult, LayerId, RequestContext};
use gs_render::RenderFormat;
use gs_security::{AclDecision, CatalogMode};
use gs_store_api::TileCoord;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Standard whitelisted cacheable parameter names (`TILE-04`).
pub const STANDARD_FILTER_PARAMS: &[&str] = &[
    "STYLES",
    "TIME",
    "ELEVATION",
    "CQL_FILTER",
    "ENV",
];

/// Cache key uniquely identifying one rendered tile (`TILE-05`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TileCacheKey {
    pub layer_id: LayerId,
    pub style_name: String,
    pub gridset_name: String,
    pub coord: TileCoord,
    pub format: RenderFormat,
    /// Deterministic hash of whitelisted parameter filters + ACL role partition (`TILE-04`, `TILE-18`).
    pub params_hash: String,
}

impl TileCacheKey {
    /// Construct a new [`TileCacheKey`].
    #[must_use]
    pub fn new(
        layer_id: LayerId,
        style_name: impl Into<String>,
        gridset_name: impl Into<String>,
        coord: TileCoord,
        format: RenderFormat,
        params_hash: impl Into<String>,
    ) -> Self {
        Self {
            layer_id,
            style_name: style_name.into(),
            gridset_name: gridset_name.into(),
            coord,
            format,
            params_hash: params_hash.into(),
        }
    }

    /// Return a copy of this key with a different tile coordinate (used when slicing metatiles).
    #[must_use]
    pub fn with_coord(&self, coord: TileCoord) -> Self {
        Self {
            layer_id: self.layer_id,
            style_name: self.style_name.clone(),
            gridset_name: self.gridset_name.clone(),
            coord,
            format: self.format,
            params_hash: self.params_hash.clone(),
        }
    }
}

/// Per-layer tile cache configuration (`TILE-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileLayerConfig {
    pub enabled: bool,
    pub gridsets: Vec<String>,
    pub formats: Vec<RenderFormat>,
    pub meta_tile_width: u32,
    pub meta_tile_height: u32,
    pub gutter_px: u32,
    pub ttl_seconds: Option<u64>,
    pub parameter_filters: BTreeMap<String, Vec<String>>,
}

impl Default for TileLayerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            gridsets: vec!["WebMercatorQuad".to_owned(), "WorldCRS84Quad".to_owned()],
            formats: vec![RenderFormat::Png, RenderFormat::Mvt],
            meta_tile_width: 3,
            meta_tile_height: 3,
            gutter_px: 0,
            ttl_seconds: None,
            parameter_filters: BTreeMap::new(),
        }
    }
}

impl TileLayerConfig {
    /// Returns true if the specified `gridset_name` is configured for this layer.
    #[must_use]
    pub fn supports_gridset(&self, gridset_name: &str) -> bool {
        self.gridsets.iter().any(|g| g == gridset_name)
    }

    /// Returns true if the specified [`RenderFormat`] is configured for this layer.
    #[must_use]
    pub fn supports_format(&self, format: RenderFormat) -> bool {
        self.formats.contains(&format)
    }

    /// Convert `self.parameter_filters` into a structured [`ParameterFilterSet`].
    #[must_use]
    pub fn to_parameter_filter_set(&self) -> ParameterFilterSet {
        ParameterFilterSet::from_whitelist_map(&self.parameter_filters)
    }

    /// Effective metatile dimensions for a given output format.
    ///
    /// Vector tiles (`Mvt`) and non-pixel formats (`Svg`, `GeoTiff`) are rendered 1x1 without gutter
    /// because they cannot be pixel-sliced from a raster metatile canvas.
    #[must_use]
    pub fn effective_metatile_for_format(&self, format: RenderFormat) -> (u32, u32, u32) {
        match format {
            RenderFormat::Mvt | RenderFormat::Svg | RenderFormat::GeoTiff => (1, 1, 0),
            _ => (
                self.meta_tile_width.max(1),
                self.meta_tile_height.max(1),
                self.gutter_px,
            ),
        }
    }
}

/// Validation rule for a single cacheable request parameter (`TILE-04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ParameterFilterRule {
    /// Exact whitelist of permitted string values.
    StringList {
        values: Vec<String>,
        #[serde(default)]
        default_value: Option<String>,
        #[serde(default = "default_true")]
        case_sensitive: bool,
    },
    /// Regular expression validator (capped to prevent ReDoS; compiled via Rust `regex` linear-time DFA).
    Regex {
        pattern: String,
        #[serde(default)]
        default_value: Option<String>,
    },
    /// Inclusive numeric range (useful for `ELEVATION` or numeric `ENV` values).
    FloatRange {
        min: f64,
        max: f64,
        #[serde(default)]
        default_value: Option<f64>,
    },
    /// Explicit opt-in wildcard accepting any non-empty value (not enabled by default).
    Any {
        #[serde(default)]
        default_value: Option<String>,
    },
}

const fn default_true() -> bool {
    true
}

impl ParameterFilterRule {
    /// Validate and canonicalize an incoming parameter value.
    pub fn validate(&self, param_name: &str, raw_value: &str) -> GsResult<String> {
        let trimmed = raw_value.trim();
        match self {
            Self::StringList {
                values,
                case_sensitive,
                ..
            } => {
                if values.iter().any(|allowed| {
                    if *case_sensitive {
                        allowed == trimmed
                    } else {
                        allowed.eq_ignore_ascii_case(trimmed)
                    }
                }) {
                    if *case_sensitive {
                        Ok(trimmed.to_owned())
                    } else {
                        // Normalize to the canonical configured spelling.
                        Ok(values
                            .iter()
                            .find(|v| v.eq_ignore_ascii_case(trimmed))
                            .cloned()
                            .unwrap_or_else(|| trimmed.to_owned()))
                    }
                } else {
                    Err(GsError::invalid_param(
                        param_name,
                        format!("value '{trimmed}' is not in parameter filter whitelist"),
                    ))
                }
            }
            Self::Regex { pattern, .. } => {
                let re = Regex::new(pattern).map_err(|e| {
                    GsError::Config {
                        message: format!(
                            "invalid regex '{pattern}' in parameter filter '{param_name}': {e}"
                        ),
                    }
                })?;
                if re.is_match(trimmed) {
                    Ok(trimmed.to_owned())
                } else {
                    Err(GsError::invalid_param(
                        param_name,
                        format!("value '{trimmed}' does not match parameter filter regex"),
                    ))
                }
            }
            Self::FloatRange { min, max, .. } => {
                let parsed: f64 = trimmed.parse().map_err(|_| {
                    GsError::invalid_param(
                        param_name,
                        format!("value '{trimmed}' is not a valid number"),
                    )
                })?;
                if !parsed.is_finite() || parsed < *min || parsed > *max {
                    return Err(GsError::invalid_param(
                        param_name,
                        format!("value {parsed} outside allowed range [{min}, {max}]"),
                    ));
                }
                Ok(format!("{parsed:.6}"))
            }
            Self::Any { .. } => Ok(trimmed.to_owned()),
        }
    }

    /// Default value configured for this rule, if any.
    #[must_use]
    pub fn default_value(&self) -> Option<String> {
        match self {
            Self::StringList { default_value, .. }
            | Self::Regex { default_value, .. }
            | Self::Any { default_value } => default_value.clone(),
            Self::FloatRange { default_value, .. } => default_value.map(|v| format!("{v:.6}")),
        }
    }
}

/// Policy when an incoming request supplies a parameter not present in the whitelist (`TILE-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmatchedParamPolicy {
    /// Bypass the tile cache and render dynamically (safe default against cache explosion).
    #[default]
    BypassCache,
    /// Reject the request with `InvalidParameter`.
    Reject,
    /// Ignore unlisted parameters and still serve from cache.
    Ignore,
}

/// Result of evaluating request parameters against a [`ParameterFilterSet`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParameterEvalResult {
    /// Request is cacheable using these canonicalized parameter pairs.
    Cacheable(BTreeMap<String, String>),
    /// Request must bypass the tile cache (e.g. unwhitelisted `CQL_FILTER` or `ENV`).
    BypassCache { reason: String },
}

/// Whitelist filter set for `STYLES`, `TIME`, `ELEVATION`, `CQL_FILTER`, `ENV`, and custom `DIM_*` (`TILE-04`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ParameterFilterSet {
    pub rules: BTreeMap<String, ParameterFilterRule>,
    pub unmatched_policy: UnmatchedParamPolicy,
}

impl ParameterFilterSet {
    /// Build a [`ParameterFilterSet`] from [`TileLayerConfig::parameter_filters`].
    ///
    /// Keys are normalized to uppercase. Special value `"*"` in a key's value list maps to
    /// [`ParameterFilterRule::Any`]; prefix `"regex:"` maps to [`ParameterFilterRule::Regex`].
    #[must_use]
    pub fn from_whitelist_map(map: &BTreeMap<String, Vec<String>>) -> Self {
        let mut rules = BTreeMap::new();
        for (k, vals) in map {
            let key = k.trim().to_ascii_uppercase();
            let rule = if vals.len() == 1 && vals[0] == "*" {
                ParameterFilterRule::Any {
                    default_value: None,
                }
            } else if let Some(pat) = (vals.len() == 1)
                .then(|| vals[0].strip_prefix("regex:"))
                .flatten()
            {
                ParameterFilterRule::Regex {
                    pattern: pat.to_owned(),
                    default_value: None,
                }
            } else {
                ParameterFilterRule::StringList {
                    values: vals.clone(),
                    default_value: vals.first().cloned(),
                    case_sensitive: true,
                }
            };
            rules.insert(key, rule);
        }
        Self {
            rules,
            unmatched_policy: UnmatchedParamPolicy::BypassCache,
        }
    }

    /// Add or replace a filter rule for `param_name` (case-insensitive, stored uppercase).
    #[must_use]
    pub fn with_rule(mut self, param_name: impl Into<String>, rule: ParameterFilterRule) -> Self {
        self.rules
            .insert(param_name.into().trim().to_ascii_uppercase(), rule);
        self
    }

    /// Set behavior for incoming parameters that do not match the whitelist.
    #[must_use]
    pub const fn with_unmatched_policy(mut self, policy: UnmatchedParamPolicy) -> Self {
        self.unmatched_policy = policy;
        self
    }

    /// Evaluate incoming request parameters (`STYLES`, `TIME`, `ELEVATION`, `CQL_FILTER`, `ENV`, `DIM_*`).
    pub fn evaluate(&self, raw_params: &BTreeMap<String, String>) -> GsResult<ParameterEvalResult> {
        let mut canonical = BTreeMap::new();

        for (raw_key, raw_val) in raw_params {
            let key = raw_key.trim().to_ascii_uppercase();
            let val = raw_val.trim();
            if val.is_empty() {
                continue;
            }
            if let Some(rule) = self.rules.get(&key) {
                match rule.validate(&key, val) {
                    Ok(norm) => {
                        canonical.insert(key, norm);
                    }
                    Err(err) => match self.unmatched_policy {
                        UnmatchedParamPolicy::BypassCache => {
                            return Ok(ParameterEvalResult::BypassCache {
                                reason: format!("parameter '{key}' value '{val}' not whitelisted"),
                            });
                        }
                        UnmatchedParamPolicy::Reject => return Err(err),
                        UnmatchedParamPolicy::Ignore => {}
                    },
                }
            } else if is_cache_sensitive_param(&key) {
                match self.unmatched_policy {
                    UnmatchedParamPolicy::BypassCache => {
                        return Ok(ParameterEvalResult::BypassCache {
                            reason: format!("parameter '{key}' is not configured in filter whitelist"),
                        });
                    }
                    UnmatchedParamPolicy::Reject => {
                        return Err(GsError::invalid_param(
                            key,
                            "parameter is not allowed by tile cache parameter filters",
                        ));
                    }
                    UnmatchedParamPolicy::Ignore => {}
                }
            }
        }

        // Fill configured defaults for omitted parameters so canonical hash is stable.
        for (key, rule) in &self.rules {
            if !canonical.contains_key(key) {
                if let Some(def) = rule.default_value() {
                    canonical.insert(key.clone(), def);
                }
            }
        }

        Ok(ParameterEvalResult::Cacheable(canonical))
    }
}

fn is_cache_sensitive_param(upper_key: &str) -> bool {
    STANDARD_FILTER_PARAMS.contains(&upper_key) || upper_key.starts_with("DIM_")
}

/// Strategy governing how spatial/row/column ACL rules interact with the tile cache (`TILE-18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AclCacheStrategy {
    /// Bypass cache completely whenever a layer has row-level CQL2, spatial fence, or attribute rules;
    /// share public cache when unrestricted allow applies.
    #[default]
    BypassOnFiltered,
    /// Partition cache keys by canonical sorted caller role set (plus matched rule ID) when ACL
    /// filtering applies, while bypassing for user-specific/dynamic-attribute rules.
    RolePartitioned,
    /// Always bypass cache for any authenticated non-anonymous request with ACL evaluation.
    AlwaysBypass,
}

/// Configuration for ACL-aware cache key partitioning (`TILE-18`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AclCacheConfig {
    pub strategy: AclCacheStrategy,
    /// If true, even unrestricted layers partition cache keys by caller role set.
    pub always_partition_by_role: bool,
}

impl Default for AclCacheConfig {
    fn default() -> Self {
        Self {
            strategy: AclCacheStrategy::RolePartitioned,
            always_partition_by_role: false,
        }
    }
}

/// Outcome of resolving ACL policy for a tile cache lookup (`TILE-18`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AclCacheResolution {
    /// Tile may be read/written from the shared public cache partition.
    Public,
    /// Tile is isolated inside a role-scoped cache partition identifier.
    RolePartition { partition_id: String },
    /// Tile MUST NOT be read from or written into shared L1/L2 tile caches; render directly.
    BypassCache { reason: String },
}

/// Evaluate how an [`AclDecision`] governs tile caching for `ctx` (`TILE-18`).
///
/// - Denied callers immediately receive `NotFound` (`CatalogMode::Hide`) or `Forbidden`/`Unauthorized`
///   (`CatalogMode::Challenge` / `CatalogMode::Mixed`).
/// - Layers with row filters (`cql2_filter`), spatial fences (`allowed_area`), or column masks
///   (`allowed_attributes`) NEVER share the public cache partition: they are either partitioned by
///   sorted principal roles + matched rule ID or bypassed completely depending on `config`.
pub fn resolve_acl_cache_policy(
    decision: &AclDecision,
    ctx: &RequestContext,
    config: &AclCacheConfig,
) -> GsResult<AclCacheResolution> {
    if !decision.allowed {
        return Err(match decision.catalog_mode {
            CatalogMode::Hide => GsError::not_found("layer", "hidden or unavailable"),
            CatalogMode::Mixed | CatalogMode::Challenge => {
                if ctx.principal.is_anonymous() {
                    GsError::Unauthorized {
                        message: "authentication required to access tile layer".to_owned(),
                    }
                } else {
                    GsError::Forbidden {
                        message: "caller lacks read permission for tile layer".to_owned(),
                    }
                }
            }
        });
    }

    if config.strategy == AclCacheStrategy::AlwaysBypass {
        return Ok(AclCacheResolution::BypassCache {
            reason: "ACL cache strategy set to always_bypass".to_owned(),
        });
    }

    let has_fine_grained_filter = decision.row_filter.is_some()
        || decision.allowed_area.is_some()
        || decision.allowed_attributes.is_some();

    if has_fine_grained_filter {
        match config.strategy {
            AclCacheStrategy::BypassOnFiltered | AclCacheStrategy::AlwaysBypass => {
                return Ok(AclCacheResolution::BypassCache {
                    reason: "layer has ACL row filter, spatial fence, or attribute mask".to_owned(),
                });
            }
            AclCacheStrategy::RolePartitioned => {
                // If the principal has user-specific attributes or no roles, bypass to avoid leaking
                // user-scoped filter results across principals.
                if !ctx.principal.attributes.is_empty() || ctx.principal.roles.is_empty() {
                    return Ok(AclCacheResolution::BypassCache {
                        reason:
                            "principal carries user-specific attributes or empty roles; bypassing shared cache"
                                .to_owned(),
                    });
                }
                let partition_id = compute_role_partition_id(ctx, decision);
                return Ok(AclCacheResolution::RolePartition { partition_id });
            }
        }
    }

    if config.always_partition_by_role {
        let partition_id = compute_role_partition_id(ctx, decision);
        return Ok(AclCacheResolution::RolePartition { partition_id });
    }

    Ok(AclCacheResolution::Public)
}

/// Compute a deterministic role-partition token from sorted principal roles and matched ACL rule ID.
#[must_use]
pub fn compute_role_partition_id(ctx: &RequestContext, decision: &AclDecision) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"acl-role-partition-v1:");
    for role in &ctx.principal.roles {
        hasher.update(role.as_bytes());
        hasher.update(b"\x1f");
    }
    if let Some(rule_id) = decision.matched_rule_id {
        hasher.update(b"rule:");
        hasher.update(rule_id.as_uuid().as_bytes());
    }
    if decision.row_filter.is_some() {
        hasher.update(b":row");
    }
    if decision.allowed_area.is_some() {
        hasher.update(b":fence");
    }
    if let Some(attrs) = &decision.allowed_attributes {
        hasher.update(b":attrs:");
        let mut sorted = attrs.clone();
        sorted.sort();
        for a in sorted {
            hasher.update(a.as_bytes());
            hasher.update(b",");
        }
    }
    let hex_digest = hex::encode(hasher.finalize());
    format!("role_{}", &hex_digest[..24])
}

/// Compute a deterministic 32-char lowercase hex hash for canonicalized parameters + optional ACL partition (`TILE-05`).
#[must_use]
pub fn compute_params_hash(
    canonical_params: &BTreeMap<String, String>,
    acl_partition: Option<&str>,
) -> String {
    if canonical_params.is_empty() && acl_partition.is_none() {
        return "default".to_owned();
    }
    let mut hasher = Sha256::new();
    hasher.update(b"gs-tile-params-v1:");
    if let Some(part) = acl_partition {
        hasher.update(b"acl=");
        hasher.update(part.as_bytes());
        hasher.update(b"\x1e");
    }
    for (k, v) in canonical_params {
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
        hasher.update(b"\x1e");
    }
    let digest = hex::encode(hasher.finalize());
    digest[..32].to_owned()
}
