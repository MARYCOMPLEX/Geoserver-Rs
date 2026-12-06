import { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  CopyPlus,
  Database,
  Edit3,
  Folder,
  Globe,
  Layers,
  LayoutGrid,
  List,
  Lock,
  Palette,
  Plus,
  RotateCcw,
  Save,
  Search,
  ShieldAlert,
  Star,
  Trash2,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type CreateWorkspaceRequest,
  type Workspace,
} from '@/api';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardFooter,
  CardHeader,
  CardTitle,
  DataTable,
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  StatCard,
  Switch,
  Textarea,
  cn,
  type ColumnDef,
} from '@/components/ui';
import {
  AdminPageHeader,
  CopyInlineButton,
  FieldLabel,
  RefreshButton,
  formatTimestamp,
} from './shared';

interface WorkspaceFormState {
  name: string;
  namespace_uri: string;
  is_default: boolean;
  isolated: boolean;
  description: string;
}

type ScopeFilter = 'ALL' | 'DEFAULT' | 'ISOLATED' | 'SHARED';
type ViewMode = 'cards' | 'table';

const DEFAULT_NS_PREFIX = 'https://gis.internal.example/ns/';

const EMPTY_FORM: WorkspaceFormState = {
  name: '',
  namespace_uri: '',
  is_default: false,
  isolated: false,
  description: '',
};

function workspaceToForm(ws: Workspace): WorkspaceFormState {
  return {
    name: ws.name,
    namespace_uri: ws.namespace_uri,
    is_default: ws.is_default,
    isolated: ws.isolated,
    description: ws.description ?? '',
  };
}

export function WorkspacesPage() {
  const { '*': routeRest } = useParams();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);

  const [search, setSearch] = useState('');
  const [scopeFilter, setScopeFilter] = useState<ScopeFilter>('ALL');
  const [viewMode, setViewMode] = useState<ViewMode>('cards');
  const [selectedWsId, setSelectedWsId] = useState<string | null>(null);
  const [inlineForm, setInlineForm] = useState<WorkspaceFormState>(EMPTY_FORM);

  const [editorOpen, setEditorOpen] = useState(false);
  const [editingWs, setEditingWs] = useState<Workspace | null>(null);
  const [form, setForm] = useState<WorkspaceFormState>(EMPTY_FORM);
  const [nsManuallyEdited, setNsManuallyEdited] = useState(false);

  const [cloneTarget, setCloneTarget] = useState<Workspace | null>(null);
  const [cloneName, setCloneName] = useState('');
  const [cloneNamespaceUri, setCloneNamespaceUri] = useState('');
  const [cloneStores, setCloneStores] = useState(true);
  const [cloneStyles, setCloneStyles] = useState(true);

  const [deleteTarget, setDeleteTarget] = useState<Workspace | null>(null);
  const [cascadeDelete, setCascadeDelete] = useState(false);
  const [deleteConfirmText, setDeleteConfirmText] = useState('');
  const lastAppliedRouteRef = useRef<string | null>(null);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const storesQuery = useQuery({
    queryKey: queryKeys.stores(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.stores.list({ page_size: 1000 }),
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.layers.list({ page_size: 1000 }),
  });

  const layerGroupsQuery = useQuery({
    queryKey: queryKeys.layerGroups(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.layerGroups.list({ page_size: 500 }),
  });

  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.styles.list({ page_size: 500 }),
  });

  const workspaces = workspacesQuery.data?.items ?? [];
  const allStores = storesQuery.data?.items ?? [];
  const allLayers = layersQuery.data?.items ?? [];
  const allGroups = layerGroupsQuery.data?.items ?? [];
  const allStyles = stylesQuery.data?.items ?? [];

  const selectedWs = useMemo<Workspace | null>(() => {
    if (selectedWsId) {
      const exact = workspaces.find((w) => w.id === selectedWsId);
      if (exact) return exact;
    }
    return workspaces.find((w) => w.is_default) ?? workspaces[0] ?? null;
  }, [workspaces, selectedWsId]);

  useEffect(() => {
    if (!selectedWs) {
      setInlineForm(EMPTY_FORM);
      return;
    }
    setInlineForm(workspaceToForm(selectedWs));
  }, [
    selectedWs?.id,
    selectedWs?.name,
    selectedWs?.namespace_uri,
    selectedWs?.is_default,
    selectedWs?.isolated,
    selectedWs?.description,
    selectedWs?.updated_at,
  ]);

  const inlineDirty = useMemo(() => {
    if (!selectedWs) return false;
    return (
      inlineForm.name !== selectedWs.name ||
      inlineForm.namespace_uri !== selectedWs.namespace_uri ||
      inlineForm.is_default !== selectedWs.is_default ||
      inlineForm.isolated !== selectedWs.isolated ||
      inlineForm.description !== (selectedWs.description ?? '')
    );
  }, [inlineForm, selectedWs]);

  // Handle deep-link `/workspaces/:id` once per route param
  useEffect(() => {
    const deepId = routeRest?.split('/')[0]?.trim() ?? '';
    if (!deepId) {
      lastAppliedRouteRef.current = null;
      return;
    }
    if (workspaces.length === 0 || lastAppliedRouteRef.current === deepId) return;
    const match = workspaces.find((w) => w.id === deepId || w.name === deepId);
    if (match) {
      lastAppliedRouteRef.current = deepId;
      setSelectedWsId(match.id);
      setSelectedEntity({ kind: 'workspace', id: match.id, name: match.name });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [routeRest, workspaces.length]);

  const invalidateCatalog = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'workspaces'] });
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'stores'] });
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'layers'] });
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'layer-groups'] });
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'styles'] });
    void queryClient.invalidateQueries({ queryKey: queryKeys.systemStatus(activeInstanceId) });
  };

  const createMutation = useMutation({
    mutationFn: (payload: CreateWorkspaceRequest) => apiClient.workspaces.create(payload),
    onSuccess: (ws) => {
      toast.success('Workspace created', `${ws.name} (${ws.namespace_uri})`);
      invalidateCatalog();
      setSelectedWsId(ws.id);
      setSelectedEntity({ kind: 'workspace', id: ws.id, name: ws.name });
      setEditorOpen(false);
    },
  });

  const updateMutation = useMutation({
    mutationFn: ({
      id,
      payload,
      etag,
    }: {
      id: string;
      payload: Partial<CreateWorkspaceRequest>;
      etag?: string;
    }) => apiClient.workspaces.update(id, payload, etag),
    onSuccess: (ws) => {
      toast.success('Workspace updated', ws.name);
      invalidateCatalog();
      setSelectedWsId(ws.id);
      setEditorOpen(false);
    },
  });

  const deleteMutation = useMutation({
    mutationFn: ({ id, cascade }: { id: string; cascade: boolean }) =>
      apiClient.workspaces.delete(id, cascade),
    onSuccess: (_res, vars) => {
      toast.success('Workspace deleted', deleteTarget?.name);
      invalidateCatalog();
      if (selectedWsId === vars.id) {
        setSelectedWsId(null);
      }
      setDeleteTarget(null);
      setDeleteConfirmText('');
      setCascadeDelete(false);
    },
  });

  const cloneMutation = useMutation({
    mutationFn: async () => {
      if (!cloneTarget) throw new Error('No source workspace');
      const created = await apiClient.workspaces.create({
        name: cloneName.trim(),
        namespace_uri: cloneNamespaceUri.trim(),
        is_default: false,
        isolated: cloneTarget.isolated,
        description: cloneTarget.description
          ? `${cloneTarget.description} (cloned from ${cloneTarget.name})`
          : `Cloned from ${cloneTarget.name}`,
      });

      let clonedStoreCount = 0;
      let clonedStyleCount = 0;

      if (cloneStores) {
        const srcStores = allStores.filter((s) => s.workspace_id === cloneTarget.id);
        for (const st of srcStores) {
          try {
            await apiClient.stores.create({
              workspace_id: created.id,
              name: st.name,
              kind: st.kind,
              enabled: st.enabled,
              description: st.description,
              connection_params: st.connection_params,
            });
            clonedStoreCount += 1;
          } catch {
            // Skip stores requiring write-only secrets or incompatible duplicates
          }
        }
      }

      if (cloneStyles) {
        const srcStyles = allStyles.filter((st) => st.workspace_id === cloneTarget.id);
        for (const st of srcStyles) {
          try {
            await apiClient.styles.create({
              workspace_id: created.id,
              name: st.name,
              source_format: st.source_format,
              raw_content: st.raw_content,
            });
            clonedStyleCount += 1;
          } catch {
            // Skip conflicting style names
          }
        }
      }

      return { workspace: created, clonedStoreCount, clonedStyleCount };
    },
    onSuccess: ({ workspace, clonedStoreCount, clonedStyleCount }) => {
      toast.success(
        'Workspace cloned',
        `${workspace.name} (${clonedStoreCount} stores, ${clonedStyleCount} styles cloned)`,
      );
      invalidateCatalog();
      setSelectedWsId(workspace.id);
      setSelectedEntity({ kind: 'workspace', id: workspace.id, name: workspace.name });
      setCloneTarget(null);
    },
  });

  const handleSelectWorkspace = (ws: Workspace) => {
    setSelectedWsId(ws.id);
    setSelectedEntity({ kind: 'workspace', id: ws.id, name: ws.name });
  };

  const openCreate = () => {
    setEditingWs(null);
    setForm(EMPTY_FORM);
    setNsManuallyEdited(false);
    setEditorOpen(true);
  };

  const openEdit = (ws: Workspace) => {
    setSelectedWsId(ws.id);
    setEditingWs(ws);
    setForm(workspaceToForm(ws));
    setNsManuallyEdited(true);
    setEditorOpen(true);
  };

  const openClone = (ws: Workspace) => {
    const suggestedName = `${ws.name}_copy`;
    setCloneTarget(ws);
    setCloneName(suggestedName);
    setCloneNamespaceUri(`${DEFAULT_NS_PREFIX}${suggestedName}`);
    setCloneStores(true);
    setCloneStyles(true);
  };

  const openDelete = (ws: Workspace) => {
    setDeleteTarget(ws);
    setCascadeDelete(false);
    setDeleteConfirmText('');
  };

  const handleSaveModal = () => {
    const trimmedName = form.name.trim();
    const trimmedUri = form.namespace_uri.trim() || `${DEFAULT_NS_PREFIX}${trimmedName}`;
    if (!trimmedName) {
      toast.error('Validation error', 'Workspace name is required');
      return;
    }
    const payload: CreateWorkspaceRequest = {
      name: trimmedName,
      namespace_uri: trimmedUri,
      is_default: form.is_default,
      isolated: form.isolated,
      description: form.description.trim() || undefined,
    };
    if (editingWs) {
      updateMutation.mutate({ id: editingWs.id, payload, etag: editingWs.etag });
    } else {
      createMutation.mutate(payload);
    }
  };

  const handleSaveInline = () => {
    if (!selectedWs) return;
    const trimmedName = inlineForm.name.trim();
    const trimmedUri = inlineForm.namespace_uri.trim() || `${DEFAULT_NS_PREFIX}${trimmedName}`;
    if (!trimmedName) {
      toast.error('Validation error', 'Workspace name is required');
      return;
    }
    updateMutation.mutate({
      id: selectedWs.id,
      payload: {
        name: trimmedName,
        namespace_uri: trimmedUri,
        is_default: inlineForm.is_default,
        isolated: inlineForm.isolated,
        description: inlineForm.description.trim() || undefined,
      },
      etag: selectedWs.etag,
    });
  };

  const countsByWs = useMemo(() => {
    const map = new Map<string, { stores: number; layers: number; groups: number; styles: number }>();
    const ensure = (id: string) => {
      let cur = map.get(id);
      if (!cur) {
        cur = { stores: 0, layers: 0, groups: 0, styles: 0 };
        map.set(id, cur);
      }
      return cur;
    };
    for (const s of allStores) ensure(s.workspace_id).stores += 1;
    for (const l of allLayers) ensure(l.workspace_id).layers += 1;
    for (const g of allGroups) if (g.workspace_id) ensure(g.workspace_id).groups += 1;
    for (const st of allStyles) if (st.workspace_id) ensure(st.workspace_id).styles += 1;
    return map;
  }, [allStores, allLayers, allGroups, allStyles]);

  const kpiStats = useMemo(() => {
    const isolatedCount = workspaces.filter((w) => w.isolated).length;
    const defaultWs = workspaces.find((w) => w.is_default) ?? null;
    return { isolatedCount, defaultWs };
  }, [workspaces]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return workspaces.filter((ws) => {
      if (scopeFilter === 'DEFAULT' && !ws.is_default) return false;
      if (scopeFilter === 'ISOLATED' && !ws.isolated) return false;
      if (scopeFilter === 'SHARED' && ws.isolated) return false;
      if (!q) return true;
      return (
        ws.name.toLowerCase().includes(q) ||
        ws.namespace_uri.toLowerCase().includes(q) ||
        (ws.description ?? '').toLowerCase().includes(q)
      );
    });
  }, [workspaces, search, scopeFilter]);

  const computeImpact = (ws: Workspace | null) => {
    if (!ws) return null;
    const stores = allStores.filter((s) => s.workspace_id === ws.id);
    const layers = allLayers.filter((l) => l.workspace_id === ws.id);
    const groups = allGroups.filter((g) => g.workspace_id === ws.id);
    const styles = allStyles.filter((st) => st.workspace_id === ws.id);
    return {
      stores,
      layers,
      groups,
      styles,
      total: stores.length + layers.length + groups.length + styles.length,
    };
  };

  const selectedImpact = useMemo(
    () => computeImpact(selectedWs),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [selectedWs, allStores, allLayers, allGroups, allStyles],
  );

  const deleteImpact = useMemo(
    () => computeImpact(deleteTarget),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [deleteTarget, allStores, allLayers, allGroups, allStyles],
  );

  const columns = useMemo<ColumnDef<Workspace, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: 'Workspace',
        cell: ({ row }) => {
          const ws = row.original;
          return (
            <div className="flex items-center gap-2 min-w-0">
              <Folder
                className={cn(
                  'h-3.5 w-3.5 shrink-0',
                  ws.isolated ? 'text-status-warn' : ws.is_default ? 'text-accent' : 'text-text-muted',
                )}
              />
              <span className="font-medium text-text-primary truncate">{ws.name}</span>
              {ws.is_default && (
                <Badge variant="default" className="text-[10px]">
                  <Star className="h-2.5 w-2.5" />
                  Default
                </Badge>
              )}
              {ws.isolated && (
                <Badge variant="warning" className="text-[10px]">
                  <Lock className="h-2.5 w-2.5" />
                  Isolated
                </Badge>
              )}
            </div>
          );
        },
      },
      {
        accessorKey: 'namespace_uri',
        header: 'Namespace URI',
        cell: ({ row }) => (
          <div className="flex items-center gap-1 font-mono text-[11px] text-text-secondary">
            <span className="truncate max-w-[220px]">{row.original.namespace_uri}</span>
            <CopyInlineButton value={row.original.namespace_uri} size="icon-sm" />
          </div>
        ),
      },
      {
        id: 'counts',
        header: 'Catalog Objects',
        enableSorting: false,
        cell: ({ row }) => {
          const c = countsByWs.get(row.original.id) ?? { stores: 0, layers: 0, groups: 0, styles: 0 };
          return (
            <div className="flex items-center gap-1.5">
              <Badge variant="outline" title="Stores">
                <Database className="h-2.5 w-2.5" />
                {c.stores}
              </Badge>
              <Badge variant="outline" title="Layers">
                <Layers className="h-2.5 w-2.5" />
                {c.layers}
              </Badge>
              <Badge variant="outline" title="Styles">
                <Palette className="h-2.5 w-2.5" />
                {c.styles}
              </Badge>
            </div>
          );
        },
      },
      {
        id: 'flags',
        header: 'Quick Toggles',
        enableSorting: false,
        cell: ({ row }) => {
          const ws = row.original;
          return (
            <div className="flex items-center gap-1.5" onClick={(e) => e.stopPropagation()}>
              <Button
                size="xs"
                variant={ws.is_default ? 'subtle' : 'ghost'}
                disabled={ws.is_default || updateMutation.isPending}
                onClick={() =>
                  updateMutation.mutate({
                    id: ws.id,
                    payload: { is_default: true },
                    etag: ws.etag,
                  })
                }
              >
                {ws.is_default ? 'Default' : 'Set Default'}
              </Button>
              <Button
                size="xs"
                variant={ws.isolated ? 'subtle' : 'ghost'}
                disabled={updateMutation.isPending}
                onClick={() =>
                  updateMutation.mutate({
                    id: ws.id,
                    payload: { isolated: !ws.isolated },
                    etag: ws.etag,
                  })
                }
              >
                {ws.isolated ? 'Isolated' : 'Shared'}
              </Button>
            </div>
          );
        },
      },
      {
        accessorKey: 'updated_at',
        header: 'Updated',
        cell: ({ row }) => (
          <span className="text-[11px] text-text-muted">{formatTimestamp(row.original.updated_at)}</span>
        ),
      },
      {
        id: 'actions',
        header: 'Actions',
        enableSorting: false,
        cell: ({ row }) => {
          const ws = row.original;
          return (
            <div className="flex items-center gap-1" onClick={(e) => e.stopPropagation()}>
              <Button size="xs" variant="ghost" onClick={() => openEdit(ws)} title="Edit in modal">
                <Edit3 className="h-3 w-3" />
              </Button>
              <Button size="xs" variant="ghost" onClick={() => openClone(ws)} title="Clone workspace">
                <CopyPlus className="h-3 w-3" />
              </Button>
              <Button
                size="xs"
                variant="ghost"
                onClick={() => navigate(`/services?workspace=${encodeURIComponent(ws.id)}`)}
                title="Virtual OGC Services"
              >
                <Globe className="h-3 w-3" />
              </Button>
              <Button
                size="xs"
                variant="ghost"
                onClick={() => openDelete(ws)}
                title="Delete workspace"
                className="text-status-err hover:text-status-err"
              >
                <Trash2 className="h-3 w-3" />
              </Button>
            </div>
          );
        },
      },
    ],
    [countsByWs, updateMutation, navigate],
  );

  const selectedCounts = selectedWs
    ? (countsByWs.get(selectedWs.id) ?? { stores: 0, layers: 0, groups: 0, styles: 0 })
    : { stores: 0, layers: 0, groups: 0, styles: 0 };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="Workspaces & Namespaces"
        subtitle="Manage logical workspace isolation, XML namespace URIs, default virtual service resolution, and cascade deletion."
        icon={<Folder className="h-4 w-4" />}
        badge={<Badge variant="secondary">{workspaces.length} total</Badge>}
        actions={
          <>
            <RefreshButton
              loading={workspacesQuery.isFetching}
              onClick={() => invalidateCatalog()}
            />
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={openCreate}
            >
              New Workspace
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-y-auto p-5 space-y-4">
        {/* Top KPI Stat Strip */}
        <div className="grid grid-cols-1 md:grid-cols-3 gap-3.5">
          <StatCard
            label="Total Workspaces"
            value={workspaces.length}
            sublabel={`${allStores.length} stores · ${allLayers.length} layers · ${allStyles.length} styles`}
            icon={<Folder className="h-4 w-4" />}
            tone="accent"
          />
          <StatCard
            label="Isolated Workspaces"
            value={kpiStats.isolatedCount}
            sublabel={
              kpiStats.isolatedCount > 0
                ? 'Scoped to /geoserver/<ws>/* virtual OGC endpoints'
                : 'All workspaces exposed in global OGC Capabilities'
            }
            icon={<Lock className="h-4 w-4" />}
            tone="warn"
          />
          <StatCard
            label="Default Namespace"
            value={kpiStats.defaultWs ? kpiStats.defaultWs.name : 'None'}
            sublabel={
              kpiStats.defaultWs
                ? kpiStats.defaultWs.namespace_uri
                : 'Set a default workspace for unqualified layer resolution'
            }
            icon={<Star className="h-4 w-4" />}
            tone={kpiStats.defaultWs ? 'ok' : 'info'}
          />
        </div>

        {/* Main Split-Pane Workspace Directory + Property Inspector */}
        <div className="grid grid-cols-1 xl:grid-cols-12 gap-4 items-start">
          {/* Left Pane: Workspace List / Cards */}
          <div className="xl:col-span-7 space-y-3">
            {/* Search & Filter Toolbar */}
            <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border border-border-subtle bg-bg-surface p-3 shadow-xs">
              <div className="flex-1 min-w-[200px]">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="Search workspaces, namespace URI, or notes..."
                  value={search}
                  clearable
                  onClear={() => setSearch('')}
                  onChange={(e) => setSearch(e.target.value)}
                />
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <div className="flex items-center gap-0.5 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                  {(
                    [
                      { id: 'ALL', label: 'All' },
                      { id: 'DEFAULT', label: 'Default' },
                      { id: 'ISOLATED', label: 'Isolated' },
                      { id: 'SHARED', label: 'Shared' },
                    ] as const
                  ).map((tab) => (
                    <Button
                      key={tab.id}
                      size="xs"
                      variant={scopeFilter === tab.id ? 'primary' : 'ghost'}
                      onClick={() => setScopeFilter(tab.id)}
                    >
                      {tab.label}
                    </Button>
                  ))}
                </div>
                <div className="flex items-center gap-0.5 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                  <Button
                    size="icon-sm"
                    variant={viewMode === 'cards' ? 'primary' : 'ghost'}
                    onClick={() => setViewMode('cards')}
                    title="Card view"
                    aria-label="Card view"
                  >
                    <LayoutGrid className="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    size="icon-sm"
                    variant={viewMode === 'table' ? 'primary' : 'ghost'}
                    onClick={() => setViewMode('table')}
                    title="Table view"
                    aria-label="Table view"
                  >
                    <List className="h-3.5 w-3.5" />
                  </Button>
                </div>
              </div>
            </div>

            {viewMode === 'cards' ? (
              <div className="space-y-2.5">
                {workspacesQuery.isLoading && workspaces.length === 0 ? (
                  <Card className="p-8 text-center text-xs text-text-muted">
                    Loading workspaces...
                  </Card>
                ) : filtered.length === 0 ? (
                  <Card className="p-8 text-center space-y-3">
                    <div className="mx-auto flex h-10 w-10 items-center justify-center rounded-xl bg-accent-soft text-accent border border-accent/20">
                      <Folder className="h-5 w-5" />
                    </div>
                    <div className="space-y-1">
                      <p className="text-sm font-medium text-text-primary">No matching workspaces</p>
                      <p className="text-xs text-text-muted">
                        {workspaces.length === 0
                          ? 'Create a workspace to start registering data stores and publishing OGC layers.'
                          : 'Try adjusting your search query or workspace isolation filter.'}
                      </p>
                    </div>
                    {workspaces.length === 0 && (
                      <Button
                        size="sm"
                        variant="primary"
                        leftIcon={<Plus className="h-3.5 w-3.5" />}
                        onClick={openCreate}
                      >
                        Create First Workspace
                      </Button>
                    )}
                  </Card>
                ) : (
                  filtered.map((ws) => {
                    const isSelected = selectedWs?.id === ws.id;
                    const counts = countsByWs.get(ws.id) ?? {
                      stores: 0,
                      layers: 0,
                      groups: 0,
                      styles: 0,
                    };
                    return (
                      <div
                        key={ws.id}
                        role="button"
                        tabIndex={0}
                        onClick={() => handleSelectWorkspace(ws)}
                        onDoubleClick={() => openEdit(ws)}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter' || e.key === ' ') {
                            e.preventDefault();
                            handleSelectWorkspace(ws);
                          }
                        }}
                        className={cn(
                          'rounded-xl border p-4 transition-all cursor-pointer space-y-3',
                          isSelected
                            ? 'border-accent bg-accent-soft/20 ring-1 ring-accent/30 shadow-xs'
                            : 'border-border-subtle bg-bg-surface hover:border-border-strong hover:bg-bg-hover/40',
                        )}
                      >
                        <div className="flex items-start justify-between gap-3">
                          <div className="flex items-center gap-3 min-w-0">
                            <div
                              className={cn(
                                'flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border',
                                ws.isolated
                                  ? 'bg-status-warn-soft text-status-warn border-status-warn/30'
                                  : ws.is_default
                                    ? 'bg-accent-soft text-accent border-accent/25'
                                    : 'bg-bg-panel text-text-secondary border-border-subtle',
                              )}
                            >
                              {ws.isolated ? (
                                <Lock className="h-4 w-4" />
                              ) : ws.is_default ? (
                                <Star className="h-4 w-4" />
                              ) : (
                                <Folder className="h-4 w-4" />
                              )}
                            </div>
                            <div className="min-w-0">
                              <div className="flex items-center gap-2 flex-wrap">
                                <span className="text-sm font-semibold text-text-primary truncate">
                                  {ws.name}
                                </span>
                                {ws.is_default && (
                                  <Badge variant="default" dot>
                                    Default
                                  </Badge>
                                )}
                                {ws.isolated ? (
                                  <Badge variant="warning" dot>
                                    Isolated
                                  </Badge>
                                ) : (
                                  <Badge variant="secondary">Shared</Badge>
                                )}
                              </div>
                              <div className="mt-0.5 text-[11px] text-text-muted">
                                Updated {formatTimestamp(ws.updated_at)}
                              </div>
                            </div>
                          </div>

                          <div
                            className="flex items-center gap-1 shrink-0"
                            onClick={(e) => e.stopPropagation()}
                          >
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              onClick={() =>
                                navigate(`/services?workspace=${encodeURIComponent(ws.id)}`)
                              }
                              title="Virtual OGC Services"
                              aria-label="Virtual OGC Services"
                            >
                              <Globe className="h-3.5 w-3.5" />
                            </Button>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              onClick={() => openClone(ws)}
                              title="Clone workspace"
                              aria-label="Clone workspace"
                            >
                              <CopyPlus className="h-3.5 w-3.5" />
                            </Button>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              onClick={() => openEdit(ws)}
                              title="Edit in dialog"
                              aria-label="Edit in dialog"
                            >
                              <Edit3 className="h-3.5 w-3.5" />
                            </Button>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              onClick={() => openDelete(ws)}
                              title="Delete workspace"
                              aria-label="Delete workspace"
                              className="text-status-err hover:text-status-err"
                            >
                              <Trash2 className="h-3.5 w-3.5" />
                            </Button>
                          </div>
                        </div>

                        {/* Namespace URI row */}
                        <div
                          className="flex items-center justify-between gap-2 rounded-lg border border-border-subtle bg-bg-panel/70 px-2.5 py-1.5"
                          onClick={(e) => e.stopPropagation()}
                        >
                          <div className="min-w-0 flex items-center gap-2">
                            <span className="text-[10px] font-semibold uppercase tracking-wider text-text-muted shrink-0">
                              NS URI
                            </span>
                            <span className="font-mono text-[11px] text-text-secondary truncate">
                              {ws.namespace_uri}
                            </span>
                          </div>
                          <CopyInlineButton value={ws.namespace_uri} size="icon-sm" />
                        </div>

                        {ws.description && (
                          <p className="text-xs text-text-muted line-clamp-2 leading-relaxed">
                            {ws.description}
                          </p>
                        )}

                        {/* Catalog footprint + quick toggles */}
                        <div className="flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-border-subtle/70">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <Badge variant="outline" title="Data Stores">
                              <Database className="h-2.5 w-2.5 text-status-info" />
                              <span className="tabular-nums">{counts.stores}</span>
                              <span className="text-text-muted">stores</span>
                            </Badge>
                            <Badge variant="outline" title="Published Layers">
                              <Layers className="h-2.5 w-2.5 text-status-ok" />
                              <span className="tabular-nums">{counts.layers}</span>
                              <span className="text-text-muted">layers</span>
                            </Badge>
                            <Badge variant="outline" title="Workspace Styles">
                              <Palette className="h-2.5 w-2.5 text-accent" />
                              <span className="tabular-nums">{counts.styles}</span>
                              <span className="text-text-muted">styles</span>
                            </Badge>
                          </div>

                          <div
                            className="flex items-center gap-1.5"
                            onClick={(e) => e.stopPropagation()}
                          >
                            {!ws.is_default && (
                              <Button
                                size="xs"
                                variant="ghost"
                                disabled={updateMutation.isPending}
                                onClick={() =>
                                  updateMutation.mutate({
                                    id: ws.id,
                                    payload: { is_default: true },
                                    etag: ws.etag,
                                  })
                                }
                              >
                                Set Default
                              </Button>
                            )}
                            <Button
                              size="xs"
                              variant={ws.isolated ? 'subtle' : 'outline'}
                              disabled={updateMutation.isPending}
                              onClick={() =>
                                updateMutation.mutate({
                                  id: ws.id,
                                  payload: { isolated: !ws.isolated },
                                  etag: ws.etag,
                                })
                              }
                            >
                              {ws.isolated ? 'Make Shared' : 'Isolate'}
                            </Button>
                          </div>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            ) : (
              <DataTable
                data={filtered}
                columns={columns}
                loading={workspacesQuery.isLoading}
                selectedRowId={selectedWs?.id}
                maxHeight={560}
                getRowId={(r) => r.id}
                onRowClick={(ws) => handleSelectWorkspace(ws)}
                onRowDoubleClick={(ws) => openEdit(ws)}
                emptyMessage="No workspaces found. Create a workspace to start registering stores and publishing layers."
              />
            )}
          </div>

          {/* Right Pane: Selected Workspace Property Editor & Cascade Delete Impact Analysis */}
          <div className="xl:col-span-5 space-y-4">
            {selectedWs ? (
              <>
                <Card>
                  <CardHeader>
                    <div className="min-w-0 flex items-center gap-2.5">
                      <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent border border-accent/20">
                        <Folder className="h-4 w-4" />
                      </div>
                      <div className="min-w-0">
                        <div className="flex items-center gap-2 flex-wrap">
                          <CardTitle className="truncate">{selectedWs.name}</CardTitle>
                          {inlineDirty && (
                            <Badge variant="warning" dot>
                              Unsaved
                            </Badge>
                          )}
                        </div>
                        <p className="text-[11px] text-text-muted truncate">
                          Workspace Properties & Namespace Configuration
                        </p>
                      </div>
                    </div>
                    <div className="flex items-center gap-1.5 shrink-0">
                      <Button
                        size="xs"
                        variant="outline"
                        leftIcon={<Globe className="h-3 w-3" />}
                        onClick={() =>
                          navigate(`/services?workspace=${encodeURIComponent(selectedWs.id)}`)
                        }
                      >
                        OGC Services
                      </Button>
                      <Button
                        size="xs"
                        variant="ghost"
                        leftIcon={<CopyPlus className="h-3 w-3" />}
                        onClick={() => openClone(selectedWs)}
                      >
                        Clone
                      </Button>
                    </div>
                  </CardHeader>

                  <CardContent className="space-y-4">
                    {/* Footprint Counters */}
                    <div className="grid grid-cols-4 gap-2">
                      <button
                        type="button"
                        onClick={() => navigate('/stores')}
                        className="rounded-lg border border-border-subtle bg-bg-panel/70 px-2.5 py-2 text-left transition-colors hover:border-border-strong hover:bg-bg-hover cursor-pointer"
                      >
                        <div className="text-[10px] font-medium uppercase tracking-wider text-text-muted">
                          Stores
                        </div>
                        <div className="mt-0.5 text-base font-semibold text-text-primary tabular-nums">
                          {selectedCounts.stores}
                        </div>
                      </button>
                      <button
                        type="button"
                        onClick={() => navigate('/layers')}
                        className="rounded-lg border border-border-subtle bg-bg-panel/70 px-2.5 py-2 text-left transition-colors hover:border-border-strong hover:bg-bg-hover cursor-pointer"
                      >
                        <div className="text-[10px] font-medium uppercase tracking-wider text-text-muted">
                          Layers
                        </div>
                        <div className="mt-0.5 text-base font-semibold text-text-primary tabular-nums">
                          {selectedCounts.layers}
                        </div>
                      </button>
                      <button
                        type="button"
                        onClick={() => navigate('/layer-groups')}
                        className="rounded-lg border border-border-subtle bg-bg-panel/70 px-2.5 py-2 text-left transition-colors hover:border-border-strong hover:bg-bg-hover cursor-pointer"
                      >
                        <div className="text-[10px] font-medium uppercase tracking-wider text-text-muted">
                          Groups
                        </div>
                        <div className="mt-0.5 text-base font-semibold text-text-primary tabular-nums">
                          {selectedCounts.groups}
                        </div>
                      </button>
                      <button
                        type="button"
                        onClick={() => navigate('/styles')}
                        className="rounded-lg border border-border-subtle bg-bg-panel/70 px-2.5 py-2 text-left transition-colors hover:border-border-strong hover:bg-bg-hover cursor-pointer"
                      >
                        <div className="text-[10px] font-medium uppercase tracking-wider text-text-muted">
                          Styles
                        </div>
                        <div className="mt-0.5 text-base font-semibold text-text-primary tabular-nums">
                          {selectedCounts.styles}
                        </div>
                      </button>
                    </div>

                    {/* Editable Fields */}
                    <div className="space-y-3.5">
                      <div>
                        <FieldLabel required htmlFor="ws-inline-name" hint="Letters, digits, _ or -">
                          Workspace Name
                        </FieldLabel>
                        <Input
                          id="ws-inline-name"
                          value={inlineForm.name}
                          placeholder="e.g. cartography"
                          onChange={(e) =>
                            setInlineForm((prev) => ({ ...prev, name: e.target.value }))
                          }
                        />
                      </div>

                      <div>
                        <div className="flex items-center justify-between gap-2 mb-1.5">
                          <label
                            htmlFor="ws-inline-uri"
                            className="text-xs font-medium text-text-secondary"
                          >
                            Namespace URI
                            <span className="text-status-err ml-0.5">*</span>
                          </label>
                          <CopyInlineButton value={inlineForm.namespace_uri} size="xs" label="Copy URI" />
                        </div>
                        <Input
                          id="ws-inline-uri"
                          className="font-mono text-xs"
                          value={inlineForm.namespace_uri}
                          placeholder="https://gis.internal.example/ns/cartography"
                          onChange={(e) =>
                            setInlineForm((prev) => ({ ...prev, namespace_uri: e.target.value }))
                          }
                        />
                      </div>

                      <div>
                        <FieldLabel htmlFor="ws-inline-desc">Description</FieldLabel>
                        <Textarea
                          id="ws-inline-desc"
                          placeholder="Optional administrative notes about this workspace..."
                          value={inlineForm.description}
                          onChange={(e) =>
                            setInlineForm((prev) => ({ ...prev, description: e.target.value }))
                          }
                        />
                      </div>

                      {/* Virtual Service Route Preview */}
                      <div className="rounded-lg border border-border-subtle bg-bg-panel/70 px-3 py-2 flex items-center justify-between gap-2">
                        <div className="min-w-0">
                          <div className="text-[10px] font-semibold uppercase tracking-wider text-text-muted">
                            Virtual Service Path
                          </div>
                          <code className="font-mono text-[11px] text-accent truncate block mt-0.5">
                            /geoserver/{inlineForm.name.trim() || selectedWs.name}/wms
                          </code>
                        </div>
                        <CopyInlineButton
                          value={`/geoserver/${inlineForm.name.trim() || selectedWs.name}/wms`}
                          size="icon-sm"
                        />
                      </div>

                      {/* Routing & Isolation Switches */}
                      <div className="space-y-3 rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5">
                        <Switch
                          checked={inlineForm.is_default}
                          onCheckedChange={(v) =>
                            setInlineForm((prev) => ({ ...prev, is_default: v }))
                          }
                          label="Default Workspace"
                          description="Unqualified layer names (without ws: prefix) resolve against this workspace."
                        />
                        <div className="border-t border-border-subtle pt-3">
                          <Switch
                            checked={inlineForm.isolated}
                            onCheckedChange={(v) =>
                              setInlineForm((prev) => ({ ...prev, isolated: v }))
                            }
                            label="Isolated Workspace"
                            description="Hide layers from global OGC Capabilities; only expose through /geoserver/<workspace>/* virtual services."
                          />
                        </div>
                      </div>
                    </div>
                  </CardContent>

                  <CardFooter className="justify-between">
                    <span className="text-[11px] text-text-muted">
                      Updated {formatTimestamp(selectedWs.updated_at)}
                    </span>
                    <div className="flex items-center gap-2">
                      {inlineDirty && (
                        <Button
                          size="sm"
                          variant="ghost"
                          leftIcon={<RotateCcw className="h-3.5 w-3.5" />}
                          onClick={() => setInlineForm(workspaceToForm(selectedWs))}
                        >
                          Reset
                        </Button>
                      )}
                      <Button
                        size="sm"
                        variant="primary"
                        loading={updateMutation.isPending}
                        disabled={!inlineDirty}
                        leftIcon={<Save className="h-3.5 w-3.5" />}
                        onClick={handleSaveInline}
                      >
                        Save Properties
                      </Button>
                    </div>
                  </CardFooter>
                </Card>

                {/* Cascade Delete Impact Analysis Card */}
                {selectedImpact && (
                  <div className="rounded-xl border border-status-warn/40 bg-status-warn-soft p-4 space-y-3">
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex items-center gap-2.5 min-w-0">
                        <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-bg-surface/80 border border-status-warn/30 text-status-warn">
                          <ShieldAlert className="h-4 w-4" />
                        </div>
                        <div className="min-w-0">
                          <h3 className="text-xs font-semibold text-text-primary">
                            Cascade Delete Impact Analysis
                          </h3>
                          <p className="text-[11px] text-text-secondary">
                            Dependent catalog footprint for{' '}
                            <code className="font-mono font-medium text-text-primary">
                              {selectedWs.name}
                            </code>
                          </p>
                        </div>
                      </div>
                      <Badge variant={selectedImpact.total > 0 ? 'warning' : 'success'} dot>
                        {selectedImpact.total} dependent
                      </Badge>
                    </div>

                    <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 text-xs">
                      <div className="rounded-lg border border-border-subtle bg-bg-surface/90 px-2.5 py-1.5 flex items-center justify-between">
                        <span className="text-text-muted">Stores</span>
                        <span className="font-mono font-semibold text-text-primary tabular-nums">
                          {selectedImpact.stores.length}
                        </span>
                      </div>
                      <div className="rounded-lg border border-border-subtle bg-bg-surface/90 px-2.5 py-1.5 flex items-center justify-between">
                        <span className="text-text-muted">Layers</span>
                        <span className="font-mono font-semibold text-text-primary tabular-nums">
                          {selectedImpact.layers.length}
                        </span>
                      </div>
                      <div className="rounded-lg border border-border-subtle bg-bg-surface/90 px-2.5 py-1.5 flex items-center justify-between">
                        <span className="text-text-muted">Groups</span>
                        <span className="font-mono font-semibold text-text-primary tabular-nums">
                          {selectedImpact.groups.length}
                        </span>
                      </div>
                      <div className="rounded-lg border border-border-subtle bg-bg-surface/90 px-2.5 py-1.5 flex items-center justify-between">
                        <span className="text-text-muted">Styles</span>
                        <span className="font-mono font-semibold text-text-primary tabular-nums">
                          {selectedImpact.styles.length}
                        </span>
                      </div>
                    </div>

                    {selectedImpact.layers.length > 0 && (
                      <div className="space-y-1.5">
                        <div className="text-[11px] font-medium text-text-secondary">
                          Affected published layers:
                        </div>
                        <div className="flex flex-wrap gap-1.5">
                          {selectedImpact.layers.slice(0, 6).map((l) => (
                            <span
                              key={l.id}
                              className="rounded-md border border-border-subtle bg-bg-surface/85 px-2 py-0.5 font-mono text-[11px] text-text-secondary"
                            >
                              {l.qualified_name}
                            </span>
                          ))}
                          {selectedImpact.layers.length > 6 && (
                            <span className="rounded-md border border-status-warn/30 bg-bg-surface/75 px-2 py-0.5 text-[11px] font-medium text-status-warn">
                              +{selectedImpact.layers.length - 6} more
                            </span>
                          )}
                        </div>
                      </div>
                    )}

                    <div className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-status-warn/25">
                      <p className="text-[11px] text-text-secondary">
                        {selectedImpact.total > 0
                          ? 'Non-empty workspace: requires Cascade Delete confirmation to remove child objects.'
                          : 'Workspace is empty and can be deleted cleanly without cascading.'}
                      </p>
                      <Button
                        size="xs"
                        variant="destructive"
                        leftIcon={<Trash2 className="h-3 w-3" />}
                        onClick={() => openDelete(selectedWs)}
                      >
                        Delete Workspace...
                      </Button>
                    </div>
                  </div>
                )}
              </>
            ) : (
              <Card className="p-8 text-center space-y-2.5">
                <div className="mx-auto flex h-10 w-10 items-center justify-center rounded-xl bg-bg-panel text-text-muted border border-border-subtle">
                  <Folder className="h-5 w-5" />
                </div>
                <p className="text-sm font-medium text-text-primary">No workspace selected</p>
                <p className="text-xs text-text-muted">
                  Select a workspace from the directory to edit its namespace properties or review deletion impact.
                </p>
              </Card>
            )}
          </div>
        </div>
      </div>

      {/* Create / Edit Workspace Dialog */}
      <Dialog open={editorOpen} onOpenChange={setEditorOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>
              {editingWs ? `Edit Workspace: ${editingWs.name}` : 'Create Workspace'}
            </DialogTitle>
            <DialogDescription>
              Each workspace pairs a short identifier with a 1:1 XML Namespace URI for WFS/GML/OWS responses.
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3.5">
            <div>
              <FieldLabel required htmlFor="ws-name" hint="Letters, digits, _ or -">
                Workspace Name
              </FieldLabel>
              <Input
                id="ws-name"
                placeholder="e.g. cartography"
                value={form.name}
                onChange={(e) => {
                  const nextName = e.target.value;
                  setForm((prev) => ({
                    ...prev,
                    name: nextName,
                    namespace_uri: nsManuallyEdited
                      ? prev.namespace_uri
                      : nextName
                        ? `${DEFAULT_NS_PREFIX}${nextName}`
                        : '',
                  }));
                }}
              />
            </div>

            <div>
              <FieldLabel required htmlFor="ws-uri">
                Namespace URI
              </FieldLabel>
              <Input
                id="ws-uri"
                className="font-mono text-xs"
                placeholder="https://gis.internal.example/ns/cartography"
                value={form.namespace_uri}
                onChange={(e) => {
                  setNsManuallyEdited(true);
                  setForm((prev) => ({ ...prev, namespace_uri: e.target.value }));
                }}
              />
            </div>

            <div>
              <FieldLabel htmlFor="ws-desc">Description</FieldLabel>
              <Textarea
                id="ws-desc"
                placeholder="Optional administrative notes about this workspace..."
                value={form.description}
                onChange={(e) => setForm((prev) => ({ ...prev, description: e.target.value }))}
              />
            </div>

            <div className="space-y-2.5 rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5">
              <Switch
                checked={form.is_default}
                onCheckedChange={(v) => setForm((prev) => ({ ...prev, is_default: v }))}
                label="Default Workspace"
                description="Unqualified layer names (without ws: prefix) resolve against the default workspace."
              />
              <div className="border-t border-border-subtle pt-2.5">
                <Switch
                  checked={form.isolated}
                  onCheckedChange={(v) => setForm((prev) => ({ ...prev, isolated: v }))}
                  label="Isolated Workspace"
                  description="Hide layers from global OGC Capabilities; only expose through /geoserver/<workspace>/* virtual services."
                />
              </div>
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setEditorOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={createMutation.isPending || updateMutation.isPending}
              onClick={handleSaveModal}
            >
              {editingWs ? 'Save Changes' : 'Create Workspace'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Clone Workspace Dialog */}
      <Dialog open={Boolean(cloneTarget)} onOpenChange={(o) => !o && setCloneTarget(null)}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>Clone Workspace: {cloneTarget?.name}</DialogTitle>
            <DialogDescription>
              Create a new workspace initialized from the source workspace metadata, stores, and workspace-scoped styles.
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3">
            <div>
              <FieldLabel required>Target Workspace Name</FieldLabel>
              <Input
                value={cloneName}
                onChange={(e) => {
                  setCloneName(e.target.value);
                  setCloneNamespaceUri(`${DEFAULT_NS_PREFIX}${e.target.value}`);
                }}
              />
            </div>
            <div>
              <FieldLabel required>Target Namespace URI</FieldLabel>
              <Input
                className="font-mono text-xs"
                value={cloneNamespaceUri}
                onChange={(e) => setCloneNamespaceUri(e.target.value)}
              />
            </div>
            <div className="space-y-2.5 rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5">
              <Switch
                checked={cloneStores}
                onCheckedChange={setCloneStores}
                label="Clone Data Store Definitions"
                description="Copies non-secret store parameters into the new workspace."
              />
              <div className="border-t border-border-subtle pt-2.5">
                <Switch
                  checked={cloneStyles}
                  onCheckedChange={setCloneStyles}
                  label="Clone Workspace-Scoped Styles"
                  description="Duplicates SLD / MapLibre JSON styles attached to this workspace."
                />
              </div>
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setCloneTarget(null)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={cloneMutation.isPending}
              disabled={!cloneName.trim() || !cloneNamespaceUri.trim()}
              onClick={() => cloneMutation.mutate()}
            >
              Clone Workspace
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Cascade Delete Impact Dialog */}
      <Dialog open={Boolean(deleteTarget)} onOpenChange={(o) => !o && setDeleteTarget(null)}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2 text-status-err">
              <AlertTriangle className="h-4 w-4" />
              Delete Workspace: {deleteTarget?.name}
            </DialogTitle>
            <DialogDescription>
              Review dependent catalog objects before removing this workspace.
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3.5">
            {deleteImpact && (
              <div className="rounded-xl border border-status-warn/40 bg-status-warn-soft p-3.5 space-y-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-semibold text-text-primary flex items-center gap-1.5">
                    <ShieldAlert className="h-3.5 w-3.5 text-status-warn" />
                    Deletion Impact Analysis
                  </span>
                  <Badge variant={deleteImpact.total > 0 ? 'warning' : 'success'} dot>
                    {deleteImpact.total} dependent object(s)
                  </Badge>
                </div>

                <div className="grid grid-cols-2 gap-2 text-xs">
                  <div className="rounded-lg border border-border-subtle bg-bg-surface/90 px-2.5 py-1.5 flex justify-between">
                    <span className="text-text-muted">Stores</span>
                    <span className="font-mono font-semibold text-text-primary tabular-nums">
                      {deleteImpact.stores.length}
                    </span>
                  </div>
                  <div className="rounded-lg border border-border-subtle bg-bg-surface/90 px-2.5 py-1.5 flex justify-between">
                    <span className="text-text-muted">Layers</span>
                    <span className="font-mono font-semibold text-text-primary tabular-nums">
                      {deleteImpact.layers.length}
                    </span>
                  </div>
                  <div className="rounded-lg border border-border-subtle bg-bg-surface/90 px-2.5 py-1.5 flex justify-between">
                    <span className="text-text-muted">Layer Groups</span>
                    <span className="font-mono font-semibold text-text-primary tabular-nums">
                      {deleteImpact.groups.length}
                    </span>
                  </div>
                  <div className="rounded-lg border border-border-subtle bg-bg-surface/90 px-2.5 py-1.5 flex justify-between">
                    <span className="text-text-muted">Styles</span>
                    <span className="font-mono font-semibold text-text-primary tabular-nums">
                      {deleteImpact.styles.length}
                    </span>
                  </div>
                </div>

                {deleteImpact.layers.length > 0 && (
                  <div className="max-h-28 overflow-auto rounded-lg border border-border-subtle bg-bg-input p-2 font-mono text-[11px] space-y-0.5">
                    {deleteImpact.layers.slice(0, 15).map((l) => (
                      <div key={l.id} className="text-text-secondary">
                        layer: {l.qualified_name}
                      </div>
                    ))}
                    {deleteImpact.layers.length > 15 && (
                      <div className="text-text-muted">
                        ...and {deleteImpact.layers.length - 15} more layers
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}

            <div className="rounded-xl border border-status-err/35 bg-status-err-soft p-3.5 space-y-2.5">
              <Switch
                checked={cascadeDelete}
                onCheckedChange={setCascadeDelete}
                label="Enable Cascade Delete"
                description="Permanently delete all stores, layers, layer groups, and workspace-scoped styles inside this workspace."
              />

              {deleteImpact && deleteImpact.total > 0 && !cascadeDelete && (
                <p className="text-[11px] font-medium text-status-warn">
                  This workspace is non-empty. Enable Cascade Delete or manually remove child objects first.
                </p>
              )}

              {cascadeDelete && deleteTarget && (
                <div>
                  <FieldLabel required>
                    Type <code className="font-mono text-text-primary">{deleteTarget.name}</code> to confirm cascade delete
                  </FieldLabel>
                  <Input
                    inputSize="sm"
                    placeholder={deleteTarget.name}
                    value={deleteConfirmText}
                    onChange={(e) => setDeleteConfirmText(e.target.value)}
                  />
                </div>
              )}
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
              Cancel
            </Button>
            <Button
              variant="destructive"
              loading={deleteMutation.isPending}
              disabled={
                !deleteTarget ||
                (Boolean(deleteImpact && deleteImpact.total > 0) && !cascadeDelete) ||
                (cascadeDelete && deleteConfirmText !== deleteTarget.name)
              }
              onClick={() => {
                if (!deleteTarget) return;
                deleteMutation.mutate({ id: deleteTarget.id, cascade: cascadeDelete });
              }}
            >
              {cascadeDelete ? 'Cascade Delete Workspace' : 'Delete Workspace'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
