/**
 * Canonical Studio & Admin Route Registry (UI-03, UIX-01..UIX-32)
 *
 * Parallel UI page workers plug their pages into `pageRegistry` without editing
 * AppShell, routing plumbing, or shared stores.
 */

export type StudioRouteId =
  | 'dashboard'
  | 'map'
  | 'workspaces'
  | 'stores'
  | 'layers'
  | 'layer-groups'
  | 'styles'
  | 'resources'
  | 'tile-cache'
  | 'services'
  | 'settings'
  | 'security'
  | 'acl'
  | 'tasks'
  | 'observability'
  | 'demo'
  | 'import'
  | 'sync'
  | 'migration'
  | 'snapshots'
  | 'about'
  | 'login';

export type RouteGroup = 'studio' | 'catalog' | 'operations' | 'admin';

export interface RouteMeta {
  id: StudioRouteId;
  path: string;
  navKey: string;
  group: RouteGroup;
  showInRail: boolean;
  /** Optional path pattern with params if detail view is nested */
  wildcard?: boolean;
}

export const STUDIO_ROUTES: readonly RouteMeta[] = [
  { id: 'dashboard', path: '/', navKey: 'nav.dashboard', group: 'studio', showInRail: true },
  { id: 'map', path: '/map', navKey: 'nav.mapStudio', group: 'studio', showInRail: true, wildcard: true },
  { id: 'workspaces', path: '/workspaces', navKey: 'nav.workspaces', group: 'catalog', showInRail: true, wildcard: true },
  { id: 'stores', path: '/stores', navKey: 'nav.stores', group: 'catalog', showInRail: true, wildcard: true },
  { id: 'layers', path: '/layers', navKey: 'nav.layers', group: 'catalog', showInRail: true, wildcard: true },
  { id: 'layer-groups', path: '/layer-groups', navKey: 'nav.layerGroups', group: 'catalog', showInRail: false, wildcard: true },
  { id: 'styles', path: '/styles', navKey: 'nav.styles', group: 'catalog', showInRail: true, wildcard: true },
  { id: 'resources', path: '/resources', navKey: 'nav.resources', group: 'catalog', showInRail: false },
  { id: 'tile-cache', path: '/tile-cache', navKey: 'nav.tileCache', group: 'operations', showInRail: true },
  { id: 'import', path: '/import', navKey: 'nav.import', group: 'operations', showInRail: true },
  { id: 'sync', path: '/sync', navKey: 'nav.sync', group: 'operations', showInRail: false },
  { id: 'migration', path: '/migration', navKey: 'nav.migration', group: 'operations', showInRail: false },
  { id: 'snapshots', path: '/snapshots', navKey: 'nav.snapshots', group: 'operations', showInRail: false },
  { id: 'security', path: '/security', navKey: 'nav.security', group: 'admin', showInRail: true },
  { id: 'acl', path: '/acl', navKey: 'nav.acl', group: 'admin', showInRail: true },
  { id: 'services', path: '/services', navKey: 'nav.services', group: 'admin', showInRail: true },
  { id: 'settings', path: '/settings', navKey: 'nav.settings', group: 'admin', showInRail: false },
  { id: 'tasks', path: '/tasks', navKey: 'nav.tasks', group: 'operations', showInRail: true },
  { id: 'observability', path: '/observability', navKey: 'nav.observability', group: 'operations', showInRail: true },
  { id: 'demo', path: '/demo', navKey: 'nav.demo', group: 'studio', showInRail: true },
  { id: 'about', path: '/about', navKey: 'nav.about', group: 'admin', showInRail: true },
  { id: 'login', path: '/login', navKey: 'nav.login', group: 'admin', showInRail: false },
] as const;

export function getRoutePath(id: StudioRouteId, subPath?: string): string {
  const meta = STUDIO_ROUTES.find((r) => r.id === id);
  const base = meta?.path ?? '/';
  if (!subPath) return base;
  const clean = subPath.replace(/^\/+/, '');
  return base === '/' ? `/${clean}` : `${base}/${clean}`;
}
