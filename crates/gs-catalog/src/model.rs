//! Clean-room Catalog Domain Model (`CAT-01`..`CAT-19`, `CAT-26`, `CAT-30`, `CFG-10`).
//!
//! Covers Workspaces, 1:1 Namespaces, Stores, Resources (FeatureType / Coverage / Tile /
//! WMSLayer / WMTSLayer), Layers, LayerGroups (all 5 modes), Styles & version history,
//! ServiceConfigs, GlobalSettings, InternationalString, Dimensions, SQL Views, ETag/OCC,
//! Changelog entries, and Cluster node metadata.

use chrono::{DateTime, Utc};
use gs_crs::CrsRef;
use gs_kernel::{
    BBox2D, ChangeOp, GsError, GsResult, LayerGroupId, LayerId, ResourceId, RoleId, StoreId,
    StyleId, UserId, WorkspaceId,
};
use gs_store_api::{DimensionDomain, FeatureSchema, FieldDef, FieldType, StoreKind};
use gs_style::{StyleFormat, StyleIR};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Projection reconciliation strategy between native and declared SRS (`CAT-09`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProjectionPolicy {
    #[default]
    ForceDeclared,
    ReprojectToDeclared,
    KeepNative,
}

impl ProjectionPolicy {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ForceDeclared => "FORCE_DECLARED",
            Self::ReprojectToDeclared => "REPROJECT_TO_DECLARED",
            Self::KeepNative => "KEEP_NATIVE",
        }
    }

    pub fn parse(raw: &str) -> GsResult<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "FORCE_DECLARED" => Ok(Self::ForceDeclared),
            "REPROJECT_TO_DECLARED" => Ok(Self::ReprojectToDeclared),
            "KEEP_NATIVE" => Ok(Self::KeepNative),
            other => Err(GsError::Validation {
                message: format!("unknown projection policy '{other}'"),
                locator: Some("projection_policy".to_owned()),
            }),
        }
    }
}

/// Resource sub-kind (`CAT-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResourceKind {
    Vector,
    Raster,
    Tile,
    WmsLayer,
    WmtsLayer,
}

impl ResourceKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vector => "VECTOR",
            Self::Raster => "RASTER",
            Self::Tile => "TILE",
            Self::WmsLayer => "WMS_LAYER",
            Self::WmtsLayer => "WMTS_LAYER",
        }
    }

    pub fn parse(raw: &str) -> GsResult<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "VECTOR" | "FEATURE_TYPE" | "FEATURETYPE" => Ok(Self::Vector),
            "RASTER" | "COVERAGE" => Ok(Self::Raster),
            "TILE" | "TILE_RESOURCE" => Ok(Self::Tile),
            "WMS_LAYER" | "WMSLAYER" => Ok(Self::WmsLayer),
            "WMTS_LAYER" | "WMTSLAYER" => Ok(Self::WmtsLayer),
            other => Err(GsError::Validation {
                message: format!("unknown resource kind '{other}'"),
                locator: Some("kind".to_owned()),
            }),
        }
    }
}

/// LayerGroup publishing semantics (`CAT-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LayerGroupMode {
    /// Advertised as a single flat layer; child layers remain individually queryable.
    #[default]
    Single,
    /// Advertised as a single opaque layer; child layers are hidden from Capabilities.
    Opaque,
    /// Advertised as a named parent tree node whose children are also exposed.
    Named,
    /// Advertised as an unnamed container tree node (children exposed, group itself not directly requestable).
    Container,
    /// Earth Observation composite with a designated root coverage band layer + supplementary layers.
    EarthObservation,
}

impl LayerGroupMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "SINGLE",
            Self::Opaque => "OPAQUE",
            Self::Named => "NAMED",
            Self::Container => "CONTAINER",
            Self::EarthObservation => "EARTH_OBSERVATION",
        }
    }

    pub fn parse(raw: &str) -> GsResult<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "SINGLE" => Ok(Self::Single),
            "OPAQUE" => Ok(Self::Opaque),
            "NAMED" => Ok(Self::Named),
            "CONTAINER" => Ok(Self::Container),
            "EARTH_OBSERVATION" | "EO" => Ok(Self::EarthObservation),
            other => Err(GsError::Validation {
                message: format!("unknown layer group mode '{other}'"),
                locator: Some("mode".to_owned()),
            }),
        }
    }

    /// Returns `true` if clients may request this layer group directly by name in WMS GetMap.
    #[must_use]
    pub const fn is_directly_renderable(self) -> bool {
        !matches!(self, Self::Container)
    }

    /// Returns `true` if child layers remain hidden from Capabilities under this mode.
    #[must_use]
    pub const fn hides_children_in_capabilities(self) -> bool {
        matches!(self, Self::Opaque)
    }
}

/// Multi-language text value supporting BCP-47 locale resolution (`CAT-13`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InternationalString {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub localized: BTreeMap<String, String>,
}

impl InternationalString {
    /// Construct from an optional default text with no localized variants.
    #[must_use]
    pub fn from_default(text: impl Into<String>) -> Self {
        Self {
            default: Some(text.into()),
            localized: BTreeMap::new(),
        }
    }

    /// Insert or update a localized value for a BCP-47 language tag (e.g. `zh-CN`, `en-US`).
    pub fn insert(&mut self, locale: impl Into<String>, value: impl Into<String>) {
        self.localized.insert(locale.into(), value.into());
    }

    /// Returns `true` when neither default nor any localized translation is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.default.as_deref().is_none_or(str::is_empty) && self.localized.is_empty()
    }

    /// Resolve the best-matching string for an optional `Accept-Language` or locale tag.
    ///
    /// Resolution order:
    /// 1. Exact case-insensitive tag match (e.g. `zh-CN`)
    /// 2. Primary language subtag match (e.g. `zh` when `zh-CN` was requested)
    /// 3. Default text
    /// 4. First available localized entry
    #[must_use]
    pub fn resolve(&self, locale: Option<&str>) -> Option<&str> {
        if let Some(raw_locale) = locale {
            for candidate in raw_locale.split(',') {
                let tag = candidate.split(';').next().unwrap_or("").trim();
                if tag.is_empty() || tag == "*" {
                    continue;
                }
                if let Some((_, val)) = self
                    .localized
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(tag))
                {
                    return Some(val.as_str());
                }
                let primary = tag.split(['-', '_']).next().unwrap_or(tag);
                if let Some((_, val)) = self.localized.iter().find(|(k, _)| {
                    k.eq_ignore_ascii_case(primary)
                        || k.split(['-', '_'])
                            .next()
                            .is_some_and(|p| p.eq_ignore_ascii_case(primary))
                }) {
                    return Some(val.as_str());
                }
            }
        }
        self.default
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.localized.values().next().map(String::as_str))
    }

    /// Collect all non-empty text variants (for full-text search indexing).
    #[must_use]
    pub fn all_values(&self) -> Vec<&str> {
        let mut out = Vec::new();
        if let Some(d) = self.default.as_deref().filter(|s| !s.is_empty()) {
            out.push(d);
        }
        for v in self.localized.values() {
            if !v.is_empty() {
                out.push(v.as_str());
            }
        }
        out
    }
}

/// 1:1 XML Namespace binding associated with a [`WorkspaceInfo`] (`CAT-01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamespaceInfo {
    pub workspace_id: WorkspaceId,
    pub prefix: String,
    pub uri: String,
    pub is_default: bool,
    pub isolated: bool,
}

/// Catalog Workspace / Namespace binding (`CAT-01`, `CAT-16`, `CAT-17`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: WorkspaceId,
    pub name: String,
    pub namespace_uri: String,
    pub is_default: bool,
    pub isolated: bool,
    pub settings: Value,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

impl WorkspaceInfo {
    /// Construct a new workspace with sensible defaults and a fresh UUID v7 ID.
    #[must_use]
    pub fn new(name: impl Into<String>, namespace_uri: impl Into<String>) -> Self {
        Self {
            id: WorkspaceId::new(),
            name: name.into(),
            namespace_uri: namespace_uri.into(),
            is_default: false,
            isolated: false,
            settings: Value::Object(serde_json::Map::new()),
            version: 1,
            updated_at: Utc::now(),
        }
    }

    /// Derive the 1:1 [`NamespaceInfo`] bound to this workspace (`CAT-01`).
    #[must_use]
    pub fn namespace(&self) -> NamespaceInfo {
        NamespaceInfo {
            workspace_id: self.id,
            prefix: self.name.clone(),
            uri: self.namespace_uri.clone(),
            is_default: self.is_default,
            isolated: self.isolated,
        }
    }

    /// Compute the deterministic HTTP ETag for optimistic concurrency (`CAT-26`).
    #[must_use]
    pub fn etag(&self) -> String {
        compute_etag("workspace", &self.id.to_string(), self.version)
    }
}

/// Configured Data Store metadata (`CAT-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreInfo {
    pub id: StoreId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub store_type: String,
    pub kind: StoreKind,
    pub enabled: bool,
    /// Decrypted in memory only when opened; persisted encrypted via AES-256-GCM.
    pub connection_params: Value,
    pub description: Option<String>,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

impl StoreInfo {
    /// Construct a new enabled data store with a fresh UUID v7 ID.
    #[must_use]
    pub fn new(
        workspace_id: WorkspaceId,
        name: impl Into<String>,
        store_type: impl Into<String>,
        kind: StoreKind,
        connection_params: Value,
    ) -> Self {
        Self {
            id: StoreId::new(),
            workspace_id,
            name: name.into(),
            store_type: store_type.into(),
            kind,
            enabled: true,
            connection_params,
            description: None,
            version: 1,
            updated_at: Utc::now(),
        }
    }

    /// Compute deterministic HTTP ETag (`CAT-26`).
    #[must_use]
    pub fn etag(&self) -> String {
        compute_etag("store", &self.id.to_string(), self.version)
    }
}

/// Per-attribute schema customization on a vector [`ResourceInfo`] (`CAT-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributeOverride {
    /// Original column / attribute name in the underlying store.
    pub native_name: String,
    /// Optional renamed public attribute name exposed in WFS/OGC API/GetFeatureInfo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposed_name: Option<String>,
    /// Human-readable display alias (UI / HTML templates).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Hide attribute completely from external queries & DescribeFeatureType.
    #[serde(default)]
    pub hidden: bool,
    /// Optional overridden logical [`FieldType`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_override: Option<FieldType>,
    /// Optional nullability override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nullable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl AttributeOverride {
    /// Effective external attribute name after applying rename if configured.
    #[must_use]
    pub fn public_name(&self) -> &str {
        self.exposed_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(self.native_name.as_str())
    }
}

/// Apply [`AttributeOverride`] rules onto a native [`FeatureSchema`] (`CAT-08`).
#[must_use]
pub fn apply_attribute_overrides(
    native: &FeatureSchema,
    overrides: &[AttributeOverride],
) -> FeatureSchema {
    if overrides.is_empty() {
        return native.clone();
    }
    let override_map: BTreeMap<&str, &AttributeOverride> = overrides
        .iter()
        .map(|o| (o.native_name.as_str(), o))
        .collect();

    let mut fields: Vec<FieldDef> = Vec::with_capacity(native.fields.len());
    let mut geometry_column = native.geometry_column.clone();
    let mut geometry_type = native.geometry_type;
    let mut primary_key = native.primary_key.clone();

    for f in &native.fields {
        if let Some(ov) = override_map.get(f.name.as_str()) {
            if ov.hidden {
                if geometry_column.as_deref() == Some(f.name.as_str()) {
                    geometry_column = None;
                    geometry_type = None;
                }
                if primary_key.as_deref() == Some(f.name.as_str()) {
                    primary_key = None;
                }
                continue;
            }
            let mut updated = f.clone();
            let new_name = ov.public_name().to_owned();
            if new_name != f.name {
                if geometry_column.as_deref() == Some(f.name.as_str()) {
                    geometry_column = Some(new_name.clone());
                }
                if primary_key.as_deref() == Some(f.name.as_str()) {
                    primary_key = Some(new_name.clone());
                }
                updated.name = new_name;
            }
            if let Some(t) = &ov.type_override {
                if geometry_column.as_deref() == Some(updated.name.as_str()) {
                    geometry_type = match t {
                        FieldType::Geometry { geometry_type: gt } => Some(*gt),
                        _ => None,
                    };
                }
                updated.field_type = t.clone();
            }
            if let Some(nullable) = ov.nullable {
                updated.nullable = nullable;
            }
            fields.push(updated);
        } else {
            fields.push(f.clone());
        }
    }

    FeatureSchema {
        native_name: native.native_name.clone(),
        primary_key,
        geometry_column,
        geometry_type,
        native_crs: native.native_crs.clone(),
        fields,
    }
}

/// Default value selection strategy for TIME / ELEVATION / custom dimensions (`CAT-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "strategy", rename_all = "snake_case")]
pub enum DimensionDefaultStrategy {
    #[default]
    Minimum,
    Maximum,
    NearestReference {
        reference: String,
    },
    FixedValue {
        value: String,
    },
    First,
    Last,
}

/// Presentation format advertised in OGC Capabilities for a dimension (`CAT-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DimensionPresentation {
    #[default]
    List,
    DiscreteInterval {
        resolution: String,
    },
    ContinuousInterval,
}

/// Rich dimension configuration for TIME, ELEVATION, or custom `DIM_*` axes (`CAT-11`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionConfig {
    pub name: String,
    pub enabled: bool,
    /// Primary backing attribute or granule column name.
    pub attribute: Option<String>,
    /// Optional end attribute for interval-valued records.
    pub end_attribute: Option<String>,
    pub presentation: DimensionPresentation,
    pub default_strategy: DimensionDefaultStrategy,
    pub nearest_match: bool,
    pub raw_nearest_match: bool,
    pub domain: DimensionDomain,
}

/// External metadata link (ISO 19115 / FGDC / TC211) advertised in Capabilities (`CAT-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataLink {
    /// Metadata standard type (e.g. `"ISO19115:2003"`, `"TC211"`).
    pub link_type: String,
    /// MIME media type (e.g. `"application/xml"`, `"text/html"`).
    pub mime_type: String,
    pub url: String,
}

/// Direct raw data link advertised in WMS Capabilities (`CAT-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataLink {
    pub mime_type: String,
    pub url: String,
}

/// Attribution / copyright metadata for a layer (`CAT-12`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerAttribution {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_height: Option<u32>,
}

/// WMS 1.3.0 / INSPIRE AuthorityURL declaration (`CAT-14`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorityUrl {
    pub name: String,
    pub href: String,
}

/// WMS 1.3.0 / INSPIRE Identifier bound to an [`AuthorityUrl`] (`CAT-14`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerIdentifier {
    pub authority: String,
    pub identifier: String,
}

/// SQL view parameter validation rule (`CAT-30`, `SEC-10`, `R16`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlViewParam {
    pub name: String,
    pub default_value: String,
    pub validation_regex: String,
}

impl SqlViewParam {
    /// Compile the full-string anchored validation regex (`^(?:<pattern>)$`) so partial
    /// matches can never slip SQL injection payloads past the validator (`R16`).
    pub fn compile_anchored_regex(&self) -> GsResult<Regex> {
        let trimmed = self.validation_regex.trim();
        if trimmed.is_empty() {
            return Err(GsError::Validation {
                message: format!(
                    "SQL view parameter '{}' must declare a non-empty validation_regex",
                    self.name
                ),
                locator: Some("sql_view.params".to_owned()),
            });
        }
        let anchored = format!("^(?:{trimmed})$");
        Regex::new(&anchored).map_err(|e| GsError::Validation {
            message: format!(
                "invalid validation_regex '{}' for SQL view parameter '{}': {e}",
                self.validation_regex, self.name
            ),
            locator: Some("sql_view.params".to_owned()),
        })
    }

    /// Validate a candidate runtime value against this parameter's anchored regex.
    pub fn validate_value(&self, value: &str) -> GsResult<()> {
        let re = self.compile_anchored_regex()?;
        if !re.is_match(value) {
            return Err(GsError::Validation {
                message: format!(
                    "SQL view parameter '{}' value failed regex validation",
                    self.name
                ),
                locator: Some(format!("viewparams.{}", self.name)),
            });
        }
        Ok(())
    }
}

/// Parameterized SQL View definition (`CAT-30`, `R16`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlViewDef {
    pub sql: String,
    pub geometry_column: Option<String>,
    pub geometry_srid: Option<i32>,
    pub key_column: Option<String>,
    pub params: Vec<SqlViewParam>,
}

/// Target SQL dialect placeholder convention for [`SqlViewDef::compile_parameterized_sql`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SqlParamStyle {
    /// PostgreSQL numbered bind parameters (`$1`, `$2`, ...).
    PostgresDollar,
    /// SQLite / JDBC positional bind parameters (`?`).
    QuestionMark,
}

impl SqlViewDef {
    /// Validate the SQL view definition itself before saving to the catalog (`CAT-30`, `R16`).
    ///
    /// Enforces:
    /// - Non-empty SQL query without stacked statement terminators (`;`)
    /// - Unique valid parameter names
    /// - Non-empty compilable `validation_regex` on every parameter
    /// - Every parameter's `default_value` satisfies its own `validation_regex`
    /// - Every `%param%` token referenced in `sql` is declared in `params`
    pub fn validate_definition(&self) -> GsResult<()> {
        let sql_trimmed = self.sql.trim();
        if sql_trimmed.is_empty() {
            return Err(GsError::Validation {
                message: "SQL view query must not be empty".to_owned(),
                locator: Some("sql_view.sql".to_owned()),
            });
        }
        // Reject multi-statement stacked SQL (allow single optional trailing semicolon stripped externally).
        let without_trailing = sql_trimmed.trim_end_matches(';');
        if without_trailing.contains(';') {
            return Err(GsError::Validation {
                message: "SQL view must be a single SELECT query without embedded semicolons"
                    .to_owned(),
                locator: Some("sql_view.sql".to_owned()),
            });
        }

        let mut seen = BTreeSet::new();
        for p in &self.params {
            gs_kernel::validate_identifier("sql_view_param", &p.name)?;
            if !seen.insert(p.name.as_str()) {
                return Err(GsError::Validation {
                    message: format!("duplicate SQL view parameter '{}'", p.name),
                    locator: Some("sql_view.params".to_owned()),
                });
            }
            p.validate_value(&p.default_value)
                .map_err(|_| GsError::Validation {
                    message: format!(
                    "default_value for SQL view parameter '{}' does not match its validation_regex",
                    p.name
                ),
                    locator: Some("sql_view.params".to_owned()),
                })?;
        }

        let token_re = Regex::new(r"%([A-Za-z_][A-Za-z0-9_.-]*)%")
            .map_err(|e| GsError::internal(format!("static regex failed: {e}")))?;
        for cap in token_re.captures_iter(sql_trimmed) {
            let name = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            if !seen.contains(name) {
                return Err(GsError::Validation {
                    message: format!(
                        "SQL view references undeclared parameter '%{name}%' (all parameters must declare validation_regex and default_value)"
                    ),
                    locator: Some("sql_view.sql".to_owned()),
                });
            }
        }
        Ok(())
    }

    /// Validate supplied runtime `viewparams` and merge with defaults (`R16`).
    pub fn validate_and_resolve_params(
        &self,
        supplied: &BTreeMap<String, String>,
    ) -> GsResult<BTreeMap<String, String>> {
        let declared: BTreeMap<&str, &SqlViewParam> =
            self.params.iter().map(|p| (p.name.as_str(), p)).collect();

        for key in supplied.keys() {
            if !declared.contains_key(key.as_str()) {
                return Err(GsError::Validation {
                    message: format!("unknown SQL view parameter '{key}'"),
                    locator: Some(format!("viewparams.{key}")),
                });
            }
        }

        let mut resolved = BTreeMap::new();
        for p in &self.params {
            let val = supplied
                .get(&p.name)
                .map(String::as_str)
                .unwrap_or(p.default_value.as_str());
            p.validate_value(val)?;
            resolved.insert(p.name.clone(), val.to_owned());
        }
        Ok(resolved)
    }

    /// Compile `%param%` placeholders strictly into bind markers (`$1` / `?`) + ordered bind values.
    ///
    /// NEVER concatenates user parameter values into SQL text (`R16`).
    pub fn compile_parameterized_sql(
        &self,
        style: SqlParamStyle,
        supplied: &BTreeMap<String, String>,
    ) -> GsResult<(String, Vec<String>)> {
        self.validate_definition()?;
        let resolved = self.validate_and_resolve_params(supplied)?;
        let token_re = Regex::new(r"%([A-Za-z_][A-Za-z0-9_.-]*)%")
            .map_err(|e| GsError::internal(format!("static regex failed: {e}")))?;

        let mut compiled = String::with_capacity(self.sql.len());
        let mut binds = Vec::new();
        let mut last_end = 0;

        for mat in token_re.captures_iter(&self.sql) {
            let full = mat
                .get(0)
                .ok_or_else(|| GsError::internal("regex match missing"))?;
            let param_name = mat
                .get(1)
                .map(|m| m.as_str())
                .ok_or_else(|| GsError::internal("regex group missing"))?;
            let val = resolved
                .get(param_name)
                .ok_or_else(|| GsError::Validation {
                    message: format!("missing resolved value for SQL view param '{param_name}'"),
                    locator: Some("viewparams".to_owned()),
                })?;

            compiled.push_str(&self.sql[last_end..full.start()]);
            binds.push(val.clone());
            match style {
                SqlParamStyle::PostgresDollar => {
                    compiled.push('$');
                    compiled.push_str(&binds.len().to_string());
                }
                SqlParamStyle::QuestionMark => {
                    compiled.push('?');
                }
            }
            last_end = full.end();
        }
        compiled.push_str(&self.sql[last_end..]);
        Ok((compiled, binds))
    }
}

/// Underlying FeatureType / Coverage / Tile / Cascaded resource (`CAT-03`, `CAT-08`..`CAT-14`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceInfo {
    pub id: ResourceId,
    pub workspace_id: WorkspaceId,
    pub store_id: StoreId,
    pub name: String,
    pub native_name: String,
    pub kind: ResourceKind,
    pub native_crs: Option<CrsRef>,
    pub declared_crs: CrsRef,
    pub projection_policy: ProjectionPolicy,
    pub native_bbox: Option<BBox2D>,
    pub latlon_bbox: Option<BBox2D>,
    pub schema_override: Option<Value>,
    pub dimensions: Vec<DimensionDomain>,
    pub sql_view: Option<SqlViewDef>,
    #[serde(default)]
    pub title: InternationalString,
    #[serde(default)]
    pub abstract_text: InternationalString,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub attribute_overrides: Vec<AttributeOverride>,
    #[serde(default)]
    pub dimension_configs: Vec<DimensionConfig>,
    #[serde(default)]
    pub metadata_links: Vec<MetadataLink>,
    #[serde(default)]
    pub data_links: Vec<DataLink>,
    #[serde(default)]
    pub identifiers: Vec<LayerIdentifier>,
    #[serde(default)]
    pub authority_urls: Vec<AuthorityUrl>,
    #[serde(default)]
    pub manual_bbox_override: bool,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

impl ResourceInfo {
    /// Construct a new resource with sensible defaults and a fresh UUID v7 ID.
    #[must_use]
    pub fn new(
        workspace_id: WorkspaceId,
        store_id: StoreId,
        name: impl Into<String>,
        native_name: impl Into<String>,
        kind: ResourceKind,
        declared_crs: CrsRef,
    ) -> Self {
        Self {
            id: ResourceId::new(),
            workspace_id,
            store_id,
            name: name.into(),
            native_name: native_name.into(),
            kind,
            native_crs: Some(declared_crs.clone()),
            declared_crs,
            projection_policy: ProjectionPolicy::ForceDeclared,
            native_bbox: None,
            latlon_bbox: None,
            schema_override: None,
            dimensions: Vec::new(),
            sql_view: None,
            title: InternationalString::default(),
            abstract_text: InternationalString::default(),
            keywords: Vec::new(),
            attribute_overrides: Vec::new(),
            dimension_configs: Vec::new(),
            metadata_links: Vec::new(),
            data_links: Vec::new(),
            identifiers: Vec::new(),
            authority_urls: Vec::new(),
            manual_bbox_override: false,
            version: 1,
            updated_at: Utc::now(),
        }
    }

    /// Resolve the effective public CRS according to [`ProjectionPolicy`] (`CAT-09`).
    #[must_use]
    pub fn effective_crs(&self) -> &CrsRef {
        match self.projection_policy {
            ProjectionPolicy::ForceDeclared | ProjectionPolicy::ReprojectToDeclared => {
                &self.declared_crs
            }
            ProjectionPolicy::KeepNative => self.native_crs.as_ref().unwrap_or(&self.declared_crs),
        }
    }

    /// Returns `true` if coordinates read from the underlying store must be reprojected
    /// from `native_crs` to `declared_crs` (`CAT-09`).
    #[must_use]
    pub fn requires_reprojection(&self) -> bool {
        if self.projection_policy != ProjectionPolicy::ReprojectToDeclared {
            return false;
        }
        match &self.native_crs {
            Some(native) => native != &self.declared_crs,
            None => false,
        }
    }

    /// Recompute `native_bbox` and `latlon_bbox` unless `manual_bbox_override` is set (`CAT-10`).
    pub fn update_computed_bounds(
        &mut self,
        computed_native: BBox2D,
        computed_latlon: Option<BBox2D>,
    ) {
        if self.manual_bbox_override {
            return;
        }
        self.native_bbox = Some(computed_native);
        if let Some(ll) = computed_latlon {
            self.latlon_bbox = Some(ll);
        } else if self.effective_crs() == &CrsRef::epsg(4326)
            || self.effective_crs() == &CrsRef::crs84()
        {
            self.latlon_bbox = Some(computed_native);
        }
    }

    /// Manually override native and/or WGS84 bounding boxes (`CAT-10`).
    pub fn set_manual_bounds(&mut self, native_bbox: Option<BBox2D>, latlon_bbox: Option<BBox2D>) {
        self.native_bbox = native_bbox;
        self.latlon_bbox = latlon_bbox;
        self.manual_bbox_override = true;
    }

    /// Compute deterministic HTTP ETag (`CAT-26`).
    #[must_use]
    pub fn etag(&self) -> String {
        compute_etag("resource", &self.id.to_string(), self.version)
    }
}

/// Published Layer bound to a [`ResourceInfo`] and styles (`CAT-04`, `CAT-12`..`CAT-14`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerInfo {
    pub id: LayerId,
    pub workspace_id: WorkspaceId,
    pub resource_id: ResourceId,
    pub name: String,
    pub title: Option<String>,
    pub abstract_text: Option<String>,
    pub localized_titles: BTreeMap<String, String>,
    pub localized_abstracts: BTreeMap<String, String>,
    pub keywords: Vec<String>,
    pub default_style_id: Option<StyleId>,
    pub alternate_style_ids: Vec<StyleId>,
    pub enabled: bool,
    pub advertised: bool,
    pub queryable: bool,
    pub opaque: bool,
    pub tile_cache_config: Option<Value>,
    pub attribution: Option<Value>,
    #[serde(default)]
    pub metadata_links: Vec<MetadataLink>,
    #[serde(default)]
    pub data_links: Vec<DataLink>,
    #[serde(default)]
    pub identifiers: Vec<LayerIdentifier>,
    #[serde(default)]
    pub authority_urls: Vec<AuthorityUrl>,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

impl LayerInfo {
    /// Construct a new published layer with sensible defaults and a fresh UUID v7 ID.
    #[must_use]
    pub fn new(
        workspace_id: WorkspaceId,
        resource_id: ResourceId,
        name: impl Into<String>,
    ) -> Self {
        Self {
            id: LayerId::new(),
            workspace_id,
            resource_id,
            name: name.into(),
            title: None,
            abstract_text: None,
            localized_titles: BTreeMap::new(),
            localized_abstracts: BTreeMap::new(),
            keywords: Vec::new(),
            default_style_id: None,
            alternate_style_ids: Vec::new(),
            enabled: true,
            advertised: true,
            queryable: true,
            opaque: false,
            tile_cache_config: None,
            attribution: None,
            metadata_links: Vec::new(),
            data_links: Vec::new(),
            identifiers: Vec::new(),
            authority_urls: Vec::new(),
            version: 1,
            updated_at: Utc::now(),
        }
    }

    /// View `title` + `localized_titles` as an [`InternationalString`] (`CAT-13`).
    #[must_use]
    pub fn international_title(&self) -> InternationalString {
        InternationalString {
            default: self.title.clone(),
            localized: self.localized_titles.clone(),
        }
    }

    /// View `abstract_text` + `localized_abstracts` as an [`InternationalString`] (`CAT-13`).
    #[must_use]
    pub fn international_abstract(&self) -> InternationalString {
        InternationalString {
            default: self.abstract_text.clone(),
            localized: self.localized_abstracts.clone(),
        }
    }

    /// Parse the optional JSON `attribution` payload into a typed [`LayerAttribution`].
    #[must_use]
    pub fn typed_attribution(&self) -> Option<LayerAttribution> {
        self.attribution
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    /// Set a typed [`LayerAttribution`] into the JSON `attribution` field.
    pub fn set_typed_attribution(&mut self, attr: Option<LayerAttribution>) {
        self.attribution = attr.and_then(|a| serde_json::to_value(a).ok());
    }

    /// All distinct [`StyleId`]s referenced by this layer (default + alternates).
    #[must_use]
    pub fn referenced_style_ids(&self) -> Vec<StyleId> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        if let Some(id) = self.default_style_id {
            if seen.insert(id) {
                out.push(id);
            }
        }
        for &id in &self.alternate_style_ids {
            if seen.insert(id) {
                out.push(id);
            }
        }
        out
    }

    /// Compute deterministic HTTP ETag (`CAT-26`).
    #[must_use]
    pub fn etag(&self) -> String {
        compute_etag("layer", &self.id.to_string(), self.version)
    }
}

/// Target item inside a [`LayerGroupInfo`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target_kind", rename_all = "snake_case")]
pub enum LayerGroupTarget {
    Layer {
        layer_id: LayerId,
        override_style_id: Option<StyleId>,
    },
    Group {
        group_id: LayerGroupId,
    },
}

/// Ordered group of layers/nested groups (`CAT-05`, `CAT-06`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerGroupInfo {
    pub id: LayerGroupId,
    pub workspace_id: Option<WorkspaceId>,
    pub name: String,
    pub title: Option<String>,
    pub abstract_text: Option<String>,
    pub mode: LayerGroupMode,
    pub bounds: Option<BBox2D>,
    pub bounds_crs: Option<CrsRef>,
    pub items: Vec<LayerGroupTarget>,
    pub enabled: bool,
    pub advertised: bool,
    #[serde(default)]
    pub localized_titles: BTreeMap<String, String>,
    #[serde(default)]
    pub localized_abstracts: BTreeMap<String, String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Root coverage/layer used in [`LayerGroupMode::EarthObservation`] mode (`CAT-05`).
    #[serde(default)]
    pub root_layer_id: Option<LayerId>,
    #[serde(default)]
    pub root_layer_style_id: Option<StyleId>,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

impl LayerGroupInfo {
    /// Construct a new layer group with sensible defaults and a fresh UUID v7 ID.
    #[must_use]
    pub fn new(workspace_id: Option<WorkspaceId>, name: impl Into<String>) -> Self {
        Self {
            id: LayerGroupId::new(),
            workspace_id,
            name: name.into(),
            title: None,
            abstract_text: None,
            mode: LayerGroupMode::Single,
            bounds: None,
            bounds_crs: None,
            items: Vec::new(),
            enabled: true,
            advertised: true,
            localized_titles: BTreeMap::new(),
            localized_abstracts: BTreeMap::new(),
            keywords: Vec::new(),
            root_layer_id: None,
            root_layer_style_id: None,
            version: 1,
            updated_at: Utc::now(),
        }
    }

    /// View `title` + `localized_titles` as an [`InternationalString`].
    #[must_use]
    pub fn international_title(&self) -> InternationalString {
        InternationalString {
            default: self.title.clone(),
            localized: self.localized_titles.clone(),
        }
    }

    /// Compute deterministic HTTP ETag (`CAT-26`).
    #[must_use]
    pub fn etag(&self) -> String {
        compute_etag("layer_group", &self.id.to_string(), self.version)
    }
}

/// Catalog Style entity preserving raw source and precompiled [`StyleIR`] (`CAT-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleInfo {
    pub id: StyleId,
    pub workspace_id: Option<WorkspaceId>,
    pub name: String,
    pub format: StyleFormat,
    pub raw_content: String,
    pub compiled_ir: Option<StyleIR>,
    pub legend_config: Option<Value>,
    #[serde(default)]
    pub description: Option<String>,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

impl StyleInfo {
    /// Construct a new style entity with a fresh UUID v7 ID.
    #[must_use]
    pub fn new(
        workspace_id: Option<WorkspaceId>,
        name: impl Into<String>,
        format: StyleFormat,
        raw_content: impl Into<String>,
    ) -> Self {
        Self {
            id: StyleId::new(),
            workspace_id,
            name: name.into(),
            format,
            raw_content: raw_content.into(),
            compiled_ir: None,
            legend_config: None,
            description: None,
            version: 1,
            updated_at: Utc::now(),
        }
    }

    /// Compute deterministic HTTP ETag (`CAT-26`).
    #[must_use]
    pub fn etag(&self) -> String {
        compute_etag("style", &self.id.to_string(), self.version)
    }
}

/// Immutable historical revision record for a [`StyleInfo`] (`STY-13`, `PER-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleVersionInfo {
    pub id: Uuid,
    pub style_id: StyleId,
    pub version: u64,
    pub format: StyleFormat,
    pub raw_content: String,
    pub compiled_ir: Option<StyleIR>,
    pub comment: Option<String>,
    pub author: String,
    pub created_at: DateTime<Utc>,
}

/// Service protocol family configurable globally or per-workspace (`CAT-15`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ServiceType {
    Wms,
    Wfs,
    Wcs,
    Wmts,
    OgcApi,
}

impl ServiceType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wms => "WMS",
            Self::Wfs => "WFS",
            Self::Wcs => "WCS",
            Self::Wmts => "WMTS",
            Self::OgcApi => "OGCAPI",
        }
    }

    pub fn parse(raw: &str) -> GsResult<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "WMS" => Ok(Self::Wms),
            "WFS" => Ok(Self::Wfs),
            "WCS" => Ok(Self::Wcs),
            "WMTS" => Ok(Self::Wmts),
            "OGCAPI" | "OGC_API" => Ok(Self::OgcApi),
            other => Err(GsError::Validation {
                message: format!("unknown service type '{other}'"),
                locator: Some("service_type".to_owned()),
            }),
        }
    }
}

/// Global (`workspace_id == None`) or workspace-scoped service configuration (`CAT-15`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceConfig {
    pub id: Uuid,
    pub workspace_id: Option<WorkspaceId>,
    pub service_type: ServiceType,
    pub enabled: bool,
    pub title: Option<String>,
    pub abstract_text: Option<String>,
    pub keywords: Vec<String>,
    pub maintainer: Option<String>,
    pub fees: Option<String>,
    pub access_constraints: Option<String>,
    pub cite_compliant: bool,
    pub max_features: Option<u64>,
    pub max_rendering_time_ms: Option<u64>,
    pub max_rendering_memory_bytes: Option<u64>,
    pub srs_allowlist: Vec<String>,
    #[serde(default)]
    pub extra: Value,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

impl ServiceConfig {
    /// Construct a default enabled service configuration for `service_type`.
    #[must_use]
    pub fn default_for(workspace_id: Option<WorkspaceId>, service_type: ServiceType) -> Self {
        Self {
            id: Uuid::now_v7(),
            workspace_id,
            service_type,
            enabled: true,
            title: Some(format!("GeoServer-RS {}", service_type.as_str())),
            abstract_text: None,
            keywords: Vec::new(),
            maintainer: None,
            fees: Some("NONE".to_owned()),
            access_constraints: Some("NONE".to_owned()),
            cite_compliant: false,
            max_features: None,
            max_rendering_time_ms: Some(60_000),
            max_rendering_memory_bytes: Some(256 * 1024 * 1024),
            srs_allowlist: Vec::new(),
            extra: Value::Object(serde_json::Map::new()),
            version: 1,
            updated_at: Utc::now(),
        }
    }

    /// Compute deterministic HTTP ETag (`CAT-26`).
    #[must_use]
    pub fn etag(&self) -> String {
        compute_etag("service_config", &self.id.to_string(), self.version)
    }
}

/// Service contact information advertised in OGC Capabilities (`CFG-10`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
}

/// Global server settings stored in the `settings` table (`CFG-10`, `PER-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlobalSettings {
    pub contact: ContactInfo,
    pub charset: String,
    pub num_decimals: u8,
    pub verbose_exceptions: bool,
    pub proxy_base_url: Option<String>,
    pub default_locale: String,
    pub cite_strict: bool,
    #[serde(default)]
    pub extra: Value,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            contact: ContactInfo::default(),
            charset: "UTF-8".to_owned(),
            num_decimals: 8,
            verbose_exceptions: false,
            proxy_base_url: None,
            default_locale: "en-US".to_owned(),
            cite_strict: false,
            extra: Value::Object(serde_json::Map::new()),
            version: 1,
            updated_at: Utc::now(),
        }
    }
}

/// Reference to a published layer or layer group resolved by qualified name (`ws:name`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PublishedRef {
    Layer(LayerId),
    LayerGroup(LayerGroupId),
}

/// Canonical catalog entity kind used across search, changelog, and declarative diffs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogEntityKind {
    Workspace,
    Store,
    Resource,
    Layer,
    LayerGroup,
    Style,
    ServiceConfig,
    GlobalSettings,
    AclRule,
}

impl CatalogEntityKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Store => "store",
            Self::Resource => "resource",
            Self::Layer => "layer",
            Self::LayerGroup => "layer_group",
            Self::Style => "style",
            Self::ServiceConfig => "service_config",
            Self::GlobalSettings => "global_settings",
            Self::AclRule => "acl_rule",
        }
    }
}

/// Optimistic concurrency precondition checked on entity updates (`CAT-26`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ExpectedVersion {
    /// Unconditional upsert (last-write-wins).
    #[default]
    Any,
    /// Require the current persisted entity version to equal this value.
    Exact(u64),
    /// Require the current entity ETag (from `If-Match`) to equal this quoted/unquoted tag.
    IfMatch(String),
}

impl ExpectedVersion {
    /// Verify this precondition against an existing `(entity_kind, entity_id, current_version)`.
    pub fn check(
        &self,
        entity_kind: &str,
        entity_id: &str,
        current_version: Option<u64>,
    ) -> GsResult<()> {
        match self {
            Self::Any => Ok(()),
            Self::Exact(expected) => match current_version {
                Some(actual) if actual == *expected => Ok(()),
                Some(actual) => Err(GsError::PreconditionFailed {
                    message: format!(
                        "{entity_kind} '{entity_id}' version mismatch: expected {expected}, found {actual}"
                    ),
                }),
                None => Err(GsError::PreconditionFailed {
                    message: format!(
                        "{entity_kind} '{entity_id}' does not exist (expected version {expected})"
                    ),
                }),
            },
            Self::IfMatch(tag) => {
                let normalized = tag.trim().trim_start_matches("W/").trim_matches('"');
                if normalized == "*" {
                    return if current_version.is_some() {
                        Ok(())
                    } else {
                        Err(GsError::PreconditionFailed {
                            message: format!("{entity_kind} '{entity_id}' does not exist"),
                        })
                    };
                }
                let Some(actual) = current_version else {
                    return Err(GsError::PreconditionFailed {
                        message: format!("{entity_kind} '{entity_id}' does not exist"),
                    });
                };
                let expected_tag = compute_etag(entity_kind, entity_id, actual);
                let expected_norm = expected_tag.trim_matches('"');
                if normalized == expected_norm {
                    Ok(())
                } else {
                    Err(GsError::PreconditionFailed {
                        message: format!(
                            "{entity_kind} '{entity_id}' ETag mismatch: expected {expected_tag}, got {tag}"
                        ),
                    })
                }
            }
        }
    }
}

/// Compute a deterministic quoted HTTP ETag for an entity `(kind, id, version)` (`CAT-26`).
#[must_use]
pub fn compute_etag(entity_kind: &str, entity_id: &str, version: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(entity_kind.as_bytes());
    hasher.update(b":");
    hasher.update(entity_id.as_bytes());
    hasher.update(b":");
    hasher.update(version.to_be_bytes());
    let digest = hasher.finalize();
    format!("\"{}-v{version}\"", hex::encode(&digest[..8]))
}

/// Single persisted revision record in `catalog_changelog` (`PER-07`, `CLU-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangelogEntry {
    pub revision: u64,
    pub entity_type: String,
    pub entity_id: String,
    pub op: ChangeOp,
    pub actor: String,
    pub payload: Option<Value>,
    pub changed_at: DateTime<Utc>,
}

/// Heartbeat record for a cluster node in `cluster_nodes` (`CLU-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterNodeInfo {
    pub node_id: String,
    pub hostname: String,
    pub address: String,
    pub app_version: String,
    pub schema_version: i64,
    pub last_revision: u64,
    pub status: String,
    pub started_at: DateTime<Utc>,
    pub last_heartbeat: DateTime<Utc>,
}

/// Persisted RBAC role record stored in `security_roles` (`ACL-01`, `MIG-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedSecurityRole {
    pub id: RoleId,
    pub name: String,
    pub parent_role_name: Option<String>,
    pub description: Option<String>,
}

/// Persisted local user record stored in `security_users` (`AUTH-02`, `MIG-05`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedSecurityUser {
    pub id: UserId,
    pub username: String,
    pub password_hash: String,
    pub legacy_hash_format: Option<String>,
    pub enabled: bool,
    pub roles: Vec<String>,
    pub groups: Vec<String>,
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
}

impl std::fmt::Debug for PersistedSecurityUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersistedSecurityUser")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("password_hash", &gs_kernel::REDACTED_MARKER)
            .field("legacy_hash_format", &self.legacy_hash_format)
            .field("enabled", &self.enabled)
            .field("roles", &self.roles)
            .field("groups", &self.groups)
            .finish()
    }
}

/// Helper to serialize [`StoreKind`] to canonical database string.
#[must_use]
pub const fn store_kind_as_str(kind: StoreKind) -> &'static str {
    match kind {
        StoreKind::Vector => "VECTOR",
        StoreKind::Raster => "RASTER",
        StoreKind::Tile => "TILE",
        StoreKind::Mosaic => "MOSAIC",
        StoreKind::CascadingWms => "CASCADING_WMS",
        StoreKind::CascadingWmts => "CASCADING_WMTS",
        StoreKind::CascadingWfs => "CASCADING_WFS",
    }
}

/// Helper to parse canonical database string back into [`StoreKind`].
pub fn parse_store_kind(raw: &str) -> GsResult<StoreKind> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "VECTOR" => Ok(StoreKind::Vector),
        "RASTER" => Ok(StoreKind::Raster),
        "TILE" => Ok(StoreKind::Tile),
        "MOSAIC" => Ok(StoreKind::Mosaic),
        "CASCADING_WMS" => Ok(StoreKind::CascadingWms),
        "CASCADING_WMTS" => Ok(StoreKind::CascadingWmts),
        "CASCADING_WFS" => Ok(StoreKind::CascadingWfs),
        other => Err(GsError::Validation {
            message: format!("unknown store kind '{other}'"),
            locator: Some("kind".to_owned()),
        }),
    }
}

/// Helper to serialize [`StyleFormat`] to canonical database string.
#[must_use]
pub const fn style_format_as_str(fmt: StyleFormat) -> &'static str {
    match fmt {
        StyleFormat::MaplibreJson => "MAPLIBRE_JSON",
        StyleFormat::Sld10 => "SLD_10",
        StyleFormat::Sld11 => "SLD_11",
    }
}

/// Helper to parse canonical database string back into [`StyleFormat`].
pub fn parse_style_format(raw: &str) -> GsResult<StyleFormat> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "MAPLIBRE_JSON" => Ok(StyleFormat::MaplibreJson),
        "SLD_10" | "SLD10" => Ok(StyleFormat::Sld10),
        "SLD_11" | "SLD11" | "SE_11" => Ok(StyleFormat::Sld11),
        other => Err(GsError::Validation {
            message: format!("unknown style format '{other}'"),
            locator: Some("source_format".to_owned()),
        }),
    }
}

/// Helper to serialize [`ChangeOp`] to canonical database string.
#[must_use]
pub const fn change_op_as_str(op: ChangeOp) -> &'static str {
    match op {
        ChangeOp::Added => "ADDED",
        ChangeOp::Modified => "MODIFIED",
        ChangeOp::Removed => "REMOVED",
    }
}

/// Helper to parse canonical database string back into [`ChangeOp`].
pub fn parse_change_op(raw: &str) -> GsResult<ChangeOp> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "ADDED" | "INSERT" | "CREATE" => Ok(ChangeOp::Added),
        "MODIFIED" | "UPDATE" | "UPSERT" => Ok(ChangeOp::Modified),
        "REMOVED" | "DELETE" => Ok(ChangeOp::Removed),
        other => Err(GsError::Validation {
            message: format!("unknown changelog op '{other}'"),
            locator: Some("op".to_owned()),
        }),
    }
}
