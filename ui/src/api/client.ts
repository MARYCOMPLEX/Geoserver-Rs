import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import type {
  AclRule,
  AclTestRequest,
  AclTestResult,
  ApiKeyInfo,
  AuditLogEntry,
  AuthLoginRequest,
  AuthLoginResponse,
  AuthMeResponse,
  AuthProviderConfig,
  BackgroundTask,
  ConnectionTestResult,
  CreateLayerGroupRequest,
  CreateStoreRequest,
  CreateStyleRequest,
  CreateWorkspaceRequest,
  CrsInfo,
  FeatureCollectionResponse,
  FeatureStatsResult,
  GlobalSettings,
  GridSetInfo,
  GroupInfo,
  ImportReport,
  Layer,
  LayerGroup,
  ListQueryParams,
  LocalZeroCopyRegisterRequest,
  ManagedResourceFile,
  MetricsSummary,
  MigrationReport,
  MigrationRequest,
  ModuleStatus,
  NativeLayerMeta,
  PaginatedResponse,
  ProblemDetails,
  PublishLayerRequest,
  RoleInfo,
  SeedTaskRequest,
  ServiceConfig,
  ServiceType,
  SnapshotImportReport,
  Store,
  StoreTypeDescriptor,
  StyleConversionReport,
  StyleFormat,
  StyleInfo,
  StyleValidationResult,
  StyleVersion,
  SyncApplyRequest,
  SyncApplyResponse,
  SyncDiffRequest,
  SyncDiffResponse,
  SyncHistoryEntry,
  SystemStatus,
  TileCacheStats,
  TileLayerConfig,
  UpdateLayerGroupRequest,
  UpdateLayerRequest,
  UpdateStoreRequest,
  UpdateStyleRequest,
  UpdateWorkspaceRequest,
  UploadInitRequest,
  UploadInitResponse,
  UserInfo,
  Workspace,
} from './types';

/* -------------------------------------------------------------------------- */
/* Error Handling                                                             */
/* -------------------------------------------------------------------------- */

export class ApiError extends Error {
  readonly status: number;
  readonly code?: string;
  readonly requestId?: string;
  readonly problem?: ProblemDetails;

  constructor(message: string, status: number, problem?: ProblemDetails) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = problem?.code;
    this.requestId = problem?.request_id;
    this.problem = problem;
  }
}

export interface RequestOptions {
  method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE';
  query?: Record<string, string | number | boolean | undefined | null>;
  body?: unknown;
  headers?: Record<string, string>;
  etag?: string;
  idempotencyKey?: string;
  signal?: AbortSignal;
  /** Suppress automatic error toast when caller handles errors inline. */
  silent?: boolean;
  /** Override base URL/token (e.g. when testing a remote server connection). */
  overrideTarget?: {
    baseUrl: string;
    token?: string | null;
    authKind?: 'bearer' | 'api_key' | 'basic' | 'oidc';
  };
  responseType?: 'json' | 'text' | 'blob' | 'void';
}

function buildQueryString(
  params?: Record<string, string | number | boolean | undefined | null>,
): string {
  if (!params) return '';
  const search = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined && v !== null && v !== '') {
      search.set(k, String(v));
    }
  }
  const str = search.toString();
  return str ? `?${str}` : '';
}

function toListQuery(params?: ListQueryParams): Record<string, string | number | boolean | undefined> {
  if (!params) return {};
  return {
    page: params.page,
    page_size: params.page_size,
    sort: params.sort,
    order: params.order,
    q: params.q,
    workspace_id: params.workspace_id,
    store_id: params.store_id,
    kind: params.kind,
    enabled: params.enabled,
  };
}

/* -------------------------------------------------------------------------- */
/* Core Request Transport                                                     */
/* -------------------------------------------------------------------------- */

export async function apiRequest<T>(path: string, options: RequestOptions = {}): Promise<T> {
  const store = useInstanceStore.getState();
  const active = store.getActiveTarget();
  const baseUrl = (options.overrideTarget?.baseUrl ?? active.baseUrl).replace(/\/+$/, '');
  const token =
    options.overrideTarget !== undefined ? (options.overrideTarget.token ?? null) : active.token;
  const authKind = options.overrideTarget?.authKind ?? active.authKind;

  const normalizedPath = path.startsWith('/') ? path : `/${path}`;
  const url = `${baseUrl}${normalizedPath}${buildQueryString(options.query)}`;

  const headers = new Headers(options.headers);
  headers.set('Accept', 'application/json, application/problem+json');

  // Strict B3 / R14 compliance: NEVER inject auth tokens in URL query parameters
  if (token) {
    if (authKind === 'api_key') {
      headers.set('X-API-Key', token);
    } else if (authKind === 'basic') {
      headers.set('Authorization', token.startsWith('Basic ') ? token : `Basic ${token}`);
    } else {
      headers.set('Authorization', token.startsWith('Bearer ') ? token : `Bearer ${token}`);
    }
  }

  if (options.etag) {
    headers.set('If-Match', options.etag);
  }
  if (options.idempotencyKey) {
    headers.set('Idempotency-Key', options.idempotencyKey);
  }

  let bodyPayload: BodyInit | undefined;
  if (options.body !== undefined) {
    if (
      options.body instanceof FormData ||
      options.body instanceof Blob ||
      options.body instanceof Uint8Array ||
      typeof options.body === 'string'
    ) {
      bodyPayload =
        options.body instanceof Uint8Array ? new Uint8Array(options.body) : options.body;
    } else {
      headers.set('Content-Type', 'application/json');
      bodyPayload = JSON.stringify(options.body);
    }
  }

  let res: Response;
  try {
    res = await fetch(url, {
      method: options.method ?? 'GET',
      headers,
      body: bodyPayload,
      signal: options.signal,
      credentials: baseUrl === '' ? 'same-origin' : 'omit',
    });
  } catch (err) {
    if ((err as Error)?.name === 'AbortError') {
      throw err;
    }
    const message = err instanceof Error ? err.message : 'Network error';
    const apiErr = new ApiError(`Engine unreachable: ${message}`, 0, {
      title: 'Connection Error',
      status: 0,
      detail: message,
      code: 'NETWORK_UNREACHABLE',
    });
    const prevState = store.connectionState;
    if (!options.overrideTarget) {
      store.setConnectionState('disconnected', message);
    }
    const isReadOnlyGet = (options.method ?? 'GET') === 'GET';
    if (!options.silent && (!isReadOnlyGet || prevState === 'connected')) {
      toast.error(apiErr.problem?.title ?? 'Connection Error', message, {
        code: 'NETWORK_UNREACHABLE',
      });
    }
    throw apiErr;
  }

  if (!res.ok) {
    let problem: ProblemDetails | undefined;
    const contentType = res.headers.get('content-type') ?? '';
    let isHtmlGatewayError = false;
    try {
      if (contentType.includes('json')) {
        problem = (await res.json()) as ProblemDetails;
      } else {
        const text = await res.text();
        isHtmlGatewayError =
          contentType.includes('html') || /^\s*<!doctype\s+html|^\s*<html[\s>]/i.test(text);
        const detail = isHtmlGatewayError
          ? res.status === 404
            ? '后端 API 服务尚未就绪或接口路径不可达，请确认 gs-server 空间引擎正在运行。'
            : `服务端返回了非 JSON 的异常页面 (HTTP ${res.status})，请检查后端引擎或反向代理状态。`
          : text.replace(/\s+/g, ' ').trim().slice(0, 240);
        problem = {
          title: isHtmlGatewayError
            ? res.status === 404
              ? '后端接口不可达'
              : `服务异常 (HTTP ${res.status})`
            : res.statusText || `HTTP ${res.status}`,
          status: res.status,
          detail: detail || undefined,
          code: isHtmlGatewayError ? `BACKEND_HTTP_${res.status}` : undefined,
        };
      }
    } catch {
      problem = {
        title: res.statusText || `HTTP ${res.status}`,
        status: res.status,
      };
    }

    const requestId = problem?.request_id ?? res.headers.get('x-request-id') ?? undefined;
    if (problem && requestId && !problem.request_id) {
      problem.request_id = requestId;
    }

    const apiErr = new ApiError(
      problem?.detail || problem?.title || `Request failed (${res.status})`,
      res.status,
      problem,
    );

    if (res.status === 401 && !options.overrideTarget) {
      store.setConnectionState('auth_required', apiErr.message);
    }

    const isReadOnlyGet = (options.method ?? 'GET') === 'GET';
    const suppressRedundantGetToast =
      isReadOnlyGet && isHtmlGatewayError && store.connectionState !== 'connected';

    if (!options.silent && !suppressRedundantGetToast) {
      toast.error(problem?.title ?? `HTTP ${res.status}`, problem?.detail ?? apiErr.message, {
        code: problem?.code,
        requestId,
      });
    }
    throw apiErr;
  }

  if (!options.overrideTarget && store.connectionState !== 'connected' && store.connectionState !== 'safe_mode') {
    store.setConnectionState('connected', null);
  }

  if (options.responseType === 'void' || res.status === 204) {
    return undefined as T;
  }
  if (options.responseType === 'text') {
    return (await res.text()) as T;
  }
  if (options.responseType === 'blob') {
    return (await res.blob()) as T;
  }
  return (await res.json()) as T;
}

/* -------------------------------------------------------------------------- */
/* Typed Control Plane Client (/api/v1/*)                                     */
/* -------------------------------------------------------------------------- */

export const apiClient = {
  request: apiRequest,

  /** Build absolute/relative URL against active instance (no tokens embedded). */
  buildUrl(path: string, query?: Record<string, string | number | boolean | undefined | null>): string {
    const baseUrl = useInstanceStore.getState().getActiveTarget().baseUrl.replace(/\/+$/, '');
    const normalizedPath = path.startsWith('/') ? path : `/${path}`;
    return `${baseUrl}${normalizedPath}${buildQueryString(query)}`;
  },

  /* Auth */
  auth: {
    login: (body: AuthLoginRequest, opts?: Pick<RequestOptions, 'silent' | 'overrideTarget'>) =>
      apiRequest<AuthLoginResponse>('/api/v1/auth/login', {
        method: 'POST',
        body,
        ...opts,
      }),
    logout: () =>
      apiRequest<void>('/api/v1/auth/logout', { method: 'POST', responseType: 'void', silent: true }),
    me: (opts?: Pick<RequestOptions, 'silent' | 'overrideTarget'>) =>
      apiRequest<AuthMeResponse>('/api/v1/auth/me', { ...opts }),
    refresh: () =>
      apiRequest<AuthLoginResponse>('/api/v1/auth/refresh', { method: 'POST', silent: true }),
  },

  /* System & Observability */
  system: {
    status: (opts?: Pick<RequestOptions, 'silent' | 'overrideTarget'>) =>
      apiRequest<SystemStatus>('/api/v1/system/status', { ...opts }),
    healthz: (opts?: Pick<RequestOptions, 'silent' | 'overrideTarget'>) =>
      apiRequest<{ status: string }>('/healthz', { ...opts }),
    readyz: (opts?: Pick<RequestOptions, 'silent' | 'overrideTarget'>) =>
      apiRequest<{ status: string }>('/readyz', { ...opts }),
    modules: () => apiRequest<ModuleStatus[]>('/api/v1/system/modules'),
    metricsSummary: () => apiRequest<MetricsSummary>('/api/v1/system/metrics'),
    reloadCatalog: () =>
      apiRequest<{ revision: number }>('/api/v1/system/reload', { method: 'POST' }),
    resetCaches: () =>
      apiRequest<void>('/api/v1/system/reset-caches', { method: 'POST', responseType: 'void' }),
    setLogLevel: (filter: string) =>
      apiRequest<void>('/api/v1/system/log-level', {
        method: 'PUT',
        body: { filter },
        responseType: 'void',
      }),
  },

  /* Workspaces */
  workspaces: {
    list: (params?: ListQueryParams) =>
      apiRequest<PaginatedResponse<Workspace>>('/api/v1/workspaces', {
        query: toListQuery(params),
      }),
    get: (id: string) => apiRequest<Workspace>(`/api/v1/workspaces/${encodeURIComponent(id)}`),
    create: (body: CreateWorkspaceRequest) =>
      apiRequest<Workspace>('/api/v1/workspaces', { method: 'POST', body }),
    update: (id: string, body: UpdateWorkspaceRequest, etag?: string) =>
      apiRequest<Workspace>(`/api/v1/workspaces/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body,
        etag,
      }),
    delete: (id: string, cascade = false) =>
      apiRequest<void>(`/api/v1/workspaces/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        query: { cascade },
        responseType: 'void',
      }),
  },

  /* Stores */
  stores: {
    listTypes: () => apiRequest<StoreTypeDescriptor[]>('/api/v1/stores/types'),
    list: (params?: ListQueryParams) =>
      apiRequest<PaginatedResponse<Store>>('/api/v1/stores', {
        query: toListQuery(params),
      }),
    get: (id: string) => apiRequest<Store>(`/api/v1/stores/${encodeURIComponent(id)}`),
    create: (body: CreateStoreRequest) =>
      apiRequest<Store>('/api/v1/stores', { method: 'POST', body }),
    update: (id: string, body: UpdateStoreRequest, etag?: string) =>
      apiRequest<Store>(`/api/v1/stores/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body,
        etag,
      }),
    delete: (id: string, cascade = false) =>
      apiRequest<void>(`/api/v1/stores/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        query: { cascade },
        responseType: 'void',
      }),
    testConnection: (body: { kind: Store['kind']; connection_params: Record<string, unknown> }) =>
      apiRequest<ConnectionTestResult>('/api/v1/stores/test-connection', {
        method: 'POST',
        body,
      }),
    listNativeLayers: (storeId: string) =>
      apiRequest<NativeLayerMeta[]>(
        `/api/v1/stores/${encodeURIComponent(storeId)}/native-layers`,
      ),
    batchPublish: (storeId: string, layers: PublishLayerRequest[], idempotencyKey?: string) =>
      apiRequest<{ published: Layer[] }>(
        `/api/v1/stores/${encodeURIComponent(storeId)}/batch-publish`,
        {
          method: 'POST',
          body: { layers },
          idempotencyKey,
        },
      ),
  },

  /* Layers */
  layers: {
    list: (params?: ListQueryParams) =>
      apiRequest<PaginatedResponse<Layer>>('/api/v1/layers', {
        query: toListQuery(params),
      }),
    get: (id: string) => apiRequest<Layer>(`/api/v1/layers/${encodeURIComponent(id)}`),
    publish: (body: PublishLayerRequest) =>
      apiRequest<Layer>('/api/v1/layers', { method: 'POST', body }),
    update: (id: string, body: UpdateLayerRequest, etag?: string) =>
      apiRequest<Layer>(`/api/v1/layers/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body,
        etag,
      }),
    delete: (id: string) =>
      apiRequest<void>(`/api/v1/layers/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        responseType: 'void',
      }),
    computeBounds: (id: string) =>
      apiRequest<Layer>(`/api/v1/layers/${encodeURIComponent(id)}/compute-bounds`, {
        method: 'POST',
      }),
    stats: (id: string, fields?: string[]) =>
      apiRequest<FeatureStatsResult>(`/api/v1/layers/${encodeURIComponent(id)}/stats`, {
        query: { fields: fields?.join(',') },
      }),
    queryFeatures: (
      qualifiedName: string,
      params?: {
        limit?: number;
        offset?: number;
        filter?: string;
        sortby?: string;
        bbox?: string;
        properties?: string;
      },
    ) =>
      apiRequest<FeatureCollectionResponse>(
        `/geoserver/ogc/features/v1/collections/${encodeURIComponent(qualifiedName)}/items`,
        { query: { f: 'json', ...params } },
      ),
  },

  /* Layer Groups */
  layerGroups: {
    list: (params?: ListQueryParams) =>
      apiRequest<PaginatedResponse<LayerGroup>>('/api/v1/layer-groups', {
        query: toListQuery(params),
      }),
    get: (id: string) => apiRequest<LayerGroup>(`/api/v1/layer-groups/${encodeURIComponent(id)}`),
    create: (body: CreateLayerGroupRequest) =>
      apiRequest<LayerGroup>('/api/v1/layer-groups', { method: 'POST', body }),
    update: (id: string, body: UpdateLayerGroupRequest, etag?: string) =>
      apiRequest<LayerGroup>(`/api/v1/layer-groups/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body,
        etag,
      }),
    delete: (id: string) =>
      apiRequest<void>(`/api/v1/layer-groups/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        responseType: 'void',
      }),
  },

  /* Styles */
  styles: {
    list: (params?: ListQueryParams) =>
      apiRequest<PaginatedResponse<StyleInfo>>('/api/v1/styles', {
        query: toListQuery(params),
      }),
    get: (id: string) => apiRequest<StyleInfo>(`/api/v1/styles/${encodeURIComponent(id)}`),
    create: (body: CreateStyleRequest) =>
      apiRequest<StyleInfo>('/api/v1/styles', { method: 'POST', body }),
    update: (id: string, body: UpdateStyleRequest, etag?: string) =>
      apiRequest<StyleInfo>(`/api/v1/styles/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body,
        etag,
      }),
    delete: (id: string) =>
      apiRequest<void>(`/api/v1/styles/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        responseType: 'void',
      }),
    validate: (body: { source_format: StyleFormat; raw_content: string }) =>
      apiRequest<StyleValidationResult>('/api/v1/styles/validate', { method: 'POST', body }),
    convert: (body: {
      source_format: StyleFormat;
      target_format: StyleFormat;
      raw_content: string;
    }) =>
      apiRequest<StyleConversionReport>('/api/v1/styles/convert', { method: 'POST', body }),
    versions: (id: string) =>
      apiRequest<StyleVersion[]>(`/api/v1/styles/${encodeURIComponent(id)}/versions`),
    rollback: (id: string, version: number) =>
      apiRequest<StyleInfo>(`/api/v1/styles/${encodeURIComponent(id)}/rollback`, {
        method: 'POST',
        body: { version },
      }),
  },

  /* Services & Settings */
  services: {
    list: (workspaceId?: string) =>
      apiRequest<ServiceConfig[]>('/api/v1/services', {
        query: { workspace_id: workspaceId },
      }),
    get: (serviceType: ServiceType, workspaceId?: string) =>
      apiRequest<ServiceConfig>(`/api/v1/services/${serviceType}`, {
        query: { workspace_id: workspaceId },
      }),
    update: (serviceType: ServiceType, body: Partial<ServiceConfig>, workspaceId?: string) =>
      apiRequest<ServiceConfig>(`/api/v1/services/${serviceType}`, {
        method: 'PUT',
        query: { workspace_id: workspaceId },
        body,
      }),
  },

  settings: {
    get: () => apiRequest<GlobalSettings>('/api/v1/settings'),
    update: (body: Partial<GlobalSettings>) =>
      apiRequest<GlobalSettings>('/api/v1/settings', { method: 'PUT', body }),
  },

  /* Security & Spatial ACL */
  security: {
    listUsers: () => apiRequest<UserInfo[]>('/api/v1/security/users'),
    createUser: (body: { username: string; password: string; roles: string[]; enabled?: boolean }) =>
      apiRequest<UserInfo>('/api/v1/security/users', { method: 'POST', body }),
    updateUser: (id: string, body: Partial<UserInfo> & { password?: string }) =>
      apiRequest<UserInfo>(`/api/v1/security/users/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body,
      }),
    deleteUser: (id: string) =>
      apiRequest<void>(`/api/v1/security/users/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        responseType: 'void',
      }),

    listRoles: () => apiRequest<RoleInfo[]>('/api/v1/security/roles'),
    createRole: (body: { name: string; parent_role?: string | null; description?: string }) =>
      apiRequest<RoleInfo>('/api/v1/security/roles', { method: 'POST', body }),
    deleteRole: (id: string) =>
      apiRequest<void>(`/api/v1/security/roles/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        responseType: 'void',
      }),

    listGroups: () => apiRequest<GroupInfo[]>('/api/v1/security/groups'),

    listApiKeys: () => apiRequest<ApiKeyInfo[]>('/api/v1/security/api-keys'),
    createApiKey: (body: {
      name: string;
      scopes: string[];
      allow_url_param?: boolean;
      expires_at?: string | null;
    }) => apiRequest<ApiKeyInfo>('/api/v1/security/api-keys', { method: 'POST', body }),
    revokeApiKey: (id: string) =>
      apiRequest<void>(`/api/v1/security/api-keys/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        responseType: 'void',
      }),

    listAuthProviders: () => apiRequest<AuthProviderConfig[]>('/api/v1/security/providers'),
    updateAuthProvider: (id: string, body: Partial<AuthProviderConfig>) =>
      apiRequest<AuthProviderConfig>(`/api/v1/security/providers/${encodeURIComponent(id)}`, {
        method: 'PUT',
        body,
      }),

    listAclRules: () => apiRequest<AclRule[]>('/api/v1/security/acl'),
    createAclRule: (body: Omit<AclRule, 'id'>) =>
      apiRequest<AclRule>('/api/v1/security/acl', { method: 'POST', body }),
    updateAclRule: (id: string, body: Partial<AclRule>) =>
      apiRequest<AclRule>(`/api/v1/security/acl/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body,
      }),
    reorderAclRules: (orderedIds: string[]) =>
      apiRequest<AclRule[]>('/api/v1/security/acl/reorder', {
        method: 'POST',
        body: { ordered_ids: orderedIds },
      }),
    deleteAclRule: (id: string) =>
      apiRequest<void>(`/api/v1/security/acl/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        responseType: 'void',
      }),
    testAcl: (body: AclTestRequest) =>
      apiRequest<AclTestResult>('/api/v1/security/acl/test', { method: 'POST', body }),
  },

  /* Tile Cache */
  tileCache: {
    stats: () => apiRequest<TileCacheStats>('/api/v1/tile-cache/stats'),
    listLayers: () => apiRequest<TileLayerConfig[]>('/api/v1/tile-cache/layers'),
    updateLayer: (layerId: string, body: Partial<TileLayerConfig>) =>
      apiRequest<TileLayerConfig>(`/api/v1/tile-cache/layers/${encodeURIComponent(layerId)}`, {
        method: 'PUT',
        body,
      }),
    listGridSets: () => apiRequest<GridSetInfo[]>('/api/v1/tile-cache/gridsets'),
    createGridSet: (body: Omit<GridSetInfo, 'built_in'>) =>
      apiRequest<GridSetInfo>('/api/v1/tile-cache/gridsets', { method: 'POST', body }),
    submitSeedTask: (body: SeedTaskRequest) =>
      apiRequest<BackgroundTask>('/api/v1/tile-cache/tasks', { method: 'POST', body }),
  },

  /* Tasks */
  tasks: {
    list: (params?: ListQueryParams) =>
      apiRequest<PaginatedResponse<BackgroundTask>>('/api/v1/tasks', {
        query: toListQuery(params),
      }),
    get: (id: string) => apiRequest<BackgroundTask>(`/api/v1/tasks/${encodeURIComponent(id)}`),
    cancel: (id: string) =>
      apiRequest<BackgroundTask>(`/api/v1/tasks/${encodeURIComponent(id)}/cancel`, {
        method: 'POST',
      }),
    logs: (id: string) => apiRequest<string[]>(`/api/v1/tasks/${encodeURIComponent(id)}/logs`),
  },

  /* Import & Zero-Copy Local Registration */
  import: {
    registerLocalPaths: (body: LocalZeroCopyRegisterRequest, idempotencyKey?: string) =>
      apiRequest<ImportReport>('/api/v1/import/local-register', {
        method: 'POST',
        body,
        idempotencyKey,
      }),
    initUpload: (body: UploadInitRequest, idempotencyKey?: string) =>
      apiRequest<UploadInitResponse>('/api/v1/import/uploads', {
        method: 'POST',
        body,
        idempotencyKey,
      }),
    uploadChunk: (uploadId: string, chunkIndex: number, chunk: Blob | Uint8Array) =>
      apiRequest<{ received: number }>(
        `/api/v1/import/uploads/${encodeURIComponent(uploadId)}/chunks/${chunkIndex}`,
        {
          method: 'PUT',
          body: chunk,
        },
      ),
    completeUpload: (
      uploadId: string,
      options?: { workspace_id?: string; auto_publish?: boolean; declared_srs?: string },
    ) =>
      apiRequest<ImportReport>(
        `/api/v1/import/uploads/${encodeURIComponent(uploadId)}/complete`,
        {
          method: 'POST',
          body: options ?? {},
        },
      ),
  },

  /* Sync, Migration & Snapshots */
  sync: {
    diff: (body: SyncDiffRequest, overrideTarget?: RequestOptions['overrideTarget']) =>
      apiRequest<SyncDiffResponse>('/api/v1/sync/diff', {
        method: 'POST',
        body,
        overrideTarget,
      }),
    apply: (body: SyncApplyRequest, overrideTarget?: RequestOptions['overrideTarget']) =>
      apiRequest<SyncApplyResponse>('/api/v1/sync/apply', {
        method: 'POST',
        body,
        overrideTarget,
      }),
    history: () => apiRequest<SyncHistoryEntry[]>('/api/v1/sync/history'),
    exportOfflineBundle: (workspaceIds?: string[]) =>
      apiRequest<Blob>('/api/v1/sync/offline-bundle/export', {
        method: 'POST',
        body: { workspace_ids: workspaceIds },
        responseType: 'blob',
      }),
    importOfflineBundle: (bundle: Blob) =>
      apiRequest<SyncApplyResponse>('/api/v1/sync/offline-bundle/import', {
        method: 'POST',
        body: bundle,
      }),
  },

  migration: {
    run: (body: MigrationRequest) =>
      apiRequest<MigrationReport>('/api/v1/migration/geoserver', { method: 'POST', body }),
  },

  snapshots: {
    exportYaml: (workspaceId?: string) =>
      apiRequest<string>('/api/v1/snapshots/export', {
        query: { workspace_id: workspaceId, format: 'yaml' },
        responseType: 'text',
      }),
    importYaml: (yamlContent: string, dryRun = true) =>
      apiRequest<SnapshotImportReport>('/api/v1/snapshots/import', {
        method: 'POST',
        query: { dry_run: dryRun },
        body: yamlContent,
        headers: { 'Content-Type': 'application/yaml' },
      }),
  },

  /* CRS, Resources & Audit */
  crs: {
    search: (q: string, limit = 30) =>
      apiRequest<CrsInfo[]>('/api/v1/crs', { query: { q, limit } }),
    get: (code: string) => apiRequest<CrsInfo>(`/api/v1/crs/${encodeURIComponent(code)}`),
  },

  resources: {
    list: (category?: ManagedResourceFile['category']) =>
      apiRequest<ManagedResourceFile[]>('/api/v1/resources', { query: { category } }),
    upload: (path: string, file: Blob) =>
      apiRequest<ManagedResourceFile>('/api/v1/resources/upload', {
        method: 'PUT',
        query: { path },
        body: file,
      }),
    delete: (path: string) =>
      apiRequest<void>('/api/v1/resources', {
        method: 'DELETE',
        query: { path },
        responseType: 'void',
      }),
  },

  audit: {
    list: (params?: ListQueryParams & { actor?: string; action?: string }) =>
      apiRequest<PaginatedResponse<AuditLogEntry>>('/api/v1/audit', {
        query: { ...toListQuery(params), actor: params?.actor, action: params?.action },
      }),
  },

  /* OGC Service Endpoint URL Builders (global & virtual service aware) */
  ogc: {
    wmsBaseUrl: (workspace?: string) =>
      apiClient.buildUrl(workspace ? `/geoserver/${encodeURIComponent(workspace)}/wms` : '/geoserver/wms'),
    wfsBaseUrl: (workspace?: string) =>
      apiClient.buildUrl(workspace ? `/geoserver/${encodeURIComponent(workspace)}/wfs` : '/geoserver/wfs'),
    wcsBaseUrl: (workspace?: string) =>
      apiClient.buildUrl(workspace ? `/geoserver/${encodeURIComponent(workspace)}/wcs` : '/geoserver/wcs'),
    wmtsBaseUrl: (workspace?: string) =>
      apiClient.buildUrl(
        workspace
          ? `/geoserver/${encodeURIComponent(workspace)}/gwc/service/wmts`
          : '/geoserver/gwc/service/wmts',
      ),
    mvtTileUrl: (qualifiedLayer: string) =>
      apiClient.buildUrl(`/geoserver/gwc/service/tms/1.0.0/${encodeURIComponent(qualifiedLayer)}/{z}/{x}/{y}.pbf`),
    xyzTileUrl: (qualifiedLayer: string, ext = 'png') =>
      apiClient.buildUrl(`/geoserver/tiles/${encodeURIComponent(qualifiedLayer)}/{z}/{x}/{y}.${ext}`),
    ogcApiFeaturesUrl: (workspace?: string) =>
      apiClient.buildUrl(
        workspace
          ? `/geoserver/${encodeURIComponent(workspace)}/ogc/features/v1`
          : '/geoserver/ogc/features/v1',
      ),
    ogcApiTilesUrl: (workspace?: string) =>
      apiClient.buildUrl(
        workspace
          ? `/geoserver/${encodeURIComponent(workspace)}/ogc/tiles/v1`
          : '/geoserver/ogc/tiles/v1',
      ),
    wmsGetMapUrl: (params: {
      layers: string;
      bbox: string;
      width: number;
      height: number;
      crs?: string;
      styles?: string;
      format?: string;
      transparent?: boolean;
      cqlFilter?: string;
      version?: '1.1.1' | '1.3.0';
      workspace?: string;
    }) => {
      const version = params.version ?? '1.3.0';
      const crsKey = version === '1.3.0' ? 'CRS' : 'SRS';
      const path = params.workspace
        ? `/geoserver/${encodeURIComponent(params.workspace)}/wms`
        : '/geoserver/wms';
      return apiClient.buildUrl(path, {
        SERVICE: 'WMS',
        VERSION: version,
        REQUEST: 'GetMap',
        LAYERS: params.layers,
        STYLES: params.styles ?? '',
        [crsKey]: params.crs ?? 'EPSG:3857',
        BBOX: params.bbox,
        WIDTH: params.width,
        HEIGHT: params.height,
        FORMAT: params.format ?? 'image/png',
        TRANSPARENT: params.transparent ?? true,
        CQL_FILTER: params.cqlFilter,
      });
    },
    wmsLegendUrl: (layer: string, style?: string, workspace?: string) => {
      const path = workspace
        ? `/geoserver/${encodeURIComponent(workspace)}/wms`
        : '/geoserver/wms';
      return apiClient.buildUrl(path, {
        SERVICE: 'WMS',
        VERSION: '1.3.0',
        REQUEST: 'GetLegendGraphic',
        LAYER: layer,
        STYLE: style,
        FORMAT: 'image/png',
      });
    },
    fontsGlyphsUrl: () => apiClient.buildUrl('/fonts/{fontstack}/{range}.pbf'),
    spriteUrl: () => apiClient.buildUrl('/sprites/default'),
  },
};
