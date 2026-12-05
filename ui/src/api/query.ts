import { QueryClient } from '@tanstack/react-query';
import { ApiError } from './client';
import type { CatalogSseEvent, ListQueryParams } from './types';

export function createAppQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: 15_000,
        gcTime: 5 * 60_000,
        refetchOnWindowFocus: false,
        retry: (failureCount, error) => {
          if (error instanceof ApiError) {
            if (error.status >= 400 && error.status < 500) return false;
          }
          return failureCount < 2;
        },
      },
      mutations: {
        retry: false,
      },
    },
  });
}

export const queryClient = createAppQueryClient();

/**
 * Standardized TanStack Query key factory scoped by active instance id so
 * switching between Local Engine and Remote Servers never leaks stale data.
 */
export const queryKeys = {
  all: (instanceId: string) => ['instance', instanceId] as const,
  systemStatus: (instanceId: string) => ['instance', instanceId, 'system', 'status'] as const,
  systemModules: (instanceId: string) => ['instance', instanceId, 'system', 'modules'] as const,
  systemMetrics: (instanceId: string) => ['instance', instanceId, 'system', 'metrics'] as const,
  authMe: (instanceId: string) => ['instance', instanceId, 'auth', 'me'] as const,

  workspaces: (instanceId: string, params?: ListQueryParams) =>
    ['instance', instanceId, 'workspaces', params ?? {}] as const,
  workspace: (instanceId: string, id: string) =>
    ['instance', instanceId, 'workspaces', 'detail', id] as const,

  storeTypes: (instanceId: string) => ['instance', instanceId, 'stores', 'types'] as const,
  stores: (instanceId: string, params?: ListQueryParams) =>
    ['instance', instanceId, 'stores', params ?? {}] as const,
  store: (instanceId: string, id: string) =>
    ['instance', instanceId, 'stores', 'detail', id] as const,
  storeNativeLayers: (instanceId: string, storeId: string) =>
    ['instance', instanceId, 'stores', storeId, 'native-layers'] as const,

  layers: (instanceId: string, params?: ListQueryParams) =>
    ['instance', instanceId, 'layers', params ?? {}] as const,
  layer: (instanceId: string, id: string) =>
    ['instance', instanceId, 'layers', 'detail', id] as const,
  layerStats: (instanceId: string, id: string) =>
    ['instance', instanceId, 'layers', id, 'stats'] as const,
  layerFeatures: (instanceId: string, qualifiedName: string, filter?: string) =>
    ['instance', instanceId, 'layers', 'features', qualifiedName, filter ?? ''] as const,

  layerGroups: (instanceId: string, params?: ListQueryParams) =>
    ['instance', instanceId, 'layer-groups', params ?? {}] as const,
  layerGroup: (instanceId: string, id: string) =>
    ['instance', instanceId, 'layer-groups', 'detail', id] as const,

  styles: (instanceId: string, params?: ListQueryParams) =>
    ['instance', instanceId, 'styles', params ?? {}] as const,
  style: (instanceId: string, id: string) =>
    ['instance', instanceId, 'styles', 'detail', id] as const,
  styleVersions: (instanceId: string, id: string) =>
    ['instance', instanceId, 'styles', id, 'versions'] as const,

  services: (instanceId: string, workspaceId?: string) =>
    ['instance', instanceId, 'services', workspaceId ?? 'global'] as const,
  settings: (instanceId: string) => ['instance', instanceId, 'settings'] as const,

  users: (instanceId: string) => ['instance', instanceId, 'security', 'users'] as const,
  roles: (instanceId: string) => ['instance', instanceId, 'security', 'roles'] as const,
  groups: (instanceId: string) => ['instance', instanceId, 'security', 'groups'] as const,
  apiKeys: (instanceId: string) => ['instance', instanceId, 'security', 'api-keys'] as const,
  authProviders: (instanceId: string) => ['instance', instanceId, 'security', 'providers'] as const,
  aclRules: (instanceId: string) => ['instance', instanceId, 'security', 'acl'] as const,

  tileCacheStats: (instanceId: string) => ['instance', instanceId, 'tile-cache', 'stats'] as const,
  tileCacheLayers: (instanceId: string) => ['instance', instanceId, 'tile-cache', 'layers'] as const,
  gridSets: (instanceId: string) => ['instance', instanceId, 'tile-cache', 'gridsets'] as const,

  tasks: (instanceId: string, params?: ListQueryParams) =>
    ['instance', instanceId, 'tasks', params ?? {}] as const,
  audit: (instanceId: string, params?: ListQueryParams) =>
    ['instance', instanceId, 'audit', params ?? {}] as const,
  resources: (instanceId: string, category?: string) =>
    ['instance', instanceId, 'resources', category ?? 'all'] as const,
  syncHistory: (instanceId: string) => ['instance', instanceId, 'sync', 'history'] as const,
};

/**
 * Invalidate matching TanStack Query caches upon receiving a backend Catalog SSE event.
 */
export function invalidateForCatalogEvent(
  client: QueryClient,
  instanceId: string,
  event: CatalogSseEvent,
): void {
  const scope = ['instance', instanceId];
  switch (event.entity_type) {
    case 'workspace':
      void client.invalidateQueries({ queryKey: [...scope, 'workspaces'] });
      break;
    case 'store':
      void client.invalidateQueries({ queryKey: [...scope, 'stores'] });
      break;
    case 'resource':
    case 'layer':
      void client.invalidateQueries({ queryKey: [...scope, 'layers'] });
      void client.invalidateQueries({ queryKey: [...scope, 'tile-cache'] });
      break;
    case 'layer_group':
      void client.invalidateQueries({ queryKey: [...scope, 'layer-groups'] });
      break;
    case 'style':
      void client.invalidateQueries({ queryKey: [...scope, 'styles'] });
      break;
    case 'acl_rule':
      void client.invalidateQueries({ queryKey: [...scope, 'security', 'acl'] });
      break;
    case 'service_config':
      void client.invalidateQueries({ queryKey: [...scope, 'services'] });
      break;
    case 'settings':
      void client.invalidateQueries({ queryKey: [...scope, 'settings'] });
      break;
  }
  void client.invalidateQueries({ queryKey: queryKeys.systemStatus(instanceId) });
}
