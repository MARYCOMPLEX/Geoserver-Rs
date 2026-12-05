import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import { useQuery } from '@tanstack/react-query';
import {
  Database,
  Folder,
  Layers,
  Map as MapIcon,
  Palette,
  Plus,
  RefreshCw,
  Search,
  Shield,
} from 'lucide-react';
import { apiClient, queryKeys } from '@/api';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore, type SelectedEntity } from '@/store/workbenchStore';
import { Badge, Button, Input, Tooltip, Tree, type TreeNodeData } from '@/components/ui';

export interface CatalogSidebarProps {
  onEntitySelect?: (entity: SelectedEntity) => void;
}

export function CatalogSidebar({ onEntitySelect }: CatalogSidebarProps) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const searchQuery = useWorkbenchStore((s) => s.catalogSearchQuery);
  const setSearchQuery = useWorkbenchStore((s) => s.setCatalogSearchQuery);
  const selectedEntity = useWorkbenchStore((s) => s.selectedEntity);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);
  const setInspectorOpen = useWorkbenchStore((s) => s.setInspectorOpen);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 200 }),
    retry: false,
  });

  const storesQuery = useQuery({
    queryKey: queryKeys.stores(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.stores.list({ page_size: 500 }),
    retry: false,
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.layers.list({ page_size: 1000 }),
    retry: false,
  });

  const layerGroupsQuery = useQuery({
    queryKey: queryKeys.layerGroups(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.layerGroups.list({ page_size: 200 }),
    retry: false,
  });

  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 300 }),
    queryFn: () => apiClient.styles.list({ page_size: 300 }),
    retry: false,
  });

  const isRefreshing =
    workspacesQuery.isFetching ||
    storesQuery.isFetching ||
    layersQuery.isFetching ||
    stylesQuery.isFetching;

  const handleRefreshAll = () => {
    void workspacesQuery.refetch();
    void storesQuery.refetch();
    void layersQuery.refetch();
    void layerGroupsQuery.refetch();
    void stylesQuery.refetch();
  };

  const treeNodes = useMemo<TreeNodeData<SelectedEntity | { route: string }>[]>(() => {
    const workspaces = workspacesQuery.data?.items ?? [];
    const stores = storesQuery.data?.items ?? [];
    const layers = layersQuery.data?.items ?? [];
    const groups = layerGroupsQuery.data?.items ?? [];
    const styles = stylesQuery.data?.items ?? [];

    const workspaceNodes: TreeNodeData<SelectedEntity | { route: string }>[] = workspaces.map(
      (ws) => {
        const wsStores = stores.filter((st) => st.workspace_id === ws.id);
        const wsLayers = layers.filter((ly) => ly.workspace_id === ws.id);

        const storeChildren: TreeNodeData<SelectedEntity | { route: string }>[] = wsStores.map(
          (st) => {
            const stLayers = wsLayers.filter((ly) => ly.store_id === st.id);
            return {
              id: `store:${st.id}`,
              label: st.name,
              sublabel: st.kind,
              icon: <Database className="h-3.5 w-3.5 text-status-info" />,
              badge: (
                <Badge variant="outline" className="text-[10px] py-0">
                  {st.kind}
                </Badge>
              ),
              meta: {
                kind: 'store',
                id: st.id,
                name: st.name,
                workspaceId: ws.id,
                workspaceName: ws.name,
              },
              children: stLayers.map((ly) => ({
                id: `layer:${ly.id}`,
                label: ly.name,
                sublabel: ly.qualified_name,
                icon: <MapIcon className="h-3.5 w-3.5 text-status-ok" />,
                badge: !ly.enabled ? (
                  <Badge variant="destructive" className="text-[9px] py-0">
                    OFF
                  </Badge>
                ) : (
                  <Badge variant="secondary" className="text-[9px] py-0">
                    {ly.kind}
                  </Badge>
                ),
                meta: {
                  kind: 'layer',
                  id: ly.id,
                  name: ly.qualified_name || ly.name,
                  workspaceId: ws.id,
                  workspaceName: ws.name,
                },
              })),
            };
          },
        );

        // Orphan layers whose store isn't in current store list
        const storeIds = new Set(wsStores.map((s) => s.id));
        const directLayers: TreeNodeData<SelectedEntity | { route: string }>[] = wsLayers
          .filter((ly) => !storeIds.has(ly.store_id))
          .map((ly) => ({
            id: `layer:${ly.id}`,
            label: ly.name,
            sublabel: ly.qualified_name,
            icon: <MapIcon className="h-3.5 w-3.5 text-status-ok" />,
            meta: {
              kind: 'layer',
              id: ly.id,
              name: ly.qualified_name || ly.name,
              workspaceId: ws.id,
              workspaceName: ws.name,
            },
          }));

        return {
          id: `workspace:${ws.id}`,
          label: ws.name,
          sublabel: ws.namespace_uri,
          icon: <Folder className="h-3.5 w-3.5 text-status-warn" />,
          badge: ws.is_default ? (
            <Badge variant="default" className="text-[9px] py-0">
              default
            </Badge>
          ) : undefined,
          meta: { kind: 'workspace', id: ws.id, name: ws.name },
          children: [...storeChildren, ...directLayers],
        };
      },
    );

    const groupNodes: TreeNodeData<SelectedEntity | { route: string }>[] = groups.map((g) => ({
      id: `layerGroup:${g.id}`,
      label: g.name,
      sublabel: g.mode,
      icon: <Layers className="h-3.5 w-3.5 text-accent" />,
      badge: (
        <Badge variant="outline" className="text-[9px] py-0">
          {g.items.length}
        </Badge>
      ),
      meta: {
        kind: 'layerGroup',
        id: g.id,
        name: g.name,
        workspaceId: g.workspace_id ?? undefined,
        workspaceName: g.workspace_name ?? undefined,
      },
    }));

    const styleNodes: TreeNodeData<SelectedEntity | { route: string }>[] = styles.map((st) => ({
      id: `style:${st.id}`,
      label: st.name,
      sublabel: st.source_format,
      icon: <Palette className="h-3.5 w-3.5 text-accent" />,
      badge: (
        <Badge variant="secondary" className="text-[9px] py-0">
          {st.source_format === 'MAPLIBRE_JSON' ? 'JSON' : 'SLD'}
        </Badge>
      ),
      meta: {
        kind: 'style',
        id: st.id,
        name: st.name,
        workspaceId: st.workspace_id ?? undefined,
        workspaceName: st.workspace_name ?? undefined,
      },
    }));

    return [
      {
        id: 'root:workspaces',
        label: t('sidebar.workspacesGroup'),
        icon: <Folder className="h-3.5 w-3.5 text-status-warn" />,
        badge: <Badge variant="secondary">{workspaces.length}</Badge>,
        actions: (
          <button
            type="button"
            title={t('sidebar.newWorkspace')}
            onClick={() => navigate('/workspaces')}
            className="rounded p-0.5 hover:bg-bg-active text-text-muted hover:text-text-primary cursor-pointer"
          >
            <Plus className="h-3 w-3" />
          </button>
        ),
        meta: { route: '/workspaces' },
        children: workspaceNodes,
      },
      {
        id: 'root:layer-groups',
        label: t('sidebar.layerGroupsGroup'),
        icon: <Layers className="h-3.5 w-3.5 text-accent" />,
        badge: <Badge variant="secondary">{groups.length}</Badge>,
        meta: { route: '/layer-groups' },
        children: groupNodes,
      },
      {
        id: 'root:styles',
        label: t('sidebar.stylesGroup'),
        icon: <Palette className="h-3.5 w-3.5 text-accent" />,
        badge: <Badge variant="secondary">{styles.length}</Badge>,
        actions: (
          <button
            type="button"
            title={t('sidebar.newStyle')}
            onClick={() => navigate('/styles')}
            className="rounded p-0.5 hover:bg-bg-active text-text-muted hover:text-text-primary cursor-pointer"
          >
            <Plus className="h-3 w-3" />
          </button>
        ),
        meta: { route: '/styles' },
        children: styleNodes,
      },
      {
        id: 'root:security',
        label: t('sidebar.securityGroup'),
        icon: <Shield className="h-3.5 w-3.5 text-status-info" />,
        meta: { route: '/acl' },
        children: [
          {
            id: 'nav:security-users',
            label: t('nav.security'),
            icon: <Shield className="h-3 w-3 text-text-muted" />,
            meta: { route: '/security' },
          },
          {
            id: 'nav:security-acl',
            label: t('nav.acl'),
            icon: <Shield className="h-3 w-3 text-status-ok" />,
            meta: { route: '/acl' },
          },
        ],
      },
    ];
  }, [
    workspacesQuery.data,
    storesQuery.data,
    layersQuery.data,
    layerGroupsQuery.data,
    stylesQuery.data,
    t,
    navigate,
  ]);

  const selectedTreeId = selectedEntity ? `${selectedEntity.kind}:${selectedEntity.id}` : null;

  return (
    <aside className="flex h-full w-full flex-col bg-bg-panel border-r border-border-subtle select-none">
      {/* Header */}
      <div className="flex items-center justify-between gap-1 px-2.5 py-2 border-b border-border-subtle">
        <span className="text-[11px] font-semibold uppercase tracking-wider text-text-muted truncate">
          {t('sidebar.catalogTitle')}
        </span>
        <div className="flex items-center gap-0.5">
          <Tooltip content={t('sidebar.newStore')}>
            <Button
              size="icon-sm"
              variant="ghost"
              onClick={() => navigate('/stores')}
              aria-label={t('sidebar.newStore')}
            >
              <Plus className="h-3.5 w-3.5" />
            </Button>
          </Tooltip>
          <Tooltip content={t('sidebar.refresh')}>
            <Button
              size="icon-sm"
              variant="ghost"
              onClick={handleRefreshAll}
              aria-label={t('sidebar.refresh')}
            >
              <RefreshCw className={`h-3 w-3 ${isRefreshing ? 'animate-spin text-accent' : ''}`} />
            </Button>
          </Tooltip>
        </div>
      </div>

      {/* Instant Filter */}
      <div className="p-2 border-b border-border-subtle">
        <Input
          inputSize="sm"
          leftIcon={<Search className="h-3.5 w-3.5" />}
          placeholder={t('sidebar.searchPlaceholder')}
          value={searchQuery}
          clearable
          onClear={() => setSearchQuery('')}
          onChange={(e) => setSearchQuery(e.target.value)}
        />
      </div>

      {/* Catalog Tree */}
      <div className="flex-1 overflow-auto p-1.5">
        <Tree
          nodes={treeNodes}
          selectedId={selectedTreeId}
          defaultExpandedIds={['root:workspaces', 'root:styles']}
          filterText={searchQuery}
          emptyMessage={t('sidebar.emptyCatalog')}
          onSelect={(node) => {
            const meta = node.meta;
            if (!meta) return;
            if ('route' in meta) {
              navigate(meta.route);
              return;
            }
            setSelectedEntity(meta);
            setInspectorOpen(true);
            onEntitySelect?.(meta);
          }}
          onDoubleClick={(node) => {
            const meta = node.meta;
            if (!meta || 'route' in meta) return;
            if (meta.kind === 'layer' || meta.kind === 'layerGroup') {
              navigate(`/map?layer=${encodeURIComponent(meta.name)}`);
            } else if (meta.kind === 'style') {
              navigate(`/styles/${encodeURIComponent(meta.id)}`);
            } else if (meta.kind === 'store') {
              navigate(`/stores/${encodeURIComponent(meta.id)}`);
            } else if (meta.kind === 'workspace') {
              navigate(`/workspaces/${encodeURIComponent(meta.id)}`);
            }
          }}
        />
      </div>
    </aside>
  );
}
