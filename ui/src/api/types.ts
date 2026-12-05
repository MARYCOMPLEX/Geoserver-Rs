/**
 * GeoServer-RS Control Plane & Spatial API Types (/api/v1/*)
 * Clean-room TypeScript domain contract matching gs-kernel, gs-catalog,
 * gs-store-api, gs-style, gs-security, gs-tilecache, and gs-admin-api.
 */

/* -------------------------------------------------------------------------- */
/* Common Primitives & Error Model (RFC 7807 Problem Details)                 */
/* -------------------------------------------------------------------------- */

export interface ProblemDetails {
  type?: string;
  title: string;
  status: number;
  detail?: string;
  instance?: string;
  code?: string;
  request_id?: string;
  errors?: Array<{ field?: string; message: string; code?: string }>;
}

export interface ListQueryParams {
  page?: number;
  page_size?: number;
  sort?: string;
  order?: 'asc' | 'desc';
  q?: string;
  workspace_id?: string;
  store_id?: string;
  kind?: string;
  enabled?: boolean;
}

export interface PaginatedResponse<T> {
  items: T[];
  total: number;
  page: number;
  page_size: number;
  revision?: number;
}

export interface BoundingBox {
  min_x: number;
  min_y: number;
  max_x: number;
  max_y: number;
  crs?: string;
}

export interface InternationalString {
  default: string;
  localized?: Record<string, string>;
}

export interface MetadataLink {
  format: string;
  metadata_type: string;
  url: string;
}

export interface AttributionInfo {
  title?: string;
  href?: string;
  logo_url?: string;
  logo_width?: number;
  logo_height?: number;
}

/* -------------------------------------------------------------------------- */
/* JSON Schema Descriptor (for dynamic Store/Process/Auth forms - SAPI-11)    */
/* -------------------------------------------------------------------------- */

export type JsonSchemaType =
  | 'string'
  | 'number'
  | 'integer'
  | 'boolean'
  | 'array'
  | 'object';

export interface JsonSchemaProperty {
  type: JsonSchemaType;
  title?: string;
  description?: string;
  default?: unknown;
  enum?: Array<string | number>;
  enumLabels?: string[];
  format?: 'password' | 'secret' | 'file-path' | 'dir-path' | 'uri' | 'textarea' | 'crs' | 'sql' | 'cql2';
  minimum?: number;
  maximum?: number;
  step?: number;
  minLength?: number;
  maxLength?: number;
  pattern?: string;
  placeholder?: string;
  readOnly?: boolean;
  writeOnly?: boolean;
  items?: JsonSchemaProperty;
  properties?: Record<string, JsonSchemaProperty>;
  required?: string[];
  fileFilters?: Array<{ name: string; extensions: string[] }>;
}

export interface JsonSchema {
  title?: string;
  description?: string;
  type: 'object';
  properties: Record<string, JsonSchemaProperty>;
  required?: string[];
}

/* -------------------------------------------------------------------------- */
/* Auth & Session                                                             */
/* -------------------------------------------------------------------------- */

export interface AuthLoginRequest {
  username: string;
  password: string;
  totp_code?: string;
}

export interface AuthLoginResponse {
  access_token: string;
  token_type: 'Bearer';
  expires_in: number;
  user: {
    id: string;
    username: string;
    roles: string[];
    auth_method: string;
  };
}

export interface AuthMeResponse {
  id: string;
  username: string;
  roles: string[];
  groups?: string[];
  auth_method: string;
  is_admin: boolean;
}

/* -------------------------------------------------------------------------- */
/* System, Health, Modules & Observability                                    */
/* -------------------------------------------------------------------------- */

export interface SystemStatus {
  product: string;
  version: string;
  git_sha?: string;
  build_time?: string;
  mode: 'desktop_local' | 'server_headless';
  safe_mode: boolean;
  catalog_backend: 'sqlite' | 'postgres';
  catalog_revision: number;
  uptime_secs: number;
  memory_rss_bytes: number;
  active_requests: number;
  enabled_features: string[];
  counts: {
    workspaces: number;
    stores: number;
    layers: number;
    layer_groups: number;
    styles: number;
    acl_rules: number;
  };
}

export interface ModuleStatus {
  id: string;
  name: string;
  category: 'core' | 'store' | 'protocol' | 'render' | 'security' | 'extension';
  enabled: boolean;
  available: boolean;
  version: string;
  message?: string;
}

export interface MetricsSummary {
  timestamp: string;
  requests_per_sec: number;
  error_rate: number;
  p50_ms: number;
  p95_ms: number;
  p99_ms: number;
  tile_l1_hit_ratio: number;
  tile_l2_hit_ratio: number;
  tile_cache_bytes: number;
  active_db_connections: number;
  memory_budget_used_bytes: number;
  memory_budget_max_bytes: number;
  protocol_qps: Record<string, number>;
}

export interface LiveRequestEvent {
  request_id: string;
  timestamp: string;
  method: string;
  path: string;
  query?: string;
  protocol: 'WMS' | 'WFS' | 'WMTS' | 'WCS' | 'OGCAPI' | 'MVT' | 'ADMIN' | 'OTHER';
  operation?: string;
  layer?: string;
  status: number;
  duration_ms: number;
  response_bytes: number;
  cache_status?: 'L1_HIT' | 'L2_HIT' | 'MISS' | 'BYPASS';
  principal?: string;
  phases?: {
    query_ms?: number;
    render_ms?: number;
    encode_ms?: number;
  };
}

export interface LogEntry {
  timestamp: string;
  level: 'TRACE' | 'DEBUG' | 'INFO' | 'WARN' | 'ERROR';
  target: string;
  message: string;
  fields?: Record<string, unknown>;
}

export interface CatalogSseEvent {
  revision: number;
  entity_type:
    | 'workspace'
    | 'store'
    | 'resource'
    | 'layer'
    | 'layer_group'
    | 'style'
    | 'acl_rule'
    | 'service_config'
    | 'settings';
  entity_id: string;
  op: 'created' | 'updated' | 'deleted' | 'features_mutated' | 'reloaded';
  actor?: string;
  timestamp: string;
}

/* -------------------------------------------------------------------------- */
/* Catalog: Workspaces, Stores, Resources, Layers, LayerGroups                */
/* -------------------------------------------------------------------------- */

export interface Workspace {
  id: string;
  name: string;
  namespace_uri: string;
  is_default: boolean;
  isolated: boolean;
  description?: string;
  settings?: Record<string, unknown>;
  etag?: string;
  created_at: string;
  updated_at: string;
}

export interface CreateWorkspaceRequest {
  name: string;
  namespace_uri: string;
  is_default?: boolean;
  isolated?: boolean;
  description?: string;
}

export type UpdateWorkspaceRequest = Partial<CreateWorkspaceRequest>;

export type StoreKind =
  | 'POSTGIS'
  | 'GPKG'
  | 'SHP'
  | 'SHP_DIR'
  | 'GEOJSON'
  | 'FLATGEOBUF'
  | 'GEOPARQUET'
  | 'CSV'
  | 'COG'
  | 'PMTILES'
  | 'MBTILES'
  | 'MOSAIC'
  | 'WMS_CASCADE'
  | 'WMTS_CASCADE'
  | 'WFS_CASCADE'
  | 'XYZ'
  | 'GDAL'
  | 'MEMORY';

export type StoreCategory = 'vector' | 'raster' | 'tile' | 'cascade';

export interface StoreTypeDescriptor {
  kind: StoreKind;
  name: string;
  category: StoreCategory;
  description: string;
  available: boolean;
  requires_feature?: string;
  supports_transactions: boolean;
  supports_native_mvt: boolean;
  json_schema: JsonSchema;
}

export interface Store {
  id: string;
  workspace_id: string;
  workspace_name?: string;
  name: string;
  kind: StoreKind;
  category: StoreCategory;
  enabled: boolean;
  description?: string;
  /** Redacted connection parameters (secrets returned as write-only placeholders per SEC-12). */
  connection_params: Record<string, unknown>;
  health_status?: 'healthy' | 'degraded' | 'error' | 'unknown';
  etag?: string;
  created_at: string;
  updated_at: string;
}

export interface CreateStoreRequest {
  workspace_id: string;
  name: string;
  kind: StoreKind;
  enabled?: boolean;
  description?: string;
  connection_params: Record<string, unknown>;
}

export type UpdateStoreRequest = Partial<Omit<CreateStoreRequest, 'workspace_id' | 'kind'>>;

export interface ConnectionTestResult {
  ok: boolean;
  latency_ms: number;
  message: string;
  server_version?: string;
  detected_layers?: number;
}

export interface NativeLayerMeta {
  native_name: string;
  kind: 'VECTOR' | 'RASTER' | 'TILE';
  geometry_type?: string;
  native_srs?: string;
  native_bbox?: BoundingBox;
  feature_count_estimate?: number;
  already_published?: boolean;
}

export type ProjectionPolicy = 'FORCE_DECLARED' | 'REPROJECT_TO_DECLARED' | 'KEEP_NATIVE';

export interface FieldDef {
  name: string;
  alias?: string;
  field_type:
    | 'string'
    | 'int32'
    | 'int64'
    | 'float32'
    | 'float64'
    | 'boolean'
    | 'date'
    | 'timestamp'
    | 'binary'
    | 'json'
    | 'geometry';
  nullable: boolean;
  is_primary_key?: boolean;
  hidden?: boolean;
  geometry_type?: string;
  srid?: number;
}

export interface FeatureSchema {
  native_name: string;
  geometry_column?: string;
  geometry_type?: string;
  srid?: number;
  fields: FieldDef[];
}

export interface SqlViewParam {
  name: string;
  default_value: string;
  validation_regex: string;
}

export interface SqlViewConfig {
  sql: string;
  geometry_column?: string;
  geometry_type?: string;
  srid?: number;
  params: SqlViewParam[];
}

export interface DimensionConfig {
  name: 'time' | 'elevation' | string;
  enabled: boolean;
  attribute: string;
  end_attribute?: string;
  presentation: 'LIST' | 'CONTINUOUS_INTERVAL' | 'DISCRETE_INTERVAL';
  resolution?: string;
  default_value_strategy:
    | 'MINIMUM'
    | 'MAXIMUM'
    | 'NEAREST'
    | 'FIXED';
  fixed_default?: string;
  nearest_match_enabled?: boolean;
  units?: string;
  unit_symbol?: string;
}

export interface Resource {
  id: string;
  store_id: string;
  workspace_id: string;
  name: string;
  native_name: string;
  kind: 'VECTOR' | 'RASTER' | 'TILE';
  native_srs?: string;
  declared_srs: string;
  projection_policy: ProjectionPolicy;
  native_bbox?: BoundingBox;
  latlon_bbox?: BoundingBox;
  schema?: FeatureSchema;
  dimensions?: DimensionConfig[];
  sql_view?: SqlViewConfig;
}

export interface Layer {
  id: string;
  workspace_id: string;
  workspace_name: string;
  store_id: string;
  store_name?: string;
  resource_id: string;
  name: string;
  qualified_name: string;
  title?: string;
  abstract_text?: string;
  kind: 'VECTOR' | 'RASTER' | 'TILE';
  default_style_id?: string;
  default_style_name?: string;
  alternate_style_ids: string[];
  enabled: boolean;
  advertised: boolean;
  queryable: boolean;
  opaque?: boolean;
  declared_srs: string;
  native_srs?: string;
  projection_policy: ProjectionPolicy;
  native_bbox?: BoundingBox;
  latlon_bbox?: BoundingBox;
  keywords: string[];
  metadata_links: MetadataLink[];
  attribution?: AttributionInfo;
  tile_cache_enabled: boolean;
  dimensions?: DimensionConfig[];
  resource?: Resource;
  etag?: string;
  created_at: string;
  updated_at: string;
}

export interface PublishLayerRequest {
  workspace_id: string;
  store_id: string;
  native_name: string;
  name?: string;
  title?: string;
  abstract_text?: string;
  declared_srs?: string;
  projection_policy?: ProjectionPolicy;
  default_style_id?: string;
  enabled?: boolean;
  advertised?: boolean;
  queryable?: boolean;
  tile_cache_enabled?: boolean;
  sql_view?: SqlViewConfig;
}

export interface UpdateLayerRequest {
  name?: string;
  title?: string;
  abstract_text?: string;
  default_style_id?: string;
  alternate_style_ids?: string[];
  enabled?: boolean;
  advertised?: boolean;
  queryable?: boolean;
  opaque?: boolean;
  declared_srs?: string;
  projection_policy?: ProjectionPolicy;
  native_bbox?: BoundingBox;
  latlon_bbox?: BoundingBox;
  keywords?: string[];
  metadata_links?: MetadataLink[];
  attribution?: AttributionInfo;
  tile_cache_enabled?: boolean;
  dimensions?: DimensionConfig[];
}

export type LayerGroupMode = 'SINGLE' | 'OPAQUE' | 'NAMED' | 'CONTAINER' | 'EO';

export interface LayerGroupItem {
  target_kind: 'LAYER' | 'GROUP';
  target_id: string;
  target_name?: string;
  override_style_id?: string;
  override_style_name?: string;
  sort_order: number;
}

export interface LayerGroup {
  id: string;
  workspace_id?: string | null;
  workspace_name?: string | null;
  name: string;
  title?: string;
  abstract_text?: string;
  mode: LayerGroupMode;
  bounds?: BoundingBox;
  enabled: boolean;
  advertised: boolean;
  items: LayerGroupItem[];
  etag?: string;
  created_at: string;
  updated_at: string;
}

export interface CreateLayerGroupRequest {
  workspace_id?: string | null;
  name: string;
  title?: string;
  abstract_text?: string;
  mode: LayerGroupMode;
  enabled?: boolean;
  advertised?: boolean;
  bounds?: BoundingBox;
  items: Array<Omit<LayerGroupItem, 'target_name' | 'override_style_name'>>;
}

export type UpdateLayerGroupRequest = Partial<CreateLayerGroupRequest>;

/* -------------------------------------------------------------------------- */
/* Styles, StyleIR Diagnostics & Lossy Conversion Reports (B5 / STY-08..13)   */
/* -------------------------------------------------------------------------- */

export type StyleFormat = 'MAPLIBRE_JSON' | 'SLD_10' | 'SLD_11';

export interface StyleInfo {
  id: string;
  workspace_id?: string | null;
  workspace_name?: string | null;
  name: string;
  source_format: StyleFormat;
  raw_content: string;
  compiled_ir_json?: Record<string, unknown>;
  legend_config_json?: Record<string, unknown>;
  version: number;
  etag?: string;
  created_at: string;
  updated_at: string;
}

export interface CreateStyleRequest {
  workspace_id?: string | null;
  name: string;
  source_format: StyleFormat;
  raw_content: string;
}

export type UpdateStyleRequest = Partial<Omit<CreateStyleRequest, 'workspace_id'>>;

export interface StyleDiagnostic {
  severity: 'error' | 'warning' | 'info';
  message: string;
  line?: number;
  column?: number;
  end_line?: number;
  end_column?: number;
  code?: string;
}

export interface StyleValidationResult {
  valid: boolean;
  diagnostics: StyleDiagnostic[];
}

export interface ConversionIssue {
  severity: 'lost' | 'approximated' | 'info';
  element: string;
  message: string;
  suggestion?: string;
}

export interface StyleConversionReport {
  source_format: StyleFormat;
  target_format: StyleFormat;
  output_content: string;
  lossy: boolean;
  issues: ConversionIssue[];
}

export interface StyleVersion {
  version: number;
  source_format: StyleFormat;
  raw_content: string;
  author?: string;
  comment?: string;
  created_at: string;
}

export interface FeatureStatsResult {
  feature_count: number;
  bounds?: BoundingBox;
  field_stats?: Record<
    string,
    {
      min?: number;
      max?: number;
      mean?: number;
      stddev?: number;
      distinct_count?: number;
      sample_values?: unknown[];
    }
  >;
}

export interface FeatureCollectionResponse {
  type: 'FeatureCollection';
  numberMatched?: number;
  numberReturned?: number;
  features: Array<{
    type: 'Feature';
    id?: string | number;
    geometry: Record<string, unknown> | null;
    properties: Record<string, unknown>;
  }>;
}

/* -------------------------------------------------------------------------- */
/* Services & Global Settings                                                 */
/* -------------------------------------------------------------------------- */

export type ServiceType = 'WMS' | 'WFS' | 'WCS' | 'WMTS' | 'OGCAPI';

export interface ServiceConfig {
  workspace_id?: string | null;
  service_type: ServiceType;
  enabled: boolean;
  title: string;
  abstract_text?: string;
  cite_compliant: boolean;
  max_features?: number;
  max_rendering_time_secs?: number;
  max_rendering_memory_mb?: number;
  srs_allowlist?: string[];
  settings: Record<string, unknown>;
}

export interface GlobalSettings {
  proxy_base_url?: string;
  contact_organization?: string;
  contact_person?: string;
  contact_email?: string;
  charset: string;
  num_decimals: number;
  verbose_exceptions: boolean;
  default_language: 'zh-CN' | 'en-US';
  audit_retention_days: number;
  rate_limit_enabled: boolean;
  max_concurrent_renders: number;
}

/* -------------------------------------------------------------------------- */
/* Security, Users, Roles, API Keys & Spatial ACL (B3 / §8.2 / UIX-20..21)    */
/* -------------------------------------------------------------------------- */

export interface UserInfo {
  id: string;
  username: string;
  enabled: boolean;
  roles: string[];
  groups: string[];
  totp_enabled?: boolean;
  last_login_at?: string;
  created_at: string;
}

export interface RoleInfo {
  id: string;
  name: string;
  parent_role?: string | null;
  description?: string;
  system_role: boolean;
}

export interface GroupInfo {
  id: string;
  name: string;
  roles: string[];
  members: string[];
}

export interface ApiKeyInfo {
  id: string;
  name: string;
  prefix: string;
  scopes: string[];
  allow_url_param: boolean;
  expires_at?: string | null;
  last_used_at?: string | null;
  created_at: string;
  /** Returned only once at creation time */
  plaintext_key?: string;
}

export interface AuthProviderConfig {
  id: string;
  name: string;
  kind: 'LOCAL' | 'JWT' | 'API_KEY' | 'BASIC' | 'OIDC' | 'LDAP' | 'PROXY_HEADER';
  enabled: boolean;
  priority: number;
  config: Record<string, unknown>;
}

export type AclAccessMode = 'ALLOW' | 'DENY' | 'LIMIT';
export type CatalogMode = 'HIDE' | 'MIXED' | 'CHALLENGE';

export interface AclRule {
  id: string;
  priority: number;
  enabled: boolean;
  description?: string;
  role_match?: string | null;
  user_match?: string | null;
  ip_cidr?: string | null;
  service_match?: string | null;
  operation_match?: string | null;
  workspace_match?: string | null;
  layer_match?: string | null;
  access_mode: AclAccessMode;
  catalog_mode: CatalogMode;
  cql2_filter?: string | null;
  write_cql2_filter?: string | null;
  allowed_attributes?: string[] | null;
  allowed_area_wkt?: string | null;
  allowed_area_crs?: string | null;
}

export interface AclTestRequest {
  username?: string;
  roles: string[];
  client_ip?: string;
  service: string;
  operation: string;
  workspace?: string;
  layer?: string;
}

export interface AclTestResult {
  decision: AclAccessMode;
  catalog_mode: CatalogMode;
  matched_rule_id?: string | null;
  reason: string;
  effective_cql2_filter?: string | null;
  effective_attributes?: string[] | null;
  effective_area_wkt?: string | null;
}

/* -------------------------------------------------------------------------- */
/* Tile Cache (Rust GWC), GridSets & Seed Tasks                               */
/* -------------------------------------------------------------------------- */

export interface GridSetInfo {
  name: string;
  crs: string;
  tile_width: number;
  tile_height: number;
  extent: BoundingBox;
  levels: number;
  built_in: boolean;
}

export interface TileLayerConfig {
  layer_id: string;
  layer_name: string;
  enabled: boolean;
  gridsets: string[];
  formats: string[];
  meta_tiling_x: number;
  meta_tiling_y: number;
  gutter_px: number;
  expire_cache_secs: number;
  expire_client_secs: number;
  parameter_filters: string[];
  disk_usage_bytes: number;
}

export interface TileCacheStats {
  l1_entries: number;
  l1_bytes: number;
  l1_hit_ratio: number;
  l2_backend: string;
  l2_bytes: number;
  l2_quota_bytes?: number | null;
  l2_hit_ratio: number;
}

export interface SeedTaskRequest {
  layer_id: string;
  operation: 'SEED' | 'RESEED' | 'TRUNCATE';
  gridset: string;
  format: string;
  zoom_start: number;
  zoom_stop: number;
  bounds?: BoundingBox;
  concurrency?: number;
  parameters?: Record<string, string>;
}

/* -------------------------------------------------------------------------- */
/* Background Tasks, Audit, CRS, Resources                                    */
/* -------------------------------------------------------------------------- */

export type TaskStatus = 'PENDING' | 'RUNNING' | 'SUCCEEDED' | 'FAILED' | 'CANCELLED';

export interface BackgroundTask {
  id: string;
  kind: string;
  title: string;
  status: TaskStatus;
  progress: number; // 0..100
  message?: string;
  created_by?: string;
  created_at: string;
  started_at?: string;
  finished_at?: string;
  result?: Record<string, unknown>;
  error?: string;
}

export interface AuditLogEntry {
  id: string;
  timestamp: string;
  actor: string;
  action: string;
  entity_type: string;
  entity_id?: string;
  client_ip?: string;
  summary: string;
  diff_json?: Record<string, unknown>;
}

export interface CrsInfo {
  code: string;
  name: string;
  axis_order: 'EN' | 'NE';
  unit: string;
  is_geographic: boolean;
  area_bbox?: [number, number, number, number];
  proj4?: string;
  wkt2?: string;
}

export interface ManagedResourceFile {
  path: string;
  category: 'icons' | 'fonts' | 'templates' | 'styles' | 'other';
  size_bytes: number;
  mime_type: string;
  updated_at: string;
}

/* -------------------------------------------------------------------------- */
/* Import, Sync, Migration & Snapshots (§9.2, IMP, SYNC, MIG, PER-13/14)      */
/* -------------------------------------------------------------------------- */

export interface LocalZeroCopyRegisterRequest {
  paths: string[];
  workspace_id: string;
  auto_publish?: boolean;
  auto_style?: boolean;
  declared_srs?: string;
}

export interface UploadInitRequest {
  filename: string;
  size_bytes: number;
  sha256: string;
  chunk_size_bytes?: number;
  workspace_id: string;
}

export interface UploadInitResponse {
  upload_id: string;
  chunk_size_bytes: number;
  uploaded_chunks: number[];
}

export interface ImportReport {
  task_id?: string;
  imported_stores: string[];
  published_layers: string[];
  warnings: string[];
  errors: string[];
}

export interface SyncDiffRequest {
  source_snapshot_hash?: string;
  workspace_ids?: string[];
  layer_ids?: string[];
  style_ids?: string[];
  entities: Array<{
    entity_type: string;
    qualified_name: string;
    fingerprint: string;
  }>;
}

export interface SyncDiffItem {
  entity_type: 'workspace' | 'store' | 'layer' | 'layer_group' | 'style' | 'acl_rule';
  qualified_name: string;
  action: 'ADD' | 'MODIFY' | 'DELETE' | 'CONFLICT' | 'UNCHANGED';
  local_fingerprint?: string;
  remote_fingerprint?: string;
  requires_data_upload?: boolean;
  dependencies: string[];
  summary?: string;
}

export interface SyncDiffResponse {
  remote_revision: number;
  items: SyncDiffItem[];
}

export interface SyncApplyRequest {
  base_revision: number;
  selected_items: string[];
  store_mappings?: Record<string, string>;
  staged_uploads?: Record<string, string>;
  conflict_policy: 'ABORT' | 'OVERWRITE' | 'SKIP';
}

export interface SyncApplyResponse {
  new_revision: number;
  applied_count: number;
  skipped_count: number;
  warnings: string[];
}

export interface SyncHistoryEntry {
  id: string;
  timestamp: string;
  target_instance: string;
  direction: 'PUSH' | 'PULL' | 'OFFLINE_EXPORT' | 'OFFLINE_IMPORT';
  base_revision: number;
  result_revision?: number;
  item_count: number;
  status: 'SUCCEEDED' | 'CONFLICT' | 'FAILED';
  actor: string;
}

export interface MigrationRequest {
  source_data_dir: string;
  master_password?: string;
  dry_run: boolean;
  path_remappings?: Record<string, string>;
}

export interface MigrationReport {
  dry_run: boolean;
  migrated_counts: Record<string, number>;
  warnings: Array<{ item: string; message: string }>;
  unsupported: Array<{ item: string; reason: string }>;
  errors: Array<{ item: string; message: string }>;
}

export interface SnapshotImportReport {
  dry_run: boolean;
  added: number;
  updated: number;
  conflicts: string[];
  warnings: string[];
}
