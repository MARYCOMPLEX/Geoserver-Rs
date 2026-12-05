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
  Lock,
  Palette,
  Plus,
  Search,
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
  Switch,
  Textarea,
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

const DEFAULT_NS_PREFIX = 'https://gis.internal.example/ns/';

const EMPTY_FORM: WorkspaceFormState = {
  name: '',
  namespace_uri: '',
  is_default: false,
  isolated: false,
  description: '',
};

export function WorkspacesPage() {
  const { '*': routeRest } = useParams();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);

  const [search, setSearch] = useState('');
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
      openEdit(match);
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
      setEditorOpen(false);
    },
  });

  const updateMutation = useMutation({
    mutationFn: ({ id, payload, etag }: { id: string; payload: Partial<CreateWorkspaceRequest>; etag?: string }) =>
      apiClient.workspaces.update(id, payload, etag),
    onSuccess: (ws) => {
      toast.success('Workspace updated', ws.name);
      invalidateCatalog();
      setEditorOpen(false);
    },
  });

  const deleteMutation = useMutation({
    mutationFn: ({ id, cascade }: { id: string; cascade: boolean }) =>
      apiClient.workspaces.delete(id, cascade),
    onSuccess: () => {
      toast.success('Workspace deleted', deleteTarget?.name);
      invalidateCatalog();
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
      setCloneTarget(null);
    },
  });

  const openCreate = () => {
    setEditingWs(null);
    setForm(EMPTY_FORM);
    setNsManuallyEdited(false);
    setEditorOpen(true);
  };

  const openEdit = (ws: Workspace) => {
    setEditingWs(ws);
    setForm({
      name: ws.name,
      namespace_uri: ws.namespace_uri,
      is_default: ws.is_default,
      isolated: ws.isolated,
      description: ws.description ?? '',
    });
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

  const handleSave = () => {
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

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return workspaces;
    return workspaces.filter(
      (ws) =>
        ws.name.toLowerCase().includes(q) ||
        ws.namespace_uri.toLowerCase().includes(q) ||
        (ws.description ?? '').toLowerCase().includes(q),
    );
  }, [workspaces, search]);

  const deleteImpact = useMemo(() => {
    if (!deleteTarget) return null;
    const stores = allStores.filter((s) => s.workspace_id === deleteTarget.id);
    const layers = allLayers.filter((l) => l.workspace_id === deleteTarget.id);
    const groups = allGroups.filter((g) => g.workspace_id === deleteTarget.id);
    const styles = allStyles.filter((st) => st.workspace_id === deleteTarget.id);
    return {
      stores,
      layers,
      groups,
      styles,
      total: stores.length + layers.length + groups.length + styles.length,
    };
  }, [deleteTarget, allStores, allLayers, allGroups, allStyles]);

  const columns = useMemo<ColumnDef<Workspace, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: 'Workspace',
        cell: ({ row }) => {
          const ws = row.original;
          return (
            <div className="flex items-center gap-2 min-w-0">
              <Folder className="h-3.5 w-3.5 text-status-warn shrink-0" />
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
            <span className="truncate max-w-[240px]">{row.original.namespace_uri}</span>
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
            <div
              className="flex items-center gap-2"
              onClick={(e) => e.stopPropagation()}
            >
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
              <Button size="xs" variant="ghost" onClick={() => openEdit(ws)} title="Edit">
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

  return (
    <div className="flex h-full flex-col overflow-hidden">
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

      <div className="flex flex-1 flex-col gap-3 overflow-hidden p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="w-72">
            <Input
              inputSize="sm"
              leftIcon={<Search className="h-3.5 w-3.5" />}
              placeholder="Search workspaces or namespace URI..."
              value={search}
              clearable
              onClear={() => setSearch('')}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>
          <div className="flex items-center gap-2 text-xs text-text-muted">
            <span>
              Isolated workspaces are only accessible via virtual service paths (
              <code className="font-mono text-text-secondary">/geoserver/&lt;ws&gt;/wms</code>).
            </span>
          </div>
        </div>

        <div className="flex-1 overflow-hidden">
          <DataTable
            data={filtered}
            columns={columns}
            loading={workspacesQuery.isLoading}
            getRowId={(r) => r.id}
            onRowClick={(ws) =>
              setSelectedEntity({ kind: 'workspace', id: ws.id, name: ws.name })
            }
            onRowDoubleClick={(ws) => openEdit(ws)}
            emptyMessage="No workspaces found. Create a workspace to start registering stores and publishing layers."
          />
        </div>
      </div>

      {/* Create / Edit Workspace Dialog */}
      <Dialog open={editorOpen} onOpenChange={setEditorOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>{editingWs ? `Edit Workspace: ${editingWs.name}` : 'Create Workspace'}</DialogTitle>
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

            <div className="space-y-2.5 rounded-md border border-border-subtle bg-bg-panel/50 p-3">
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
              onClick={handleSave}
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
            <div className="space-y-2 rounded-md border border-border-subtle bg-bg-panel/50 p-3">
              <Switch
                checked={cloneStores}
                onCheckedChange={setCloneStores}
                label="Clone Data Store Definitions"
                description="Copies non-secret store parameters into the new workspace."
              />
              <Switch
                checked={cloneStyles}
                onCheckedChange={setCloneStyles}
                label="Clone Workspace-Scoped Styles"
                description="Duplicates SLD / MapLibre JSON styles attached to this workspace."
              />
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
          <DialogBody className="space-y-3">
            {deleteImpact && (
              <Card>
                <CardHeader className="py-2">
                  <CardTitle className="text-xs">Deletion Impact Analysis</CardTitle>
                  <Badge variant={deleteImpact.total > 0 ? 'warning' : 'success'}>
                    {deleteImpact.total} dependent object(s)
                  </Badge>
                </CardHeader>
                <CardContent className="p-3 space-y-2 text-xs">
                  <div className="grid grid-cols-2 gap-2">
                    <div className="rounded bg-bg-panel px-2.5 py-1.5 flex justify-between">
                      <span className="text-text-muted">Stores</span>
                      <span className="font-mono font-semibold">{deleteImpact.stores.length}</span>
                    </div>
                    <div className="rounded bg-bg-panel px-2.5 py-1.5 flex justify-between">
                      <span className="text-text-muted">Layers</span>
                      <span className="font-mono font-semibold">{deleteImpact.layers.length}</span>
                    </div>
                    <div className="rounded bg-bg-panel px-2.5 py-1.5 flex justify-between">
                      <span className="text-text-muted">Layer Groups</span>
                      <span className="font-mono font-semibold">{deleteImpact.groups.length}</span>
                    </div>
                    <div className="rounded bg-bg-panel px-2.5 py-1.5 flex justify-between">
                      <span className="text-text-muted">Styles</span>
                      <span className="font-mono font-semibold">{deleteImpact.styles.length}</span>
                    </div>
                  </div>

                  {deleteImpact.layers.length > 0 && (
                    <div className="max-h-28 overflow-auto rounded border border-border-subtle bg-bg-input p-2 font-mono text-[11px] space-y-0.5">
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
                </CardContent>
              </Card>
            )}

            <div className="rounded-md border border-status-err/30 bg-status-err/5 p-3 space-y-2.5">
              <Switch
                checked={cascadeDelete}
                onCheckedChange={setCascadeDelete}
                label="Enable Cascade Delete"
                description="Permanently delete all stores, layers, layer groups, and workspace-scoped styles inside this workspace."
              />

              {deleteImpact && deleteImpact.total > 0 && !cascadeDelete && (
                <p className="text-[11px] text-status-warn">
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
