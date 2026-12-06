//! OpenAPI 3.1 specification (`utoipa`) and 100% offline API documentation page
//! (`/api/v1/openapi.json` and `/api/v1/docs`, `API-02`, `OFF-10`, `OFF-11`).

use crate::dto::{
    AclRuleDto, AclTestRequest, AclTestResultDto, ApiKeyInfoDto, AttributionInfoDto,
    AuditRecordDto, AuthLoginRequest, AuthLoginResponse, AuthLoginUserDto, AuthMeResponse,
    AuthProviderConfigDto, BackgroundTaskDto, BatchPublishRequest, BatchPublishResponse,
    BoundingBoxDto, CatalogSseEventDto, ComponentHealthDto, ConnectionTestResultDto,
    ConversionIssueDto, ConvertStyleRequest, CreateAclRuleRequest, CreateApiKeyRequest,
    CreateGridSetRequest, CreateGroupRequest, CreateLayerGroupRequest, CreateRoleRequest,
    CreateStoreRequest, CreateStyleRequest, CreateUserRequest, CreateWorkspaceRequest, CrsInfoDto,
    DimensionConfigDto, ExportBundleRequest, FeatureSchemaDto, FeatureStatsResultDto, FieldDefDto,
    FieldStatsEntryDto, GlobalSettingsDto, GridSetInfoDto, GroupInfoDto, HealthResponseDto,
    ImportReportDto, LayerDto, LayerGroupDto, LayerGroupItemDto, LiveRequestEventDto,
    LocalZeroCopyRegisterRequest, LogEntryDto, ManagedResourceFileDto, MetadataLinkDto,
    MetricsSummaryDto, MigrationMessageItem, MigrationReportDto, MigrationRequestDto,
    MigrationUnsupportedItem, ModuleStatusDto, NativeLayerMetaDto, PaginatedResponse,
    ProblemDetailsDto, ProblemFieldError, PublishLayerRequest, ReloadResponseDto,
    ReorderAclRulesRequest, RequestPhasesDto, ResourceDto, RoleInfoDto, SeedTaskRequest,
    ServiceConfigDto, SetLogLevelRequest, SnapshotImportReportDto, SqlViewConfigDto,
    SqlViewParamDto, StoreDto, StoreTypeDescriptorDto, StyleConversionReportDto,
    StyleDiagnosticDto, StyleInfoDto, StylePreviewRequest, StyleRollbackRequest,
    StyleValidationResultDto, StyleVersionDto, SyncApplyRequest, SyncApplyResponse,
    SyncDiffEntityInput, SyncDiffItemDto, SyncDiffRequest, SyncDiffResponse, SyncGcRequest,
    SyncGcResponse, SyncHistoryEntryDto, SyncStagingUploadResponse, SystemCountsDto,
    SystemStatusDto, TestStoreConnectionRequest, TileCacheStatsDto, TileLayerConfigDto,
    UpdateAclRuleRequest, UpdateAuthProviderRequest, UpdateGlobalSettingsRequest,
    UpdateLayerGroupRequest, UpdateLayerRequest, UpdateServiceConfigRequest, UpdateStoreRequest,
    UpdateStyleRequest, UpdateTileLayerConfigRequest, UpdateUserRequest, UpdateWorkspaceRequest,
    UploadChunkResponse, UploadCompleteRequest, UploadInitRequest, UploadInitResponse,
    UserInfoDto, ValidateStyleRequest, WorkspaceDto,
};
use crate::handlers::{
    auth, catalog, crs_resources, import, security_mgmt, sse, styles, sync, system,
    tilecache_tasks,
};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

/// Adds Bearer JWT / Session Token and `X-API-Key` security schemes to the OpenAPI 3.1 document.
#[derive(Debug)]
struct SecuritySchemesAddon;

impl Modify for SecuritySchemesAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearerAuth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .description(Some(
                        "Admin JWT from POST /api/v1/auth/login or desktop local session token",
                    ))
                    .build(),
            ),
        );
        components.add_security_scheme(
            "apiKeyAuth",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                "X-API-Key",
                "Scoped API key passed via header (URL query auth is forbidden on /api/v1/*)",
            ))),
        );
    }
}

/// Complete OpenAPI 3.1 contract for GeoServer-RS Control Plane (`/api/v1/*`).
#[derive(Debug, OpenApi)]
#[openapi(
    info(
        title = "GeoServer-RS Control Plane API",
        version = "0.1.0",
        description = "Clean-room management REST API (/api/v1/*) for GeoServer-RS covering catalog CRUD, styles, spatial ACLs, tile cache, zero-copy local registration, resumable chunked uploads, atomic local-to-remote sync (R15), snapshots, migration, and SSE live observability.",
        license(name = "Apache-2.0 OR MIT")
    ),
    modifiers(&SecuritySchemesAddon),
    paths(
        // Auth
        auth::login,
        auth::logout,
        auth::me,
        auth::refresh,
        // System & Health
        system::healthz,
        system::readyz,
        system::prometheus_metrics,
        system::system_status,
        system::system_modules,
        system::system_metrics,
        system::system_reload,
        system::system_reset_caches,
        system::set_log_level,
        // Workspaces
        catalog::list_workspaces,
        catalog::get_workspace,
        catalog::create_workspace,
        catalog::update_workspace,
        catalog::delete_workspace,
        // Stores
        catalog::list_store_types,
        catalog::list_stores,
        catalog::get_store,
        catalog::create_store,
        catalog::update_store,
        catalog::delete_store,
        catalog::test_store_connection,
        catalog::test_existing_store,
        catalog::list_store_native_layers,
        catalog::batch_publish_store_layers,
        // Layers
        catalog::list_layers,
        catalog::get_layer,
        catalog::publish_layer,
        catalog::update_layer,
        catalog::delete_layer,
        catalog::compute_layer_bounds,
        catalog::get_layer_stats,
        // LayerGroups
        catalog::list_layer_groups,
        catalog::get_layer_group,
        catalog::create_layer_group,
        catalog::update_layer_group,
        catalog::delete_layer_group,
        // Styles
        styles::list_styles,
        styles::get_style,
        styles::create_style,
        styles::update_style,
        styles::delete_style,
        styles::validate_style,
        styles::convert_style,
        styles::preview_style_inline,
        styles::preview_saved_style,
        styles::list_style_versions,
        styles::rollback_style,
        // Services & Settings
        catalog::list_services,
        catalog::get_service,
        catalog::update_service,
        catalog::get_settings,
        catalog::update_settings,
        // Security, ACL & Audit
        security_mgmt::list_users,
        security_mgmt::create_user,
        security_mgmt::update_user,
        security_mgmt::delete_user,
        security_mgmt::list_roles,
        security_mgmt::create_role,
        security_mgmt::delete_role,
        security_mgmt::list_groups,
        security_mgmt::create_group,
        security_mgmt::list_api_keys,
        security_mgmt::create_api_key,
        security_mgmt::revoke_api_key,
        security_mgmt::list_auth_providers,
        security_mgmt::update_auth_provider,
        security_mgmt::list_acl_rules,
        security_mgmt::create_acl_rule,
        security_mgmt::update_acl_rule,
        security_mgmt::reorder_acl_rules,
        security_mgmt::delete_acl_rule,
        security_mgmt::test_acl_rules,
        security_mgmt::list_audit_logs,
        security_mgmt::export_audit_logs,
        // TileCache & Tasks
        tilecache_tasks::tile_cache_stats,
        tilecache_tasks::list_tile_layers,
        tilecache_tasks::update_tile_layer,
        tilecache_tasks::list_gridsets,
        tilecache_tasks::create_gridset,
        tilecache_tasks::submit_tile_task,
        tilecache_tasks::seed_tiles,
        tilecache_tasks::truncate_tiles,
        tilecache_tasks::list_tasks,
        tilecache_tasks::get_task,
        tilecache_tasks::cancel_task,
        tilecache_tasks::get_task_logs,
        // CRS & Resources
        crs_resources::search_crs,
        crs_resources::get_crs,
        crs_resources::list_resources,
        crs_resources::upload_resource,
        crs_resources::download_resource_query,
        crs_resources::download_resource_path,
        crs_resources::delete_resource,
        // Import & Upload
        import::register_local_paths,
        import::init_upload,
        import::upload_chunk,
        import::complete_upload,
        // Sync, Snapshots & Migration
        sync::sync_diff,
        sync::sync_staging_upload,
        sync::sync_commit,
        sync::sync_gc,
        sync::sync_export_bundle,
        sync::sync_import_bundle,
        sync::list_sync_history,
        sync::export_snapshot,
        sync::import_snapshot,
        sync::run_legacy_migration,
        // SSE Observability
        sse::catalog_events_sse,
        sse::live_request_stream_sse,
        sse::observability_logs,
    ),
    components(
        schemas(
            ProblemDetailsDto,
            ProblemFieldError,
            BoundingBoxDto,
            MetadataLinkDto,
            AttributionInfoDto,
            AuthLoginRequest,
            AuthLoginResponse,
            AuthLoginUserDto,
            AuthMeResponse,
            SystemCountsDto,
            SystemStatusDto,
            ComponentHealthDto,
            HealthResponseDto,
            ModuleStatusDto,
            MetricsSummaryDto,
            ReloadResponseDto,
            SetLogLevelRequest,
            RequestPhasesDto,
            LiveRequestEventDto,
            LogEntryDto,
            CatalogSseEventDto,
            WorkspaceDto,
            CreateWorkspaceRequest,
            UpdateWorkspaceRequest,
            StoreTypeDescriptorDto,
            StoreDto,
            CreateStoreRequest,
            UpdateStoreRequest,
            TestStoreConnectionRequest,
            ConnectionTestResultDto,
            NativeLayerMetaDto,
            FieldDefDto,
            FeatureSchemaDto,
            SqlViewParamDto,
            SqlViewConfigDto,
            DimensionConfigDto,
            ResourceDto,
            LayerDto,
            PublishLayerRequest,
            BatchPublishRequest,
            BatchPublishResponse,
            UpdateLayerRequest,
            FieldStatsEntryDto,
            FeatureStatsResultDto,
            LayerGroupItemDto,
            LayerGroupDto,
            CreateLayerGroupRequest,
            UpdateLayerGroupRequest,
            StyleInfoDto,
            CreateStyleRequest,
            UpdateStyleRequest,
            StyleDiagnosticDto,
            ValidateStyleRequest,
            StyleValidationResultDto,
            ConvertStyleRequest,
            ConversionIssueDto,
            StyleConversionReportDto,
            StylePreviewRequest,
            StyleVersionDto,
            StyleRollbackRequest,
            ServiceConfigDto,
            UpdateServiceConfigRequest,
            GlobalSettingsDto,
            UpdateGlobalSettingsRequest,
            UserInfoDto,
            CreateUserRequest,
            UpdateUserRequest,
            RoleInfoDto,
            CreateRoleRequest,
            GroupInfoDto,
            CreateGroupRequest,
            ApiKeyInfoDto,
            CreateApiKeyRequest,
            AuthProviderConfigDto,
            UpdateAuthProviderRequest,
            AclRuleDto,
            CreateAclRuleRequest,
            UpdateAclRuleRequest,
            ReorderAclRulesRequest,
            AclTestRequest,
            AclTestResultDto,
            AuditRecordDto,
            GridSetInfoDto,
            CreateGridSetRequest,
            TileLayerConfigDto,
            UpdateTileLayerConfigRequest,
            TileCacheStatsDto,
            SeedTaskRequest,
            BackgroundTaskDto,
            CrsInfoDto,
            ManagedResourceFileDto,
            LocalZeroCopyRegisterRequest,
            UploadInitRequest,
            UploadInitResponse,
            UploadChunkResponse,
            UploadCompleteRequest,
            ImportReportDto,
            SyncDiffEntityInput,
            SyncDiffRequest,
            SyncDiffItemDto,
            SyncDiffResponse,
            SyncStagingUploadResponse,
            SyncApplyRequest,
            SyncApplyResponse,
            SyncGcRequest,
            SyncGcResponse,
            ExportBundleRequest,
            SyncHistoryEntryDto,
            SnapshotImportReportDto,
            MigrationRequestDto,
            MigrationMessageItem,
            MigrationUnsupportedItem,
            MigrationReportDto,
            PaginatedResponse<WorkspaceDto>,
            PaginatedResponse<StoreDto>,
            PaginatedResponse<LayerDto>,
            PaginatedResponse<LayerGroupDto>,
            PaginatedResponse<StyleInfoDto>,
            PaginatedResponse<AuditRecordDto>,
            PaginatedResponse<BackgroundTaskDto>,
        )
    ),
    tags(
        (name = "Auth", description = "Session & JWT authentication"),
        (name = "System", description = "Health probes, modules, metrics & runtime maintenance"),
        (name = "Workspaces", description = "Catalog workspace & namespace CRUD"),
        (name = "Stores", description = "Vector, raster, tile & cascading data stores"),
        (name = "Layers", description = "Published layers, bounds & statistics"),
        (name = "LayerGroups", description = "Ordered composite layer groups"),
        (name = "Styles", description = "StyleIR, SLD 1.0/1.1 & MapLibre Style JSON"),
        (name = "Services", description = "OGC service configuration"),
        (name = "Settings", description = "Global server settings"),
        (name = "Security", description = "Users, roles, groups, API keys & auth providers"),
        (name = "ACL", description = "Spatial ACL rules & live rule tester"),
        (name = "Audit", description = "Mutation & security audit log"),
        (name = "TileCache", description = "Built-in tile cache, GridSets & seeding"),
        (name = "Tasks", description = "Managed asynchronous background tasks"),
        (name = "CRS", description = "Embedded offline EPSG / CGCS2000 CRS registry"),
        (name = "Resources", description = "Managed icons, fonts & templates"),
        (name = "Import", description = "Zero-copy local registration & chunked resumable uploads"),
        (name = "Sync", description = "Local-to-remote atomic sync protocol (R15)"),
        (name = "Snapshots", description = "Declarative YAML/JSON GitOps snapshots"),
        (name = "Migration", description = "Clean-room legacy GeoServer data_dir migration"),
        (name = "Observability", description = "SSE live catalog, request & log streams"),
    )
)]
pub struct AdminApiDoc;

/// Generate the OpenAPI 3.1 JSON document as a [`serde_json::Value`].
#[must_use]
pub fn openapi_document() -> utoipa::openapi::OpenApi {
    AdminApiDoc::openapi()
}

/// Serve `GET /api/v1/openapi.json` (`API-02`).
pub async fn serve_openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(openapi_document())
}

/// Serve 100% air-gapped offline HTML documentation page (`GET /api/v1/docs`, `OFF-10`, `OFF-11`).
///
/// Contains ZERO external `http://` or `https://` URLs; embeds the serialized OpenAPI 3.1 JSON
/// directly into an interactive pure-HTML/CSS/JS viewer.
pub async fn serve_offline_docs_html() -> Response {
    let spec_json = serde_json::to_string(&openapi_document())
        .unwrap_or_else(|_| "{}".to_owned())
        .replace("</", "<\\/");
    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>GeoServer-RS Control Plane API Docs (Offline OpenAPI 3.1)</title>
<style>
  :root {{ color-scheme: dark light; --bg: #0f172a; --card: #1e293b; --fg: #e2e8f0; --muted: #94a3b8; --border: #334155; }}
  body {{ margin: 0; font-family: system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--fg); line-height: 1.5; }}
  header {{ padding: 1.25rem 2rem; border-bottom: 1px solid var(--border); display: flex; justify-content: space-between; align-items: center; }}
  h1 {{ margin: 0; font-size: 1.25rem; }}
  .badge {{ background: #1d4ed8; color: #fff; padding: 0.2rem 0.6rem; border-radius: 999px; font-size: 0.75rem; }}
  main {{ max-width: 1100px; margin: 1.5rem auto; padding: 0 1.5rem 3rem; }}
  input {{ width: 100%; box-sizing: border-box; padding: 0.65rem 0.9rem; border-radius: 6px; border: 1px solid var(--border); background: var(--card); color: var(--fg); margin-bottom: 1rem; }}
  .group {{ margin-bottom: 1.5rem; }}
  .group h2 {{ font-size: 1rem; color: #38bdf8; border-bottom: 1px solid var(--border); padding-bottom: 0.35rem; }}
  .op {{ background: var(--card); border: 1px solid var(--border); border-radius: 6px; padding: 0.6rem 0.9rem; margin: 0.45rem 0; display: flex; gap: 0.75rem; align-items: baseline; }}
  .method {{ font-weight: 700; font-size: 0.75rem; min-width: 4.5rem; text-align: center; padding: 0.15rem 0.4rem; border-radius: 4px; text-transform: uppercase; }}
  .GET {{ background: #0369a1; color: #fff; }}
  .POST {{ background: #15803d; color: #fff; }}
  .PUT {{ background: #b45309; color: #fff; }}
  .PATCH {{ background: #7e22ce; color: #fff; }}
  .DELETE {{ background: #b91c1c; color: #fff; }}
  .path {{ font-family: ui-monospace, SFMono-Regular, monospace; font-size: 0.9rem; }}
  .desc {{ color: var(--muted); font-size: 0.85rem; margin-left: auto; }}
</style>
</head>
<body>
<header>
  <div>
    <h1>GeoServer-RS Control Plane API</h1>
    <div style="color:var(--muted);font-size:0.85rem;">100% Offline OpenAPI 3.1 Specification Viewer (Zero External Assets)</div>
  </div>
  <span class="badge" id="spec-version">OpenAPI 3.1</span>
</header>
<main>
  <input id="filter" type="search" placeholder="Filter endpoints by path, method, or tag..." />
  <div id="root"></div>
</main>
<script>
const SPEC = {spec_json};
document.getElementById('spec-version').textContent = 'OpenAPI ' + (SPEC.openapi || '3.1.0') + ' · v' + (SPEC.info && SPEC.info.version || '0.1.0');
function render(q) {{
  const root = document.getElementById('root');
  root.innerHTML = '';
  const groups = {{}};
  const paths = SPEC.paths || {{}};
  const needle = (q || '').trim().toLowerCase();
  for (const [p, item] of Object.entries(paths)) {{
    for (const [m, op] of Object.entries(item)) {{
      const method = m.toUpperCase();
      if (!['GET','POST','PUT','PATCH','DELETE'].includes(method)) continue;
      const tag = (op.tags && op.tags[0]) || 'General';
      const summary = op.summary || op.description || '';
      const hay = (method + ' ' + p + ' ' + tag + ' ' + summary).toLowerCase();
      if (needle && !hay.includes(needle)) continue;
      (groups[tag] = groups[tag] || []).push({{ method, path: p, summary }});
    }}
  }}
  for (const tag of Object.keys(groups).sort()) {{
    const sec = document.createElement('section');
    sec.className = 'group';
    const h2 = document.createElement('h2');
    h2.textContent = tag + ' (' + groups[tag].length + ')';
    sec.appendChild(h2);
    for (const row of groups[tag]) {{
      const div = document.createElement('div');
      div.className = 'op';
      const m = document.createElement('span');
      m.className = 'method ' + row.method;
      m.textContent = row.method;
      const code = document.createElement('span');
      code.className = 'path';
      code.textContent = row.path;
      const desc = document.createElement('span');
      desc.className = 'desc';
      desc.textContent = row.summary;
      div.append(m, code, desc);
      sec.appendChild(div);
    }}
    root.appendChild(sec);
  }}
}}
document.getElementById('filter').addEventListener('input', e => render(e.target.value));
render('');
</script>
</body>
</html>
"#
    );
    let mut resp = (StatusCode::OK, html).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    resp
}
