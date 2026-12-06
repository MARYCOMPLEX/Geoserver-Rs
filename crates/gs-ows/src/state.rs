//! Service-state facade (`OwsAppState`), configuration, data provider traits,
//! stored query registry, and WFS-T transaction hooks.
//!
//! Designed so `apps/gs-server` wires live concrete engines (`CatalogEngine`, `ResourcePool`,
//! `MapRenderer`, `TileCacheEngine`, `AclEngine`, `FilterEngine`, `CrsRegistry`, `StyleCompiler`,
//! `OutboundUrlGuard`) cleanly without coupling `gs-ows` to concrete backend structs.

use crate::wmts::gridset::builtin_gridsets;
use crate::{DispatcherCallback, OwsServiceType};
use async_trait::async_trait;
use gs_catalog::{CatalogEngine, CatalogSnapshot, ResourceInfo, StoreInfo};
use gs_cql2::FilterEngine;
use gs_crs::CrsRegistry;
use gs_kernel::{
    EventBus, GsError, GsResult, LayerId, MemoryBudget, RequestContext, RuntimeMode, WorkspaceId,
};
use gs_render::MapRenderer;
use gs_security::{
    AccessMode, AclDecision, AclEngine, AclTarget, CompiledAclIndex, OutboundUrlGuard,
};
use gs_store_api::{
    CoverageReader, RasterReadPlan, TileSource, TransactionOp, TransactionResult, VectorQuery,
    VectorStore,
};
use gs_style::StyleCompiler;
use gs_tilecache::{GridSet, TileCacheEngine};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// Default clean-room `minijinja` HTML template for WMS `GetFeatureInfo` (`WMS-11`).
pub const DEFAULT_FEATURE_INFO_HTML_TEMPLATE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<title>GeoServer-RS GetFeatureInfo</title>
<style>
body { font-family: system-ui, -apple-system, sans-serif; margin: 1rem; color: #1e293b; }
h2 { font-size: 1rem; margin: 1rem 0 0.5rem; }
table { border-collapse: collapse; width: 100%; margin-bottom: 1rem; font-size: 0.875rem; }
th, td { border: 1px solid #cbd5e1; padding: 0.35rem 0.6rem; text-align: left; }
th { background: #f1f5f9; }
</style>
</head>
<body>
<h1>Feature Info Results ({{ hits | length }})</h1>
{% if hits | length == 0 %}
<p>No features found at the queried location.</p>
{% else %}
{% for hit in hits %}
<h2>{{ hit.layer_name }}{% if hit.feature_id %} ({{ hit.feature_id }}){% endif %}</h2>
<table>
<thead><tr><th>Property</th><th>Value</th></tr></thead>
<tbody>
{% for key, val in hit.properties | items %}
<tr><td>{{ key }}</td><td>{{ val }}</td></tr>
{% endfor %}
</tbody>
</table>
{% endfor %}
{% endif %}
</body>
</html>
"#;

/// Built-in WFS 2.0 `GetFeatureById` stored query URI (OGC 09-025r2 §7.9.3.6).
pub const STORED_QUERY_GET_FEATURE_BY_ID: &str = "urn:ogc:def:query:OGC-WFS::GetFeatureById";

/// Lock-free catalog snapshot source, implemented directly for [`CatalogEngine`].
pub trait CatalogSnapshotProvider: Send + Sync + 'static {
    fn snapshot(&self) -> Arc<CatalogSnapshot>;
}

impl CatalogSnapshotProvider for CatalogEngine {
    fn snapshot(&self) -> Arc<CatalogSnapshot> {
        CatalogEngine::snapshot(self)
    }
}

/// Simple mutable snapshot provider useful for standalone wiring and integration tests.
#[derive(Debug)]
pub struct StaticCatalogProvider {
    snapshot: RwLock<Arc<CatalogSnapshot>>,
}

impl StaticCatalogProvider {
    #[must_use]
    pub fn new(snapshot: CatalogSnapshot) -> Arc<Self> {
        Arc::new(Self {
            snapshot: RwLock::new(Arc::new(snapshot)),
        })
    }

    pub fn update(&self, snapshot: CatalogSnapshot) {
        *self.snapshot.write() = Arc::new(snapshot);
    }
}

impl CatalogSnapshotProvider for StaticCatalogProvider {
    fn snapshot(&self) -> Arc<CatalogSnapshot> {
        Arc::clone(&self.snapshot.read())
    }
}

/// Runtime data store resolver bridging `gs-ows` to `ResourcePool` / `gs-stores`.
#[async_trait]
pub trait OwsDataProvider: Send + Sync + 'static {
    async fn vector_store(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
    ) -> GsResult<Arc<dyn VectorStore>>;

    async fn coverage_reader(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
        resource: &ResourceInfo,
    ) -> GsResult<Arc<dyn CoverageReader>>;

    async fn tile_source(
        &self,
        _ctx: &RequestContext,
        _store: &StoreInfo,
        _resource: &ResourceInfo,
    ) -> GsResult<Option<Arc<dyn TileSource>>> {
        Ok(None)
    }
}

/// Extension hook executed before and after WFS-T transactions (`WFST-08`).
#[async_trait]
pub trait TransactionHook: Send + Sync + 'static {
    fn name(&self) -> &'static str;

    async fn before_transaction(
        &self,
        _ctx: &RequestContext,
        _workspace_id: WorkspaceId,
        _layer_id: LayerId,
        _ops: &[TransactionOp],
    ) -> GsResult<()> {
        Ok(())
    }

    async fn after_transaction(
        &self,
        _ctx: &RequestContext,
        _workspace_id: WorkspaceId,
        _layer_id: LayerId,
        _result: &TransactionResult,
    ) {
    }
}

/// Service provider contact metadata rendered in OWS Capabilities (`OWS-07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProviderMetadata {
    pub provider_name: String,
    pub provider_site: String,
    pub contact_person: Option<String>,
    pub contact_position: Option<String>,
    pub contact_email: Option<String>,
    pub fees: String,
    pub access_constraints: String,
}

impl Default for ServiceProviderMetadata {
    fn default() -> Self {
        Self {
            provider_name: "GeoServer-RS".to_owned(),
            provider_site: "https://geoserver-rs.local".to_owned(),
            contact_person: None,
            contact_position: None,
            contact_email: None,
            fees: "NONE".to_owned(),
            access_constraints: "NONE".to_owned(),
        }
    }
}

/// Per-service settings (can be specified globally or overridden per workspace, `OWS-06`, `CAT-15`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwsServiceConfig {
    pub enabled: bool,
    pub title: String,
    pub abstract_text: String,
    pub keywords: Vec<String>,
    pub localized_titles: BTreeMap<String, String>,
    pub localized_abstracts: BTreeMap<String, String>,
    /// Maximum WMS GetMap width in pixels (`WMS-07`).
    pub wms_max_width: u32,
    /// Maximum WMS GetMap height in pixels (`WMS-07`).
    pub wms_max_height: u32,
    /// Maximum WMS GetMap image memory budget in bytes (`WMS-07`).
    pub wms_max_memory_bytes: usize,
    /// Optional CRS allowlist advertised in WMS Capabilities (`WMS-01`).
    pub wms_srs_allowlist: Vec<String>,
    /// Maximum features returned by WFS GetFeature (`WFS-12`).
    pub wfs_max_features: u64,
    /// Enable/disable WFS-T transactional writes (`WFST-01`).
    pub wfs_transactional_enabled: bool,
    /// Maximum total output pixels for WCS GetCoverage (`WCS-10`).
    pub wcs_max_output_pixels: u64,
    /// Maximum output buffer memory in bytes for WCS GetCoverage (`WCS-10`).
    pub wcs_max_memory_bytes: usize,
    /// Service-level default `env` variables injected into `RequestContext` (`OWS-13`).
    pub default_env_vars: BTreeMap<String, Value>,
    /// Whether to include detailed diagnostic text in OGC exception reports (`CFG-10`).
    pub verbose_exceptions: bool,
}

impl OwsServiceConfig {
    #[must_use]
    pub fn default_for(service: OwsServiceType) -> Self {
        let (title, abstract_text) = match service {
            OwsServiceType::Wms => (
                "GeoServer-RS Web Map Service",
                "OGC WMS 1.1.1 / 1.3.0 compliant mapping service",
            ),
            OwsServiceType::Wfs => (
                "GeoServer-RS Web Feature Service",
                "OGC WFS 1.1.0 / 2.0.0 transactional vector feature service",
            ),
            OwsServiceType::Wmts => (
                "GeoServer-RS Web Map Tile Service",
                "OGC WMTS 1.0.0 / XYZ / TMS / TileJSON tiled mapping service",
            ),
            OwsServiceType::Wcs => (
                "GeoServer-RS Web Coverage Service",
                "OGC WCS 2.0.1 multidimensional raster coverage service",
            ),
        };
        Self {
            enabled: true,
            title: title.to_owned(),
            abstract_text: abstract_text.to_owned(),
            keywords: vec![
                "GeoServer-RS".to_owned(),
                "OGC".to_owned(),
                format!("{service:?}").to_ascii_uppercase(),
            ],
            localized_titles: BTreeMap::new(),
            localized_abstracts: BTreeMap::new(),
            wms_max_width: 4096,
            wms_max_height: 4096,
            wms_max_memory_bytes: 64 * 1024 * 1024,
            wms_srs_allowlist: vec![
                "EPSG:4326".to_owned(),
                "EPSG:3857".to_owned(),
                "EPSG:4490".to_owned(),
                "CRS:84".to_owned(),
            ],
            wfs_max_features: 100_000,
            wfs_transactional_enabled: true,
            wcs_max_output_pixels: 64_000_000,
            wcs_max_memory_bytes: 256 * 1024 * 1024,
            default_env_vars: BTreeMap::new(),
            verbose_exceptions: true,
        }
    }
}

/// Global and workspace-scoped OWS runtime configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwsGlobalConfig {
    pub runtime_mode: RuntimeMode,
    pub proxy_base_url: Option<String>,
    pub trust_forwarded_headers: bool,
    /// Enable strict OGC CITE compliance checks (`OWS-12`).
    pub cite_strict: bool,
    pub provider: ServiceProviderMetadata,
    pub global_services: BTreeMap<String, OwsServiceConfig>,
    pub workspace_services: BTreeMap<(WorkspaceId, String), OwsServiceConfig>,
    /// Maximum XML POST payload size in bytes (`SEC-09`).
    pub max_xml_body_bytes: usize,
    /// Maximum XML element nesting depth (`SEC-09`).
    pub max_xml_depth: usize,
    /// Optional default Cache-Control max-age seconds for tiles (`WMTS-11`).
    pub tile_cache_max_age_secs: u64,
}

impl Default for OwsGlobalConfig {
    fn default() -> Self {
        let mut global_services = BTreeMap::new();
        for svc in [
            OwsServiceType::Wms,
            OwsServiceType::Wfs,
            OwsServiceType::Wmts,
            OwsServiceType::Wcs,
        ] {
            global_services.insert(
                service_key(svc).to_owned(),
                OwsServiceConfig::default_for(svc),
            );
        }
        Self {
            runtime_mode: RuntimeMode::ServerHeadless,
            proxy_base_url: None,
            trust_forwarded_headers: false,
            cite_strict: false,
            provider: ServiceProviderMetadata::default(),
            global_services,
            workspace_services: BTreeMap::new(),
            max_xml_body_bytes: 16 * 1024 * 1024,
            max_xml_depth: 64,
            tile_cache_max_age_secs: 3600,
        }
    }
}

impl OwsGlobalConfig {
    /// Resolve effective service configuration for an optional workspace scope.
    #[must_use]
    pub fn effective_service_config(
        &self,
        workspace_id: Option<WorkspaceId>,
        service: OwsServiceType,
    ) -> OwsServiceConfig {
        let key = service_key(service);
        if let Some(ws_id) = workspace_id {
            if let Some(ws_cfg) = self.workspace_services.get(&(ws_id, key.to_owned())) {
                return ws_cfg.clone();
            }
        }
        self.global_services
            .get(key)
            .cloned()
            .unwrap_or_else(|| OwsServiceConfig::default_for(service))
    }

    /// Set enabled/disabled state globally for a service (`OWS-06`).
    pub fn set_service_enabled(&mut self, service: OwsServiceType, enabled: bool) {
        let entry = self
            .global_services
            .entry(service_key(service).to_owned())
            .or_insert_with(|| OwsServiceConfig::default_for(service));
        entry.enabled = enabled;
    }

    /// Override service configuration for a specific workspace (`OWS-06`).
    pub fn set_workspace_service_config(
        &mut self,
        workspace_id: WorkspaceId,
        service: OwsServiceType,
        config: OwsServiceConfig,
    ) {
        self.workspace_services
            .insert((workspace_id, service_key(service).to_owned()), config);
    }
}

#[must_use]
pub const fn service_key(service: OwsServiceType) -> &'static str {
    match service {
        OwsServiceType::Wms => "WMS",
        OwsServiceType::Wfs => "WFS",
        OwsServiceType::Wmts => "WMTS",
        OwsServiceType::Wcs => "WCS",
    }
}

/// Stored Query parameter definition (`WFS-10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredQueryParameter {
    pub name: String,
    pub param_type: String,
}

/// Registered WFS 2.0 Stored Query definition (`WFS-10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredQueryDefinition {
    pub id: String,
    pub title: String,
    pub abstract_text: Option<String>,
    pub parameters: Vec<StoredQueryParameter>,
    pub return_feature_types: Vec<String>,
    pub query_expression_xml: String,
    /// Optional CQL template where `${param}` placeholders are substituted safely at execution time.
    pub cql_template: Option<String>,
    pub is_builtin: bool,
}

/// Thread-safe registry of WFS 2.0 Stored Queries (`WFS-10`).
#[derive(Debug)]
pub struct StoredQueryRegistry {
    queries: RwLock<BTreeMap<String, StoredQueryDefinition>>,
}

impl Default for StoredQueryRegistry {
    fn default() -> Self {
        let mut map = BTreeMap::new();
        map.insert(
            STORED_QUERY_GET_FEATURE_BY_ID.to_owned(),
            StoredQueryDefinition {
                id: STORED_QUERY_GET_FEATURE_BY_ID.to_owned(),
                title: "Get feature by identifier".to_owned(),
                abstract_text: Some(
                    "Returns the single feature whose value is equal to the specified value of the ID argument."
                        .to_owned(),
                ),
                parameters: vec![StoredQueryParameter {
                    name: "ID".to_owned(),
                    param_type: "xs:string".to_owned(),
                }],
                return_feature_types: vec!["gml:AbstractFeatureType".to_owned()],
                query_expression_xml: r#"<wfs:Query xmlns:wfs="http://www.opengis.net/wfs/2.0" xmlns:fes="http://www.opengis.net/fes/2.0" typeNames="schema-element(gml:AbstractFeature)"><fes:Filter><fes:ResourceId rid="${ID}"/></fes:Filter></wfs:Query>"#.to_owned(),
                cql_template: None,
                is_builtin: true,
            },
        );
        Self {
            queries: RwLock::new(map),
        }
    }
}

impl StoredQueryRegistry {
    #[must_use]
    pub fn list(&self) -> Vec<StoredQueryDefinition> {
        self.queries.read().values().cloned().collect()
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<StoredQueryDefinition> {
        self.queries.read().get(id).cloned()
    }

    pub fn create(&self, def: StoredQueryDefinition) -> GsResult<()> {
        if def.id.trim().is_empty() {
            return Err(GsError::invalid_param(
                "StoredQueryDefinition",
                "stored query id must not be empty",
            ));
        }
        let mut guard = self.queries.write();
        if guard.contains_key(&def.id) {
            return Err(GsError::Conflict {
                message: format!("stored query '{}' already exists", def.id),
            });
        }
        guard.insert(def.id.clone(), def);
        Ok(())
    }

    pub fn drop_query(&self, id: &str) -> GsResult<()> {
        let mut guard = self.queries.write();
        match guard.get(id) {
            None => Err(GsError::not_found("StoredQuery", id)),
            Some(existing) if existing.is_builtin => Err(GsError::Forbidden {
                message: format!("cannot drop built-in stored query '{id}'"),
            }),
            Some(_) => {
                guard.remove(id);
                Ok(())
            }
        }
    }
}

/// Built-in default ACL evaluator used when a custom `gs-security` implementation isn't injected.
///
/// Honors `CompiledAclIndex` rule priority, role/user/workspace/layer/service/operation matching,
/// `CatalogMode`, `allowed_attributes`, and `allowed_area` geometry fences!
#[derive(Debug, Default)]
pub struct BasicAclEngine;

impl AclEngine for BasicAclEngine {
    fn evaluate(
        &self,
        index: &CompiledAclIndex,
        ctx: &RequestContext,
        target: &AclTarget,
        mode: AccessMode,
    ) -> GsResult<AclDecision> {
        if ctx.principal.is_admin() {
            return Ok(AclDecision::allow_all());
        }
        for rule in &index.rules {
            if rule.access_mode != mode && rule.access_mode != AccessMode::Admin {
                continue;
            }
            if let Some(ref role) = rule.role_match {
                if role != "*" && !ctx.principal.has_role(role) {
                    continue;
                }
            }
            if let Some(ref user) = rule.user_match {
                if user != "*" && ctx.principal.username != *user {
                    continue;
                }
            }
            if let Some(ref net) = rule.ip_range {
                if !net.contains(&ctx.client_ip) {
                    continue;
                }
            }
            if let Some(ref ws) = rule.workspace_match {
                if ws != "*" && !ws.eq_ignore_ascii_case(&target.workspace) {
                    continue;
                }
            }
            if let Some(ref lyr) = rule.layer_match {
                if lyr != "*" && !lyr.eq_ignore_ascii_case(&target.layer) {
                    continue;
                }
            }
            if let Some(ref svc) = rule.service_match {
                if svc != "*" && !svc.eq_ignore_ascii_case(&target.service) {
                    continue;
                }
            }
            if let Some(ref op) = rule.operation_match {
                if op != "*" && !op.eq_ignore_ascii_case(&target.operation) {
                    continue;
                }
            }
            return match rule.effect {
                gs_security::AclEffect::Allow => Ok(AclDecision {
                    allowed: true,
                    catalog_mode: rule.catalog_mode,
                    matched_rule_id: Some(rule.id),
                    row_filter: None,
                    allowed_attributes: rule.allowed_attributes.clone(),
                    allowed_area: rule.allowed_area.clone(),
                    allowed_area_crs: rule.allowed_area_crs.clone(),
                }),
                gs_security::AclEffect::Deny => {
                    Ok(AclDecision::deny(rule.catalog_mode, Some(rule.id)))
                }
            };
        }
        if index.default_allow {
            Ok(AclDecision::allow_all())
        } else {
            Ok(AclDecision::deny(index.default_catalog_mode, None))
        }
    }

    fn rewrite_vector_query(
        &self,
        decision: &AclDecision,
        query: &mut VectorQuery,
    ) -> GsResult<bool> {
        if !decision.allowed {
            return Ok(false);
        }
        if let Some(ref expr) = decision.row_filter {
            query.and_filter(expr.clone());
        }
        if let Some(ref allowed_attrs) = decision.allowed_attributes {
            query.restrict_properties(allowed_attrs);
        }
        if let Some(ref area) = decision.allowed_area {
            if let Some(fence_bbox) = gs_geo::geometry_bbox(area) {
                if !query.intersect_bbox(fence_bbox) {
                    return Ok(false);
                }
            }
            query.clip_geometry = Some(area.clone());
        }
        Ok(true)
    }

    fn rewrite_raster_plan(
        &self,
        decision: &AclDecision,
        plan: &mut RasterReadPlan,
    ) -> GsResult<bool> {
        if !decision.allowed {
            return Ok(false);
        }
        if let Some(ref area) = decision.allowed_area {
            if let Some(fence_bbox) = gs_geo::geometry_bbox(area) {
                match plan.bbox.intersection(&fence_bbox) {
                    Some(clipped) => plan.bbox = clipped,
                    None => return Ok(false),
                }
            }
            plan.acl_clip_geometry = Some(area.clone());
        }
        Ok(true)
    }
}

/// Shared application state facade passed into the `gs-ows` Axum router.
///
/// `apps/gs-server` constructs one `OwsAppState` by wiring its concrete engines and calls
/// [`crate::ows_router`] to mount all classic OGC endpoints (global + workspace + layer virtual services).
#[derive(Clone)]
pub struct OwsAppState {
    pub catalog: Arc<dyn CatalogSnapshotProvider>,
    pub data_provider: Arc<dyn OwsDataProvider>,
    pub renderer: Arc<dyn MapRenderer>,
    pub tile_cache: Option<Arc<dyn TileCacheEngine>>,
    pub acl_engine: Arc<dyn AclEngine>,
    pub filter_engine: Option<Arc<dyn FilterEngine>>,
    pub crs_registry: Option<Arc<dyn CrsRegistry>>,
    pub style_compiler: Option<Arc<dyn StyleCompiler>>,
    pub url_guard: Option<Arc<dyn OutboundUrlGuard>>,
    pub events: EventBus,
    pub gridsets: Arc<RwLock<BTreeMap<String, GridSet>>>,
    pub stored_queries: Arc<StoredQueryRegistry>,
    pub config: Arc<RwLock<OwsGlobalConfig>>,
    pub callbacks: Arc<RwLock<Vec<Arc<dyn DispatcherCallback>>>>,
    pub transaction_hooks: Arc<RwLock<Vec<Arc<dyn TransactionHook>>>>,
    pub memory_budget: Arc<MemoryBudget>,
    pub feature_info_template: Arc<RwLock<String>>,
    pub http_client: reqwest::Client,
}

impl fmt::Debug for OwsAppState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwsAppState")
            .field("has_tile_cache", &self.tile_cache.is_some())
            .field("has_filter_engine", &self.filter_engine.is_some())
            .field("has_crs_registry", &self.crs_registry.is_some())
            .field("has_style_compiler", &self.style_compiler.is_some())
            .field("has_url_guard", &self.url_guard.is_some())
            .field("gridset_count", &self.gridsets.read().len())
            .finish()
    }
}

impl OwsAppState {
    /// Construct a new `OwsAppState` with required core facades and sensible defaults for optional services.
    #[must_use]
    pub fn new(
        catalog: Arc<dyn CatalogSnapshotProvider>,
        data_provider: Arc<dyn OwsDataProvider>,
        renderer: Arc<dyn MapRenderer>,
        events: EventBus,
    ) -> Self {
        Self {
            catalog,
            data_provider,
            renderer,
            tile_cache: None,
            acl_engine: Arc::new(BasicAclEngine),
            filter_engine: None,
            crs_registry: None,
            style_compiler: None,
            url_guard: None,
            events,
            gridsets: Arc::new(RwLock::new(builtin_gridsets())),
            stored_queries: Arc::new(StoredQueryRegistry::default()),
            config: Arc::new(RwLock::new(OwsGlobalConfig::default())),
            callbacks: Arc::new(RwLock::new(Vec::new())),
            transaction_hooks: Arc::new(RwLock::new(Vec::new())),
            memory_budget: MemoryBudget::new(512 * 1024 * 1024),
            feature_info_template: Arc::new(RwLock::new(
                DEFAULT_FEATURE_INFO_HTML_TEMPLATE.to_owned(),
            )),
            http_client: reqwest::Client::new(),
        }
    }

    #[must_use]
    pub fn with_tile_cache(mut self, engine: Arc<dyn TileCacheEngine>) -> Self {
        self.tile_cache = Some(engine);
        self
    }

    #[must_use]
    pub fn with_acl_engine(mut self, engine: Arc<dyn AclEngine>) -> Self {
        self.acl_engine = engine;
        self
    }

    #[must_use]
    pub fn with_filter_engine(mut self, engine: Arc<dyn FilterEngine>) -> Self {
        self.filter_engine = Some(engine);
        self
    }

    #[must_use]
    pub fn with_crs_registry(mut self, registry: Arc<dyn CrsRegistry>) -> Self {
        self.crs_registry = Some(registry);
        self
    }

    #[must_use]
    pub fn with_style_compiler(mut self, compiler: Arc<dyn StyleCompiler>) -> Self {
        self.style_compiler = Some(compiler);
        self
    }

    #[must_use]
    pub fn with_url_guard(mut self, guard: Arc<dyn OutboundUrlGuard>) -> Self {
        self.url_guard = Some(guard);
        self
    }

    #[must_use]
    pub fn with_config(mut self, config: OwsGlobalConfig) -> Self {
        self.config = Arc::new(RwLock::new(config));
        self
    }

    #[must_use]
    pub fn with_memory_budget(mut self, budget: Arc<MemoryBudget>) -> Self {
        self.memory_budget = budget;
        self
    }

    /// Register a [`DispatcherCallback`] request lifecycle hook (`EXT-03`).
    pub fn add_callback(&self, cb: Arc<dyn DispatcherCallback>) {
        self.callbacks.write().push(cb);
    }

    /// Register a WFS-T [`TransactionHook`] (`WFST-08`).
    pub fn add_transaction_hook(&self, hook: Arc<dyn TransactionHook>) {
        self.transaction_hooks.write().push(hook);
    }

    /// Register or replace a custom [`GridSet`].
    pub fn register_gridset(&self, gridset: GridSet) {
        self.gridsets.write().insert(gridset.name.clone(), gridset);
    }

    /// Read the current consistent [`CatalogSnapshot`].
    #[must_use]
    pub fn snapshot(&self) -> Arc<CatalogSnapshot> {
        self.catalog.snapshot()
    }
}
