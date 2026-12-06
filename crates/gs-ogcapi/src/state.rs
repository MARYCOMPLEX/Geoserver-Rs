//! Shared application state (`OgcApiAppState`), store resolution, and ACL helper layer.

use crate::common::html::HtmlRenderer;
use crate::common::problem::DEFAULT_API_VERSION;
use crate::processes::{ProcessLimits, ProcessRegistry};
use crate::tiles::GridSetRegistry;
use async_trait::async_trait;
use dashmap::DashMap;
use gs_catalog::{
    CatalogEngine, CatalogSnapshot, LayerInfo, ResourceInfo, StoreInfo, WorkspaceInfo,
};
use gs_cql2::FilterEngine;
use gs_crs::CrsRegistry;
use gs_kernel::{
    BackgroundTaskRegistry, CancellationToken, GsError, GsResult, MemoryBudget, RequestContext,
    StoreId,
};
use gs_render::MapRenderer;
use gs_security::{AccessMode, AclDecision, AclEffect, AclEngine, AclTarget, CatalogMode};
use gs_store_api::{StoreFactoryRegistry, StoreHandle};
use gs_style::StyleCompiler;
use gs_tilecache::TileCacheEngine;
use std::sync::Arc;

/// Service-level configuration for the OGC API suite.
#[derive(Debug, Clone)]
pub struct OgcApiConfig {
    pub service_title: String,
    pub service_description: String,
    pub api_version: String,
    pub default_limit: u64,
    pub max_limit: u64,
    pub max_map_width: u32,
    pub max_map_height: u32,
    /// Optional explicit external public base URL (e.g. `https://maps.example.org`).
    /// Defaults to relative URLs (`/geoserver/...`) so responses remain portable and offline-safe.
    pub base_url: Option<String>,
}

impl Default for OgcApiConfig {
    fn default() -> Self {
        Self {
            service_title: "GeoServer-RS".to_owned(),
            service_description: "Clean-room Rust OGC API Suite (Features, Tiles, Maps, Styles, Coverages, Processes)".to_owned(),
            api_version: DEFAULT_API_VERSION.to_owned(),
            default_limit: 10,
            max_limit: 10_000,
            max_map_width: 4096,
            max_map_height: 4096,
            base_url: None,
        }
    }
}

/// Pluggable runtime store handle resolver decoupling `gs-ogcapi` from concrete store pool wiring.
#[async_trait]
pub trait StoreResolver: Send + Sync + 'static {
    async fn resolve_store(&self, ctx: &RequestContext, store: &StoreInfo)
        -> GsResult<StoreHandle>;
}

/// Thread-safe in-memory [`StoreResolver`] storing pre-opened [`StoreHandle`] instances by [`StoreId`].
#[derive(Debug, Default)]
pub struct InMemoryStoreResolver {
    handles: DashMap<StoreId, StoreHandle>,
}

impl InMemoryStoreResolver {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Register or replace a live [`StoreHandle`] for `store_id`.
    pub fn insert(&self, store_id: StoreId, handle: StoreHandle) {
        self.handles.insert(store_id, handle);
    }

    /// Remove a registered store handle.
    pub fn remove(&self, store_id: StoreId) -> Option<StoreHandle> {
        self.handles.remove(&store_id).map(|(_, v)| v)
    }
}

#[async_trait]
impl StoreResolver for InMemoryStoreResolver {
    async fn resolve_store(
        &self,
        _ctx: &RequestContext,
        store: &StoreInfo,
    ) -> GsResult<StoreHandle> {
        if !store.enabled {
            return Err(GsError::Store {
                message: format!("store '{}' is disabled", store.name),
            });
        }
        self.handles
            .get(&store.id)
            .map(|entry| entry.value().clone())
            .ok_or_else(|| GsError::not_found("store", &store.name))
    }
}

/// Factory-backed [`StoreResolver`] caching opened handles keyed by `(StoreId, version)`.
pub struct FactoryStoreResolver {
    registry: Arc<StoreFactoryRegistry>,
    cache: DashMap<(StoreId, u64), StoreHandle>,
}

impl std::fmt::Debug for FactoryStoreResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FactoryStoreResolver")
            .field("cached_stores", &self.cache.len())
            .finish()
    }
}

impl FactoryStoreResolver {
    #[must_use]
    pub fn new(registry: Arc<StoreFactoryRegistry>) -> Arc<Self> {
        Arc::new(Self {
            registry,
            cache: DashMap::new(),
        })
    }

    /// Invalidate cached entries for a store.
    pub fn invalidate(&self, store_id: StoreId) {
        self.cache.retain(|k, _| k.0 != store_id);
    }
}

#[async_trait]
impl StoreResolver for FactoryStoreResolver {
    async fn resolve_store(
        &self,
        ctx: &RequestContext,
        store: &StoreInfo,
    ) -> GsResult<StoreHandle> {
        if !store.enabled {
            return Err(GsError::Store {
                message: format!("store '{}' is disabled", store.name),
            });
        }
        let key = (store.id, store.version);
        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit.value().clone());
        }
        let opened = self
            .registry
            .open(ctx, &store.store_type, &store.connection_params)
            .await?;
        self.cache.insert(key, opened.clone());
        Ok(opened)
    }
}

/// Resolved catalog collection bundle used across Features, Tiles, Maps, Styles, and Coverages.
#[derive(Debug, Clone)]
pub struct ResolvedCollection {
    /// Public OGC collection identifier (`"ws:layer"` globally, or `"layer"` inside a workspace scope).
    pub collection_id: String,
    pub workspace: Arc<WorkspaceInfo>,
    pub store: Arc<StoreInfo>,
    pub resource: Arc<ResourceInfo>,
    pub layer: Arc<LayerInfo>,
    pub acl_decision: AclDecision,
}

/// Unified state shared by all 6 OGC API Axum routers.
pub struct OgcApiAppState {
    pub catalog: Arc<CatalogEngine>,
    pub stores: Arc<dyn StoreResolver>,
    pub tasks: Arc<BackgroundTaskRegistry>,
    pub memory_budget: Arc<MemoryBudget>,
    pub acl: Option<Arc<dyn AclEngine>>,
    pub filter_engine: Option<Arc<dyn FilterEngine>>,
    pub crs_registry: Option<Arc<dyn CrsRegistry>>,
    pub style_compiler: Option<Arc<dyn StyleCompiler>>,
    pub renderer: Option<Arc<dyn MapRenderer>>,
    pub tile_cache: Option<Arc<dyn TileCacheEngine>>,
    pub gridsets: Arc<GridSetRegistry>,
    pub processes: Arc<ProcessRegistry>,
    pub html: Arc<HtmlRenderer>,
    pub config: OgcApiConfig,
}

impl std::fmt::Debug for OgcApiAppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OgcApiAppState")
            .field("catalog", &self.catalog)
            .field("tasks", &self.tasks)
            .field("memory_budget", &self.memory_budget)
            .field("has_acl", &self.acl.is_some())
            .field("has_filter_engine", &self.filter_engine.is_some())
            .field("has_crs_registry", &self.crs_registry.is_some())
            .field("has_style_compiler", &self.style_compiler.is_some())
            .field("has_renderer", &self.renderer.is_some())
            .field("has_tile_cache", &self.tile_cache.is_some())
            .field("gridsets", &self.gridsets)
            .field("processes", &self.processes)
            .field("config", &self.config)
            .finish()
    }
}

impl OgcApiAppState {
    /// Start building an [`OgcApiAppState`] with required `catalog` and `stores`.
    #[must_use]
    pub fn builder(
        catalog: Arc<CatalogEngine>,
        stores: Arc<dyn StoreResolver>,
    ) -> OgcApiAppStateBuilder {
        OgcApiAppStateBuilder::new(catalog, stores)
    }

    /// Evaluate ACL rules for a target collection/service/operation.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_acl(
        &self,
        ctx: &RequestContext,
        snapshot: &CatalogSnapshot,
        workspace: &str,
        layer: &str,
        service: &str,
        operation: &str,
        mode: AccessMode,
    ) -> GsResult<AclDecision> {
        let target = AclTarget {
            workspace: workspace.to_owned(),
            layer: layer.to_owned(),
            service: service.to_owned(),
            operation: operation.to_owned(),
        };
        if let Some(acl) = &self.acl {
            return acl.evaluate(&snapshot.acl_index, ctx, &target, mode);
        }

        // Built-in fallback ACL evaluation when no external AclEngine is wired.
        if ctx.principal.is_admin() {
            return Ok(AclDecision::allow_all());
        }
        let idx = &snapshot.acl_index;
        if idx.rules.is_empty() {
            // If no explicit ACL rules exist in the catalog snapshot, allow reads by default
            // and allow writes unless default_allow was explicitly configured false with rules.
            return Ok(AclDecision::allow_all());
        }
        for rule in &idx.rules {
            if rule.access_mode != mode {
                continue;
            }
            if let Some(ref rm) = rule.role_match {
                if rm != "*" && !ctx.principal.has_role(rm) {
                    continue;
                }
            }
            if let Some(ref um) = rule.user_match {
                if um != "*" && ctx.principal.username != *um {
                    continue;
                }
            }
            if let Some(ref wm) = rule.workspace_match {
                if wm != "*" && wm != workspace {
                    continue;
                }
            }
            if let Some(ref lm) = rule.layer_match {
                if lm != "*" && lm != layer {
                    continue;
                }
            }
            if let Some(ref sm) = rule.service_match {
                if sm != "*" && !sm.eq_ignore_ascii_case(service) {
                    continue;
                }
            }
            if let Some(ref om) = rule.operation_match {
                if om != "*" && !om.eq_ignore_ascii_case(operation) {
                    continue;
                }
            }
            return match rule.effect {
                AclEffect::Allow => Ok(AclDecision {
                    allowed: true,
                    catalog_mode: rule.catalog_mode,
                    matched_rule_id: Some(rule.id),
                    row_filter: None,
                    allowed_attributes: rule.allowed_attributes.clone(),
                    allowed_area: rule.allowed_area.clone(),
                    allowed_area_crs: rule.allowed_area_crs.clone(),
                }),
                AclEffect::Deny => Ok(AclDecision::deny(rule.catalog_mode, Some(rule.id))),
            };
        }

        if idx.default_allow {
            Ok(AclDecision::allow_all())
        } else {
            Ok(AclDecision::deny(idx.default_catalog_mode, None))
        }
    }

    /// Enforce an [`AclDecision`], mapping denials according to [`CatalogMode`] (`ACL-05`).
    pub fn enforce_acl(
        &self,
        ctx: &RequestContext,
        decision: &AclDecision,
        entity: &str,
        identifier: &str,
    ) -> GsResult<()> {
        if decision.allowed {
            return Ok(());
        }
        match decision.catalog_mode {
            CatalogMode::Hide => Err(GsError::not_found(entity, identifier)),
            CatalogMode::Mixed | CatalogMode::Challenge => {
                if ctx.principal.is_anonymous() {
                    Err(GsError::Unauthorized {
                        message: format!(
                            "authentication required to access {entity} '{identifier}'"
                        ),
                    })
                } else {
                    Err(GsError::Forbidden {
                        message: format!("access denied to {entity} '{identifier}'"),
                    })
                }
            }
        }
    }
}

/// Fluent builder for [`OgcApiAppState`].
pub struct OgcApiAppStateBuilder {
    catalog: Arc<CatalogEngine>,
    stores: Arc<dyn StoreResolver>,
    tasks: Option<Arc<BackgroundTaskRegistry>>,
    memory_budget: Option<Arc<MemoryBudget>>,
    acl: Option<Arc<dyn AclEngine>>,
    filter_engine: Option<Arc<dyn FilterEngine>>,
    crs_registry: Option<Arc<dyn CrsRegistry>>,
    style_compiler: Option<Arc<dyn StyleCompiler>>,
    renderer: Option<Arc<dyn MapRenderer>>,
    tile_cache: Option<Arc<dyn TileCacheEngine>>,
    gridsets: Option<Arc<GridSetRegistry>>,
    processes: Option<Arc<ProcessRegistry>>,
    process_limits: ProcessLimits,
    config: OgcApiConfig,
}

impl std::fmt::Debug for OgcApiAppStateBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OgcApiAppStateBuilder")
            .field("config", &self.config)
            .finish()
    }
}

impl OgcApiAppStateBuilder {
    #[must_use]
    pub fn new(catalog: Arc<CatalogEngine>, stores: Arc<dyn StoreResolver>) -> Self {
        Self {
            catalog,
            stores,
            tasks: None,
            memory_budget: None,
            acl: None,
            filter_engine: None,
            crs_registry: None,
            style_compiler: None,
            renderer: None,
            tile_cache: None,
            gridsets: None,
            processes: None,
            process_limits: ProcessLimits::default(),
            config: OgcApiConfig::default(),
        }
    }

    #[must_use]
    pub fn tasks(mut self, tasks: Arc<BackgroundTaskRegistry>) -> Self {
        self.tasks = Some(tasks);
        self
    }

    #[must_use]
    pub fn memory_budget(mut self, budget: Arc<MemoryBudget>) -> Self {
        self.memory_budget = Some(budget);
        self
    }

    #[must_use]
    pub fn acl(mut self, acl: Arc<dyn AclEngine>) -> Self {
        self.acl = Some(acl);
        self
    }

    #[must_use]
    pub fn filter_engine(mut self, engine: Arc<dyn FilterEngine>) -> Self {
        self.filter_engine = Some(engine);
        self
    }

    #[must_use]
    pub fn crs_registry(mut self, registry: Arc<dyn CrsRegistry>) -> Self {
        self.crs_registry = Some(registry);
        self
    }

    #[must_use]
    pub fn style_compiler(mut self, compiler: Arc<dyn StyleCompiler>) -> Self {
        self.style_compiler = Some(compiler);
        self
    }

    #[must_use]
    pub fn renderer(mut self, renderer: Arc<dyn MapRenderer>) -> Self {
        self.renderer = Some(renderer);
        self
    }

    #[must_use]
    pub fn tile_cache(mut self, tile_cache: Arc<dyn TileCacheEngine>) -> Self {
        self.tile_cache = Some(tile_cache);
        self
    }

    #[must_use]
    pub fn gridsets(mut self, gridsets: Arc<GridSetRegistry>) -> Self {
        self.gridsets = Some(gridsets);
        self
    }

    #[must_use]
    pub fn processes(mut self, processes: Arc<ProcessRegistry>) -> Self {
        self.processes = Some(processes);
        self
    }

    #[must_use]
    pub fn process_limits(mut self, limits: ProcessLimits) -> Self {
        self.process_limits = limits;
        self
    }

    #[must_use]
    pub fn config(mut self, config: OgcApiConfig) -> Self {
        self.config = config;
        self
    }

    #[must_use]
    pub fn build(self) -> Arc<OgcApiAppState> {
        let tasks = self
            .tasks
            .unwrap_or_else(|| BackgroundTaskRegistry::new(CancellationToken::new()));
        let memory_budget = self
            .memory_budget
            .unwrap_or_else(|| MemoryBudget::from_mib(256));
        let gridsets = self
            .gridsets
            .unwrap_or_else(|| Arc::new(GridSetRegistry::with_builtin_gridsets()));
        let processes = self.processes.unwrap_or_else(|| {
            Arc::new(ProcessRegistry::with_builtin_processes(
                self.process_limits,
                Arc::clone(&self.catalog),
                Arc::clone(&self.stores),
                self.crs_registry.clone(),
            ))
        });

        Arc::new(OgcApiAppState {
            catalog: self.catalog,
            stores: self.stores,
            tasks,
            memory_budget,
            acl: self.acl,
            filter_engine: self.filter_engine,
            crs_registry: self.crs_registry,
            style_compiler: self.style_compiler,
            renderer: self.renderer,
            tile_cache: self.tile_cache,
            gridsets,
            processes,
            html: Arc::new(HtmlRenderer::new()),
            config: self.config,
        })
    }
}
