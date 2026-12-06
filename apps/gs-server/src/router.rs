//! Unified Axum application state, graded QoS concurrency pools, workspace module
//! registration, extension hook wiring, and `build_app_router(...)` (`D-01`, `QOS-01`, `OBS-04`, `OBS-09`).

use crate::assets::{
    has_embedded_assets, has_embedded_ui, serve_basemap_asset, serve_embedded_ui_fallback,
    serve_embedded_ui_root, serve_font_glyphs, serve_font_registry, serve_ogc_schema,
    serve_sprites_asset, EmbeddedCrsIndex, OfflineAssetStore,
};
use crate::config::{QosConfig, ServerConfig};
use crate::logging::LogReloadHandle;
use crate::security::{
    admin_auth_middleware, host_and_origin_guard_middleware, ogc_auth_gate_middleware,
    problem_json_response, request_context_and_cancellation_middleware,
    security_headers_middleware, SecurityMiddlewareState,
};
use async_trait::async_trait;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use compact_str::CompactString;
use gs_admin_api::{PageParams, PageResponse};
use gs_catalog::{
    CatalogEngine, CatalogRepository, CatalogSnapshot, LayerGroupInfo, LayerInfo, ResourceInfo,
    StoreInfo, StyleInfo, WorkspaceInfo,
};
use gs_cql2::FilterEngine;
use gs_crs::{CrsRef, CrsRegistry};
use gs_kernel::{
    xml_escape, BackgroundTaskRegistry, EventBus, GsError, GsResult, HealthRegistry, HealthStatus,
    LayerGroupId, LayerId, MemoryBudget, ModuleCategory, ModuleRegistry, ModuleStatus,
    RequestContext, ResourceId, SecretString, ShutdownCoordinator, StoreId, StyleId, WorkspaceId,
};
use gs_ogcapi::{OgcApiKind, OgcLink};
use gs_ows::{OwsRequest, OwsServiceType};
use gs_render::MapRenderer;
use gs_security::{AclEngine, OutboundUrlGuard};
use gs_store_api::StoreFactoryRegistry;
use gs_store_gdal::GdalExtensionConfig;
use gs_style::StyleCompiler;
use gs_tilecache::TileCacheEngine;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;

/// Build metadata compiled in via `build.rs` (`REPO-17`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildInfo {
    pub name: String,
    pub version: String,
    pub git_sha: String,
    pub build_timestamp: String,
    pub target: String,
    pub profile: String,
    pub features: Vec<String>,
    pub embedded_ui: bool,
    pub embedded_assets: bool,
}

impl BuildInfo {
    #[must_use]
    pub fn current() -> Self {
        let mut features = vec![
            "pure-rust-core".to_owned(),
            "rustls-ring".to_owned(),
            "sqlite-wal".to_owned(),
        ];
        if gs_store_gdal::is_compiled_in() {
            features.push("gdal-ext".to_owned());
        }
        if has_embedded_ui() {
            features.push("embedded-ui".to_owned());
        }
        if has_embedded_assets() {
            features.push("embedded-offline-assets".to_owned());
        }
        Self {
            name: "geoserver-rs".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            git_sha: option_env!("GS_BUILD_GIT_SHA")
                .unwrap_or("unknown")
                .to_owned(),
            build_timestamp: option_env!("GS_BUILD_TIMESTAMP")
                .unwrap_or("unknown")
                .to_owned(),
            target: option_env!("GS_BUILD_TARGET")
                .unwrap_or("unknown")
                .to_owned(),
            profile: option_env!("GS_BUILD_PROFILE")
                .unwrap_or("unknown")
                .to_owned(),
            features,
            embedded_ui: has_embedded_ui(),
            embedded_assets: has_embedded_assets(),
        }
    }
}

/// Graded concurrency semaphore pools (`QOS-01`, `QOS-02`, `§8.3`).
#[derive(Debug)]
pub struct QosLimiters {
    pub global: Arc<Semaphore>,
    pub render: Arc<Semaphore>,
    pub tile: Arc<Semaphore>,
    pub wfs_export: Arc<Semaphore>,
    pub wcs: Arc<Semaphore>,
    pub admin: Arc<Semaphore>,
}

impl QosLimiters {
    #[must_use]
    pub fn from_config(cfg: &QosConfig) -> Self {
        Self {
            global: Arc::new(Semaphore::new(cfg.global_max_concurrency.max(1))),
            render: Arc::new(Semaphore::new(cfg.render_concurrency.max(1))),
            tile: Arc::new(Semaphore::new(cfg.tile_concurrency.max(1))),
            wfs_export: Arc::new(Semaphore::new(cfg.wfs_export_concurrency.max(1))),
            wcs: Arc::new(Semaphore::new(cfg.wcs_concurrency.max(1))),
            admin: Arc::new(Semaphore::new(cfg.admin_concurrency.max(1))),
        }
    }
}

/// Clean cross-crate integration hooks populated by `@git-integrator` once all Wave 1 crates merge.
///
/// Each field is optional so `gs-server` compiles and runs cleanly against the current crate
/// contracts on `main` while providing drop-in mount points for every subsystem.
#[derive(Default)]
pub struct ExtensionHooks {
    pub ows_router: Option<Router>,
    pub ogcapi_router: Option<Router>,
    pub admin_router: Option<Router>,
    pub acl_engine: Option<Arc<dyn AclEngine>>,
    pub outbound_guard: Option<Arc<dyn OutboundUrlGuard>>,
    pub filter_engine: Option<Arc<dyn FilterEngine>>,
    pub style_compiler: Option<Arc<dyn StyleCompiler>>,
    pub renderer: Option<Arc<dyn MapRenderer>>,
    pub tile_cache: Option<Arc<dyn TileCacheEngine>>,
    pub crs_registry: Option<Arc<dyn CrsRegistry>>,
}

impl fmt::Debug for ExtensionHooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExtensionHooks")
            .field("has_ows_router", &self.ows_router.is_some())
            .field("has_ogcapi_router", &self.ogcapi_router.is_some())
            .field("has_admin_router", &self.admin_router.is_some())
            .field("has_acl_engine", &self.acl_engine.is_some())
            .field("has_outbound_guard", &self.outbound_guard.is_some())
            .field("has_filter_engine", &self.filter_engine.is_some())
            .field("has_style_compiler", &self.style_compiler.is_some())
            .field("has_renderer", &self.renderer.is_some())
            .field("has_tile_cache", &self.tile_cache.is_some())
            .field("has_crs_registry", &self.crs_registry.is_some())
            .finish()
    }
}

/// Core shared runtime state passed into [`build_app_router`].
pub struct AppState {
    pub config: Arc<ServerConfig>,
    pub build_info: BuildInfo,
    pub started_at: DateTime<Utc>,
    pub shutdown: Arc<ShutdownCoordinator>,
    pub health: Arc<HealthRegistry>,
    pub modules: Arc<ModuleRegistry>,
    pub events: EventBus,
    pub memory_budget: Arc<MemoryBudget>,
    pub tasks: Arc<BackgroundTaskRegistry>,
    pub catalog: Arc<CatalogEngine>,
    pub store_registry: Arc<StoreFactoryRegistry>,
    pub crs_registry: Arc<dyn CrsRegistry>,
    pub assets: Arc<OfflineAssetStore>,
    pub qos: Arc<QosLimiters>,
    pub session_token: Option<SecretString>,
    pub prometheus: Option<PrometheusHandle>,
    pub log_reload: Option<LogReloadHandle>,
    pub hooks: Arc<ExtensionHooks>,
}

impl fmt::Debug for AppState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppState")
            .field("mode", &self.config.mode)
            .field("safe_mode", &self.config.safe_mode)
            .field("bind_addr", &self.config.bind_addr)
            .field("data_dir", &self.config.data_dir)
            .field("has_session_token", &self.session_token.is_some())
            .field("hooks", &self.hooks)
            .finish()
    }
}

impl AppState {
    /// Construct a fully wired [`AppState`] from [`ServerConfig`], optional SQLite pool,
    /// optional desktop session token, and optional cross-crate [`ExtensionHooks`].
    pub async fn initialize(
        config: ServerConfig,
        sqlite_pool: Option<SqlitePool>,
        session_token: Option<SecretString>,
        log_reload: Option<LogReloadHandle>,
        install_global_prometheus: bool,
        hooks: ExtensionHooks,
    ) -> GsResult<Arc<Self>> {
        let config = Arc::new(config);
        let shutdown = ShutdownCoordinator::new();
        let health = HealthRegistry::new();
        let modules = ModuleRegistry::new();
        let events = EventBus::new(256);
        let memory_budget = MemoryBudget::new(config.max_memory_mb.saturating_mul(1024 * 1024));
        let tasks = BackgroundTaskRegistry::new(shutdown.token());
        let store_registry = StoreFactoryRegistry::new();

        // Wire pure-Rust built-in stores and (when not in --safe-mode) optional GDAL extension (`DSK-31`)
        gs_stores::register_builtin_stores(&store_registry);
        if !config.safe_mode && gs_store_gdal::is_compiled_in() {
            gs_store_gdal::register_gdal_stores(
                &store_registry,
                &GdalExtensionConfig {
                    enabled: true,
                    ..GdalExtensionConfig::default()
                },
            );
        }

        // Register all workspace crate module statuses (`KRN-23`)
        register_workspace_modules(&modules, config.safe_mode);

        // Initialize catalog repository + lock-free ArcSwap snapshot
        let repo: Arc<dyn CatalogRepository> = match sqlite_pool {
            Some(pool) => Arc::new(BootstrapSqliteCatalogRepo::new(pool, config.safe_mode)),
            None => Arc::new(InMemoryCatalogRepo),
        };
        let initial_snapshot = repo.load_full_snapshot().await?;
        let catalog = CatalogEngine::new(initial_snapshot, repo, events.clone());

        let crs_registry: Arc<dyn CrsRegistry> = hooks
            .crs_registry
            .clone()
            .unwrap_or_else(|| Arc::new(EmbeddedCrsIndex::load(Some(&config.data_dir))));

        let assets = Arc::new(OfflineAssetStore::new(config.data_dir.clone()));
        let qos = Arc::new(QosLimiters::from_config(&config.qos));

        let prometheus = if install_global_prometheus {
            PrometheusBuilder::new().install_recorder().ok()
        } else {
            Some(PrometheusBuilder::new().build_recorder().handle())
        };

        health.set_component(
            "catalog",
            HealthStatus::Healthy,
            Some(if config.safe_mode {
                "read-only safe mode".to_owned()
            } else {
                "ready".to_owned()
            }),
        );
        health.set_component("crs_registry", HealthStatus::Healthy, None);
        health.set_component(
            "embedded_ui",
            HealthStatus::Healthy,
            Some(if has_embedded_ui() {
                "embedded ui/dist".to_owned()
            } else {
                "offline fallback page".to_owned()
            }),
        );

        Ok(Arc::new(Self {
            config,
            build_info: BuildInfo::current(),
            started_at: Utc::now(),
            shutdown,
            health,
            modules,
            events,
            memory_budget,
            tasks,
            catalog,
            store_registry,
            crs_registry,
            assets,
            qos,
            session_token,
            prometheus,
            log_reload,
            hooks: Arc::new(hooks),
        }))
    }
}

/// Register every workspace subsystem into [`ModuleRegistry`] (`KRN-23`, `DSK-31`).
pub fn register_workspace_modules(registry: &ModuleRegistry, safe_mode: bool) {
    let ver = env!("CARGO_PKG_VERSION").to_owned();
    let core_modules: &[(&str, &str, ModuleCategory, &[&str])] = &[
        ("gs-kernel", "GeoServer-RS Micro-Kernel", ModuleCategory::Core, &["RFC 7807", "RFC 9562", "ISO 8601"]),
        ("gs-geo", "Geometry & Spatial Operators", ModuleCategory::Core, &["ISO 19125-1", "RFC 7946"]),
        ("gs-crs", "Coordinate Reference System Registry", ModuleCategory::Core, &["ISO 19111", "EPSG"]),
        ("gs-cql2", "CQL / ECQL / CQL2 / FES Filter Engine", ModuleCategory::Core, &["OGC API Features Part 3", "FES 2.0"]),
        ("gs-catalog", "Lock-Free RCU Catalog Engine", ModuleCategory::Core, &["ArcSwap", "imbl"]),
        ("gs-security", "Authentication & Streaming Spatial ACL", ModuleCategory::Security, &["JWT", "Argon2id", "OIDC"]),
        ("gs-store-api", "Data Store Trait Contracts", ModuleCategory::Store, &["OGC SFA"]),
        ("gs-style", "Unified StyleIR (SLD / MapLibre)", ModuleCategory::Style, &["OGC SLD 1.0", "OGC SE 1.1", "MapLibre Style v8"]),
        ("gs-render", "CPU Cartographic Renderer & Encoders", ModuleCategory::Render, &["tiny-skia", "MVT 2.1"]),
        ("gs-tilecache", "Built-in Metatile & Singleflight Cache", ModuleCategory::Cache, &["OGC 2D TileMatrixSet"]),
        ("gs-ows", "Classic OGC Web Services (WMS/WFS/WCS/WMTS)", ModuleCategory::Protocol, &["WMS 1.1.1/1.3.0", "WFS 1.1/2.0", "WMTS 1.0", "WCS 2.0.1"]),
        ("gs-ogcapi", "Modern OGC API Suite", ModuleCategory::Protocol, &["Features", "Tiles", "Maps", "Styles", "Coverages", "Processes"]),
        ("gs-admin-api", "Control Plane REST API (/api/v1)", ModuleCategory::Protocol, &["OpenAPI 3.1"]),
        ("gs-migrator", "Legacy GeoServer data_dir Importer", ModuleCategory::Extension, &["MIG-01"]),
        ("gs-server", "Unified Headless Server & Desktop Sidecar", ModuleCategory::Core, &["HTTP/1.1", "HTTP/2", "rustls"]),
    ];

    for &(id, name, category, standards) in core_modules {
        registry.register(ModuleStatus {
            id: id.to_owned(),
            name: name.to_owned(),
            component: id.to_owned(),
            category,
            version: ver.clone(),
            is_available: true,
            is_enabled: true,
            message: None,
            standards: standards.iter().map(|s| (*s).to_owned()).collect(),
        });
    }

    registry.register(gs_stores::module_status());

    let mut gdal_status = gs_store_gdal::module_status();
    if safe_mode {
        gdal_status.is_enabled = false;
        gdal_status.message = Some("Disabled in --safe-mode (DSK-31)".to_owned());
    }
    registry.register(gdal_status);
}

/// Build the complete GeoServer-RS Axum [`Router`] wiring OWS, OGC API, Admin API,
/// security middleware (`Host`/`Origin`/token), `DropGuard` cancellation, observability probes,
/// offline cartographic assets, and the embedded Web UI SPA (`D-01`, `B3`, `B7`, `OFF-01`).
pub fn build_app_router(state: Arc<AppState>) -> Router {
    let trusted_proxies = state
        .config
        .parsed_trusted_proxies()
        .unwrap_or_default();
    let sec_state = Arc::new(SecurityMiddlewareState::new(
        Arc::clone(&state.config),
        trusted_proxies,
        state.session_token.clone(),
        Arc::clone(&state.shutdown),
    ));

    // 1. Management API (`/api/v1/*`) — strict Origin guard + Bearer auth, ZERO CORS (`B3`, `SEC-03`)
    let admin_routes = if let Some(ref custom) = state.hooks.admin_router {
        custom.clone()
    } else {
        Router::new()
            .route("/system/status", get(admin_system_status))
            .route("/system/modules", get(admin_system_modules))
            .route("/system/log-level", post(admin_set_log_level))
            .route("/crs", get(admin_crs_search))
            .route("/crs/{code}", get(admin_crs_get))
            .route("/workspaces", get(admin_list_workspaces))
            .route("/layers", get(admin_list_layers))
            .route("/tasks", get(admin_list_tasks))
            .with_state(Arc::clone(&state))
    }
    .layer(middleware::from_fn_with_state(
        Arc::clone(&sec_state),
        admin_auth_middleware,
    ));

    // 2. OGC endpoints (`/geoserver/*`) — scoped OGC CORS allowed (`SEC-03`), optional LAN auth gate
    let ogc_cors = build_ogc_cors_layer(&state.config.http.ogc_cors_allowed_origins);

    let ows_routes = if let Some(ref custom) = state.hooks.ows_router {
        custom.clone()
    } else {
        Router::new()
            .route("/ows", get(ows_dispatch_handler).post(ows_dispatch_handler))
            .route("/wms", get(ows_wms_handler).post(ows_wms_handler))
            .route("/wfs", get(ows_wfs_handler).post(ows_wfs_handler))
            .route("/wcs", get(ows_wcs_handler).post(ows_wcs_handler))
            .route(
                "/gwc/service/wmts",
                get(ows_wmts_handler).post(ows_wmts_handler),
            )
            // Workspace-scoped virtual services (`§7`, `OWS-01`)
            .route(
                "/{workspace}/ows",
                get(ows_workspace_handler).post(ows_workspace_handler),
            )
            .route(
                "/{workspace}/wms",
                get(ows_workspace_wms_handler).post(ows_workspace_wms_handler),
            )
            .route(
                "/{workspace}/wfs",
                get(ows_workspace_wfs_handler).post(ows_workspace_wfs_handler),
            )
            .route(
                "/{workspace}/wcs",
                get(ows_workspace_wcs_handler).post(ows_workspace_wcs_handler),
            )
            .route(
                "/{workspace}/gwc/service/wmts",
                get(ows_workspace_wmts_handler).post(ows_workspace_wmts_handler),
            )
            // Layer-scoped virtual services (`§7`, `OWS-01`)
            .route(
                "/{workspace}/{layer}/ows",
                get(ows_layer_handler).post(ows_layer_handler),
            )
            .route(
                "/{workspace}/{layer}/wms",
                get(ows_layer_wms_handler).post(ows_layer_wms_handler),
            )
            .with_state(Arc::clone(&state))
    };

    let ogcapi_routes = if let Some(ref custom) = state.hooks.ogcapi_router {
        custom.clone()
    } else {
        Router::new()
            .route("/ogc/{api}/v1", get(ogcapi_landing_handler))
            .route("/ogc/{api}/v1/conformance", get(ogcapi_conformance_handler))
            .route("/ogc/{api}/v1/collections", get(ogcapi_collections_handler))
            .route("/{workspace}/ogc/{api}/v1", get(ogcapi_workspace_landing_handler))
            .with_state(Arc::clone(&state))
    };

    let geoserver_router = ows_routes
        .merge(ogcapi_routes)
        .layer(ogc_cors)
        .layer(middleware::from_fn_with_state(
            Arc::clone(&sec_state),
            ogc_auth_gate_middleware,
        ));

    // 3. Offline cartographic assets (`/assets/basemap/...`, `/fonts/...`, `/sprites/...`, `/schemas/...`)
    let offline_asset_routes = Router::new()
        .route("/assets/basemap/{*path}", get(serve_basemap_asset))
        .route("/fonts/registry.json", get(serve_font_registry))
        .route("/fonts/{fontstack}/{range}", get(serve_font_glyphs))
        .route("/sprites/{*path}", get(serve_sprites_asset))
        .route("/schemas/{*path}", get(serve_ogc_schema))
        .with_state(Arc::clone(&state.assets));

    // 4. Embedded offline Web UI SPA routes (uses `.fallback(...)` to avoid wildcard conflicts)
    let ui_routes = Router::new()
        .route("/", get(serve_embedded_ui_root))
        .fallback(serve_embedded_ui_fallback)
        .with_state(Arc::clone(&state.assets));

    // 5. Observability & health probes (`/healthz`, `/readyz`, `/metrics`)
    let probe_routes = Router::new()
        .route("/healthz", get(healthz_handler))
        .route("/readyz", get(readyz_handler))
        .route("/metrics", get(metrics_handler))
        .with_state(Arc::clone(&state));

    // Combine routers with ordered outer security, body limit, compression, and RequestContext layers
    Router::new()
        .merge(probe_routes)
        .nest("/api/v1", admin_routes)
        .nest("/geoserver", geoserver_router)
        .merge(offline_asset_routes)
        .merge(ui_routes)
        .layer(middleware::from_fn_with_state(
            Arc::clone(&sec_state),
            request_context_and_cancellation_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&sec_state),
            host_and_origin_guard_middleware,
        ))
        .layer(RequestBodyLimitLayer::new(state.config.http.max_body_bytes))
        .layer(CompressionLayer::new())
        .layer(middleware::from_fn_with_state(
            sec_state,
            security_headers_middleware,
        ))
}

fn build_ogc_cors_layer(origins: &[String]) -> CorsLayer {
    let base = CorsLayer::new()
        .allow_methods([Method::GET, Method::POST, Method::HEAD, Method::OPTIONS])
        .allow_headers([
            header::CONTENT_TYPE,
            header::ACCEPT,
            header::AUTHORIZATION,
            header::HeaderName::from_static("x-api-key"),
        ]);

    if origins.is_empty() || origins.iter().any(|o| o.trim() == "*") {
        base.allow_origin(AllowOrigin::any())
    } else {
        let parsed: Vec<HeaderValue> = origins
            .iter()
            .filter_map(|o| HeaderValue::from_str(o.trim()).ok())
            .collect();
        base.allow_origin(AllowOrigin::list(parsed))
    }
}

/* -------------------------------------------------------------------------- */
/* Probe & Metrics Handlers (`OBS-04`, `OBS-09`)                              */
/* -------------------------------------------------------------------------- */

async fn healthz_handler(State(state): State<Arc<AppState>>) -> Response {
    let report = state.health.report();
    let status = match report.status {
        HealthStatus::Unhealthy => StatusCode::SERVICE_UNAVAILABLE,
        HealthStatus::Healthy | HealthStatus::Degraded => StatusCode::OK,
    };
    (status, Json(report)).into_response()
}

async fn readyz_handler(State(state): State<Arc<AppState>>) -> Response {
    if state.shutdown.is_shutting_down() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "status": "draining",
                "in_flight": state.shutdown.in_flight_count()
            })),
        )
            .into_response();
    }
    let report = state.health.report();
    let status = match report.status {
        HealthStatus::Healthy => StatusCode::OK,
        HealthStatus::Degraded | HealthStatus::Unhealthy => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, Json(report)).into_response()
}

async fn metrics_handler(State(state): State<Arc<AppState>>) -> Response {
    let body = state
        .prometheus
        .as_ref()
        .map(PrometheusHandle::render)
        .unwrap_or_default();
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

// --------------------------------------------------------------------------
// Built-in Core Admin API Handlers (/api/v1/*)
// --------------------------------------------------------------------------

async fn admin_system_status(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
) -> Json<Value> {
    let snap = state.catalog.snapshot();
    Json(json!({
        "name": state.build_info.name,
        "version": state.build_info.version,
        "git_sha": state.build_info.git_sha,
        "mode": state.config.mode,
        "safe_mode": state.config.safe_mode,
        "lan_share": state.config.lan_share,
        "started_at": state.started_at,
        "uptime_secs": (Utc::now() - state.started_at).num_seconds().max(0),
        "catalog_revision": snap.revision,
        "workspaces_count": snap.workspaces_by_id.len(),
        "layers_count": snap.layers_by_id.len(),
        "styles_count": snap.styles_by_id.len(),
        "in_flight_requests": state.shutdown.in_flight_count(),
        "memory_budget_bytes": state.memory_budget.limit_bytes(),
        "memory_used_bytes": state.memory_budget.used_bytes(),
        "principal": ctx.principal.username,
        "request_id": ctx.request_id,
    }))
}

async fn admin_system_modules(State(state): State<Arc<AppState>>) -> Json<Vec<ModuleStatus>> {
    Json(state.modules.list())
}

#[derive(Debug, Deserialize)]
struct SetLogLevelRequest {
    level: String,
}

async fn admin_set_log_level(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    Json(req): Json<SetLogLevelRequest>,
) -> Response {
    let Some(ref handle) = state.log_reload else {
        let err = GsError::UnsupportedOperation {
            operation: "set_log_level".to_owned(),
            message: "runtime log reload handle is not active".to_owned(),
        };
        return problem_json_response(&err, Some(ctx.request_id), None);
    };
    match handle.set_level(&req.level) {
        Ok(()) => Json(json!({ "level": handle.current_level() })).into_response(),
        Err(err) => problem_json_response(&err, Some(ctx.request_id), None),
    }
}

#[derive(Debug, Deserialize)]
struct CrsSearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default = "default_crs_limit")]
    limit: usize,
}

const fn default_crs_limit() -> usize {
    30
}

async fn admin_crs_search(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CrsSearchQuery>,
) -> Json<Vec<gs_crs::CrsDefinition>> {
    Json(state.crs_registry.search(&query.q, query.limit.min(200)))
}

async fn admin_crs_get(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(code): AxumPath<String>,
) -> Response {
    match CrsRef::parse(&code).and_then(|c| state.crs_registry.lookup(&c)) {
        Ok(def) => Json(def).into_response(),
        Err(err) => problem_json_response(&err, Some(ctx.request_id), None),
    }
}

async fn admin_list_workspaces(
    State(state): State<Arc<AppState>>,
    Query(page): Query<PageParams>,
) -> Json<PageResponse<WorkspaceInfo>> {
    let snap = state.catalog.snapshot();
    let mut all: Vec<WorkspaceInfo> = snap
        .workspaces_by_id
        .values()
        .map(|w| (**w).clone())
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    let total = all.len() as u64;
    let items = all
        .into_iter()
        .skip(page.offset as usize)
        .take(page.limit.min(500) as usize)
        .collect();
    Json(PageResponse {
        items,
        total,
        offset: page.offset,
        limit: page.limit,
    })
}

async fn admin_list_layers(
    State(state): State<Arc<AppState>>,
    Query(page): Query<PageParams>,
) -> Json<PageResponse<LayerInfo>> {
    let snap = state.catalog.snapshot();
    let mut all: Vec<LayerInfo> = snap
        .layers_by_id
        .values()
        .map(|l| (**l).clone())
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    let total = all.len() as u64;
    let items = all
        .into_iter()
        .skip(page.offset as usize)
        .take(page.limit.min(500) as usize)
        .collect();
    Json(PageResponse {
        items,
        total,
        offset: page.offset,
        limit: page.limit,
    })
}

async fn admin_list_tasks(
    State(state): State<Arc<AppState>>,
) -> Json<Vec<gs_kernel::TaskInfo>> {
    Json(state.tasks.list())
}

/* -------------------------------------------------------------------------- */
/* Classic OWS & Modern OGC API Core Adapters (wired cleanly until Wave 1)    */
/* -------------------------------------------------------------------------- */

fn parse_ows_request(
    default_service: Option<OwsServiceType>,
    raw_query: BTreeMap<String, String>,
) -> GsResult<OwsRequest> {
    let mut kvp = BTreeMap::new();
    for (k, v) in raw_query {
        kvp.insert(k.to_ascii_uppercase(), v);
    }

    let service = match kvp.get("SERVICE").map(|s| s.to_ascii_uppercase()).as_deref() {
        Some("WMS") => OwsServiceType::Wms,
        Some("WFS") => OwsServiceType::Wfs,
        Some("WMTS") => OwsServiceType::Wmts,
        Some("WCS") => OwsServiceType::Wcs,
        Some(other) => {
            return Err(GsError::invalid_param(
                "SERVICE",
                format!("unsupported OGC service '{other}' (supported: WMS, WFS, WMTS, WCS)"),
            ));
        }
        None => default_service.ok_or_else(|| {
            GsError::missing_param("SERVICE", "SERVICE parameter is required for OWS endpoint")
        })?,
    };

    let operation = kvp
        .get("REQUEST")
        .cloned()
        .unwrap_or_else(|| "GetCapabilities".to_owned());
    let version = kvp.get("VERSION").cloned();

    Ok(OwsRequest {
        service,
        version,
        operation,
        kvp,
        xml_body: None,
    })
}

fn render_ows_response(
    state: &AppState,
    ctx: &RequestContext,
    workspace: Option<&str>,
    layer: Option<&str>,
    default_service: Option<OwsServiceType>,
    query: BTreeMap<String, String>,
) -> Response {
    let req = match parse_ows_request(default_service, query) {
        Ok(r) => r,
        Err(err) => {
            return (
                err.http_status(),
                [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
                err.to_ows_exception_xml("2.0.0"),
            )
                .into_response();
        }
    };

    if req.operation.eq_ignore_ascii_case("GetCapabilities") {
        let snap = state.catalog.snapshot();
        let service_name = match req.service {
            OwsServiceType::Wms => "WMS",
            OwsServiceType::Wfs => "WFS",
            OwsServiceType::Wmts => "WMTS",
            OwsServiceType::Wcs => "WCS",
        };
        let version = req.version.as_deref().unwrap_or(match req.service {
            OwsServiceType::Wms => "1.3.0",
            OwsServiceType::Wfs => "2.0.0",
            OwsServiceType::Wmts => "1.0.0",
            OwsServiceType::Wcs => "2.0.1",
        });
        let scope_label = match (workspace, layer) {
            (Some(ws), Some(ly)) => format!("{ws}:{ly}"),
            (Some(ws), None) => ws.to_owned(),
            _ => "global".to_owned(),
        };
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <Capabilities service=\"{service_name}\" version=\"{ver}\" updateSequence=\"{rev}\">\n  \
               <ServiceIdentification>\n    \
                 <Title>GeoServer-RS {service_name} ({scope})</Title>\n    \
                 <Abstract>Clean-room GeoServer-RS OGC {service_name} endpoint (v{pkg_ver})</Abstract>\n  \
               </ServiceIdentification>\n  \
               <ServiceProvider>\n    \
                 <ProviderName>{org}</ProviderName>\n  \
               </ServiceProvider>\n  \
               <RequestId>{req_id}</RequestId>\n\
             </Capabilities>",
            ver = xml_escape(version),
            rev = snap.revision,
            scope = xml_escape(&scope_label),
            pkg_ver = xml_escape(&state.build_info.version),
            org = xml_escape(&state.config.global.contact_organization),
            req_id = ctx.request_id,
        );
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
            xml,
        )
            .into_response();
    }

    let err = GsError::UnsupportedOperation {
        operation: req.operation,
        message: "operation awaiting concrete gs-ows handler merge".to_owned(),
    };
    (
        err.http_status(),
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        err.to_ows_exception_xml("2.0.0"),
    )
        .into_response()
}

async fn ows_dispatch_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(&state, &ctx, None, None, None, query)
}

async fn ows_wms_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(&state, &ctx, None, None, Some(OwsServiceType::Wms), query)
}

async fn ows_wfs_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(&state, &ctx, None, None, Some(OwsServiceType::Wfs), query)
}

async fn ows_wcs_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(&state, &ctx, None, None, Some(OwsServiceType::Wcs), query)
}

async fn ows_wmts_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(&state, &ctx, None, None, Some(OwsServiceType::Wmts), query)
}

async fn ows_workspace_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(workspace): AxumPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(&state, &ctx, Some(&workspace), None, None, query)
}

async fn ows_workspace_wms_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(workspace): AxumPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(
        &state,
        &ctx,
        Some(&workspace),
        None,
        Some(OwsServiceType::Wms),
        query,
    )
}

async fn ows_workspace_wfs_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(workspace): AxumPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(
        &state,
        &ctx,
        Some(&workspace),
        None,
        Some(OwsServiceType::Wfs),
        query,
    )
}

async fn ows_workspace_wcs_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(workspace): AxumPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(
        &state,
        &ctx,
        Some(&workspace),
        None,
        Some(OwsServiceType::Wcs),
        query,
    )
}

async fn ows_workspace_wmts_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(workspace): AxumPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(
        &state,
        &ctx,
        Some(&workspace),
        None,
        Some(OwsServiceType::Wmts),
        query,
    )
}

async fn ows_layer_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath((workspace, layer)): AxumPath<(String, String)>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(&state, &ctx, Some(&workspace), Some(&layer), None, query)
}

async fn ows_layer_wms_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath((workspace, layer)): AxumPath<(String, String)>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    render_ows_response(
        &state,
        &ctx,
        Some(&workspace),
        Some(&layer),
        Some(OwsServiceType::Wms),
        query,
    )
}

fn parse_ogc_api_kind(raw: &str) -> GsResult<OgcApiKind> {
    match raw.to_ascii_lowercase().as_str() {
        "features" => Ok(OgcApiKind::Features),
        "tiles" => Ok(OgcApiKind::Tiles),
        "maps" => Ok(OgcApiKind::Maps),
        "styles" => Ok(OgcApiKind::Styles),
        "coverages" => Ok(OgcApiKind::Coverages),
        "processes" => Ok(OgcApiKind::Processes),
        _ => Err(GsError::not_found("ogc_api", raw)),
    }
}

async fn ogcapi_landing_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(api): AxumPath<String>,
) -> Response {
    render_ogcapi_landing(&state, &ctx, None, &api)
}

async fn ogcapi_workspace_landing_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath((workspace, api)): AxumPath<(String, String)>,
) -> Response {
    render_ogcapi_landing(&state, &ctx, Some(&workspace), &api)
}

fn render_ogcapi_landing(
    state: &AppState,
    ctx: &RequestContext,
    workspace: Option<&str>,
    api: &str,
) -> Response {
    let kind = match parse_ogc_api_kind(api) {
        Ok(k) => k,
        Err(err) => return problem_json_response(&err, Some(ctx.request_id), None),
    };
    let base = ctx.base_url.as_deref().unwrap_or("");
    let prefix = match workspace {
        Some(ws) => format!("{base}/geoserver/{ws}/ogc/{api}/v1"),
        None => format!("{base}/geoserver/ogc/{api}/v1"),
    };
    let links = vec![
        OgcLink {
            href: prefix.clone(),
            rel: "self".to_owned(),
            media_type: Some("application/json".to_owned()),
            title: Some("This landing page".to_owned()),
            hreflang: None,
        },
        OgcLink {
            href: format!("{prefix}/conformance"),
            rel: "conformance".to_owned(),
            media_type: Some("application/json".to_owned()),
            title: Some("OGC API conformance classes".to_owned()),
            hreflang: None,
        },
        OgcLink {
            href: format!("{prefix}/collections"),
            rel: "data".to_owned(),
            media_type: Some("application/json".to_owned()),
            title: Some("Feature/raster/tile collections".to_owned()),
            hreflang: None,
        },
    ];
    Json(json!({
        "title": format!("GeoServer-RS OGC API - {kind:?}"),
        "description": format!("GeoServer-RS v{} clean-room OGC API endpoint", state.build_info.version),
        "links": links,
    }))
    .into_response()
}

async fn ogcapi_conformance_handler(
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(api): AxumPath<String>,
) -> Response {
    if let Err(err) = parse_ogc_api_kind(&api) {
        return problem_json_response(&err, Some(ctx.request_id), None);
    }
    Json(json!({
        "conformsTo": [
            "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core",
            "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/json"
        ]
    }))
    .into_response()
}

async fn ogcapi_collections_handler(
    State(state): State<Arc<AppState>>,
    Extension(ctx): Extension<Arc<RequestContext>>,
    AxumPath(api): AxumPath<String>,
) -> Response {
    if let Err(err) = parse_ogc_api_kind(&api) {
        return problem_json_response(&err, Some(ctx.request_id), None);
    }
    let snap = state.catalog.snapshot();
    let collections: Vec<Value> = snap
        .layers_by_id
        .values()
        .filter(|l| l.enabled && l.advertised)
        .map(|l| {
            json!({
                "id": l.name,
                "title": l.title.as_deref().unwrap_or(&l.name),
                "description": l.abstract_text,
            })
        })
        .collect();
    Json(json!({
        "collections": collections,
        "links": []
    }))
    .into_response()
}

/* -------------------------------------------------------------------------- */
/* Bootstrap CatalogRepository Adapters (SQLite + In-Memory)                  */
/* -------------------------------------------------------------------------- */

#[derive(Debug)]
struct BootstrapSqliteCatalogRepo {
    pool: SqlitePool,
    read_only: bool,
}

impl BootstrapSqliteCatalogRepo {
    fn new(pool: SqlitePool, read_only: bool) -> Self {
        Self { pool, read_only }
    }

    fn ensure_writable(&self) -> GsResult<()> {
        if self.read_only {
            return Err(GsError::Forbidden {
                message: "catalog is read-only in --safe-mode (DSK-31)".to_owned(),
            });
        }
        Ok(())
    }
}

#[async_trait]
impl CatalogRepository for BootstrapSqliteCatalogRepo {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot> {
        let mut snap = CatalogSnapshot::default();
        let rows = sqlx::query(
            "SELECT id, name, namespace_uri, is_default, isolated, settings_json, version, updated_at FROM workspaces",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed loading workspaces from SQLite: {e}"),
        })?;

        for row in rows {
            let id_str: String = row.get("id");
            let Ok(uuid) = uuid::Uuid::parse_str(&id_str) else {
                continue;
            };
            let id = WorkspaceId::from(uuid);
            let name: String = row.get("name");
            let namespace_uri: String = row.get("namespace_uri");
            let is_default: i64 = row.get("is_default");
            let isolated: i64 = row.get("isolated");
            let settings_raw: String = row.get("settings_json");
            let version: i64 = row.get("version");
            let updated_raw: String = row.get("updated_at");
            let updated_at = DateTime::parse_from_rfc3339(&updated_raw)
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            let settings = serde_json::from_str(&settings_raw).unwrap_or_else(|_| json!({}));

            let ws = Arc::new(WorkspaceInfo {
                id,
                name: name.clone(),
                namespace_uri,
                is_default: is_default != 0,
                isolated: isolated != 0,
                settings,
                version: version.max(0) as u64,
                updated_at,
            });
            if ws.is_default {
                snap.default_workspace = Some(id);
            }
            snap.workspaces_by_name.insert(CompactString::new(&name), id);
            snap.workspaces_by_id.insert(id, ws);
        }

        let rev_row = sqlx::query("SELECT COALESCE(MAX(revision), 0) AS rev FROM catalog_changelog")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed reading catalog revision: {e}"),
            })?;
        let rev: i64 = rev_row.get("rev");
        snap.revision = rev.max(0) as u64;

        Ok(snap)
    }

    async fn current_revision(&self) -> GsResult<u64> {
        let row = sqlx::query("SELECT COALESCE(MAX(revision), 0) AS rev FROM catalog_changelog")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed reading catalog revision: {e}"),
            })?;
        let rev: i64 = row.get("rev");
        Ok(rev.max(0) as u64)
    }

    async fn upsert_workspace(&self, ctx: &RequestContext, ws: &WorkspaceInfo) -> GsResult<u64> {
        self.ensure_writable()?;
        let now = Utc::now().to_rfc3339();
        let settings_json = serde_json::to_string(&ws.settings).unwrap_or_else(|_| "{}".to_owned());
        sqlx::query(
            "INSERT INTO workspaces (id, name, namespace_uri, is_default, isolated, settings_json, version, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, namespace_uri=excluded.namespace_uri, \
             is_default=excluded.is_default, isolated=excluded.isolated, settings_json=excluded.settings_json, \
             version=excluded.version, updated_at=excluded.updated_at",
        )
        .bind(ws.id.to_string())
        .bind(&ws.name)
        .bind(&ws.namespace_uri)
        .bind(i64::from(ws.is_default))
        .bind(i64::from(ws.isolated))
        .bind(&settings_json)
        .bind(ws.version as i64)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed upserting workspace: {e}"),
        })?;

        sqlx::query(
            "INSERT INTO catalog_changelog (entity_type, entity_id, op, actor, changed_at) \
             VALUES ('workspace', ?1, 'upserted', ?2, ?3)",
        )
        .bind(ws.id.to_string())
        .bind(&ctx.principal.username)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed appending catalog_changelog: {e}"),
        })?;
        self.current_revision().await
    }

    async fn delete_workspace(&self, ctx: &RequestContext, id: WorkspaceId) -> GsResult<u64> {
        self.ensure_writable()?;
        sqlx::query("DELETE FROM workspaces WHERE id = ?1")
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed deleting workspace: {e}"),
            })?;
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO catalog_changelog (entity_type, entity_id, op, actor, changed_at) \
             VALUES ('workspace', ?1, 'deleted', ?2, ?3)",
        )
        .bind(id.to_string())
        .bind(&ctx.principal.username)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed appending catalog_changelog: {e}"),
        })?;
        self.current_revision().await
    }

    async fn upsert_store(&self, _ctx: &RequestContext, _store: &StoreInfo) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn delete_store(&self, _ctx: &RequestContext, _id: StoreId) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn upsert_resource(&self, _ctx: &RequestContext, _res: &ResourceInfo) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn delete_resource(&self, _ctx: &RequestContext, _id: ResourceId) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn upsert_layer(&self, _ctx: &RequestContext, _layer: &LayerInfo) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn delete_layer(&self, _ctx: &RequestContext, _id: LayerId) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn upsert_layer_group(
        &self,
        _ctx: &RequestContext,
        _group: &LayerGroupInfo,
    ) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn delete_layer_group(&self, _ctx: &RequestContext, _id: LayerGroupId) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn upsert_style(&self, _ctx: &RequestContext, _style: &StyleInfo) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }

    async fn delete_style(&self, _ctx: &RequestContext, _id: StyleId) -> GsResult<u64> {
        self.ensure_writable()?;
        self.current_revision().await
    }
}

#[derive(Debug, Default)]
struct InMemoryCatalogRepo;

#[async_trait]
impl CatalogRepository for InMemoryCatalogRepo {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot> {
        Ok(CatalogSnapshot::default())
    }
    async fn current_revision(&self) -> GsResult<u64> {
        Ok(0)
    }
    async fn upsert_workspace(&self, _ctx: &RequestContext, _ws: &WorkspaceInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_workspace(&self, _ctx: &RequestContext, _id: WorkspaceId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_store(&self, _ctx: &RequestContext, _store: &StoreInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_store(&self, _ctx: &RequestContext, _id: StoreId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_resource(&self, _ctx: &RequestContext, _res: &ResourceInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_resource(&self, _ctx: &RequestContext, _id: ResourceId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_layer(&self, _ctx: &RequestContext, _layer: &LayerInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_layer(&self, _ctx: &RequestContext, _id: LayerId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_layer_group(
        &self,
        _ctx: &RequestContext,
        _group: &LayerGroupInfo,
    ) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_layer_group(&self, _ctx: &RequestContext, _id: LayerGroupId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_style(&self, _ctx: &RequestContext, _style: &StyleInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_style(&self, _ctx: &RequestContext, _id: StyleId) -> GsResult<u64> {
        Ok(1)
    }
}
