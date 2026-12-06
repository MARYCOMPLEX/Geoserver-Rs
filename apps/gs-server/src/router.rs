//! Unified Axum application state, graded QoS concurrency pools, workspace module
//! registration, extension hook wiring, and `build_app_router(...)` (`D-01`, `QOS-01`, `OBS-04`, `OBS-09`).

use crate::assets::{
    has_embedded_assets, has_embedded_ui, serve_basemap_asset, serve_embedded_ui_fallback,
    serve_embedded_ui_root, serve_font_glyphs, serve_font_registry, serve_ogc_schema,
    serve_sprites_asset, OfflineAssetStore,
};
use crate::config::{QosConfig, ServerConfig};
use crate::logging::LogReloadHandle;
use crate::security::{
    admin_auth_middleware, host_and_origin_guard_middleware, ogc_auth_gate_middleware,
    request_context_and_cancellation_middleware, security_headers_middleware,
    SecurityMiddlewareState,
};
use crate::wiring::{ogc_principal_extraction_middleware, wire_integrated_runtime, OgcAuthState};
use axum::extract::State;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use gs_admin_api::AdminState;
use gs_catalog::{CatalogEngine, ResourcePool};
use gs_cql2::FilterEngine;
use gs_crs::CrsRegistry;
use gs_kernel::{
    BackgroundTaskRegistry, EventBus, GsResult, HealthRegistry, HealthStatus, MemoryBudget,
    ModuleCategory, ModuleRegistry, ModuleStatus, SecretString, ShutdownCoordinator,
};
use gs_ogcapi::OgcApiAppState;
use gs_ows::OwsAppState;
use gs_render::MapRenderer;
use gs_security::{AclEngine, OutboundUrlGuard};
use gs_store_api::StoreFactoryRegistry;
use gs_style::StyleCompiler;
use gs_tilecache::{DefaultTileCacheEngine, TileCacheEngine};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::SqlitePool;
use std::fmt;
use std::fmt::Write as _;
use std::sync::atomic::Ordering;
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

/// Optional cross-crate override hooks for custom embedding or integration tests.
///
/// When fields are `None` (the default), [`AppState::initialize`] and [`build_app_router`]
/// automatically wire all concrete workspace implementations (`gs-catalog`, `gs-crs`,
/// `gs-cql2`, `gs-style`, `gs-stores`, `gs-render`, `gs-tilecache`, `gs-security`,
/// `gs-migrator`, `gs-ows`, `gs-ogcapi`, `gs-admin-api`).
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
    pub resource_pool: Arc<ResourcePool>,
    pub store_registry: Arc<StoreFactoryRegistry>,
    pub crs_registry: Arc<dyn CrsRegistry>,
    pub acl_engine: Arc<dyn AclEngine>,
    pub tile_cache: Arc<DefaultTileCacheEngine>,
    pub admin_state: Arc<AdminState>,
    pub ows_state: OwsAppState,
    pub ogcapi_state: Arc<OgcApiAppState>,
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
    /// Construct a fully wired [`AppState`] connecting all concrete GeoServer-RS crates.
    pub async fn initialize(
        config: ServerConfig,
        sqlite_pool: Option<SqlitePool>,
        session_token: Option<SecretString>,
        log_reload: Option<LogReloadHandle>,
        install_global_prometheus: bool,
        hooks: ExtensionHooks,
    ) -> GsResult<Arc<Self>> {
        let config = Arc::new(config);
        let runtime =
            wire_integrated_runtime(&config, sqlite_pool, session_token.clone(), &hooks).await?;

        let assets = Arc::new(OfflineAssetStore::new(config.data_dir.clone()));
        let qos = Arc::new(QosLimiters::from_config(&config.qos));

        let prometheus = if install_global_prometheus {
            PrometheusBuilder::new().install_recorder().ok()
        } else {
            Some(PrometheusBuilder::new().build_recorder().handle())
        };

        runtime.health.set_component(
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
            shutdown: runtime.shutdown,
            health: runtime.health,
            modules: runtime.modules,
            events: runtime.events,
            memory_budget: runtime.memory_budget,
            tasks: runtime.tasks,
            catalog: runtime.catalog,
            resource_pool: runtime.resource_pool,
            store_registry: runtime.store_registry,
            crs_registry: runtime.crs_registry,
            acl_engine: runtime.acl_engine,
            tile_cache: runtime.tile_cache,
            admin_state: runtime.admin_state,
            ows_state: runtime.ows_state,
            ogcapi_state: runtime.ogcapi_state,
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
        (
            "gs-kernel",
            "GeoServer-RS Micro-Kernel",
            ModuleCategory::Core,
            &["RFC 7807", "RFC 9562", "ISO 8601"],
        ),
        (
            "gs-geo",
            "Geometry & Spatial Operators",
            ModuleCategory::Core,
            &["ISO 19125-1", "RFC 7946"],
        ),
        (
            "gs-crs",
            "Coordinate Reference System Registry",
            ModuleCategory::Core,
            &["ISO 19111", "EPSG"],
        ),
        (
            "gs-cql2",
            "CQL / ECQL / CQL2 / FES Filter Engine",
            ModuleCategory::Core,
            &["OGC API Features Part 3", "FES 2.0"],
        ),
        (
            "gs-catalog",
            "Lock-Free RCU Catalog Engine",
            ModuleCategory::Core,
            &["ArcSwap", "imbl"],
        ),
        (
            "gs-security",
            "Authentication & Streaming Spatial ACL",
            ModuleCategory::Security,
            &["JWT", "Argon2id", "OIDC"],
        ),
        (
            "gs-store-api",
            "Data Store Trait Contracts",
            ModuleCategory::Store,
            &["OGC SFA"],
        ),
        (
            "gs-style",
            "Unified StyleIR (SLD / MapLibre)",
            ModuleCategory::Style,
            &["OGC SLD 1.0", "OGC SE 1.1", "MapLibre Style v8"],
        ),
        (
            "gs-render",
            "CPU Cartographic Renderer & Encoders",
            ModuleCategory::Render,
            &["tiny-skia", "MVT 2.1"],
        ),
        (
            "gs-tilecache",
            "Built-in Metatile & Singleflight Cache",
            ModuleCategory::Cache,
            &["OGC 2D TileMatrixSet"],
        ),
        (
            "gs-ows",
            "Classic OGC Web Services (WMS/WFS/WCS/WMTS)",
            ModuleCategory::Protocol,
            &["WMS 1.1.1/1.3.0", "WFS 1.1/2.0", "WMTS 1.0", "WCS 2.0.1"],
        ),
        (
            "gs-ogcapi",
            "Modern OGC API Suite",
            ModuleCategory::Protocol,
            &[
                "Features",
                "Tiles",
                "Maps",
                "Styles",
                "Coverages",
                "Processes",
            ],
        ),
        (
            "gs-admin-api",
            "Control Plane REST API (/api/v1)",
            ModuleCategory::Protocol,
            &["OpenAPI 3.1"],
        ),
        (
            "gs-migrator",
            "Legacy GeoServer data_dir Importer",
            ModuleCategory::Extension,
            &["MIG-01"],
        ),
        (
            "gs-server",
            "Unified Headless Server & Desktop Sidecar",
            ModuleCategory::Core,
            &["HTTP/1.1", "HTTP/2", "rustls"],
        ),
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

/// Build the complete GeoServer-RS Axum [`Router`] wiring live OWS, OGC API, Admin API,
/// security middleware (`Host`/`Origin`/token), `DropGuard` cancellation, observability probes,
/// offline cartographic assets, and the embedded Web UI SPA (`D-01`, `B3`, `B7`, `OFF-01`).
pub fn build_app_router(state: Arc<AppState>) -> Router {
    let trusted_proxies = state.config.parsed_trusted_proxies().unwrap_or_default();
    let sec_state = Arc::new(SecurityMiddlewareState::new(
        Arc::clone(&state.config),
        trusted_proxies,
        state.session_token.clone(),
        Arc::clone(&state.shutdown),
    ));

    // 1. Management API (`/api/v1/*`) — strict Origin guard + Bearer/JWT/API-Key/Basic auth, ZERO CORS (`B3`, `SEC-03`)
    let admin_mount = if let Some(ref custom) = state.hooks.admin_router {
        Router::new().nest(
            "/api/v1",
            custom.clone().layer(middleware::from_fn_with_state(
                Arc::clone(&sec_state),
                admin_auth_middleware,
            )),
        )
    } else {
        // `gs_admin_api::build_api_v1_router` already mounts full `/api/v1/...` paths
        // and attaches `admin_security_middleware` internally.
        gs_admin_api::build_api_v1_router(Arc::clone(&state.admin_state))
    };

    // 2. OGC endpoints (`/geoserver/*`) — scoped OGC CORS allowed (`SEC-03`), optional LAN auth gate,
    //    and unified principal extraction for WFS-T & GeoFence spatial ACLs (`ACL-01`..`ACL-15`)
    let ogc_cors = build_ogc_cors_layer(&state.config.http.ogc_cors_allowed_origins);
    let ogc_auth_state = OgcAuthState {
        admin_state: Arc::clone(&state.admin_state),
        session_token: state.session_token.clone(),
        mode: state.config.mode,
    };

    let ows_mount = if let Some(ref custom) = state.hooks.ows_router {
        Router::new().nest("/geoserver", custom.clone())
    } else {
        gs_ows::ows_router(state.ows_state.clone())
    };

    let ogcapi_mount = if let Some(ref custom) = state.hooks.ogcapi_router {
        Router::new().nest("/geoserver", custom.clone())
    } else {
        gs_ogcapi::ogcapi_router(Arc::clone(&state.ogcapi_state))
    };

    let geoserver_mount = ows_mount
        .merge(ogcapi_mount)
        .layer(middleware::from_fn_with_state(
            ogc_auth_state,
            ogc_principal_extraction_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&sec_state),
            ogc_auth_gate_middleware,
        ))
        .layer(ogc_cors);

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
        .merge(admin_mount)
        .merge(geoserver_mount)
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
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::HEAD,
            Method::OPTIONS,
        ])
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
    let snap = state.catalog.snapshot();
    let uptime = (Utc::now() - state.started_at).num_seconds().max(0);
    let in_flight = state.shutdown.in_flight_count();
    let admin_reqs = state
        .admin_state
        .metrics
        .total_requests
        .load(Ordering::Relaxed);
    let tile_stats = state.tile_cache.stats();

    let mut out = String::with_capacity(1536);
    let _ = writeln!(
        out,
        "# HELP geoserver_rs_uptime_seconds Server uptime in seconds."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_uptime_seconds counter");
    let _ = writeln!(out, "geoserver_rs_uptime_seconds {uptime}");
    let _ = writeln!(
        out,
        "# HELP geoserver_rs_active_requests In-flight HTTP requests."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_active_requests gauge");
    let _ = writeln!(out, "geoserver_rs_active_requests {in_flight}");
    let _ = writeln!(
        out,
        "# HELP geoserver_rs_admin_requests_total Admin API requests handled."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_admin_requests_total counter");
    let _ = writeln!(out, "geoserver_rs_admin_requests_total {admin_reqs}");
    let _ = writeln!(
        out,
        "# HELP geoserver_rs_catalog_revision Monotonic catalog revision."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_catalog_revision gauge");
    let _ = writeln!(out, "geoserver_rs_catalog_revision {}", snap.revision);
    let _ = writeln!(
        out,
        "# HELP geoserver_rs_catalog_entities Catalog entity counts."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_catalog_entities gauge");
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"workspaces\"}} {}",
        snap.workspaces_by_id.len()
    );
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"stores\"}} {}",
        snap.stores_by_id.len()
    );
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"layers\"}} {}",
        snap.layers_by_id.len()
    );
    let _ = writeln!(
        out,
        "geoserver_rs_catalog_entities{{entity=\"styles\"}} {}",
        snap.styles_by_id.len()
    );
    let _ = writeln!(
        out,
        "# HELP geoserver_rs_tilecache_hits_total Tile cache L1/L2 hits."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_tilecache_hits_total counter");
    let _ = writeln!(
        out,
        "geoserver_rs_tilecache_hits_total{{tier=\"l1\"}} {}",
        tile_stats.l1_hits
    );
    let _ = writeln!(
        out,
        "geoserver_rs_tilecache_hits_total{{tier=\"l2\"}} {}",
        tile_stats.l2_hits
    );
    let _ = writeln!(
        out,
        "# HELP geoserver_rs_tilecache_misses_total Tile cache misses."
    );
    let _ = writeln!(out, "# TYPE geoserver_rs_tilecache_misses_total counter");
    let _ = writeln!(
        out,
        "geoserver_rs_tilecache_misses_total {}",
        tile_stats.misses
    );

    if let Some(ref handle) = state.prometheus {
        let prom_body = handle.render();
        if !prom_body.is_empty() {
            out.push('\n');
            out.push_str(&prom_body);
        }
    }

    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        out,
    )
        .into_response()
}
