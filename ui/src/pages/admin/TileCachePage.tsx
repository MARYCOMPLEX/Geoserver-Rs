import { useEffect, useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ArrowRight,
  CheckCircle2,
  Database,
  Edit3,
  Eraser,
  Flame,
  Gauge,
  Grid2x2,
  HardDrive,
  Layers,
  Play,
  Plus,
  Rocket,
  Search,
  SlidersHorizontal,
  Zap,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type BackgroundTask,
  type GridSetInfo,
  type SeedTaskRequest,
  type TileLayerConfig,
} from '@/api';
import { useInstanceStore } from '@/store/instanceStore';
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
  Select,
  Slider,
  StatCard,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  cn,
  formatBytes,
  formatDurationMs,
  type ColumnDef,
} from '@/components/ui';
import { AdminPageHeader, FieldLabel, RefreshButton, StatusPill } from './shared';
import { useStudioTr } from '@/pages/studio/studioUtils';

const TILE_FORMATS = [
  'image/png',
  'image/png8',
  'image/jpeg',
  'image/webp',
  'application/vnd.mapbox-vector-tile',
];

const CONCURRENCY_PRESETS = [2, 4, 8, 16] as const;

const BUILTIN_GRIDSET_FALLBACK: GridSetInfo[] = [
  {
    name: 'WebMercatorQuad',
    crs: 'EPSG:3857',
    tile_width: 256,
    tile_height: 256,
    extent: {
      min_x: -20037508.3428,
      min_y: -20037508.3428,
      max_x: 20037508.3428,
      max_y: 20037508.3428,
    },
    levels: 22,
    built_in: true,
  },
  {
    name: 'WorldCRS84Quad',
    crs: 'CRS:84',
    tile_width: 256,
    tile_height: 256,
    extent: { min_x: -180, min_y: -90, max_x: 180, max_y: 90 },
    levels: 19,
    built_in: true,
  },
  {
    name: 'CGCS2000_Tianditu',
    crs: 'EPSG:4490',
    tile_width: 256,
    tile_height: 256,
    extent: { min_x: -180, min_y: -90, max_x: 180, max_y: 90 },
    levels: 20,
    built_in: true,
  },
];

const GRIDSET_PRESETS: Array<{
  label: string;
  labelZh: string;
  spec: Omit<GridSetInfo, 'built_in'>;
}> = [
  {
    label: 'CGCS2000 Tianditu (EPSG:4490)',
    labelZh: 'CGCS2000 天地图 (EPSG:4490)',
    spec: {
      name: 'CGCS2000_Tianditu_Custom',
      crs: 'EPSG:4490',
      tile_width: 256,
      tile_height: 256,
      extent: { min_x: -180, min_y: -90, max_x: 180, max_y: 90 },
      levels: 20,
    },
  },
  {
    label: 'CGCS2000 3° Gauss-Kruger CM 117E (EPSG:4525)',
    labelZh: 'CGCS2000 3度带 中央经线117E (EPSG:4525)',
    spec: {
      name: 'CGCS2000_3Deg_Zone39',
      crs: 'EPSG:4525',
      tile_width: 256,
      tile_height: 256,
      extent: { min_x: 39300000, min_y: 2000000, max_x: 39700000, max_y: 5500000 },
      levels: 18,
    },
  },
  {
    label: 'WebMercator 512px HiDPI (EPSG:3857)',
    labelZh: 'WebMercator 512px 高分屏 (EPSG:3857)',
    spec: {
      name: 'WebMercatorQuad_512',
      crs: 'EPSG:3857',
      tile_width: 512,
      tile_height: 512,
      extent: {
        min_x: -20037508.3428,
        min_y: -20037508.3428,
        max_x: 20037508.3428,
        max_y: 20037508.3428,
      },
      levels: 20,
    },
  },
];

function isCgcsCrs(crs: string): boolean {
  return crs.includes('4490') || crs.includes('452') || crs.includes('454');
}

function formatShortTileFormat(fmt: string): string {
  if (fmt === 'application/vnd.mapbox-vector-tile') return 'MVT';
  return fmt.replace(/^image\//, '').toUpperCase();
}

function renderLayerHitBadge(
  cfg: TileLayerConfig,
  combinedHitPct: number | null,
  l1HitPct: number | null,
  tr: (en: string, zh: string) => string,
) {
  if (!cfg.enabled) {
    return (
      <Badge variant="secondary" dot>
        {tr('Bypass', '旁路')}
      </Badge>
    );
  }
  if (cfg.disk_usage_bytes <= 0 && l1HitPct === null) {
    return (
      <Badge variant="outline" dot>
        {tr('Cold', '冷缓存')}
      </Badge>
    );
  }
  if (combinedHitPct === null) {
    return (
      <Badge variant="success" dot>
        {tr('Active', '活跃')}
      </Badge>
    );
  }
  const effectivePct = cfg.disk_usage_bytes > 0 ? combinedHitPct : (l1HitPct ?? combinedHitPct);
  const tierLabel = cfg.disk_usage_bytes > 0 ? 'L1+L2' : 'L1';
  const variant =
    effectivePct >= 80 ? 'success' : effectivePct >= 50 ? 'info' : 'warning';
  return (
    <Badge
      variant={variant}
      dot
      className="font-mono tabular-nums"
      title={tr(`Cache tier hit ratio (${tierLabel})`, `缓存层级命中率 (${tierLabel})`)}
    >
      {effectivePct.toFixed(1)}% · {tierLabel}
    </Badge>
  );
}

function miniTaskToneClass(task: BackgroundTask): string {
  switch (task.status) {
    case 'RUNNING':
      return 'bg-gradient-to-r from-accent to-status-info';
    case 'PENDING':
      return 'bg-status-warn';
    case 'SUCCEEDED':
      return 'bg-status-ok';
    case 'FAILED':
      return 'bg-status-err';
    case 'CANCELLED':
      return 'bg-text-muted';
  }
}

export function TileCachePage() {
  const tr = useStudioTr();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [activeTab, setActiveTab] = useState('layers');
  const [layerSearch, setLayerSearch] = useState('');
  const [onlyEnabledLayers, setOnlyEnabledLayers] = useState(false);

  // Edit tile layer dialog
  const [editingLayer, setEditingLayer] = useState<TileLayerConfig | null>(null);

  // Quick Seed Launcher (right-hand panel)
  const [quickLayerId, setQuickLayerId] = useState<string>('');
  const [quickOp, setQuickOp] = useState<SeedTaskRequest['operation']>('SEED');
  const [quickGridSet, setQuickGridSet] = useState('WebMercatorQuad');
  const [quickFormat, setQuickFormat] = useState('image/png');
  const [quickZoomRange, setQuickZoomRange] = useState<[number, number]>([0, 10]);
  const [quickConcurrency, setQuickConcurrency] = useState(4);
  const [quickUseBbox, setQuickUseBbox] = useState(false);
  const [quickBbox, setQuickBbox] = useState({
    min_x: 73.5,
    min_y: 18.0,
    max_x: 135.1,
    max_y: 53.6,
  });

  // Seed / Truncate modal dialog
  const [seedLayer, setSeedLayer] = useState<TileLayerConfig | null>(null);
  const [seedOp, setSeedOp] = useState<SeedTaskRequest['operation']>('SEED');
  const [seedGridSet, setSeedGridSet] = useState('WebMercatorQuad');
  const [seedFormat, setSeedFormat] = useState('image/png');
  const [seedZoomRange, setSeedZoomRange] = useState<[number, number]>([0, 10]);
  const [seedConcurrency, setSeedConcurrency] = useState(4);
  const [seedUseBbox, setSeedUseBbox] = useState(false);
  const [seedBbox, setSeedBbox] = useState({
    min_x: 73.5,
    min_y: 18.0,
    max_x: 135.1,
    max_y: 53.6,
  });

  // GridSet viewer & creator
  const [selectedGridSet, setSelectedGridSet] = useState<GridSetInfo | null>(null);
  const [gridModalOpen, setGridModalOpen] = useState(false);
  const [newGrid, setNewGrid] = useState<Omit<GridSetInfo, 'built_in'>>(
    GRIDSET_PRESETS[0]!.spec,
  );

  const statsQuery = useQuery({
    queryKey: queryKeys.tileCacheStats(activeInstanceId),
    queryFn: () => apiClient.tileCache.stats(),
    retry: false,
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.tileCacheLayers(activeInstanceId),
    queryFn: () => apiClient.tileCache.listLayers(),
    retry: false,
  });

  const gridSetsQuery = useQuery({
    queryKey: queryKeys.gridSets(activeInstanceId),
    queryFn: () => apiClient.tileCache.listGridSets(),
    retry: false,
  });

  const tasksQuery = useQuery({
    queryKey: queryKeys.tasks(activeInstanceId, { page_size: 50 }),
    queryFn: () => apiClient.tasks.list({ page_size: 50 }),
    refetchInterval: (q) => {
      const items = q.state.data?.items ?? [];
      const hasActive = items.some((t) => t.status === 'RUNNING' || t.status === 'PENDING');
      return hasActive ? 4000 : 20000;
    },
    retry: false,
  });

  const metricsQuery = useQuery({
    queryKey: queryKeys.systemMetrics(activeInstanceId),
    queryFn: () => apiClient.system.metricsSummary(),
    refetchInterval: 10000,
    retry: false,
  });

  const stats = statsQuery.data;
  const metrics = metricsQuery.data;
  const tileLayers = layersQuery.data ?? [];
  const gridSets = useMemo(
    () =>
      gridSetsQuery.data && gridSetsQuery.data.length > 0
        ? gridSetsQuery.data
        : BUILTIN_GRIDSET_FALLBACK,
    [gridSetsQuery.data],
  );

  const allTasks = tasksQuery.data?.items ?? [];
  const runningTasks = useMemo(
    () => allTasks.filter((t) => t.status === 'RUNNING'),
    [allTasks],
  );
  const pendingTasks = useMemo(
    () => allTasks.filter((t) => t.status === 'PENDING'),
    [allTasks],
  );
  const recentQueueTasks = useMemo(() => {
    const active = allTasks.filter((t) => t.status === 'RUNNING' || t.status === 'PENDING');
    if (active.length > 0) return active.slice(0, 4);
    return allTasks.slice(0, 3);
  }, [allTasks]);

  // Keep quick-launcher layer synced with loaded layers
  useEffect(() => {
    if (tileLayers.length === 0) {
      if (quickLayerId !== '') setQuickLayerId('');
      return;
    }
    const exists = tileLayers.some((l) => l.layer_id === quickLayerId);
    if (!exists) {
      const first = tileLayers[0];
      if (first) {
        setQuickLayerId(first.layer_id);
        if (first.gridsets[0]) setQuickGridSet(first.gridsets[0]);
        if (first.formats[0]) setQuickFormat(first.formats[0]);
      }
    }
  }, [tileLayers, quickLayerId]);

  const activeGridSet = useMemo(
    () =>
      (selectedGridSet && gridSets.find((g) => g.name === selectedGridSet.name)) ??
      gridSets[0] ??
      null,
    [selectedGridSet, gridSets],
  );

  const quickSelectedLayer = useMemo(
    () => tileLayers.find((l) => l.layer_id === quickLayerId) ?? null,
    [tileLayers, quickLayerId],
  );

  const quickSelectedGridSet = useMemo(
    () => gridSets.find((g) => g.name === quickGridSet) ?? gridSets[0] ?? null,
    [gridSets, quickGridSet],
  );

  const quickMaxZoom = Math.max(1, (quickSelectedGridSet?.levels ?? 20) - 1);
  const clampedQuickStart = Math.min(quickZoomRange[0], quickZoomRange[1], quickMaxZoom);
  const clampedQuickStop = Math.min(Math.max(quickZoomRange[0], quickZoomRange[1]), quickMaxZoom);

  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tile-cache'] });
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tasks'] });
    void queryClient.invalidateQueries({ queryKey: queryKeys.systemMetrics(activeInstanceId) });
  };

  const updateLayerMutation = useMutation({
    mutationFn: (cfg: TileLayerConfig) => apiClient.tileCache.updateLayer(cfg.layer_id, cfg),
    onSuccess: (updated) => {
      toast.success(tr('Tile cache config saved', '瓦片缓存配置已保存'), updated.layer_name);
      invalidate();
      setEditingLayer(null);
    },
  });

  const seedMutation = useMutation({
    mutationFn: () => {
      if (!seedLayer) throw new Error(tr('No layer selected', '未选择图层'));
      const payload: SeedTaskRequest = {
        layer_id: seedLayer.layer_id,
        operation: seedOp,
        gridset: seedGridSet,
        format: seedFormat,
        zoom_start: seedZoomRange[0],
        zoom_stop: seedZoomRange[1],
        concurrency: seedConcurrency,
        ...(seedUseBbox ? { bounds: seedBbox } : {}),
      };
      return apiClient.tileCache.submitSeedTask(payload);
    },
    onSuccess: (task) => {
      toast.success(
        tr(`${seedOp} task submitted`, `已提交 ${seedOp} 任务`),
        `${task.title} (ID: ${task.id.slice(0, 8)}…)`,
      );
      setSeedLayer(null);
      void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tasks'] });
      navigate('/tasks');
    },
  });

  const quickSeedMutation = useMutation({
    mutationFn: () => {
      if (!quickSelectedLayer) throw new Error(tr('No layer selected', '未选择图层'));
      const payload: SeedTaskRequest = {
        layer_id: quickSelectedLayer.layer_id,
        operation: quickOp,
        gridset: quickGridSet,
        format: quickFormat,
        zoom_start: clampedQuickStart,
        zoom_stop: clampedQuickStop,
        concurrency: quickConcurrency,
        ...(quickUseBbox ? { bounds: quickBbox } : {}),
      };
      return apiClient.tileCache.submitSeedTask(payload);
    },
    onSuccess: (task) => {
      toast.success(
        tr(`${quickOp} job dispatched`, `已派发 ${quickOp} 任务`),
        `${task.title} (ID: ${task.id.slice(0, 8)}…)`,
      );
      void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tasks'] });
      void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tile-cache'] });
    },
  });

  const createGridSetMutation = useMutation({
    mutationFn: () => apiClient.tileCache.createGridSet(newGrid),
    onSuccess: (created) => {
      toast.success(tr('GridSet created', '网格集已创建'), `${created.name} (${created.crs})`);
      invalidate();
      setGridModalOpen(false);
      setSelectedGridSet(created);
    },
  });

  const selectLayerIntoLauncher = (layer: TileLayerConfig) => {
    setQuickLayerId(layer.layer_id);
    if (layer.gridsets[0]) setQuickGridSet(layer.gridsets[0]);
    if (layer.formats[0]) setQuickFormat(layer.formats[0]);
  };

  const openSeedDialog = (layer: TileLayerConfig, op: SeedTaskRequest['operation']) => {
    selectLayerIntoLauncher(layer);
    setSeedLayer(layer);
    setSeedOp(op);
    setSeedGridSet(layer.gridsets[0] ?? gridSets[0]?.name ?? 'WebMercatorQuad');
    setSeedFormat(layer.formats[0] ?? 'image/png');
    setSeedZoomRange([0, 8]);
    setSeedUseBbox(false);
  };

  const l1HitPct = stats
    ? stats.l1_hit_ratio * 100
    : metrics
      ? metrics.tile_l1_hit_ratio * 100
      : null;

  const l2HitPct = stats
    ? stats.l2_hit_ratio * 100
    : metrics
      ? metrics.tile_l2_hit_ratio * 100
      : null;

  const combinedHitPct = useMemo(() => {
    if (l1HitPct === null && l2HitPct === null) return null;
    const l1 = (l1HitPct ?? 0) / 100;
    const l2 = (l2HitPct ?? 0) / 100;
    return Math.min(100, (1 - (1 - l1) * (1 - l2)) * 100);
  }, [l1HitPct, l2HitPct]);

  const l2Pct =
    stats?.l2_quota_bytes && stats.l2_quota_bytes > 0
      ? Math.min(100, Math.round((stats.l2_bytes / stats.l2_quota_bytes) * 100))
      : null;

  const maxLayerDiskBytes = useMemo(
    () => tileLayers.reduce((acc, l) => Math.max(acc, l.disk_usage_bytes), 0),
    [tileLayers],
  );

  const filteredLayers = useMemo(() => {
    const q = layerSearch.trim().toLowerCase();
    return tileLayers.filter((layer) => {
      if (onlyEnabledLayers && !layer.enabled) return false;
      if (!q) return true;
      return (
        layer.layer_name.toLowerCase().includes(q) ||
        layer.gridsets.some((g) => g.toLowerCase().includes(q)) ||
        layer.formats.some((f) => f.toLowerCase().includes(q))
      );
    });
  }, [tileLayers, layerSearch, onlyEnabledLayers]);

  const layerColumns = useMemo<ColumnDef<TileLayerConfig, unknown>[]>(
    () => [
      {
        accessorKey: 'layer_name',
        header: tr('Cached Layer', '缓存图层'),
        cell: ({ row }) => {
          const cfg = row.original;
          return (
            <div className="min-w-0 py-0.5">
              <div className="font-mono text-sm font-semibold text-text-primary truncate">
                {cfg.layer_name}
              </div>
              <div className="flex items-center gap-1.5 text-xs text-text-muted mt-0.5">
                <span className="font-mono tabular-nums">
                  TTL {cfg.expire_client_secs}s
                </span>
                <span>·</span>
                <span className="truncate">
                  {cfg.gridsets.slice(0, 2).join(', ')}
                  {cfg.gridsets.length > 2 ? ` +${cfg.gridsets.length - 2}` : ''}
                </span>
              </div>
            </div>
          );
        },
      },
      {
        accessorKey: 'enabled',
        header: tr('Status', '状态'),
        cell: ({ row }) => (
          <StatusPill
            enabled={row.original.enabled}
            trueLabel={tr('Enabled', '已启用')}
            falseLabel={tr('Disabled', '已停用')}
          />
        ),
      },
      {
        id: 'hit_ratio',
        header: tr('Hit Ratio', '命中率'),
        enableSorting: false,
        cell: ({ row }) => renderLayerHitBadge(row.original, combinedHitPct, l1HitPct, tr),
      },
      {
        id: 'meta',
        header: tr('Meta-Tile', '元切片'),
        enableSorting: false,
        cell: ({ row }) => (
          <Badge variant="sync" className="font-mono tabular-nums">
            {row.original.meta_tiling_x}×{row.original.meta_tiling_y} · {row.original.gutter_px}px
          </Badge>
        ),
      },
      {
        accessorKey: 'formats',
        header: tr('Tile Formats', '瓦片格式'),
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.formats.slice(0, 3).map((f) => (
              <Badge key={f} variant="outline" className="font-mono">
                {formatShortTileFormat(f)}
              </Badge>
            ))}
            {row.original.formats.length > 3 && (
              <Badge variant="secondary" className="font-mono">
                +{row.original.formats.length - 3}
              </Badge>
            )}
          </div>
        ),
      },
      {
        accessorKey: 'disk_usage_bytes',
        header: tr('Disk Usage', '磁盘占用'),
        cell: ({ row }) => {
          const bytes = row.original.disk_usage_bytes;
          const pct =
            maxLayerDiskBytes > 0 ? Math.max(4, Math.round((bytes / maxLayerDiskBytes) * 100)) : 0;
          return (
            <div className="min-w-[92px] space-y-1.5">
              <div className="font-mono text-xs text-text-primary tabular-nums">
                {formatBytes(bytes)}
              </div>
              <div className="h-1.5 w-full rounded-full bg-bg-active overflow-hidden">
                <div
                  className="h-full rounded-full bg-accent transition-all"
                  style={{ width: `${bytes > 0 ? pct : 0}%` }}
                />
              </div>
            </div>
          );
        },
      },
      {
        id: 'actions',
        header: tr('Actions', '操作'),
        enableSorting: false,
        cell: ({ row }) => {
          const cfg = row.original;
          return (
            <div className="flex items-center gap-1.5" onClick={(e) => e.stopPropagation()}>
              <Button
                size="xs"
                variant="subtle"
                leftIcon={<Play className="h-3.5 w-3.5" />}
                onClick={() => openSeedDialog(cfg, 'SEED')}
              >
                {tr('Seed', '切图')}
              </Button>
              <Button
                size="xs"
                variant="ghost"
                className="text-status-warn hover:bg-status-warn-soft hover:text-status-warn"
                leftIcon={<Eraser className="h-3.5 w-3.5" />}
                onClick={() => openSeedDialog(cfg, 'TRUNCATE')}
              >
                {tr('Truncate', '清理')}
              </Button>
              <Button
                size="xs"
                variant="ghost"
                aria-label={tr(`Edit ${cfg.layer_name}`, `编辑 ${cfg.layer_name}`)}
                onClick={() =>
                  setEditingLayer({
                    ...cfg,
                    gridsets: [...cfg.gridsets],
                    formats: [...cfg.formats],
                    parameter_filters: [...cfg.parameter_filters],
                  })
                }
              >
                <Edit3 className="h-3.5 w-3.5" />
              </Button>
            </div>
          );
        },
      },
    ],
    [combinedHitPct, l1HitPct, maxLayerDiskBytes, gridSets, tr],
  );

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title={tr('Tile Cache & Seeding', '瓦片缓存与切图中心')}
        subtitle={tr(
          'Manage L1 memory & L2 disk/S3 tile caches, CGCS2000/WebMercator GridSets, and launch async seed or truncate jobs.',
          '管理 L1 内存与 L2 磁盘/S3 瓦片缓存、CGCS2000/WebMercator 格网集（GridSet），并一键发起后台异步预热或清理任务。',
        )}
        icon={<Grid2x2 className="h-5 w-5" />}
        badge={
          <div className="flex items-center gap-2">
            <Badge variant="default" className="font-mono">
              Rust GWC
            </Badge>
            {runningTasks.length > 0 && (
              <Badge variant="warning" dot>
                {tr(
                  `${runningTasks.length} active ${runningTasks.length === 1 ? 'job' : 'jobs'}`,
                  `${runningTasks.length} 个切图任务进行中`,
                )}
              </Badge>
            )}
          </div>
        }
        actions={
          <>
            <Button
              size="md"
              variant="outline"
              rightIcon={<ArrowRight className="h-4 w-4" />}
              onClick={() => navigate('/tasks')}
            >
              {tr('Task Queue', '后台任务队列')}
            </Button>
            <RefreshButton
              loading={statsQuery.isFetching || layersQuery.isFetching || tasksQuery.isFetching}
              onClick={invalidate}
              label={tr('Refresh', '刷新')}
            />
            <Button
              size="md"
              variant="primary"
              leftIcon={<Plus className="h-4 w-4" />}
              onClick={() => {
                setNewGrid({
                  ...GRIDSET_PRESETS[0]!.spec,
                  extent: { ...GRIDSET_PRESETS[0]!.spec.extent },
                });
                setGridModalOpen(true);
              }}
            >
              {tr('New GridSet', '新建网格集')}
            </Button>
          </>
        }
      />

      {/* Top 4-Column KPI Telemetry Strip */}
      <div className="border-b border-border-subtle bg-bg-panel/40 px-6 py-4 shrink-0">
        <div className="max-w-7xl mx-auto grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-5">
          <StatCard
            tone="ok"
            label={tr('L1 Memory Hit Ratio', 'L1 内存命中率')}
            value={l1HitPct !== null ? `${l1HitPct.toFixed(1)}%` : '—'}
            sublabel={
              stats
                ? tr(
                    `${stats.l1_entries.toLocaleString()} tiles · ${formatBytes(stats.l1_bytes)}`,
                    `${stats.l1_entries.toLocaleString()} 张瓦片 · ${formatBytes(stats.l1_bytes)}`,
                  )
                : tr('Moka in-memory tile cache', 'Moka 高速内存缓存层')
            }
            icon={<Zap className="h-5 w-5" />}
          />
          <StatCard
            tone="accent"
            label={tr('L2 Disk / S3 Storage', 'L2 磁盘 / S3 存储')}
            value={stats ? formatBytes(stats.l2_bytes) : '—'}
            sublabel={
              stats
                ? `${stats.l2_backend}${
                    l2Pct !== null && stats.l2_quota_bytes
                      ? tr(
                          ` · ${l2Pct}% / ${formatBytes(stats.l2_quota_bytes)} used`,
                          ` · 已用 ${l2Pct}% / ${formatBytes(stats.l2_quota_bytes)}`,
                        )
                      : tr(' · Unlimited quota', ' · 不限配额')
                  }`
                : tr('Local disk / MBTiles / Object storage', '本地磁盘 / MBTiles / 对象存储')
            }
            icon={<HardDrive className="h-5 w-5" />}
          />
          <StatCard
            tone="warn"
            label={tr('Running Seed Jobs', '运行中切图任务')}
            value={tasksQuery.data ? String(runningTasks.length) : '0'}
            sublabel={
              tasksQuery.data
                ? tr(
                    `${pendingTasks.length} queued · ${runningTasks.length + pendingTasks.length} active`,
                    `${pendingTasks.length} 个排队 · 共 ${runningTasks.length + pendingTasks.length} 个活跃任务`,
                  )
                : tr('Async seeding & truncation pool', '异步切图与缓存清理工作池')
            }
            icon={<Flame className="h-5 w-5" />}
          />
          <StatCard
            tone="sync"
            label={tr('P95 Latency', 'P95 响应耗时')}
            value={metrics ? formatDurationMs(metrics.p95_ms) : '—'}
            sublabel={
              metrics
                ? tr(
                    `P50 ${formatDurationMs(metrics.p50_ms)} · L2 hit ${
                      l2HitPct !== null ? `${l2HitPct.toFixed(1)}%` : '—'
                    }`,
                    `P50 ${formatDurationMs(metrics.p50_ms)} · L2 命中 ${
                      l2HitPct !== null ? `${l2HitPct.toFixed(1)}%` : '—'
                    }`,
                  )
                : tr(
                    `${tileLayers.length} cached layers · ${gridSets.length} GridSets`,
                    `${tileLayers.length} 个缓存图层 · ${gridSets.length} 套网格集`,
                  )
            }
            icon={<Gauge className="h-5 w-5" />}
          />
        </div>
      </div>

      <Tabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <div className="border-b border-border-subtle bg-bg-panel/30 px-6 py-2.5 shrink-0">
          <div className="max-w-7xl mx-auto flex flex-wrap items-center justify-between gap-3">
            <TabsList>
              <TabsTrigger value="layers">
                <Layers className="h-4 w-4" />
                {tr('Overview & Layers', '缓存总览与图层')} ({tileLayers.length})
              </TabsTrigger>
              <TabsTrigger value="gridsets">
                <Grid2x2 className="h-4 w-4" />
                {tr('GridSets & TileMatrixSet', '网格集与 TileMatrixSet')} ({gridSets.length})
              </TabsTrigger>
            </TabsList>

            {stats && (
              <div className="flex items-center gap-3.5 text-sm text-text-secondary">
                <span className="inline-flex items-center gap-1.5">
                  <Database className="h-4 w-4 text-accent" />
                  <span>{tr('L2 Hit Ratio:', 'L2 命中率：')}</span>
                  <span className="font-mono font-semibold text-text-primary tabular-nums">
                    {(stats.l2_hit_ratio * 100).toFixed(1)}%
                  </span>
                </span>
                {l2Pct !== null && (
                  <div className="hidden sm:flex items-center gap-2">
                    <span>{tr('Quota', '存储配额')}</span>
                    <div className="h-2 w-24 rounded-full bg-bg-active overflow-hidden">
                      <div
                        className={cn(
                          'h-full rounded-full transition-all',
                          l2Pct >= 85
                            ? 'bg-status-err'
                            : l2Pct >= 65
                              ? 'bg-status-warn'
                              : 'bg-accent',
                        )}
                        style={{ width: `${l2Pct}%` }}
                      />
                    </div>
                    <span className="font-mono text-xs text-text-secondary tabular-nums">
                      {l2Pct}%
                    </span>
                  </div>
                )}
              </div>
            )}
          </div>
        </div>

        {/* Screen 08 Main Workspace: GridSets Matrix + Cached Layers Table + Right Quick Seed Launcher */}
        <TabsContent value="layers" className="flex-1 overflow-auto">
          <div className="max-w-7xl mx-auto p-6 grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
            {/* Left 8 Columns: GridSets Matrix Strip + Cached Layers Table */}
            <div className="xl:col-span-8 space-y-6 min-w-0">
              {/* GridSets Matrix Cards */}
              <Card>
                <CardHeader>
                  <div className="flex items-center gap-2.5 min-w-0">
                    <Grid2x2 className="h-4 w-4 text-accent shrink-0" />
                    <CardTitle>{tr('Available GridSets', '可用切图网格集 (GridSets)')}</CardTitle>
                    <Badge variant="outline" className="font-mono">
                      {tr(`${gridSets.length} pyramids`, `${gridSets.length} 套金字塔`)}
                    </Badge>
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                    onClick={() => setActiveTab('gridsets')}
                  >
                    {tr('Inspect Matrices', '查看分层矩阵')}
                  </Button>
                </CardHeader>
                <CardContent className="p-5">
                  <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
                    {gridSets.map((gs) => {
                      const cgcs = isCgcsCrs(gs.crs);
                      const isQuickSelected = quickGridSet === gs.name;
                      const depthPct = Math.min(100, Math.round((gs.levels / 24) * 100));
                      return (
                        <button
                          key={gs.name}
                          type="button"
                          onClick={() => {
                            setQuickGridSet(gs.name);
                            setSelectedGridSet(gs);
                          }}
                          className={cn(
                            'text-left rounded-xl border p-4 transition-all cursor-pointer flex flex-col gap-2.5',
                            isQuickSelected
                              ? 'border-accent bg-accent-soft/20 ring-1 ring-accent/25'
                              : 'border-border-subtle bg-bg-panel/40 hover:border-border-strong hover:bg-bg-hover/40',
                          )}
                        >
                          <div className="flex items-start justify-between gap-2">
                            <span className="font-mono text-sm font-semibold text-text-primary truncate">
                              {gs.name}
                            </span>
                            <span className="inline-flex items-center rounded-md border border-accent/35 bg-accent-soft px-2 py-0.5 font-mono text-xs font-semibold text-accent shrink-0">
                              {gs.crs}
                            </span>
                          </div>

                          <div className="flex items-center justify-between gap-2 text-xs">
                            <span className="font-mono text-text-secondary tabular-nums">
                              Z0 – Z{Math.max(0, gs.levels - 1)}
                            </span>
                            <span className="font-mono text-text-muted tabular-nums">
                              {gs.tile_width}×{gs.tile_height}px
                            </span>
                          </div>

                          <div className="space-y-1.5">
                            <div className="h-1.5 w-full rounded-full bg-bg-active overflow-hidden">
                              <div
                                className="h-full rounded-full bg-accent/80"
                                style={{ width: `${depthPct}%` }}
                              />
                            </div>
                            <div className="flex items-center justify-between gap-1.5 pt-1">
                              <div className="flex items-center gap-1.5">
                                {cgcs && <Badge variant="info">CGCS2000</Badge>}
                                <Badge variant={gs.built_in ? 'secondary' : 'sync'}>
                                  {gs.built_in ? tr('Built-in', '内置') : tr('Custom', '自定义')}
                                </Badge>
                              </div>
                              <span className="text-xs font-mono text-text-muted tabular-nums">
                                {tr(`${gs.levels} levels`, `${gs.levels} 级`)}
                              </span>
                            </div>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </CardContent>
              </Card>

              {/* Cached Layers Table */}
              <Card>
                <CardHeader className="flex-wrap gap-3">
                  <div className="flex items-center gap-2.5">
                    <Layers className="h-4 w-4 text-accent" />
                    <CardTitle>{tr('Cached Layers', '已配置缓存的图层')}</CardTitle>
                    <Badge variant="secondary" className="font-mono tabular-nums">
                      {filteredLayers.length} / {tileLayers.length}
                    </Badge>
                  </div>
                  <div className="flex items-center gap-2.5 flex-wrap">
                    <div className="w-60">
                      <Input
                        leftIcon={<Search className="h-4 w-4" />}
                        placeholder={tr('Search layer, GridSet, format...', '搜索图层名、网格集、格式...')}
                        value={layerSearch}
                        clearable
                        onClear={() => setLayerSearch('')}
                        onChange={(e) => setLayerSearch(e.target.value)}
                      />
                    </div>
                    <Button
                      size="sm"
                      variant={onlyEnabledLayers ? 'subtle' : 'outline'}
                      leftIcon={<SlidersHorizontal className="h-3.5 w-3.5" />}
                      onClick={() => setOnlyEnabledLayers((v) => !v)}
                    >
                      {onlyEnabledLayers ? tr('Enabled Only', '仅显示已启用') : tr('All Statuses', '全部状态')}
                    </Button>
                  </div>
                </CardHeader>
                <CardContent className="p-5">
                  {!layersQuery.isLoading && tileLayers.length === 0 ? (
                    <div className="flex flex-col items-center justify-center py-10 px-6 text-center space-y-3.5">
                      <div className="flex h-14 w-14 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                        <Grid2x2 className="h-7 w-7" />
                      </div>
                      <div className="space-y-1">
                        <h3 className="text-base font-semibold text-text-primary">
                          {tr('No cached layers yet', '暂无启用切片缓存的图层')}
                        </h3>
                        <p className="text-sm text-text-secondary max-w-md leading-relaxed">
                          {tr(
                            'Enable tile caching on any layer in Layer Management, then return here to configure meta-tiling and seeding.',
                            '您可以在「图层管理」中为任意图层开启切片缓存，然后回到这里配置元切片与后台预热。',
                          )}
                        </p>
                      </div>
                      <Button
                        size="md"
                        variant="primary"
                        onClick={() => navigate('/layers')}
                      >
                        {tr('Go to Layer Management', '前往图层管理开启缓存')}
                      </Button>
                    </div>
                  ) : (
                    <DataTable
                      data={filteredLayers}
                      columns={layerColumns}
                      loading={layersQuery.isLoading}
                      virtualized={filteredLayers.length > 50}
                      rowHeight={52}
                      maxHeight={480}
                      selectedRowId={quickLayerId || undefined}
                      getRowId={(r) => r.layer_id}
                      onRowClick={(layer) => selectLayerIntoLauncher(layer)}
                      emptyMessage={tr('No cached layers match the current filter.', '当前筛选条件下没有缓存图层。')}
                    />
                  )}
                </CardContent>
              </Card>
            </div>

            {/* Right 4 Columns: Quick Tile Seed Launcher + Active Seed Queue */}
            <div className="xl:col-span-4 space-y-6 min-w-0">
              <Card elevated className="overflow-hidden">
                <CardHeader className="bg-bg-panel/50">
                  <div className="flex items-center gap-2.5 min-w-0">
                    <div className="h-9 w-9 rounded-lg border border-accent/30 bg-accent-soft text-accent flex items-center justify-center shrink-0">
                      <Rocket className="h-4 w-4" />
                    </div>
                    <div className="min-w-0">
                      <CardTitle className="truncate">
                        {tr('Quick Seed & Truncate', '快速切图与清理发射器')}
                      </CardTitle>
                      <p className="text-xs text-text-muted truncate mt-0.5">
                        {tr(
                          'Dispatch async Seed / Reseed / Truncate jobs',
                          '提交异步 Seed / Reseed / Truncate 任务',
                        )}
                      </p>
                    </div>
                  </div>
                  <Badge variant="default" className="font-mono">
                    {tr('Async', '异步执行')}
                  </Badge>
                </CardHeader>

                <CardContent className="p-5 space-y-4">
                  <div>
                    <FieldLabel
                      required
                      hint={
                        quickSelectedLayer
                          ? tr('Click a row on the left to switch', '点击左侧行可快速切换')
                          : undefined
                      }
                    >
                      {tr('Target Layer', '目标图层')}
                    </FieldLabel>
                    <Select
                      value={quickLayerId || undefined}
                      onValueChange={(val) => {
                        const found = tileLayers.find((l) => l.layer_id === val);
                        if (found) selectLayerIntoLauncher(found);
                        else setQuickLayerId(val);
                      }}
                      disabled={tileLayers.length === 0}
                      placeholder={
                        tileLayers.length === 0
                          ? tr('No cached layers available', '暂无可选缓存图层')
                          : tr('Select a layer...', '请选择要操作的图层...')
                      }
                      options={tileLayers.map((l) => ({
                        value: l.layer_id,
                        label: l.layer_name,
                        description: `${l.gridsets.join(', ')} · ${formatBytes(l.disk_usage_bytes)}`,
                      }))}
                    />
                  </div>

                  <div>
                    <FieldLabel>{tr('Operation', '操作模式')}</FieldLabel>
                    <div className="grid grid-cols-3 gap-1.5 rounded-xl border border-border-subtle bg-bg-panel p-1">
                      {(['SEED', 'RESEED', 'TRUNCATE'] as const).map((op) => {
                        const active = quickOp === op;
                        return (
                          <button
                            key={op}
                            type="button"
                            onClick={() => setQuickOp(op)}
                            className={cn(
                              'rounded-lg py-2 text-xs font-semibold tracking-wide transition-all cursor-pointer',
                              active
                                ? op === 'TRUNCATE'
                                  ? 'bg-status-err text-text-inverse shadow-xs'
                                  : op === 'RESEED'
                                    ? 'bg-status-warn text-text-inverse shadow-xs'
                                    : 'bg-accent text-text-inverse shadow-xs'
                                : 'text-text-secondary hover:bg-bg-hover hover:text-text-primary',
                            )}
                          >
                            {op}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                    <div>
                      <FieldLabel>{tr('GridSet', '切图网格集')}</FieldLabel>
                      <Select
                        value={quickGridSet}
                        onValueChange={(v) => {
                          setQuickGridSet(v);
                          const target = gridSets.find((g) => g.name === v);
                          if (target) {
                            const maxZ = Math.max(1, target.levels - 1);
                            setQuickZoomRange(([s, e]) => [
                              Math.min(s, maxZ),
                              Math.min(e, maxZ),
                            ]);
                          }
                        }}
                        options={gridSets.map((g) => ({
                          value: g.name,
                          label: g.name,
                          description: `${g.crs} · Z0–Z${Math.max(0, g.levels - 1)}`,
                        }))}
                      />
                    </div>
                    <div>
                      <FieldLabel>{tr('Tile Format', '瓦片输出格式')}</FieldLabel>
                      <Select
                        value={quickFormat}
                        onValueChange={setQuickFormat}
                        options={TILE_FORMATS.map((f) => ({
                          value: f,
                          label: formatShortTileFormat(f),
                          description: f,
                        }))}
                      />
                    </div>
                  </div>

                  <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-4 space-y-3">
                    <Slider
                      label={tr('Zoom Level Range', '缩放金字塔层级范围')}
                      min={0}
                      max={quickMaxZoom}
                      step={1}
                      value={[clampedQuickStart, clampedQuickStop]}
                      formatValue={(v) => `Z${v}`}
                      onValueChange={(vals) => {
                        if (
                          vals.length === 2 &&
                          vals[0] !== undefined &&
                          vals[1] !== undefined
                        ) {
                          setQuickZoomRange([vals[0], vals[1]]);
                        }
                      }}
                    />
                    <div className="flex items-center justify-between text-xs text-text-muted">
                      <span>
                        {tr('Span:', '跨越层级：')}{' '}
                        <strong className="font-mono text-text-primary tabular-nums">
                          {tr(
                            `${clampedQuickStop - clampedQuickStart + 1} ${
                              clampedQuickStop - clampedQuickStart + 1 === 1 ? 'level' : 'levels'
                            }`,
                            `共 ${clampedQuickStop - clampedQuickStart + 1} 级`,
                          )}
                        </strong>
                      </span>
                      <span className="font-mono text-accent">
                        {quickSelectedGridSet?.crs ?? 'EPSG:3857'}
                      </span>
                    </div>
                  </div>

                  <div>
                    <FieldLabel hint={tr('Parallel render threads', '并行渲染线程数')}>
                      {tr('Concurrency', '并发线程数')}
                    </FieldLabel>
                    <div className="flex items-center gap-2">
                      <div className="flex items-center gap-1.5 shrink-0">
                        {CONCURRENCY_PRESETS.map((n) => (
                          <button
                            key={n}
                            type="button"
                            onClick={() => setQuickConcurrency(n)}
                            className={cn(
                              'h-9 px-3 rounded-lg border font-mono text-xs tabular-nums transition-colors cursor-pointer',
                              quickConcurrency === n
                                ? 'border-accent bg-accent-soft text-accent font-semibold'
                                : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                            )}
                          >
                            {n}
                          </button>
                        ))}
                      </div>
                      <Input
                        type="number"
                        min={1}
                        max={32}
                        className="font-mono tabular-nums"
                        value={quickConcurrency}
                        onChange={(e) =>
                          setQuickConcurrency(Math.max(1, Math.min(32, Number(e.target.value) || 1)))
                        }
                      />
                    </div>
                  </div>

                  <div className="space-y-2.5 rounded-xl border border-border-subtle bg-bg-panel/40 p-3.5">
                    <Switch
                      checked={quickUseBbox}
                      onCheckedChange={setQuickUseBbox}
                      label={tr('Custom Bounding Box (BBOX)', '限定自定义范围 (Custom BBOX)')}
                    />
                    {quickUseBbox && (
                      <div className="grid grid-cols-2 gap-2.5 pt-1">
                        {(['min_x', 'min_y', 'max_x', 'max_y'] as const).map((k) => (
                          <div key={k}>
                            <FieldLabel>{k.toUpperCase()}</FieldLabel>
                            <Input
                              inputSize="sm"
                              type="number"
                              step="any"
                              className="font-mono tabular-nums"
                              value={quickBbox[k]}
                              onChange={(e) =>
                                setQuickBbox({ ...quickBbox, [k]: Number(e.target.value) })
                              }
                            />
                          </div>
                        ))}
                      </div>
                    )}
                  </div>

                  {/* Dispatch Summary Surface */}
                  <div className="gs-code-surface rounded-xl border border-border-subtle px-3.5 py-3 font-mono text-xs text-text-secondary space-y-1.5">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-text-muted">{tr('Job Summary', '任务摘要')}</span>
                      <span className="text-accent font-semibold">
                        {quickOp} · {formatShortTileFormat(quickFormat)}
                      </span>
                    </div>
                    <div className="truncate text-text-primary font-semibold">
                      {quickSelectedLayer
                        ? quickSelectedLayer.layer_name
                        : tr('No layer selected', '尚未选择图层')}
                    </div>
                    <div className="text-xs text-text-muted tabular-nums">
                      {quickGridSet} · Z{clampedQuickStart}–Z{clampedQuickStop} ·{' '}
                      {tr(
                        `${quickConcurrency} ${quickConcurrency === 1 ? 'thread' : 'threads'}`,
                        `${quickConcurrency} 线程`,
                      )}
                      {quickUseBbox
                        ? tr(' · Custom BBOX', ' · 自定义范围')
                        : tr(' · Full Extent', ' · 全图范围')}
                    </div>
                  </div>

                  <Button
                    className="w-full"
                    size="lg"
                    variant={
                      quickOp === 'TRUNCATE'
                        ? 'destructive'
                        : quickOp === 'RESEED'
                          ? 'warning'
                          : 'primary'
                    }
                    leftIcon={
                      quickOp === 'TRUNCATE' ? (
                        <Eraser className="h-4 w-4" />
                      ) : (
                        <Flame className="h-4 w-4" />
                      )
                    }
                    loading={quickSeedMutation.isPending}
                    disabled={!quickSelectedLayer}
                    onClick={() => quickSeedMutation.mutate()}
                  >
                    {tr(`Submit ${quickOp} Job`, `立即提交 ${quickOp} 任务`)}
                  </Button>
                </CardContent>
              </Card>

              {/* Compact Live Seed Queue Card */}
              <Card>
                <CardHeader>
                  <div className="flex items-center gap-2">
                    <Flame className="h-4 w-4 text-status-warn" />
                    <CardTitle>{tr('Live Task Queue', '实时任务进度')}</CardTitle>
                    {runningTasks.length > 0 && (
                      <Badge variant="info" dot>
                        {tr(`${runningTasks.length} running`, `${runningTasks.length} 运行中`)}
                      </Badge>
                    )}
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                    onClick={() => navigate('/tasks')}
                  >
                    {tr('All Tasks', '全部任务')}
                  </Button>
                </CardHeader>
                <CardContent className="p-5 space-y-3">
                  {recentQueueTasks.length === 0 ? (
                    <div className="flex items-center gap-2.5 rounded-xl border border-dashed border-border-default bg-bg-panel/40 px-4 py-4 text-xs text-text-secondary">
                      <CheckCircle2 className="h-4 w-4 text-status-ok shrink-0" />
                      <span>
                        {tr(
                          'Worker pool is idle. Submitted seed or truncate jobs will stream progress here.',
                          '当前工作池空闲，在上方提交切图或清理任务后将实时显示进度。',
                        )}
                      </span>
                    </div>
                  ) : (
                    recentQueueTasks.map((task) => {
                      const pct = Math.max(0, Math.min(100, Math.round(task.progress)));
                      return (
                        <button
                          key={task.id}
                          type="button"
                          onClick={() => navigate('/tasks')}
                          className="w-full text-left rounded-xl border border-border-subtle bg-bg-panel/40 hover:border-border-strong hover:bg-bg-hover/40 p-3.5 transition-colors cursor-pointer space-y-2"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-sm font-medium text-text-primary truncate">
                              {task.title}
                            </span>
                            <span className="font-mono text-xs text-text-muted shrink-0">
                              #{task.id.slice(0, 8)}
                            </span>
                          </div>
                          <div className="flex items-center gap-2.5">
                            <div className="h-2 flex-1 rounded-full bg-bg-active overflow-hidden">
                              <div
                                className={cn(
                                  'h-full rounded-full transition-all',
                                  miniTaskToneClass(task),
                                )}
                                style={{ width: `${pct}%` }}
                              />
                            </div>
                            <span className="font-mono text-xs font-medium text-text-secondary tabular-nums w-10 text-right">
                              {pct}%
                            </span>
                          </div>
                        </button>
                      );
                    })
                  )}
                </CardContent>
              </Card>
            </div>
          </div>
        </TabsContent>

        {/* Full GridSets & OGC 2D TileMatrixSet Inspector Tab */}
        <TabsContent value="gridsets" className="flex-1 overflow-auto">
          <div className="max-w-7xl mx-auto p-6 grid grid-cols-1 lg:grid-cols-3 gap-6 items-start">
            <div className="lg:col-span-2 grid grid-cols-1 md:grid-cols-2 gap-5">
              {gridSets.map((gs) => {
                const cgcs = isCgcsCrs(gs.crs);
                const selected = activeGridSet?.name === gs.name;
                const depthPct = Math.min(100, Math.round((gs.levels / 24) * 100));
                return (
                  <Card
                    key={gs.name}
                    onClick={() => setSelectedGridSet(gs)}
                    className={cn(
                      'cursor-pointer transition-all',
                      selected
                        ? 'border-accent bg-accent-soft/15 ring-1 ring-accent/25'
                        : 'hover:border-border-strong',
                    )}
                  >
                    <CardHeader>
                      <CardTitle className="font-mono truncate">{gs.name}</CardTitle>
                      <div className="flex items-center gap-1.5 shrink-0">
                        {cgcs && <Badge variant="info">CGCS2000</Badge>}
                        <Badge variant={gs.built_in ? 'secondary' : 'sync'}>
                          {gs.built_in ? tr('Built-in', '内置') : tr('Custom', '自定义')}
                        </Badge>
                      </div>
                    </CardHeader>
                    <CardContent className="p-5 text-sm space-y-3">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-text-muted">{tr('CRS', '空间参考系')}</span>
                        <span className="inline-flex items-center rounded-md border border-accent/35 bg-accent-soft px-2.5 py-0.5 font-mono text-xs font-semibold text-accent">
                          {gs.crs}
                        </span>
                      </div>
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-text-muted">{tr('Tile Size', '瓦片尺寸')}</span>
                        <span className="font-mono text-text-primary tabular-nums">
                          {gs.tile_width} × {gs.tile_height} px
                        </span>
                      </div>
                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-text-muted">{tr('Zoom Pyramid', '缩放金字塔')}</span>
                          <span className="font-mono text-text-primary tabular-nums">
                            Z0 – Z{Math.max(0, gs.levels - 1)} (
                            {tr(`${gs.levels} levels`, `${gs.levels} 级`)})
                          </span>
                        </div>
                        <div className="h-2 w-full rounded-full bg-bg-active overflow-hidden">
                          <div
                            className="h-full rounded-full bg-accent"
                            style={{ width: `${depthPct}%` }}
                          />
                        </div>
                      </div>
                      <div className="gs-code-surface rounded-lg border border-border-subtle px-3 py-2 font-mono text-xs text-text-muted truncate tabular-nums">
                        [{gs.extent.min_x}, {gs.extent.min_y}, {gs.extent.max_x},{' '}
                        {gs.extent.max_y}]
                      </div>
                      <div className="flex items-center justify-end pt-1">
                        <Button
                          size="sm"
                          variant="subtle"
                          leftIcon={<Rocket className="h-3.5 w-3.5" />}
                          onClick={(e) => {
                            e.stopPropagation();
                            setQuickGridSet(gs.name);
                            setSelectedGridSet(gs);
                            setActiveTab('layers');
                          }}
                        >
                          {tr('Use in Launcher', '用于切图发射器')}
                        </Button>
                      </div>
                    </CardContent>
                  </Card>
                );
              })}
            </div>

            <Card elevated className="h-fit sticky top-0">
              <CardHeader>
                <div className="min-w-0">
                  <CardTitle className="truncate">
                    {activeGridSet
                      ? tr(`Tile Matrix: ${activeGridSet.name}`, `分层矩阵：${activeGridSet.name}`)
                      : tr('Select a GridSet', '选择一个网格集')}
                  </CardTitle>
                  {activeGridSet && (
                    <p className="text-xs font-mono text-accent mt-1">
                      {activeGridSet.crs} · {activeGridSet.tile_width}×{activeGridSet.tile_height}px
                    </p>
                  )}
                </div>
                {activeGridSet && (
                  <Badge variant="outline" className="font-mono shrink-0">
                    Z0–Z{Math.max(0, activeGridSet.levels - 1)}
                  </Badge>
                )}
              </CardHeader>
              <CardContent className="p-5">
                {activeGridSet ? (
                  <div className="max-h-[480px] overflow-auto rounded-xl border border-border-subtle">
                    <table className="w-full text-left font-mono text-xs tabular-nums">
                      <thead className="sticky top-0 bg-bg-panel border-b border-border-subtle text-text-muted">
                        <tr>
                          <th className="px-3 py-2.5">{tr('Level', '层级')}</th>
                          <th className="px-3 py-2.5">{tr('Matrix (Cols×Rows)', '瓦片矩阵 (列×行)')}</th>
                          <th className="px-3 py-2.5 text-right">{tr('Resolution', '分辨率')}</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-border-subtle/60 bg-bg-surface">
                        {Array.from({ length: Math.min(activeGridSet.levels, 22) }).map((_, z) => {
                          const spanX = activeGridSet.extent.max_x - activeGridSet.extent.min_x;
                          const spanY = activeGridSet.extent.max_y - activeGridSet.extent.min_y;
                          const isGeo = Math.abs(spanX) <= 360.5;
                          const cols = isGeo ? Math.pow(2, z + 1) : Math.pow(2, z);
                          const rows = Math.pow(2, z);
                          const res = spanY / (rows * activeGridSet.tile_height);
                          return (
                            <tr key={z} className="hover:bg-bg-hover/60 transition-colors">
                              <td className="px-3 py-2 text-accent font-semibold">Z{z}</td>
                              <td className="px-3 py-2 text-text-primary">
                                {cols.toLocaleString()} × {rows.toLocaleString()}
                              </td>
                              <td className="px-3 py-2 text-right text-text-secondary">
                                {res >= 0.01 ? res.toFixed(4) : res.toExponential(3)}
                              </td>
                            </tr>
                          );
                        })}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <p className="text-sm text-text-muted">
                    {tr(
                      'Click any GridSet card on the left to inspect its OGC 2D TileMatrixSet resolutions.',
                      '点击左侧任意网格集卡片，即可查看其 OGC 2D TileMatrixSet 各级分辨率明细。',
                    )}
                  </p>
                )}
              </CardContent>
            </Card>
          </div>
        </TabsContent>
      </Tabs>

      {/* Edit Tile Layer Dialog */}
      <Dialog open={Boolean(editingLayer)} onOpenChange={(o) => !o && setEditingLayer(null)}>
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>
              {tr('Tile Cache Config', '瓦片缓存配置')}: {editingLayer?.layer_name}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'Configure GridSets, output formats, meta-tiling buffer, cache TTLs, and parameter filters.',
                '配置网格集、输出格式、元切片缓冲、缓存过期时间及参数过滤器。',
              )}
            </DialogDescription>
          </DialogHeader>
          {editingLayer && (
            <DialogBody className="space-y-4">
              <Switch
                checked={editingLayer.enabled}
                onCheckedChange={(v) => setEditingLayer({ ...editingLayer, enabled: v })}
                label={tr('Enable Tile Caching', '启用瓦片缓存')}
                description={tr(
                  'Serve WMTS / XYZ / MVT requests through L1 Moka memory & L2 persistent tiers.',
                  '通过 L1 Moka 内存层与 L2 持久化层响应 WMTS / XYZ / MVT 瓦片请求。',
                )}
              />

              <div>
                <FieldLabel>{tr('Enabled GridSets', '已启用网格集')}</FieldLabel>
                <div className="flex flex-wrap gap-1.5">
                  {gridSets.map((gs) => {
                    const active = editingLayer.gridsets.includes(gs.name);
                    return (
                      <button
                        key={gs.name}
                        type="button"
                        onClick={() =>
                          setEditingLayer({
                            ...editingLayer,
                            gridsets: active
                              ? editingLayer.gridsets.filter((x) => x !== gs.name)
                              : [...editingLayer.gridsets, gs.name],
                          })
                        }
                        className={cn(
                          'rounded-full border px-2.5 py-1 font-mono text-xs transition-colors cursor-pointer',
                          active
                            ? 'border-accent bg-accent-soft text-accent font-semibold'
                            : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                        )}
                      >
                        {gs.name} ({gs.crs})
                      </button>
                    );
                  })}
                </div>
              </div>

              <div>
                <FieldLabel>{tr('Cached Tile Formats', '缓存瓦片格式')}</FieldLabel>
                <div className="flex flex-wrap gap-1.5">
                  {TILE_FORMATS.map((fmt) => {
                    const active = editingLayer.formats.includes(fmt);
                    return (
                      <button
                        key={fmt}
                        type="button"
                        onClick={() =>
                          setEditingLayer({
                            ...editingLayer,
                            formats: active
                              ? editingLayer.formats.filter((x) => x !== fmt)
                              : [...editingLayer.formats, fmt],
                          })
                        }
                        className={cn(
                          'rounded-full border px-2.5 py-1 font-mono text-xs transition-colors cursor-pointer',
                          active
                            ? 'border-accent bg-accent-soft text-accent font-semibold'
                            : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                        )}
                      >
                        {fmt}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="grid grid-cols-2 sm:grid-cols-5 gap-3">
                <div>
                  <FieldLabel>{tr('Meta-Tile X', '元切片 X')}</FieldLabel>
                  <Input
                    inputSize="sm"
                    type="number"
                    min={1}
                    max={16}
                    value={editingLayer.meta_tiling_x}
                    onChange={(e) =>
                      setEditingLayer({ ...editingLayer, meta_tiling_x: Number(e.target.value) })
                    }
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Meta-Tile Y', '元切片 Y')}</FieldLabel>
                  <Input
                    inputSize="sm"
                    type="number"
                    min={1}
                    max={16}
                    value={editingLayer.meta_tiling_y}
                    onChange={(e) =>
                      setEditingLayer({ ...editingLayer, meta_tiling_y: Number(e.target.value) })
                    }
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Gutter (px)', '缓冲区 (px)')}</FieldLabel>
                  <Input
                    inputSize="sm"
                    type="number"
                    min={0}
                    max={128}
                    value={editingLayer.gutter_px}
                    onChange={(e) =>
                      setEditingLayer({ ...editingLayer, gutter_px: Number(e.target.value) })
                    }
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Server TTL (s)', '服务端 TTL (秒)')}</FieldLabel>
                  <Input
                    inputSize="sm"
                    type="number"
                    min={0}
                    value={editingLayer.expire_cache_secs}
                    onChange={(e) =>
                      setEditingLayer({
                        ...editingLayer,
                        expire_cache_secs: Number(e.target.value),
                      })
                    }
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Client TTL (s)', '客户端 TTL (秒)')}</FieldLabel>
                  <Input
                    inputSize="sm"
                    type="number"
                    min={0}
                    value={editingLayer.expire_client_secs}
                    onChange={(e) =>
                      setEditingLayer({
                        ...editingLayer,
                        expire_client_secs: Number(e.target.value),
                      })
                    }
                  />
                </div>
              </div>

              <div>
                <FieldLabel>
                  {tr(
                    'Parameter Filters (comma-separated: STYLES, TIME, CQL_FILTER)',
                    '参数过滤器（逗号分隔：STYLES, TIME, CQL_FILTER）',
                  )}
                </FieldLabel>
                <Input
                  inputSize="sm"
                  className="font-mono"
                  value={editingLayer.parameter_filters.join(', ')}
                  onChange={(e) =>
                    setEditingLayer({
                      ...editingLayer,
                      parameter_filters: e.target.value
                        .split(',')
                        .map((s) => s.trim())
                        .filter(Boolean),
                    })
                  }
                />
              </div>
            </DialogBody>
          )}
          <DialogFooter>
            <Button variant="ghost" onClick={() => setEditingLayer(null)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="primary"
              loading={updateLayerMutation.isPending}
              onClick={() => editingLayer && updateLayerMutation.mutate(editingLayer)}
            >
              {tr('Save Tile Layer', '保存图层配置')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Seed / Reseed / Truncate Launch Dialog */}
      <Dialog open={Boolean(seedLayer)} onOpenChange={(o) => !o && setSeedLayer(null)}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Flame className="h-4 w-4 text-accent" />
              {tr('Launch Tile Cache Job', '发起瓦片缓存任务')}: {seedLayer?.layer_name}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'Runs asynchronously in the Background Task Queue with live progress tracking and cancellation.',
                '在后台任务队列中异步执行，支持实时进度追踪与任务取消。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3.5">
            <div className="grid grid-cols-3 gap-2">
              {(['SEED', 'RESEED', 'TRUNCATE'] as const).map((op) => (
                <Button
                  key={op}
                  size="sm"
                  variant={
                    seedOp === op
                      ? op === 'TRUNCATE'
                        ? 'destructive'
                        : op === 'RESEED'
                          ? 'warning'
                          : 'primary'
                      : 'outline'
                  }
                  onClick={() => setSeedOp(op)}
                >
                  {op}
                </Button>
              ))}
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <FieldLabel>{tr('GridSet', '网格集')}</FieldLabel>
                <Select
                  size="sm"
                  value={seedGridSet}
                  onValueChange={setSeedGridSet}
                  options={gridSets.map((g) => ({
                    value: g.name,
                    label: `${g.name} (${g.crs})`,
                  }))}
                />
              </div>
              <div>
                <FieldLabel>{tr('Tile Format', '瓦片格式')}</FieldLabel>
                <Select
                  size="sm"
                  value={seedFormat}
                  onValueChange={setSeedFormat}
                  options={TILE_FORMATS.map((f) => ({ value: f, label: f }))}
                />
              </div>
            </div>

            <Slider
              label={tr('Zoom Level Range (Start – Stop)', '缩放层级范围（起始 – 终止）')}
              min={0}
              max={18}
              step={1}
              value={seedZoomRange}
              formatValue={(v) => `Z${v}`}
              onValueChange={(vals) => {
                if (vals.length === 2 && vals[0] !== undefined && vals[1] !== undefined) {
                  setSeedZoomRange([vals[0], vals[1]]);
                }
              }}
            />

            <div>
              <FieldLabel>{tr('Worker Concurrency Threads', '并发工作线程数')}</FieldLabel>
              <Input
                inputSize="sm"
                type="number"
                min={1}
                max={32}
                value={seedConcurrency}
                onChange={(e) => setSeedConcurrency(Number(e.target.value))}
              />
            </div>

            <div className="space-y-2 rounded-lg border border-border-subtle bg-bg-panel/40 p-3">
              <Switch
                checked={seedUseBbox}
                onCheckedChange={setSeedUseBbox}
                label={tr('Restrict to Custom Bounding Box', '限定自定义空间范围 (BBOX)')}
              />
              {seedUseBbox && (
                <div className="grid grid-cols-2 gap-2 pt-1">
                  {(['min_x', 'min_y', 'max_x', 'max_y'] as const).map((k) => (
                    <div key={k}>
                      <FieldLabel>{k.toUpperCase()}</FieldLabel>
                      <Input
                        inputSize="sm"
                        type="number"
                        step="any"
                        className="font-mono"
                        value={seedBbox[k]}
                        onChange={(e) => setSeedBbox({ ...seedBbox, [k]: Number(e.target.value) })}
                      />
                    </div>
                  ))}
                </div>
              )}
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setSeedLayer(null)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant={
                seedOp === 'TRUNCATE'
                  ? 'destructive'
                  : seedOp === 'RESEED'
                    ? 'warning'
                    : 'primary'
              }
              loading={seedMutation.isPending}
              onClick={() => seedMutation.mutate()}
            >
              {tr(`Start ${seedOp} Task`, `启动 ${seedOp} 任务`)}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Create GridSet Dialog (incl. CGCS2000 presets) */}
      <Dialog open={gridModalOpen} onOpenChange={setGridModalOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>
              {tr('Create Custom GridSet (TileMatrixSet)', '创建自定义网格集 (TileMatrixSet)')}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'Pick a CGCS2000 / WebMercator preset or define custom CRS bounds and zoom pyramid depth.',
                '选择 CGCS2000 / WebMercator 预设，或自定义空间参考范围与金字塔层级深度。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3">
            <div className="flex flex-wrap gap-1.5">
              {GRIDSET_PRESETS.map((p) => (
                <Button
                  key={p.label}
                  size="xs"
                  variant="outline"
                  onClick={() => setNewGrid({ ...p.spec, extent: { ...p.spec.extent } })}
                >
                  {tr(p.label, p.labelZh)}
                </Button>
              ))}
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <FieldLabel required>{tr('GridSet Name', '网格集名称')}</FieldLabel>
                <Input
                  className="font-mono"
                  value={newGrid.name}
                  onChange={(e) => setNewGrid({ ...newGrid, name: e.target.value })}
                />
              </div>
              <div>
                <FieldLabel required>{tr('CRS Code', '坐标系代码')}</FieldLabel>
                <Input
                  className="font-mono"
                  value={newGrid.crs}
                  onChange={(e) => setNewGrid({ ...newGrid, crs: e.target.value })}
                />
              </div>
              <div>
                <FieldLabel>{tr('Tile Width × Height', '瓦片宽 × 高')}</FieldLabel>
                <div className="flex items-center gap-1.5">
                  <Input
                    inputSize="sm"
                    type="number"
                    value={newGrid.tile_width}
                    onChange={(e) =>
                      setNewGrid({ ...newGrid, tile_width: Number(e.target.value) })
                    }
                  />
                  <span className="text-text-muted">×</span>
                  <Input
                    inputSize="sm"
                    type="number"
                    value={newGrid.tile_height}
                    onChange={(e) =>
                      setNewGrid({ ...newGrid, tile_height: Number(e.target.value) })
                    }
                  />
                </div>
              </div>
              <div>
                <FieldLabel>{tr('Zoom Levels', '缩放级数')}</FieldLabel>
                <Input
                  inputSize="sm"
                  type="number"
                  min={1}
                  max={24}
                  value={newGrid.levels}
                  onChange={(e) => setNewGrid({ ...newGrid, levels: Number(e.target.value) })}
                />
              </div>
            </div>
            <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
              {(['min_x', 'min_y', 'max_x', 'max_y'] as const).map((k) => (
                <div key={k}>
                  <FieldLabel>{k.toUpperCase()}</FieldLabel>
                  <Input
                    inputSize="sm"
                    type="number"
                    step="any"
                    className="font-mono"
                    value={newGrid.extent[k]}
                    onChange={(e) =>
                      setNewGrid({
                        ...newGrid,
                        extent: { ...newGrid.extent, [k]: Number(e.target.value) },
                      })
                    }
                  />
                </div>
              ))}
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setGridModalOpen(false)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="primary"
              loading={createGridSetMutation.isPending}
              disabled={!newGrid.name.trim() || !newGrid.crs.trim()}
              onClick={() => createGridSetMutation.mutate()}
            >
              {tr('Create GridSet', '创建网格集')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
