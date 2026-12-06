import { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ArrowDown,
  ArrowUp,
  Calculator,
  ExternalLink,
  Eye,
  Folder,
  Globe,
  GripVertical,
  Layers,
  Map as MapIcon,
  Palette,
  Plus,
  RefreshCw,
  Save,
  Search,
  Sparkles,
  Trash2,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type BoundingBox,
  type CreateLayerGroupRequest,
  type Layer,
  type LayerGroup,
  type LayerGroupItem,
  type LayerGroupMode,
} from '@/api';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import { useStudioTr } from '@/pages/studio/studioUtils';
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
  type BadgeVariant,
} from '@/components/ui';
import {
  AdminPageHeader,
  CopyInlineButton,
  FieldLabel,
  RefreshButton,
  StatusPill,
} from './shared';

interface GroupModeMeta {
  value: LayerGroupMode;
  label: string;
  enLabel: string;
  zhLabel: string;
  variant: BadgeVariant;
  enDesc: string;
  zhDesc: string;
}

const GROUP_MODES: GroupModeMeta[] = [
  {
    value: 'SINGLE',
    label: 'SINGLE',
    enLabel: 'Single Composite',
    zhLabel: '单一合成',
    variant: 'default',
    enDesc:
      'Exposed as a single composite layer; member layers are collapsed in GetCapabilities.',
    zhDesc: '对外作为单一复合图层暴露，在能力文档树中折叠隐藏成员图层。',
  },
  {
    value: 'OPAQUE',
    label: 'OPAQUE',
    enLabel: 'Opaque Container',
    zhLabel: '不透明封装',
    variant: 'warning',
    enDesc:
      'Rendered as a single layer; member layers are completely hidden from root WMS GetCapabilities.',
    zhDesc: '作为单一图层渲染，并从根 WMS GetCapabilities 中彻底隐藏成员图层。',
  },
  {
    value: 'NAMED',
    label: 'NAMED',
    enLabel: 'Named Tree',
    zhLabel: '命名透明组',
    variant: 'info',
    enDesc:
      'Named group; both the group itself and each member layer can be rendered and queried individually.',
    zhDesc: '命名图层组；图层组本身与每一个内部成员图层均可独立渲染和查询。',
  },
  {
    value: 'CONTAINER',
    label: 'CONTAINER',
    enLabel: 'Container Tree',
    zhLabel: '目录容器',
    variant: 'secondary',
    enDesc:
      'Logical folder grouping in WMS GetCapabilities only (cannot be rendered directly via GetMap).',
    zhDesc: '仅作 WMS GetCapabilities 逻辑目录树分组（不可直接作为单层 GetMap 渲染）。',
  },
  {
    value: 'EO',
    label: 'EO',
    enLabel: 'Earth Observation',
    zhLabel: '对地观测',
    variant: 'sync',
    enDesc:
      'Earth Observation layer tree binding a primary coverage layer with auxiliary band/mask sub-layers.',
    zhDesc: 'Earth Observation 对地观测图层树，绑定主影像覆盖层与波段/掩膜辅助子层。',
  },
];

const MODE_META_MAP: Record<LayerGroupMode, GroupModeMeta> = {
  SINGLE: GROUP_MODES[0]!,
  OPAQUE: GROUP_MODES[1]!,
  NAMED: GROUP_MODES[2]!,
  CONTAINER: GROUP_MODES[3]!,
  EO: GROUP_MODES[4]!,
};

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

function getLayerGeometryPill(
  layer: Layer | undefined,
  tr: (en: string, zh: string) => string,
): { label: string; variant: BadgeVariant } {
  if (!layer) {
    return { label: 'LAYER', variant: 'outline' };
  }
  if (layer.kind === 'RASTER') {
    return { label: tr('RASTER', '栅格 RASTER'), variant: 'warning' };
  }
  if (layer.kind === 'TILE') {
    return { label: tr('TILE', '瓦片 TILE'), variant: 'sync' };
  }
  const geom = (layer.resource?.schema?.geometry_type ?? '').toLowerCase();
  if (geom.includes('polygon')) {
    return { label: tr('POLYGON', '多边形 POLYGON'), variant: 'default' };
  }
  if (geom.includes('line')) {
    return { label: tr('LINE', '线要素 LINE'), variant: 'info' };
  }
  if (geom.includes('point')) {
    return { label: tr('POINT', '点要素 POINT'), variant: 'info' };
  }
  return { label: tr('VECTOR', '矢量 VECTOR'), variant: 'default' };
}

function formatStackOrderLabel(
  idx: number,
  total: number,
  tr: (en: string, zh: string) => string,
): string {
  const num = String(idx + 1).padStart(2, '0');
  if (total <= 1) return `${num} · ${tr('Bottom', '底层')}`;
  if (idx === 0) return `${num} · ${tr('Bottom', '底层')}`;
  if (idx === total - 1) return `${num} · ${tr('Top', '顶层')}`;
  return `${num} · ${tr(`Layer ${idx + 1}`, `第${idx + 1}层`)}`;
}

function formatCoord(n: number): string {
  if (!Number.isFinite(n)) return '—';
  return Math.abs(n) >= 1000 ? n.toFixed(1) : n.toFixed(4);
}

function isValidBbox(bb?: BoundingBox | null): bb is BoundingBox {
  if (!bb) return false;
  return (
    Number.isFinite(bb.min_x) &&
    Number.isFinite(bb.min_y) &&
    Number.isFinite(bb.max_x) &&
    Number.isFinite(bb.max_y) &&
    bb.max_x > bb.min_x &&
    bb.max_y > bb.min_y
  );
}

export function LayerGroupsPage() {
  const tr = useStudioTr();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const selectedEntity = useWorkbenchStore((s) => s.selectedEntity);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);

  const [search, setSearch] = useState('');
  const [modeFilter, setModeFilter] = useState<'ALL' | LayerGroupMode>('ALL');
  const [draft, setDraft] = useState<GroupDraft | null>(null);
  const [addKind, setAddKind] = useState<'LAYER' | 'GROUP'>('LAYER');
  const [addTargetId, setAddTargetId] = useState<string>('');
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [dragOverIndex, setDragOverIndex] = useState<number | null>(null);
  const [previewSource, setPreviewSource] = useState<'draft' | 'published'>('draft');
  const [previewNonce, setPreviewNonce] = useState(0);
  const [previewImgState, setPreviewImgState] = useState<'loading' | 'loaded' | 'error'>('loading');
  const autoSelectedRef = useRef(false);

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
  const styleById = useMemo(() => new Map(styles.map((s) => [s.id, s])), [styles]);
  const workspaceById = useMemo(() => new Map(workspaces.map((w) => [w.id, w])), [workspaces]);

  // Select first group or workbench-selected group once on initial data load
  useEffect(() => {
    if (autoSelectedRef.current || draft || groups.length === 0) return;
    const matched =
      selectedEntity?.kind === 'layerGroup'
        ? groups.find((g) => g.id === selectedEntity.id)
        : undefined;
    const initial = matched ?? groups[0];
    if (initial) {
      autoSelectedRef.current = true;
      setDraft(groupToDraft(initial));
    }
  }, [draft, groups, selectedEntity]);

  const invalidate = () => {
    void queryClient.invalidateQueries({
      queryKey: ['instance', activeInstanceId, 'layer-groups'],
    });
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
      toast.success(tr('Layer group saved', '图层组已保存'), saved.name);
      invalidate();
      setDraft(groupToDraft(saved));
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => apiClient.layerGroups.delete(id),
    onSuccess: () => {
      toast.success(tr('Layer group deleted', '图层组已删除'));
      invalidate();
      setDraft(null);
    },
  });

  const filteredGroups = useMemo(() => {
    const q = search.trim().toLowerCase();
    return groups.filter((g) => {
      if (modeFilter !== 'ALL' && g.mode !== modeFilter) return false;
      if (!q) return true;
      return (
        g.name.toLowerCase().includes(q) ||
        (g.title ?? '').toLowerCase().includes(q) ||
        g.mode.toLowerCase().includes(q) ||
        (g.workspace_name ?? '').toLowerCase().includes(q)
      );
    });
  }, [groups, search, modeFilter]);

  const handleCreateNew = () => {
    autoSelectedRef.current = true;
    setPreviewSource('draft');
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
      toast.error(
        tr('Circular nesting not allowed', '禁止循环嵌套'),
        tr('A layer group cannot nest itself as a member.', '图层组不能将自身作为子成员嵌套。'),
      );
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
      toast.warning(
        tr('No member bounds available', '暂无可用成员边界'),
        tr('Ensure member layers have computed spatial bounds first.', '请先确保成员图层已计算空间边界范围。'),
      );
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
    toast.success(
      tr('Union bounds computed', '已自动计算联合边界范围'),
      tr(
        `Merged spatial extents from ${bboxes.length} member${bboxes.length === 1 ? '' : 's'}`,
        `合并了 ${bboxes.length} 个成员的空间范围`,
      ),
    );
  };

  const activeWorkspaceName = useMemo(() => {
    if (!draft || draft.workspace_id === '__global__') return undefined;
    return workspaceById.get(draft.workspace_id)?.name;
  }, [draft, workspaceById]);

  const memberBoundsReadyCount = useMemo(() => {
    if (!draft) return 0;
    let count = 0;
    for (const item of draft.items) {
      if (item.target_kind === 'LAYER') {
        const ly = layerById.get(item.target_id);
        if (isValidBbox(ly?.latlon_bbox ?? ly?.native_bbox)) count += 1;
      } else {
        const grp = groupById.get(item.target_id);
        if (isValidBbox(grp?.bounds)) count += 1;
      }
    }
    return count;
  }, [draft, layerById, groupById]);

  // Build real-time WMS composite preview parameters & URL
  const compositePreview = useMemo(() => {
    if (!draft) return null;
    const bb = isValidBbox(draft.bounds) ? draft.bounds : DEFAULT_BBOX;
    const crs = draft.bounds.crs?.trim() || 'EPSG:4326';
    const bboxStr = `${bb.min_x},${bb.min_y},${bb.max_x},${bb.max_y}`;

    const usePublished =
      previewSource === 'published' &&
      Boolean(draft.id && draft.name.trim()) &&
      draft.mode !== 'CONTAINER';

    if (usePublished) {
      const qualifiedGroup = activeWorkspaceName
        ? `${activeWorkspaceName}:${draft.name.trim()}`
        : draft.name.trim();
      const base = apiClient.ogc.wmsGetMapUrl({
        layers: qualifiedGroup,
        styles: '',
        bbox: bboxStr,
        width: 560,
        height: 420,
        crs,
        format: 'image/png',
        transparent: true,
        version: '1.1.1',
        workspace: activeWorkspaceName,
      });
      return {
        layersParam: qualifiedGroup,
        stylesParam: '',
        crs,
        bboxStr,
        url: previewNonce > 0 ? `${base}&_r=${previewNonce}` : base,
        modeLabel: tr('Published Group', '已发布组端点'),
      };
    }

    const layerTokens: string[] = [];
    const styleTokens: string[] = [];
    for (const item of draft.items) {
      const layerName =
        item.target_kind === 'LAYER'
          ? layerById.get(item.target_id)?.qualified_name ?? item.target_name ?? item.target_id
          : groupById.get(item.target_id)?.name ?? item.target_name ?? item.target_id;
      const overrideStyleName = item.override_style_id
        ? styleById.get(item.override_style_id)?.name ?? item.override_style_name ?? ''
        : '';
      layerTokens.push(layerName);
      styleTokens.push(overrideStyleName);
    }

    if (layerTokens.length === 0) {
      return {
        layersParam: '',
        stylesParam: '',
        crs,
        bboxStr,
        url: '',
        modeLabel: tr('Live Draft Composite', '草稿实时合成'),
      };
    }

    const layersParam = layerTokens.join(',');
    const stylesParam = styleTokens.join(',');
    const base = apiClient.ogc.wmsGetMapUrl({
      layers: layersParam,
      styles: stylesParam,
      bbox: bboxStr,
      width: 560,
      height: 420,
      crs,
      format: 'image/png',
      transparent: true,
      version: '1.1.1',
      workspace: activeWorkspaceName,
    });
    return {
      layersParam,
      stylesParam,
      crs,
      bboxStr,
      url: previewNonce > 0 ? `${base}&_r=${previewNonce}` : base,
      modeLabel: tr('Live Draft Composite', '草稿实时合成'),
    };
  }, [draft, previewSource, previewNonce, activeWorkspaceName, layerById, groupById, styleById, tr]);

  useEffect(() => {
    if (compositePreview?.url) {
      setPreviewImgState('loading');
    }
  }, [compositePreview?.url]);

  const activeModeMeta = draft ? MODE_META_MAP[draft.mode] : null;
  const groupWmsBaseUrl = apiClient.ogc.wmsBaseUrl(activeWorkspaceName);

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title={tr('Layer Group Composer', '图层组可视化编排')}
        subtitle={tr(
          'Compose vector, raster, or nested groups into a unified service with drag-and-drop stacking, per-layer style overrides, and live WMS preview.',
          '将多个矢量、栅格或子图层组打包为一个复合服务，支持拖拽调整叠放顺序、覆盖单个图层样式并实时预览合成效果。',
        )}
        icon={<Layers className="h-5 w-5" />}
        badge={
          <Badge variant="secondary" className="tabular-nums">
            {tr(
              `${groups.length} ${groups.length === 1 ? 'group' : 'groups'}`,
              `${groups.length} 个图层组`,
            )}
          </Badge>
        }
        actions={
          <>
            <RefreshButton
              loading={groupsQuery.isFetching}
              onClick={invalidate}
              label={tr('Refresh', '刷新')}
            />
            <Button
              size="md"
              variant="primary"
              leftIcon={<Plus className="h-4 w-4" />}
              onClick={handleCreateNew}
            >
              {tr('New Layer Group', '新建图层组')}
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          defaultSize={292}
          minSize={244}
          maxSize={400}
          first={
            /* COLUMN 1: Left Layer Groups List */
            <div className="flex h-full flex-col border-r border-border-subtle bg-bg-panel/60">
              <div className="p-4 space-y-3 border-b border-border-subtle bg-bg-surface/60">
                <Input
                  leftIcon={<Search className="h-4 w-4" />}
                  placeholder={tr('Search layer groups by name or mode...', '搜索图层组名称、模式...')}
                  value={search}
                  clearable
                  onClear={() => setSearch('')}
                  onChange={(e) => setSearch(e.target.value)}
                />
                <div className="flex flex-wrap gap-1.5">
                  <button
                    type="button"
                    onClick={() => setModeFilter('ALL')}
                    className={cn(
                      'rounded-full border px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                      modeFilter === 'ALL'
                        ? 'border-accent bg-accent-soft text-accent'
                        : 'border-border-subtle bg-bg-surface text-text-muted hover:text-text-primary',
                    )}
                  >
                    {tr(`All (${groups.length})`, `全部 (${groups.length})`)}
                  </button>
                  {GROUP_MODES.map((m) => (
                    <button
                      key={m.value}
                      type="button"
                      onClick={() => setModeFilter(m.value)}
                      className={cn(
                        'rounded-full border px-2.5 py-1 text-xs font-mono font-medium transition-colors cursor-pointer',
                        modeFilter === m.value
                          ? 'border-accent bg-accent-soft text-accent'
                          : 'border-border-subtle bg-bg-surface text-text-muted hover:text-text-primary',
                      )}
                    >
                      {m.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="flex-1 overflow-auto p-3 space-y-2">
                {filteredGroups.length === 0 ? (
                  <div className="flex flex-col items-center justify-center gap-3 p-8 text-center">
                    <div className="flex h-12 w-12 items-center justify-center rounded-xl bg-accent-soft text-accent border border-accent/25">
                      <Layers className="h-6 w-6" />
                    </div>
                    <div className="text-sm font-semibold text-text-primary">
                      {groups.length === 0
                        ? tr('No layer groups yet', '还没有图层组')
                        : tr('No matching layer groups', '暂无匹配的图层组')}
                    </div>
                    <p className="text-xs text-text-secondary leading-relaxed">
                      {groups.length === 0
                        ? tr(
                            'Combine basemaps and thematic layers into a single composite service.',
                            '把多个底图与专题图层组合成一套统一服务。',
                          )
                        : tr(
                            'Try clearing the search query or switching the mode filter.',
                            '试试清空筛选词或切换模式分类。',
                          )}
                    </p>
                    <Button size="sm" variant="primary" onClick={handleCreateNew}>
                      {tr('New Layer Group', '新建图层组')}
                    </Button>
                  </div>
                ) : (
                  filteredGroups.map((g) => {
                    const active = draft?.id === g.id;
                    const modeMeta = MODE_META_MAP[g.mode];
                    return (
                      <button
                        key={g.id}
                        type="button"
                        onClick={() => {
                          autoSelectedRef.current = true;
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
                          'w-full rounded-xl border px-3.5 py-3 text-left transition-all cursor-pointer',
                          active
                            ? 'border-accent/60 bg-accent-soft/60 shadow-xs'
                            : 'border-transparent bg-bg-surface/60 hover:bg-bg-hover/80 hover:border-border-subtle',
                        )}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex items-center gap-2 min-w-0">
                            <span
                              title={g.enabled ? tr('Enabled', '已启用') : tr('Disabled', '已停用')}
                              className={cn(
                                'h-2 w-2 rounded-full shrink-0',
                                g.enabled
                                  ? 'bg-status-ok ring-2 ring-status-ok-soft'
                                  : 'bg-text-subtle/70',
                              )}
                            />
                            <span
                              className={cn(
                                'text-sm font-semibold truncate',
                                active ? 'text-accent' : 'text-text-primary',
                              )}
                            >
                              {g.name}
                            </span>
                          </div>
                          <Badge
                            variant={modeMeta.variant}
                            className="font-mono shrink-0"
                          >
                            {g.mode}
                          </Badge>
                        </div>

                        <div className="mt-2 flex items-center justify-between gap-2 text-xs text-text-muted">
                          <span className="truncate flex items-center gap-1.5">
                            <Folder className="h-3.5 w-3.5 text-text-subtle shrink-0" />
                            {g.workspace_name ?? tr('Global', '全局作用域')}
                          </span>
                          <Badge variant="secondary" className="tabular-nums shrink-0">
                            {tr(
                              `${g.items.length} ${g.items.length === 1 ? 'layer' : 'layers'}`,
                              `${g.items.length} 图层`,
                            )}
                          </Badge>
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
              <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
                {/* Editor Top Bar */}
                <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle bg-bg-surface px-6 py-3.5">
                  <div className="flex items-center gap-2.5 min-w-0 flex-wrap">
                    <span className="text-base font-semibold text-text-primary truncate">
                      {draft.id ? draft.name : tr('New Layer Group', '新建图层组')}
                    </span>
                    {activeModeMeta && (
                      <Badge variant={activeModeMeta.variant} className="font-mono">
                        {activeModeMeta.label} · {tr(activeModeMeta.enLabel, activeModeMeta.zhLabel)}
                      </Badge>
                    )}
                    <StatusPill
                      enabled={draft.enabled}
                      trueLabel={tr('Enabled', '已启用')}
                      falseLabel={tr('Disabled', '已停用')}
                    />
                    {draft.name && (
                      <CopyInlineButton
                        value={groupWmsBaseUrl}
                        label={tr('Copy WMS URL', '复制 WMS URL')}
                      />
                    )}
                  </div>

                  <div className="flex items-center gap-2 shrink-0">
                    {draft.id && draft.name && draft.mode !== 'CONTAINER' && (
                      <Button
                        size="md"
                        variant="outline"
                        leftIcon={<MapIcon className="h-4 w-4" />}
                        onClick={() => {
                          const target = activeWorkspaceName
                            ? `${activeWorkspaceName}:${draft.name}`
                            : draft.name;
                          navigate(`/map?layer=${encodeURIComponent(target)}`);
                        }}
                      >
                        {tr('Map Preview', '全屏地图预览')}
                      </Button>
                    )}
                    {draft.id && (
                      <Button
                        size="md"
                        variant="destructive"
                        loading={deleteMutation.isPending}
                        leftIcon={<Trash2 className="h-4 w-4" />}
                        onClick={() => draft.id && deleteMutation.mutate(draft.id)}
                      >
                        {tr('Delete', '删除')}
                      </Button>
                    )}
                    <Button
                      size="md"
                      variant="primary"
                      loading={saveMutation.isPending}
                      disabled={!draft.name.trim()}
                      leftIcon={<Save className="h-4 w-4" />}
                      onClick={() => saveMutation.mutate(draft)}
                    >
                      {tr('Save Group', '保存图层组')}
                    </Button>
                  </div>
                </div>

                {/* Inner Split: Column 2 (Center Orchestrator) + Column 3 (Right Live Composite Preview) */}
                <div className="flex-1 overflow-hidden">
                  <SplitPane
                    direction="horizontal"
                    primary="second"
                    defaultSize={344}
                    minSize={280}
                    maxSize={520}
                    first={
                      /* COLUMN 2: Center Mode Capsules + Draggable Stack Cards + Union BBox + Metadata */
                      <div className="h-full overflow-auto p-6 space-y-6">
                        {/* 1. Mode Switcher Capsule Group (5 Modes) */}
                        <Card>
                          <CardHeader>
                            <CardTitle className="flex items-center gap-2">
                              <Sparkles className="h-4 w-4 text-accent" />
                              {tr('Layer Group Mode (5 Modes)', '图层组合成模式 (5 Modes)')}
                            </CardTitle>
                            {activeModeMeta && (
                              <Badge variant={activeModeMeta.variant} className="font-mono">
                                {activeModeMeta.label}
                              </Badge>
                            )}
                          </CardHeader>
                          <CardContent className="p-5 space-y-4">
                            <div className="flex flex-wrap gap-2 rounded-xl border border-border-subtle bg-bg-panel/70 p-2">
                              {GROUP_MODES.map((m) => {
                                const isActive = draft.mode === m.value;
                                return (
                                  <button
                                    key={m.value}
                                    type="button"
                                    onClick={() => setDraft({ ...draft, mode: m.value })}
                                    className={cn(
                                      'flex-1 min-w-[110px] rounded-lg border px-3.5 py-2.5 text-left transition-all cursor-pointer',
                                      isActive
                                        ? 'border-accent bg-bg-surface shadow-xs ring-1 ring-accent/30'
                                        : 'border-transparent bg-transparent hover:bg-bg-hover/70',
                                    )}
                                  >
                                    <div className="flex items-center justify-between gap-1">
                                      <span
                                        className={cn(
                                          'font-mono text-sm font-semibold',
                                          isActive ? 'text-accent' : 'text-text-primary',
                                        )}
                                      >
                                        {m.label}
                                      </span>
                                      {isActive && (
                                        <span className="h-2 w-2 rounded-full bg-accent shrink-0" />
                                      )}
                                    </div>
                                    <div className="mt-1 text-xs text-text-muted truncate">
                                      {tr(m.enLabel, m.zhLabel)}
                                    </div>
                                  </button>
                                );
                              })}
                            </div>

                            {activeModeMeta && (
                              <div className="rounded-xl border border-border-subtle bg-bg-panel/40 px-4 py-3 text-sm text-text-secondary leading-relaxed">
                                <span className="font-mono font-semibold text-accent mr-1.5">
                                  {activeModeMeta.label}:
                                </span>
                                {tr(activeModeMeta.enDesc, activeModeMeta.zhDesc)}
                              </div>
                            )}
                          </CardContent>
                        </Card>

                        {/* 2. Draggable Stack Order Cards (Bottom -> Top) & Style Overrides */}
                        <Card>
                          <CardHeader>
                            <div className="flex items-center gap-2">
                              <Layers className="h-4 w-4 text-accent" />
                              <CardTitle>
                                {tr(
                                  'Layer Stack Order (01 Bottom → Top) & Style Overrides',
                                  '拖拽叠放顺序编排（01 底层 → 顶层）与样式覆盖',
                                )}
                              </CardTitle>
                            </div>
                            <Badge variant="secondary" className="tabular-nums">
                              {tr(
                                `${draft.items.length} ${draft.items.length === 1 ? 'member' : 'members'}`,
                                `${draft.items.length} 项成员`,
                              )}
                            </Badge>
                          </CardHeader>
                          <CardContent className="p-5 space-y-4">
                            {/* Append Member Toolbar */}
                            <div className="flex flex-wrap items-end gap-3 rounded-xl border border-border-subtle bg-bg-panel/50 p-4">
                              <div className="w-36">
                                <FieldLabel>{tr('Member Type', '成员类型')}</FieldLabel>
                                <Select
                                  value={addKind}
                                  onValueChange={(v) => {
                                    setAddKind(v as 'LAYER' | 'GROUP');
                                    setAddTargetId('');
                                  }}
                                  options={[
                                    { value: 'LAYER', label: tr('Layer', '图层 Layer') },
                                    { value: 'GROUP', label: tr('Nested Group', '嵌套组 Group') },
                                  ]}
                                />
                              </div>
                              <div className="flex-1 min-w-[220px]">
                                <FieldLabel>
                                  {addKind === 'LAYER'
                                    ? tr('Target Layer', '选择目标图层')
                                    : tr('Target Nested Group', '选择目标嵌套图层组')}
                                </FieldLabel>
                                <Select
                                  value={addTargetId}
                                  onValueChange={setAddTargetId}
                                  placeholder={
                                    addKind === 'LAYER'
                                      ? tr('Select a layer to append...', '请选择要追加的图层...')
                                      : tr('Select a layer group to append...', '请选择要追加的图层组...')
                                  }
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
                                            description: `${g.mode} · ${tr(
                                              `${g.items.length} ${g.items.length === 1 ? 'layer' : 'layers'}`,
                                              `${g.items.length} 图层`,
                                            )}`,
                                          }))
                                  }
                                />
                              </div>
                              <Button
                                size="md"
                                variant="secondary"
                                disabled={!addTargetId}
                                leftIcon={<Plus className="h-4 w-4" />}
                                onClick={handleAddItem}
                              >
                                {tr('Append to Stack', '追加至叠放栈')}
                              </Button>
                            </div>

                            {/* Draggable Cards */}
                            <div className="space-y-3">
                              {draft.items.length === 0 ? (
                                <div className="rounded-xl border border-dashed border-border-default bg-bg-panel/40 p-10 text-center space-y-2">
                                  <Layers className="h-7 w-7 text-text-subtle mx-auto" />
                                  <div className="text-sm font-semibold text-text-primary">
                                    {tr('No layers in stack yet', '叠放栈暂无成员图层')}
                                  </div>
                                  <p className="text-xs text-text-secondary max-w-md mx-auto leading-relaxed">
                                    {tr(
                                      'Select a vector/raster layer or nested group above and append it. Drag cards by the handle to reorder stacking.',
                                      '从上方下拉框选择矢量/栅格图层或嵌套图层组并追加，拖动卡片手柄即可实时调整上下覆盖顺序。',
                                    )}
                                  </p>
                                </div>
                              ) : (
                                draft.items.map((item, idx) => {
                                  const targetLayer =
                                    item.target_kind === 'LAYER'
                                      ? layerById.get(item.target_id)
                                      : undefined;
                                  const targetGroup =
                                    item.target_kind === 'GROUP'
                                      ? groupById.get(item.target_id)
                                      : undefined;
                                  const displayName =
                                    item.target_name ??
                                    targetLayer?.qualified_name ??
                                    targetGroup?.name ??
                                    item.target_id;
                                  const geomPill =
                                    item.target_kind === 'LAYER'
                                      ? getLayerGeometryPill(targetLayer, tr)
                                      : {
                                          label: tr(
                                            `Group ${targetGroup?.mode ?? 'GROUP'}`,
                                            `嵌套组 ${targetGroup?.mode ?? 'GROUP'}`,
                                          ),
                                          variant: 'sync' as BadgeVariant,
                                        };
                                  const overrideStyleName = item.override_style_id
                                    ? styleById.get(item.override_style_id)?.name ??
                                      item.override_style_name ??
                                      item.override_style_id
                                    : null;
                                  const isDragging = dragIndex === idx;
                                  const isDragOver = dragOverIndex === idx && dragIndex !== idx;

                                  return (
                                    <div
                                      key={`${item.target_kind}:${item.target_id}:${idx}`}
                                      draggable
                                      onDragStart={() => setDragIndex(idx)}
                                      onDragOver={(e) => {
                                        e.preventDefault();
                                        if (dragOverIndex !== idx) setDragOverIndex(idx);
                                      }}
                                      onDragLeave={() => {
                                        if (dragOverIndex === idx) setDragOverIndex(null);
                                      }}
                                      onDrop={() => {
                                        if (dragIndex !== null) reorderItems(dragIndex, idx);
                                        setDragIndex(null);
                                        setDragOverIndex(null);
                                      }}
                                      onDragEnd={() => {
                                        setDragIndex(null);
                                        setDragOverIndex(null);
                                      }}
                                      className={cn(
                                        'group rounded-xl border bg-bg-surface px-4 py-3.5 transition-all',
                                        isDragging
                                          ? 'opacity-50 border-accent bg-accent-soft/40'
                                          : isDragOver
                                            ? 'border-accent ring-2 ring-accent/25 bg-accent-soft/30'
                                            : 'border-border-subtle hover:border-border-default hover:bg-bg-hover/40',
                                      )}
                                    >
                                      <div className="flex flex-wrap items-center gap-2.5">
                                        <GripVertical className="h-4 w-4 text-text-muted cursor-grab active:cursor-grabbing shrink-0" />

                                        {/* Order Index Pill */}
                                        <Badge
                                          variant={
                                            idx === 0
                                              ? 'default'
                                              : idx === draft.items.length - 1
                                                ? 'info'
                                                : 'secondary'
                                          }
                                          className="font-mono shrink-0 tabular-nums"
                                        >
                                          {formatStackOrderLabel(idx, draft.items.length, tr)}
                                        </Badge>

                                        {/* Layer/Group Name */}
                                        <div className="min-w-[150px] flex-1">
                                          <div className="flex items-center gap-2 flex-wrap">
                                            <span className="font-mono text-sm font-semibold text-text-primary truncate">
                                              {displayName}
                                            </span>
                                            {/* Geometry / Raster / Nested Group Pill */}
                                            <Badge variant={geomPill.variant}>
                                              {geomPill.label}
                                            </Badge>
                                            {targetLayer?.declared_srs && (
                                              <span className="font-mono text-xs text-text-subtle">
                                                {targetLayer.declared_srs}
                                              </span>
                                            )}
                                          </div>
                                          <div className="mt-1.5 flex items-center gap-2 flex-wrap">
                                            <Palette className="h-3.5 w-3.5 text-text-subtle shrink-0" />
                                            {overrideStyleName ? (
                                              <Badge variant="default" className="font-mono">
                                                {tr('Style Override', '覆盖样式')}: {overrideStyleName}
                                              </Badge>
                                            ) : (
                                              <Badge variant="outline" className="text-text-muted">
                                                {tr('Default Style', '默认样式')}
                                                {targetLayer?.default_style_name
                                                  ? ` (${targetLayer.default_style_name})`
                                                  : ''}
                                              </Badge>
                                            )}
                                          </div>
                                        </div>

                                        {/* Style Override Selector */}
                                        <div className="w-48 shrink-0">
                                          <Select
                                            size="sm"
                                            value={item.override_style_id ?? '__default__'}
                                            onValueChange={(v) => {
                                              const next = [...draft.items];
                                              next[idx] = {
                                                ...item,
                                                override_style_id:
                                                  v === '__default__' ? undefined : v,
                                              };
                                              setDraft({ ...draft, items: next });
                                            }}
                                            options={[
                                              {
                                                value: '__default__',
                                                label: tr('Use Default Style', '使用默认样式'),
                                              },
                                              ...styles.map((s) => ({
                                                value: s.id,
                                                label: s.name,
                                                description: s.source_format,
                                              })),
                                            ]}
                                          />
                                        </div>

                                        {/* Up / Down / Remove */}
                                        <div className="flex items-center gap-1 shrink-0">
                                          <Button
                                            size="icon-sm"
                                            variant="ghost"
                                            disabled={idx === 0}
                                            onClick={() => reorderItems(idx, idx - 1)}
                                            title={tr('Move toward bottom', '下移至更底层')}
                                          >
                                            <ArrowUp className="h-4 w-4" />
                                          </Button>
                                          <Button
                                            size="icon-sm"
                                            variant="ghost"
                                            disabled={idx === draft.items.length - 1}
                                            onClick={() => reorderItems(idx, idx + 1)}
                                            title={tr('Move toward top', '上移至更顶层')}
                                          >
                                            <ArrowDown className="h-4 w-4" />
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
                                            title={tr('Remove from stack', '从叠放栈移除')}
                                          >
                                            <Trash2 className="h-4 w-4" />
                                          </Button>
                                        </div>
                                      </div>
                                    </div>
                                  );
                                })
                              )}
                            </div>
                          </CardContent>
                        </Card>

                        {/* 3. Union Bounding Box Auto-Compute Strip */}
                        <Card>
                          <CardHeader>
                            <div className="flex items-center gap-2.5 flex-wrap">
                              <Globe className="h-4 w-4 text-accent" />
                              <CardTitle>
                                {tr('Union Bounding Box', '联合边界范围自动计算条 (Union BBox)')}
                              </CardTitle>
                              <Badge variant="outline" className="tabular-nums">
                                {tr(
                                  `Ready Extents ${memberBoundsReadyCount}/${draft.items.length}`,
                                  `有效成员范围 ${memberBoundsReadyCount}/${draft.items.length}`,
                                )}
                              </Badge>
                            </div>
                            <Button
                              size="sm"
                              variant="primary"
                              leftIcon={<Calculator className="h-3.5 w-3.5" />}
                              onClick={computeUnionBounds}
                            >
                              {tr('Compute Union BBox', '自动计算联合范围')}
                            </Button>
                          </CardHeader>
                          <CardContent className="p-5 space-y-3">
                            <div className="grid grid-cols-2 sm:grid-cols-5 gap-3.5">
                              <div>
                                <FieldLabel>CRS</FieldLabel>
                                <Input
                                  className="font-mono"
                                  value={draft.bounds.crs ?? 'EPSG:4326'}
                                  onChange={(e) =>
                                    setDraft({
                                      ...draft,
                                      bounds: { ...draft.bounds, crs: e.target.value },
                                    })
                                  }
                                />
                              </div>
                              {(['min_x', 'min_y', 'max_x', 'max_y'] as const).map((field) => (
                                <div key={field}>
                                  <FieldLabel>{field.toUpperCase()}</FieldLabel>
                                  <Input
                                    type="number"
                                    step="any"
                                    className="font-mono tabular-nums"
                                    value={draft.bounds[field]}
                                    onChange={(e) =>
                                      setDraft({
                                        ...draft,
                                        bounds: {
                                          ...draft.bounds,
                                          [field]: Number(e.target.value),
                                        },
                                      })
                                    }
                                  />
                                </div>
                              ))}
                            </div>
                          </CardContent>
                        </Card>

                        {/* 4. General Metadata & Publishing Switches */}
                        <Card>
                          <CardHeader>
                            <CardTitle>{tr('Metadata & Capabilities', '基础信息与能力宣告')}</CardTitle>
                          </CardHeader>
                          <CardContent className="p-5 space-y-5">
                            <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                              <div>
                                <FieldLabel required>
                                  {tr('Group Name', '图层组名称 (Group Name)')}
                                </FieldLabel>
                                <Input
                                  className="font-mono"
                                  value={draft.name}
                                  placeholder={tr('e.g. basemap_composite', '例如：basemap_composite')}
                                  onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                                />
                              </div>
                              <div>
                                <FieldLabel>{tr('Workspace Scope', '工作区作用域')}</FieldLabel>
                                <Select
                                  value={draft.workspace_id}
                                  onValueChange={(v) => setDraft({ ...draft, workspace_id: v })}
                                  options={[
                                    {
                                      value: '__global__',
                                      label: tr('Global (All Workspaces)', '全局（跨工作区可见）'),
                                    },
                                    ...workspaces.map((w) => ({ value: w.id, label: w.name })),
                                  ]}
                                />
                              </div>
                              <div>
                                <FieldLabel>{tr('Capabilities Title', 'Capabilities 标题')}</FieldLabel>
                                <Input
                                  value={draft.title}
                                  placeholder={tr('Human-readable display title', '人类可读的图层组展示标题')}
                                  onChange={(e) => setDraft({ ...draft, title: e.target.value })}
                                />
                              </div>
                            </div>

                            <div>
                              <FieldLabel>{tr('Abstract', '图层组摘要 (Abstract)')}</FieldLabel>
                              <Textarea
                                value={draft.abstract_text}
                                onChange={(e) =>
                                  setDraft({ ...draft, abstract_text: e.target.value })
                                }
                                placeholder={tr(
                                  'Description published in WMS / WMTS GetCapabilities...',
                                  '发布至 WMS / WMTS GetCapabilities 的组描述信息...',
                                )}
                              />
                            </div>

                            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                              <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-4">
                                <Switch
                                  checked={draft.enabled}
                                  onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                                  label={tr('Enabled', '启用图层组 (Enabled)')}
                                  description={tr(
                                    'Allow rendering and querying this layer group via WMS / WMTS.',
                                    '允许通过 WMS / WMTS 请求渲染和查询此图层组。',
                                  )}
                                />
                              </div>
                              <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-4">
                                <Switch
                                  checked={draft.advertised}
                                  onCheckedChange={(v) => setDraft({ ...draft, advertised: v })}
                                  label={tr('Advertised', '公开宣告 (Advertised)')}
                                  description={tr(
                                    'Expose this layer group in WMS / WMTS GetCapabilities documents.',
                                    '在 WMS / WMTS GetCapabilities 清单中暴露此图层组。',
                                  )}
                                />
                              </div>
                            </div>
                          </CardContent>
                        </Card>
                      </div>
                    }
                    second={
                      /* COLUMN 3: Right Live Composite Preview (.gs-map-backdrop) */
                      <div className="flex h-full flex-col overflow-auto border-l border-border-subtle bg-bg-panel/60 p-5 space-y-5">
                        <Card className="overflow-hidden">
                          <CardHeader className="flex-wrap gap-2">
                            <div className="flex items-center gap-2 min-w-0">
                              <Eye className="h-4 w-4 text-accent shrink-0" />
                              <CardTitle className="truncate">
                                {tr('Live Composite Preview', '实时合成预览')}
                              </CardTitle>
                            </div>
                            <div className="flex items-center gap-1.5 shrink-0 ml-auto">
                              <Button
                                size="icon-sm"
                                variant="ghost"
                                title={tr('Reload WMS composite render', '重新请求 WMS 合成渲染')}
                                onClick={() => setPreviewNonce((n) => n + 1)}
                              >
                                <RefreshCw
                                  className={cn(
                                    'h-4 w-4',
                                    previewImgState === 'loading' &&
                                      Boolean(compositePreview?.url) &&
                                      'animate-spin',
                                  )}
                                />
                              </Button>
                              {draft.id && draft.name && draft.mode !== 'CONTAINER' && (
                                <Button
                                  size="icon-sm"
                                  variant="ghost"
                                  title={tr('Open in full-screen Map Studio', '在全屏地图工作台中打开')}
                                  onClick={() => {
                                    const target = activeWorkspaceName
                                      ? `${activeWorkspaceName}:${draft.name}`
                                      : draft.name;
                                    navigate(`/map?layer=${encodeURIComponent(target)}`);
                                  }}
                                >
                                  <ExternalLink className="h-4 w-4" />
                                </Button>
                              )}
                            </div>
                          </CardHeader>

                          <CardContent className="p-4 space-y-3.5">
                            {/* Preview Source Mode Toggle */}
                            <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-1">
                              <button
                                type="button"
                                onClick={() => setPreviewSource('draft')}
                                className={cn(
                                  'flex-1 rounded-md px-2.5 py-1.5 text-xs font-medium transition-colors cursor-pointer',
                                  previewSource === 'draft'
                                    ? 'bg-bg-surface text-text-primary shadow-xs'
                                    : 'text-text-muted hover:text-text-primary',
                                )}
                              >
                                {tr('Live Draft', '草稿实时合成')}
                              </button>
                              <button
                                type="button"
                                disabled={!draft.id || draft.mode === 'CONTAINER'}
                                onClick={() => setPreviewSource('published')}
                                className={cn(
                                  'flex-1 rounded-md px-2.5 py-1.5 text-xs font-medium transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed',
                                  previewSource === 'published'
                                    ? 'bg-bg-surface text-text-primary shadow-xs'
                                    : 'text-text-muted hover:text-text-primary',
                                )}
                              >
                                {tr('Published Group', '已发布组端点')}
                              </button>
                            </div>

                            {draft.mode === 'CONTAINER' && (
                              <div className="rounded-lg border border-status-warn/35 bg-status-warn-soft px-3 py-2 text-xs text-status-warn">
                                {tr(
                                  'CONTAINER mode is a logical folder only; previewing via member layer draft composite.',
                                  'CONTAINER 模式仅作目录分组，已自动使用成员图层列表进行草稿合成预览。',
                                )}
                              </div>
                            )}

                            {/* Live Composite Map Viewport (.gs-map-backdrop) */}
                            <div className="gs-map-backdrop relative aspect-[4/3] w-full overflow-hidden rounded-xl border border-border-subtle flex items-center justify-center">
                              {!compositePreview?.url ? (
                                <div className="flex flex-col items-center justify-center gap-2.5 p-5 text-center">
                                  <div className="flex h-11 w-11 items-center justify-center rounded-xl border border-border-default bg-bg-elevated/90 text-text-muted">
                                    <Layers className="h-5 w-5" />
                                  </div>
                                  <div className="text-sm font-medium text-text-primary">
                                    {tr('Waiting for member layers', '等待添加成员图层')}
                                  </div>
                                  <p className="text-xs text-text-secondary max-w-[240px] leading-relaxed">
                                    {tr(
                                      'Append layers in the stack editor to render a live server-side WMS composite here.',
                                      '在中间栏追加图层后，此处将按叠放顺序实时调用服务端 WMS 渲染合成结果。',
                                    )}
                                  </p>
                                </div>
                              ) : (
                                <>
                                  {previewImgState !== 'error' && (
                                    <img
                                      src={compositePreview.url}
                                      alt={tr(
                                        `Composite preview for ${draft.name || 'layer group'}`,
                                        `图层组 ${draft.name || ''} 合成预览`,
                                      )}
                                      onLoad={() => setPreviewImgState('loaded')}
                                      onError={() => setPreviewImgState('error')}
                                      className={cn(
                                        'h-full w-full object-contain transition-opacity duration-200',
                                        previewImgState === 'loaded'
                                          ? 'opacity-100'
                                          : 'opacity-0',
                                      )}
                                    />
                                  )}

                                  {previewImgState === 'loading' && (
                                    <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 text-text-muted">
                                      <RefreshCw className="h-5 w-5 animate-spin text-accent" />
                                      <span className="text-xs">
                                        {tr(
                                          `Rendering ${draft.items.length}-layer WMS composite...`,
                                          `正在合成 ${draft.items.length} 层 WMS 图像...`,
                                        )}
                                      </span>
                                    </div>
                                  )}

                                  {previewImgState === 'error' && (
                                    <div className="absolute inset-0 flex flex-col items-center justify-center gap-2.5 p-4 text-center">
                                      <div className="flex h-10 w-10 items-center justify-center rounded-xl border border-border-default bg-bg-elevated/90 text-text-muted">
                                        <MapIcon className="h-5 w-5" />
                                      </div>
                                      <div className="text-sm font-medium text-text-primary">
                                        {tr('Composite render unavailable', '暂未返回合成渲染图像')}
                                      </div>
                                      <p className="text-xs text-text-secondary max-w-[240px] leading-relaxed">
                                        {tr(
                                          'Try clicking "Compute Union BBox" to calibrate bounds, or check member layer status and retry.',
                                          '可先点击「自动计算联合范围」校准 BBox，或检查成员图层状态后重试。',
                                        )}
                                      </p>
                                      <Button
                                        size="sm"
                                        variant="secondary"
                                        leftIcon={<RefreshCw className="h-3.5 w-3.5" />}
                                        onClick={() => setPreviewNonce((n) => n + 1)}
                                      >
                                        {tr('Retry Render', '重试合成')}
                                      </Button>
                                    </div>
                                  )}
                                </>
                              )}

                              {/* Top Glass HUD Pill */}
                              <div className="gs-glass-hud pointer-events-none absolute top-2.5 left-2.5 max-w-[calc(100%-1.25rem)] flex items-center gap-1.5 rounded-full px-3 py-1 text-xs">
                                <span
                                  className={cn(
                                    'h-2 w-2 rounded-full shrink-0',
                                    !compositePreview?.url
                                      ? 'bg-text-subtle'
                                      : previewImgState === 'loaded'
                                        ? 'bg-status-ok'
                                        : previewImgState === 'error'
                                          ? 'bg-status-warn'
                                          : 'bg-accent animate-pulse',
                                  )}
                                />
                                <span className="font-mono font-semibold text-text-primary">
                                  {draft.mode}
                                </span>
                                <span className="text-text-subtle">·</span>
                                <span className="text-text-secondary tabular-nums">
                                  {tr(
                                    `${draft.items.length} ${draft.items.length === 1 ? 'layer' : 'layers'}`,
                                    `${draft.items.length} 层合成`,
                                  )}
                                </span>
                              </div>

                              {/* Bottom Glass HUD Coordinates */}
                              <div className="gs-glass-hud pointer-events-none absolute bottom-2.5 left-2.5 right-2.5 flex items-center justify-between gap-2 rounded-lg px-3 py-1.5 text-xs">
                                <span className="font-mono text-accent shrink-0">
                                  {draft.bounds.crs ?? 'EPSG:4326'}
                                </span>
                                <span className="font-mono tabular-nums text-text-secondary truncate">
                                  [{formatCoord(draft.bounds.min_x)},{' '}
                                  {formatCoord(draft.bounds.min_y)},{' '}
                                  {formatCoord(draft.bounds.max_x)},{' '}
                                  {formatCoord(draft.bounds.max_y)}]
                                </span>
                              </div>
                            </div>
                          </CardContent>
                        </Card>

                        {/* Visual Top-to-Bottom Stack Inspector */}
                        <Card>
                          <CardHeader>
                            <CardTitle>
                              {tr('Render Stack (Top → Bottom)', '渲染叠放视图（顶层 → 底层）')}
                            </CardTitle>
                            <Badge variant="outline">{tr('Live Sync', '实时同步')}</Badge>
                          </CardHeader>
                          <CardContent className="p-4 space-y-2">
                            {draft.items.length === 0 ? (
                              <div className="text-xs text-text-muted text-center py-4">
                                {tr('No stacked layers', '暂无叠加层')}
                              </div>
                            ) : (
                              [...draft.items]
                                .map((item, origIdx) => ({ item, origIdx }))
                                .reverse()
                                .map(({ item, origIdx }) => {
                                  const ly =
                                    item.target_kind === 'LAYER'
                                      ? layerById.get(item.target_id)
                                      : undefined;
                                  const grp =
                                    item.target_kind === 'GROUP'
                                      ? groupById.get(item.target_id)
                                      : undefined;
                                  const label =
                                    item.target_name ??
                                    ly?.qualified_name ??
                                    grp?.name ??
                                    item.target_id;
                                  const styleName = item.override_style_id
                                    ? styleById.get(item.override_style_id)?.name
                                    : undefined;
                                  return (
                                    <div
                                      key={`stack-vis-${origIdx}-${item.target_id}`}
                                      className="flex items-center justify-between gap-2 rounded-lg border border-border-subtle bg-bg-surface/80 px-3 py-2 text-xs"
                                    >
                                      <div className="flex items-center gap-2 min-w-0">
                                        <span className="font-mono font-semibold text-accent tabular-nums shrink-0">
                                          {String(origIdx + 1).padStart(2, '0')}
                                        </span>
                                        <span className="font-mono text-text-primary truncate">
                                          {label}
                                        </span>
                                      </div>
                                      <span className="text-xs text-text-muted shrink-0 truncate max-w-[110px]">
                                        {styleName
                                          ? `${tr('Style', '样式')}:${styleName}`
                                          : tr('Default', '默认')}
                                      </span>
                                    </div>
                                  );
                                })
                            )}
                          </CardContent>
                        </Card>

                        {/* Composite WMS Query Inspector */}
                        <Card>
                          <CardHeader>
                            <CardTitle>
                              {tr('Composite Request (WMS GetMap)', '合成请求参数 (WMS GetMap)')}
                            </CardTitle>
                          </CardHeader>
                          <CardContent className="p-4 space-y-2.5 text-xs">
                            <div className="gs-code-surface flex items-center gap-2 rounded-lg border border-border-subtle px-3 py-2">
                              <span className="font-mono font-semibold text-accent shrink-0">
                                WMS
                              </span>
                              <code className="font-mono text-text-secondary truncate flex-1">
                                {groupWmsBaseUrl}
                              </code>
                              <CopyInlineButton value={groupWmsBaseUrl} size="icon-sm" />
                            </div>
                            {compositePreview?.layersParam && (
                              <div className="gs-code-surface rounded-lg border border-border-subtle p-3 space-y-1.5 font-mono text-xs">
                                <div className="flex items-start justify-between gap-2">
                                  <span className="text-text-muted shrink-0">LAYERS=</span>
                                  <span className="text-text-primary break-all flex-1">
                                    {compositePreview.layersParam}
                                  </span>
                                </div>
                                <div className="flex items-start justify-between gap-2">
                                  <span className="text-text-muted shrink-0">STYLES=</span>
                                  <span className="text-text-secondary break-all flex-1">
                                    {compositePreview.stylesParam || '(default)'}
                                  </span>
                                </div>
                              </div>
                            )}
                          </CardContent>
                        </Card>
                      </div>
                    }
                  />
                </div>
              </div>
            ) : (
              <div className="flex h-full flex-col items-center justify-center p-10 text-center gap-4 bg-bg-canvas">
                <div className="flex h-16 w-16 items-center justify-center rounded-2xl border border-accent/25 bg-accent-soft text-accent shadow-xs">
                  <Layers className="h-8 w-8" />
                </div>
                <div className="space-y-1.5">
                  <div className="text-lg font-semibold text-text-primary">
                    {groups.length === 0
                      ? tr('No layer groups created yet', '还没有创建图层组')
                      : tr('Select or create a layer group', '选择或新建图层组')}
                  </div>
                  <p className="max-w-md text-sm text-text-secondary leading-relaxed">
                    {tr(
                      'Compose multiple vector, raster, or nested layer groups into a unified WMS / WMTS service with drag-and-drop ordering, per-layer style overrides, and live composite preview.',
                      '将多个矢量、栅格图层或嵌套图层组编排为统一 WMS / WMTS 复合服务，支持拖拽调整层序、逐层样式覆盖与实时合成预览。',
                    )}
                  </p>
                </div>
                <Button
                  size="md"
                  variant="primary"
                  leftIcon={<Plus className="h-4 w-4" />}
                  onClick={handleCreateNew}
                >
                  {tr('Create First Layer Group', '新建第一个图层组')}
                </Button>
              </div>
            )
          }
        />
      </div>
    </div>
  );
}
