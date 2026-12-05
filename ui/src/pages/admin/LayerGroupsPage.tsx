import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ArrowDown,
  ArrowUp,
  Calculator,
  GripVertical,
  Layers,
  Plus,
  Save,
  Search,
  Trash2,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type BoundingBox,
  type CreateLayerGroupRequest,
  type LayerGroup,
  type LayerGroupItem,
  type LayerGroupMode,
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
  Input,
  Select,
  SplitPane,
  Switch,
  Textarea,
  cn,
} from '@/components/ui';
import {
  AdminPageHeader,
  CopyInlineButton,
  FieldLabel,
  RefreshButton,
  StatusPill,
} from './shared';

const GROUP_MODES: Array<{ value: LayerGroupMode; label: string; desc: string }> = [
  { value: 'SINGLE', label: 'SINGLE', desc: 'Single opaque layer entry; member layers hidden inside tree.' },
  { value: 'OPAQUE', label: 'OPAQUE', desc: 'Renders as single layer and hides member layers from root capabilities.' },
  { value: 'NAMED', label: 'NAMED', desc: 'Named group; both the group and individual member layers are queryable.' },
  { value: 'CONTAINER', label: 'CONTAINER', desc: 'Structural folder in WMS GetCapabilities (not directly renderable).' },
  { value: 'EO', label: 'EO (Earth Observation)', desc: 'Earth Observation tree pairing a root coverage with auxiliary bands/masks.' },
];

interface GroupDraft {
  id?: string;
  etag?: string;
  workspace_id: string;
  name: string;
  title: string;
  abstract_text: string;
  mode: LayerGroupMode;
  enabled: boolean;
  advertised: boolean;
  bounds: BoundingBox;
  items: LayerGroupItem[];
}

const DEFAULT_BBOX: BoundingBox = {
  min_x: -180,
  min_y: -90,
  max_x: 180,
  max_y: 90,
  crs: 'EPSG:4326',
};

function groupToDraft(g: LayerGroup): GroupDraft {
  return {
    id: g.id,
    etag: g.etag,
    workspace_id: g.workspace_id ?? '__global__',
    name: g.name,
    title: g.title ?? '',
    abstract_text: g.abstract_text ?? '',
    mode: g.mode,
    enabled: g.enabled,
    advertised: g.advertised,
    bounds: g.bounds ? { ...g.bounds } : { ...DEFAULT_BBOX },
    items: [...g.items].sort((a, b) => a.sort_order - b.sort_order),
  };
}

export function LayerGroupsPage() {
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);

  const [search, setSearch] = useState('');
  const [draft, setDraft] = useState<GroupDraft | null>(null);
  const [addKind, setAddKind] = useState<'LAYER' | 'GROUP'>('LAYER');
  const [addTargetId, setAddTargetId] = useState<string>('');
  const [dragIndex, setDragIndex] = useState<number | null>(null);

  const groupsQuery = useQuery({
    queryKey: queryKeys.layerGroups(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.layerGroups.list({ page_size: 500 }),
  });

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.layers.list({ page_size: 1000 }),
  });

  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.styles.list({ page_size: 500 }),
  });

  const groups = groupsQuery.data?.items ?? [];
  const workspaces = workspacesQuery.data?.items ?? [];
  const layers = layersQuery.data?.items ?? [];
  const styles = stylesQuery.data?.items ?? [];

  const layerById = useMemo(() => new Map(layers.map((l) => [l.id, l])), [layers]);
  const groupById = useMemo(() => new Map(groups.map((g) => [g.id, g])), [groups]);

  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'layer-groups'] });
    void queryClient.invalidateQueries({ queryKey: queryKeys.systemStatus(activeInstanceId) });
  };

  const saveMutation = useMutation({
    mutationFn: async (current: GroupDraft) => {
      const payload: CreateLayerGroupRequest = {
        workspace_id: current.workspace_id === '__global__' ? null : current.workspace_id,
        name: current.name.trim(),
        title: current.title.trim() || undefined,
        abstract_text: current.abstract_text.trim() || undefined,
        mode: current.mode,
        enabled: current.enabled,
        advertised: current.advertised,
        bounds: current.bounds,
        items: current.items.map((it, idx) => ({
          target_kind: it.target_kind,
          target_id: it.target_id,
          override_style_id: it.override_style_id || undefined,
          sort_order: idx,
        })),
      };
      if (current.id) {
        return apiClient.layerGroups.update(current.id, payload, current.etag);
      }
      return apiClient.layerGroups.create(payload);
    },
    onSuccess: (saved) => {
      toast.success('Layer group saved', saved.name);
      invalidate();
      setDraft(groupToDraft(saved));
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => apiClient.layerGroups.delete(id),
    onSuccess: () => {
      toast.success('Layer group deleted');
      invalidate();
      setDraft(null);
    },
  });

  const filteredGroups = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return groups;
    return groups.filter(
      (g) =>
        g.name.toLowerCase().includes(q) ||
        (g.title ?? '').toLowerCase().includes(q) ||
        g.mode.toLowerCase().includes(q),
    );
  }, [groups, search]);

  const handleCreateNew = () => {
    setDraft({
      workspace_id: '__global__',
      name: '',
      title: '',
      abstract_text: '',
      mode: 'SINGLE',
      enabled: true,
      advertised: true,
      bounds: { ...DEFAULT_BBOX },
      items: [],
    });
  };

  const handleAddItem = () => {
    if (!draft || !addTargetId) return;
    if (addKind === 'GROUP' && draft.id && addTargetId === draft.id) {
      toast.error('Cyclic nesting prevented', 'A layer group cannot contain itself.');
      return;
    }
    const targetName =
      addKind === 'LAYER'
        ? layerById.get(addTargetId)?.qualified_name ?? addTargetId
        : groupById.get(addTargetId)?.name ?? addTargetId;
    const nextItem: LayerGroupItem = {
      target_kind: addKind,
      target_id: addTargetId,
      target_name: targetName,
      sort_order: draft.items.length,
    };
    setDraft({ ...draft, items: [...draft.items, nextItem] });
    setAddTargetId('');
  };

  const reorderItems = (fromIdx: number, toIdx: number) => {
    if (!draft) return;
    if (fromIdx === toIdx || toIdx < 0 || toIdx >= draft.items.length) return;
    const next = [...draft.items];
    const [moved] = next.splice(fromIdx, 1);
    if (!moved) return;
    next.splice(toIdx, 0, moved);
    setDraft({
      ...draft,
      items: next.map((item, idx) => ({ ...item, sort_order: idx })),
    });
  };

  const computeUnionBounds = () => {
    if (!draft) return;
    const bboxes: BoundingBox[] = [];
    for (const item of draft.items) {
      if (item.target_kind === 'LAYER') {
        const ly = layerById.get(item.target_id);
        const bb = ly?.latlon_bbox ?? ly?.native_bbox;
        if (bb) bboxes.push(bb);
      } else {
        const grp = groupById.get(item.target_id);
        if (grp?.bounds) bboxes.push(grp.bounds);
      }
    }
    if (bboxes.length === 0) {
      toast.warning('No member bounds available', 'Ensure member layers have computed bounding boxes first.');
      return;
    }
    const union: BoundingBox = {
      min_x: Math.min(...bboxes.map((b) => b.min_x)),
      min_y: Math.min(...bboxes.map((b) => b.min_y)),
      max_x: Math.max(...bboxes.map((b) => b.max_x)),
      max_y: Math.max(...bboxes.map((b) => b.max_y)),
      crs: bboxes[0]?.crs ?? 'EPSG:4326',
    };
    setDraft({ ...draft, bounds: union });
    toast.success('Bounding box computed', `Union of ${bboxes.length} member extent(s)`);
  };

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Layer Groups"
        subtitle="Compose ordered multi-layer maps across SINGLE, OPAQUE, NAMED, CONTAINER, and EO modes with per-item style overrides."
        icon={<Layers className="h-4 w-4" />}
        badge={<Badge variant="secondary">{groups.length} groups</Badge>}
        actions={
          <>
            <RefreshButton loading={groupsQuery.isFetching} onClick={invalidate} />
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={handleCreateNew}
            >
              New Layer Group
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          defaultSize={300}
          minSize={220}
          maxSize={460}
          first={
            <div className="flex h-full flex-col border-r border-border-subtle bg-bg-panel/40">
              <div className="p-2.5 border-b border-border-subtle">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="Filter layer groups..."
                  value={search}
                  clearable
                  onClear={() => setSearch('')}
                  onChange={(e) => setSearch(e.target.value)}
                />
              </div>
              <div className="flex-1 overflow-auto p-1.5 space-y-1">
                {filteredGroups.length === 0 ? (
                  <div className="p-6 text-center text-xs text-text-muted">
                    No layer groups configured.
                  </div>
                ) : (
                  filteredGroups.map((g) => {
                    const active = draft?.id === g.id;
                    return (
                      <button
                        key={g.id}
                        type="button"
                        onClick={() => {
                          setDraft(groupToDraft(g));
                          setSelectedEntity({
                            kind: 'layerGroup',
                            id: g.id,
                            name: g.name,
                            workspaceId: g.workspace_id ?? undefined,
                            workspaceName: g.workspace_name ?? undefined,
                          });
                        }}
                        className={cn(
                          'w-full rounded-md border px-2.5 py-2 text-left transition-colors cursor-pointer',
                          active
                            ? 'border-accent bg-accent-soft/50'
                            : 'border-transparent hover:bg-bg-hover',
                        )}
                      >
                        <div className="flex items-center justify-between gap-1">
                          <span className="text-xs font-semibold text-text-primary truncate">
                            {g.name}
                          </span>
                          <Badge variant="outline" className="text-[9px]">
                            {g.mode}
                          </Badge>
                        </div>
                        <div className="mt-1 flex items-center justify-between text-[11px] text-text-muted">
                          <span>{g.workspace_name ?? 'Global'}</span>
                          <span>{g.items.length} item(s)</span>
                        </div>
                      </button>
                    );
                  })
                )}
              </div>
            </div>
          }
          second={
            draft ? (
              <div className="flex h-full flex-col overflow-hidden">
                <div className="flex items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2.5">
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="text-xs font-semibold text-text-primary truncate">
                      {draft.id ? `Edit Group: ${draft.name}` : 'New Layer Group'}
                    </span>
                    <StatusPill enabled={draft.enabled} />
                    {draft.name && (
                      <CopyInlineButton
                        value={apiClient.ogc.wmsBaseUrl(
                          draft.workspace_id === '__global__'
                            ? undefined
                            : workspaces.find((w) => w.id === draft.workspace_id)?.name,
                        )}
                        label="WMS URL"
                      />
                    )}
                  </div>
                  <div className="flex items-center gap-2">
                    {draft.id && (
                      <Button
                        size="sm"
                        variant="destructive"
                        loading={deleteMutation.isPending}
                        leftIcon={<Trash2 className="h-3.5 w-3.5" />}
                        onClick={() => draft.id && deleteMutation.mutate(draft.id)}
                      >
                        Delete
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="primary"
                      loading={saveMutation.isPending}
                      disabled={!draft.name.trim()}
                      leftIcon={<Save className="h-3.5 w-3.5" />}
                      onClick={() => saveMutation.mutate(draft)}
                    >
                      Save Layer Group
                    </Button>
                  </div>
                </div>

                <div className="flex-1 overflow-auto p-4 space-y-4">
                  {/* Metadata & Mode */}
                  <Card>
                    <CardHeader className="py-2.5">
                      <CardTitle className="text-xs">General & Composition Mode</CardTitle>
                    </CardHeader>
                    <CardContent className="space-y-3">
                      <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                        <div>
                          <FieldLabel required>Group Name</FieldLabel>
                          <Input
                            value={draft.name}
                            placeholder="e.g. basemap_composite"
                            onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                          />
                        </div>
                        <div>
                          <FieldLabel>Workspace Scope</FieldLabel>
                          <Select
                            value={draft.workspace_id}
                            onValueChange={(v) => setDraft({ ...draft, workspace_id: v })}
                            options={[
                              { value: '__global__', label: 'Global (all workspaces)' },
                              ...workspaces.map((w) => ({ value: w.id, label: w.name })),
                            ]}
                          />
                        </div>
                        <div>
                          <FieldLabel>Title</FieldLabel>
                          <Input
                            value={draft.title}
                            placeholder="Human-readable capabilities title"
                            onChange={(e) => setDraft({ ...draft, title: e.target.value })}
                          />
                        </div>
                      </div>

                      <div>
                        <FieldLabel>Abstract</FieldLabel>
                        <Textarea
                          value={draft.abstract_text}
                          onChange={(e) => setDraft({ ...draft, abstract_text: e.target.value })}
                          placeholder="Description exposed in WMS GetCapabilities..."
                        />
                      </div>

                      <div>
                        <FieldLabel>Group Mode (5 Modes)</FieldLabel>
                        <div className="grid grid-cols-1 sm:grid-cols-5 gap-2">
                          {GROUP_MODES.map((m) => (
                            <button
                              key={m.value}
                              type="button"
                              onClick={() => setDraft({ ...draft, mode: m.value })}
                              className={cn(
                                'rounded-md border p-2 text-left transition-colors cursor-pointer',
                                draft.mode === m.value
                                  ? 'border-accent bg-accent-soft/50'
                                  : 'border-border-subtle bg-bg-panel/40 hover:bg-bg-hover',
                              )}
                            >
                              <div className="text-xs font-semibold text-text-primary">{m.label}</div>
                              <div className="mt-0.5 text-[10px] text-text-muted leading-snug">{m.desc}</div>
                            </button>
                          ))}
                        </div>
                      </div>

                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-1">
                        <Switch
                          checked={draft.enabled}
                          onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                          label="Enabled"
                          description="Allow rendering and querying this layer group."
                        />
                        <Switch
                          checked={draft.advertised}
                          onCheckedChange={(v) => setDraft({ ...draft, advertised: v })}
                          label="Advertised"
                          description="List in WMS/WMTS GetCapabilities."
                        />
                      </div>
                    </CardContent>
                  </Card>

                  {/* Ordered Member Layers & Nested Groups (Drag + Up/Down + Style Override) */}
                  <Card>
                    <CardHeader className="py-2.5">
                      <CardTitle className="text-xs">
                        Drawing Order (Bottom → Top) & Style Overrides
                      </CardTitle>
                      <Badge variant="secondary">{draft.items.length} item(s)</Badge>
                    </CardHeader>
                    <CardContent className="space-y-3">
                      <div className="flex flex-wrap items-end gap-2">
                        <div className="w-32">
                          <FieldLabel>Add Kind</FieldLabel>
                          <Select
                            size="sm"
                            value={addKind}
                            onValueChange={(v) => {
                              setAddKind(v as 'LAYER' | 'GROUP');
                              setAddTargetId('');
                            }}
                            options={[
                              { value: 'LAYER', label: 'Layer' },
                              { value: 'GROUP', label: 'Nested Group' },
                            ]}
                          />
                        </div>
                        <div className="flex-1 min-w-[200px]">
                          <FieldLabel>Target {addKind === 'LAYER' ? 'Layer' : 'Layer Group'}</FieldLabel>
                          <Select
                            size="sm"
                            value={addTargetId}
                            onValueChange={setAddTargetId}
                            placeholder={`Select ${addKind === 'LAYER' ? 'layer' : 'group'}...`}
                            options={
                              addKind === 'LAYER'
                                ? layers.map((l) => ({
                                    value: l.id,
                                    label: l.qualified_name,
                                    description: `${l.kind} · ${l.declared_srs}`,
                                  }))
                                : groups
                                    .filter((g) => g.id !== draft.id)
                                    .map((g) => ({
                                      value: g.id,
                                      label: g.name,
                                      description: `${g.mode} · ${g.items.length} items`,
                                    }))
                            }
                          />
                        </div>
                        <Button
                          size="sm"
                          variant="secondary"
                          disabled={!addTargetId}
                          leftIcon={<Plus className="h-3.5 w-3.5" />}
                          onClick={handleAddItem}
                        >
                          Append Item
                        </Button>
                      </div>

                      <div className="rounded-md border border-border-subtle divide-y divide-border-subtle bg-bg-panel/40">
                        {draft.items.length === 0 ? (
                          <div className="p-6 text-center text-xs text-text-muted">
                            Add layers or nested groups above. Drag rows by the handle to change drawing order.
                          </div>
                        ) : (
                          draft.items.map((item, idx) => {
                            const displayName =
                              item.target_name ??
                              (item.target_kind === 'LAYER'
                                ? layerById.get(item.target_id)?.qualified_name
                                : groupById.get(item.target_id)?.name) ??
                              item.target_id;
                            return (
                              <div
                                key={`${item.target_kind}:${item.target_id}:${idx}`}
                                draggable
                                onDragStart={() => setDragIndex(idx)}
                                onDragOver={(e) => e.preventDefault()}
                                onDrop={() => {
                                  if (dragIndex !== null) reorderItems(dragIndex, idx);
                                  setDragIndex(null);
                                }}
                                className={cn(
                                  'flex flex-wrap items-center gap-2 px-2.5 py-2 text-xs',
                                  dragIndex === idx && 'opacity-50 bg-accent-soft',
                                )}
                              >
                                <GripVertical className="h-4 w-4 text-text-muted cursor-grab shrink-0" />
                                <span className="font-mono text-[11px] text-text-muted w-5">
                                  #{idx + 1}
                                </span>
                                <Badge variant={item.target_kind === 'LAYER' ? 'default' : 'info'}>
                                  {item.target_kind}
                                </Badge>
                                <span className="font-mono font-medium text-text-primary flex-1 min-w-[140px] truncate">
                                  {displayName}
                                </span>
                                <div className="w-44">
                                  <Select
                                    size="sm"
                                    value={item.override_style_id ?? '__default__'}
                                    onValueChange={(v) => {
                                      const next = [...draft.items];
                                      next[idx] = {
                                        ...item,
                                        override_style_id: v === '__default__' ? undefined : v,
                                      };
                                      setDraft({ ...draft, items: next });
                                    }}
                                    options={[
                                      { value: '__default__', label: 'Default Layer Style' },
                                      ...styles.map((s) => ({ value: s.id, label: s.name })),
                                    ]}
                                  />
                                </div>
                                <div className="flex items-center gap-0.5">
                                  <Button
                                    size="icon-sm"
                                    variant="ghost"
                                    disabled={idx === 0}
                                    onClick={() => reorderItems(idx, idx - 1)}
                                    title="Move up"
                                  >
                                    <ArrowUp className="h-3 w-3" />
                                  </Button>
                                  <Button
                                    size="icon-sm"
                                    variant="ghost"
                                    disabled={idx === draft.items.length - 1}
                                    onClick={() => reorderItems(idx, idx + 1)}
                                    title="Move down"
                                  >
                                    <ArrowDown className="h-3 w-3" />
                                  </Button>
                                  <Button
                                    size="icon-sm"
                                    variant="ghost"
                                    className="text-status-err"
                                    onClick={() =>
                                      setDraft({
                                        ...draft,
                                        items: draft.items
                                          .filter((_, i) => i !== idx)
                                          .map((it, i) => ({ ...it, sort_order: i })),
                                      })
                                    }
                                    title="Remove"
                                  >
                                    <Trash2 className="h-3 w-3" />
                                  </Button>
                                </div>
                              </div>
                            );
                          })
                        )}
                      </div>
                    </CardContent>
                  </Card>

                  {/* Bounding Box */}
                  <Card>
                    <CardHeader className="py-2.5">
                      <CardTitle className="text-xs">Group Bounding Box</CardTitle>
                      <Button
                        size="xs"
                        variant="secondary"
                        leftIcon={<Calculator className="h-3 w-3" />}
                        onClick={computeUnionBounds}
                      >
                        Compute From Members
                      </Button>
                    </CardHeader>
                    <CardContent className="grid grid-cols-2 md:grid-cols-5 gap-2.5">
                      <div>
                        <FieldLabel>CRS</FieldLabel>
                        <Input
                          inputSize="sm"
                          className="font-mono"
                          value={draft.bounds.crs ?? 'EPSG:4326'}
                          onChange={(e) =>
                            setDraft({ ...draft, bounds: { ...draft.bounds, crs: e.target.value } })
                          }
                        />
                      </div>
                      {(['min_x', 'min_y', 'max_x', 'max_y'] as const).map((field) => (
                        <div key={field}>
                          <FieldLabel>{field.toUpperCase()}</FieldLabel>
                          <Input
                            inputSize="sm"
                            type="number"
                            step="any"
                            className="font-mono tabular-nums"
                            value={draft.bounds[field]}
                            onChange={(e) =>
                              setDraft({
                                ...draft,
                                bounds: { ...draft.bounds, [field]: Number(e.target.value) },
                              })
                            }
                          />
                        </div>
                      ))}
                    </CardContent>
                  </Card>
                </div>
              </div>
            ) : (
              <div className="flex h-full flex-col items-center justify-center p-6 text-center gap-2">
                <Layers className="h-8 w-8 text-text-muted/60" />
                <div className="text-xs font-semibold text-text-primary">Select or Create a Layer Group</div>
                <p className="max-w-md text-xs text-text-muted">
                  Combine multiple vector, raster, or nested groups into unified WMS/WMTS endpoints with custom drawing order and style overrides.
                </p>
                <Button size="sm" variant="primary" onClick={handleCreateNew}>
                  Create Layer Group
                </Button>
              </div>
            )
          }
        />
      </div>
    </div>
  );
}
