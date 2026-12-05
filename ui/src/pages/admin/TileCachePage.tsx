import { useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Database,
  Edit3,
  Eraser,
  Flame,
  Grid2x2,
  HardDrive,
  Layers,
  Play,
  Plus,
  Zap,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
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
  type ColumnDef,
} from '@/components/ui';
import { AdminPageHeader, FieldLabel, RefreshButton, StatusPill } from './shared';

const TILE_FORMATS = [
  'image/png',
  'image/png8',
  'image/jpeg',
  'image/webp',
  'application/vnd.mapbox-vector-tile',
];

const BUILTIN_GRIDSET_FALLBACK: GridSetInfo[] = [
  {
    name: 'WebMercatorQuad',
    crs: 'EPSG:3857',
    tile_width: 256,
    tile_height: 256,
    extent: { min_x: -20037508.3428, min_y: -20037508.3428, max_x: 20037508.3428, max_y: 20037508.3428 },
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

const GRIDSET_PRESETS: Array<{ label: string; spec: Omit<GridSetInfo, 'built_in'> }> = [
  {
    label: 'CGCS2000 Tianditu (EPSG:4490)',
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
    spec: {
      name: 'WebMercatorQuad_512',
      crs: 'EPSG:3857',
      tile_width: 512,
      tile_height: 512,
      extent: { min_x: -20037508.3428, min_y: -20037508.3428, max_x: 20037508.3428, max_y: 20037508.3428 },
      levels: 20,
    },
  },
];

export function TileCachePage() {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [activeTab, setActiveTab] = useState('layers');

  // Edit tile layer dialog
  const [editingLayer, setEditingLayer] = useState<TileLayerConfig | null>(null);

  // Seed / Truncate dialog
  const [seedLayer, setSeedLayer] = useState<TileLayerConfig | null>(null);
  const [seedOp, setSeedOp] = useState<SeedTaskRequest['operation']>('SEED');
  const [seedGridSet, setSeedGridSet] = useState('WebMercatorQuad');
  const [seedFormat, setSeedFormat] = useState('image/png');
  const [seedZoomRange, setSeedZoomRange] = useState<[number, number]>([0, 10]);
  const [seedConcurrency, setSeedConcurrency] = useState(4);
  const [seedUseBbox, setSeedUseBbox] = useState(false);
  const [seedBbox, setSeedBbox] = useState({ min_x: 73.5, min_y: 18.0, max_x: 135.1, max_y: 53.6 });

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

  const stats = statsQuery.data;
  const tileLayers = layersQuery.data ?? [];
  const gridSets = useMemo(
    () => (gridSetsQuery.data && gridSetsQuery.data.length > 0 ? gridSetsQuery.data : BUILTIN_GRIDSET_FALLBACK),
    [gridSetsQuery.data],
  );

  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tile-cache'] });
  };

  const updateLayerMutation = useMutation({
    mutationFn: (cfg: TileLayerConfig) => apiClient.tileCache.updateLayer(cfg.layer_id, cfg),
    onSuccess: (updated) => {
      toast.success('Tile cache config saved', updated.layer_name);
      invalidate();
      setEditingLayer(null);
    },
  });

  const seedMutation = useMutation({
    mutationFn: () => {
      if (!seedLayer) throw new Error('No layer selected');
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
      toast.success(`${seedOp} task submitted`, `${task.title} (ID: ${task.id.slice(0, 8)}…)`);
      setSeedLayer(null);
      void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tasks'] });
      navigate('/tasks');
    },
  });

  const createGridSetMutation = useMutation({
    mutationFn: () => apiClient.tileCache.createGridSet(newGrid),
    onSuccess: (created) => {
      toast.success('GridSet created', `${created.name} (${created.crs})`);
      invalidate();
      setGridModalOpen(false);
      setSelectedGridSet(created);
    },
  });

  const openSeedDialog = (layer: TileLayerConfig, op: SeedTaskRequest['operation']) => {
    setSeedLayer(layer);
    setSeedOp(op);
    setSeedGridSet(layer.gridsets[0] ?? gridSets[0]?.name ?? 'WebMercatorQuad');
    setSeedFormat(layer.formats[0] ?? 'image/png');
    setSeedZoomRange([0, 8]);
    setSeedUseBbox(false);
  };

  const layerColumns = useMemo<ColumnDef<TileLayerConfig, unknown>[]>(
    () => [
      {
        accessorKey: 'layer_name',
        header: 'Cached Layer',
        cell: ({ row }) => (
          <span className="font-mono font-medium text-text-primary">{row.original.layer_name}</span>
        ),
      },
      {
        accessorKey: 'enabled',
        header: 'Status',
        cell: ({ row }) => <StatusPill enabled={row.original.enabled} />,
      },
      {
        accessorKey: 'gridsets',
        header: 'GridSets',
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.gridsets.map((g) => (
              <Badge key={g} variant="outline" className="font-mono text-[10px]">
                {g}
              </Badge>
            ))}
          </div>
        ),
      },
      {
        accessorKey: 'formats',
        header: 'Formats',
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.formats.map((f) => (
              <Badge key={f} variant="secondary" className="text-[10px]">
                {f.replace('image/', '').replace('application/vnd.mapbox-vector-tile', 'MVT')}
              </Badge>
            ))}
          </div>
        ),
      },
      {
        id: 'meta',
        header: 'Meta-Tile / Gutter',
        enableSorting: false,
        cell: ({ row }) => (
          <span className="font-mono text-xs tabular-nums">
            {row.original.meta_tiling_x}×{row.original.meta_tiling_y} · {row.original.gutter_px}px
          </span>
        ),
      },
      {
        accessorKey: 'disk_usage_bytes',
        header: 'Disk Usage',
        cell: ({ row }) => (
          <span className="font-mono tabular-nums">{formatBytes(row.original.disk_usage_bytes)}</span>
        ),
      },
      {
        id: 'actions',
        header: 'Actions',
        enableSorting: false,
        cell: ({ row }) => {
          const cfg = row.original;
          return (
            <div className="flex items-center gap-1" onClick={(e) => e.stopPropagation()}>
              <Button
                size="xs"
                variant="subtle"
                leftIcon={<Play className="h-3 w-3" />}
                onClick={() => openSeedDialog(cfg, 'SEED')}
              >
                Seed
              </Button>
              <Button
                size="xs"
                variant="ghost"
                className="text-status-warn"
                leftIcon={<Eraser className="h-3 w-3" />}
                onClick={() => openSeedDialog(cfg, 'TRUNCATE')}
              >
                Truncate
              </Button>
              <Button
                size="xs"
                variant="ghost"
                onClick={() =>
                  setEditingLayer({
                    ...cfg,
                    gridsets: [...cfg.gridsets],
                    formats: [...cfg.formats],
                    parameter_filters: [...cfg.parameter_filters],
                  })
                }
              >
                <Edit3 className="h-3 w-3" />
              </Button>
            </div>
          );
        },
      },
    ],
    [gridSets],
  );

  const l2Pct =
    stats?.l2_quota_bytes && stats.l2_quota_bytes > 0
      ? Math.min(100, Math.round((stats.l2_bytes / stats.l2_quota_bytes) * 100))
      : null;

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Tile Cache (Rust GWC) & GridSets"
        subtitle="Manage L1 memory & L2 disk/object-store tile caching, CGCS2000 / WebMercator GridSets, meta-tiling, and seed/truncate jobs."
        icon={<Grid2x2 className="h-4 w-4" />}
        actions={
          <>
            <RefreshButton loading={statsQuery.isFetching || layersQuery.isFetching} onClick={invalidate} />
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={() => {
                setNewGrid({ ...GRIDSET_PRESETS[0]!.spec });
                setGridModalOpen(true);
              }}
            >
              New GridSet
            </Button>
          </>
        }
      />

      {/* Cache Telemetry Bar */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3 border-b border-border-subtle bg-bg-panel/40 px-4 py-3 shrink-0">
        <StatCard
          label="L1 Memory Hit Ratio"
          value={stats ? `${(stats.l1_hit_ratio * 100).toFixed(1)}%` : '—'}
          sublabel={
            stats ? `${stats.l1_entries.toLocaleString()} entries · ${formatBytes(stats.l1_bytes)}` : 'In-memory Moka cache'
          }
          icon={<Zap className="h-4 w-4" />}
        />
        <StatCard
          label="L2 Persistent Hit Ratio"
          value={stats ? `${(stats.l2_hit_ratio * 100).toFixed(1)}%` : '—'}
          sublabel={stats ? `Backend: ${stats.l2_backend}` : 'Disk / MBTiles / Object Store'}
          icon={<Database className="h-4 w-4" />}
        />
        <StatCard
          label="L2 Storage Used"
          value={stats ? formatBytes(stats.l2_bytes) : '—'}
          sublabel={
            stats?.l2_quota_bytes
              ? `${l2Pct}% of ${formatBytes(stats.l2_quota_bytes)} quota`
              : 'Unlimited quota'
          }
          icon={<HardDrive className="h-4 w-4" />}
        />
        <StatCard
          label="Cached Layers / GridSets"
          value={`${tileLayers.length} / ${gridSets.length}`}
          sublabel="Includes CGCS2000 & WebMercatorQuad"
          icon={<Layers className="h-4 w-4" />}
        />
      </div>

      <Tabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <TabsList className="shrink-0">
          <TabsTrigger value="layers">Cached Layers ({tileLayers.length})</TabsTrigger>
          <TabsTrigger value="gridsets">GridSets &amp; CGCS2000 ({gridSets.length})</TabsTrigger>
        </TabsList>

        <TabsContent value="layers" className="flex-1 overflow-hidden p-4">
          <DataTable
            data={tileLayers}
            columns={layerColumns}
            loading={layersQuery.isLoading}
            getRowId={(r) => r.layer_id}
            emptyMessage="No tile-cached layers yet. Enable TileCache on any layer to configure meta-tiling and seeding."
          />
        </TabsContent>

        <TabsContent value="gridsets" className="flex-1 overflow-auto p-4">
          <div className="grid grid-cols-1 lg:grid-cols-3 gap-4">
            <div className="lg:col-span-2 grid grid-cols-1 md:grid-cols-2 gap-3">
              {gridSets.map((gs) => {
                const isCgcs = gs.crs.includes('4490') || gs.crs.includes('452') || gs.crs.includes('454');
                const selected = selectedGridSet?.name === gs.name;
                return (
                  <Card
                    key={gs.name}
                    onClick={() => setSelectedGridSet(gs)}
                    className={cn(
                      'cursor-pointer transition-colors',
                      selected ? 'border-accent bg-accent-soft/20' : 'hover:border-border-strong',
                    )}
                  >
                    <CardHeader className="py-2.5">
                      <CardTitle className="font-mono text-xs truncate">{gs.name}</CardTitle>
                      <div className="flex items-center gap-1">
                        {isCgcs && <Badge variant="info">CGCS2000</Badge>}
                        <Badge variant={gs.built_in ? 'default' : 'outline'}>
                          {gs.built_in ? 'Built-in' : 'Custom'}
                        </Badge>
                      </div>
                    </CardHeader>
                    <CardContent className="p-3 text-xs space-y-1.5">
                      <div className="flex justify-between">
                        <span className="text-text-muted">CRS</span>
                        <span className="font-mono font-semibold text-accent">{gs.crs}</span>
                      </div>
                      <div className="flex justify-between">
                        <span className="text-text-muted">Tile Size</span>
                        <span className="font-mono">
                          {gs.tile_width} × {gs.tile_height} px
                        </span>
                      </div>
                      <div className="flex justify-between">
                        <span className="text-text-muted">Zoom Levels</span>
                        <span className="font-mono">0 .. {gs.levels - 1} ({gs.levels})</span>
                      </div>
                      <div className="pt-1 border-t border-border-subtle font-mono text-[10px] text-text-muted truncate">
                        Extent: [{gs.extent.min_x}, {gs.extent.min_y}, {gs.extent.max_x}, {gs.extent.max_y}]
                      </div>
                    </CardContent>
                  </Card>
                );
              })}
            </div>

            <Card className="h-fit">
              <CardHeader className="py-2.5">
                <CardTitle className="text-xs">
                  {selectedGridSet ? `TileMatrix Levels: ${selectedGridSet.name}` : 'Select a GridSet'}
                </CardTitle>
              </CardHeader>
              <CardContent className="p-3">
                {selectedGridSet ? (
                  <div className="max-h-[380px] overflow-auto">
                    <table className="w-full text-left font-mono text-[11px] tabular-nums">
                      <thead className="sticky top-0 bg-bg-surface border-b border-border-subtle text-text-muted">
                        <tr>
                          <th className="py-1">Z</th>
                          <th className="py-1">Matrix (W×H)</th>
                          <th className="py-1 text-right">Units / px</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-border-subtle/60">
                        {Array.from({ length: Math.min(selectedGridSet.levels, 22) }).map((_, z) => {
                          const spanX = selectedGridSet.extent.max_x - selectedGridSet.extent.min_x;
                          const spanY = selectedGridSet.extent.max_y - selectedGridSet.extent.min_y;
                          const isGeo = Math.abs(spanX) <= 360.5;
                          const cols = isGeo ? Math.pow(2, z + 1) : Math.pow(2, z);
                          const rows = Math.pow(2, z);
                          const res = spanY / (rows * selectedGridSet.tile_height);
                          return (
                            <tr key={z}>
                              <td className="py-1 text-accent font-semibold">Z{z}</td>
                              <td className="py-1">
                                {cols.toLocaleString()} × {rows.toLocaleString()}
                              </td>
                              <td className="py-1 text-right text-text-secondary">
                                {res >= 0.01 ? res.toFixed(4) : res.toExponential(3)}
                              </td>
                            </tr>
                          );
                        })}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <p className="text-xs text-text-muted">
                    Click any GridSet card to inspect its OGC 2D TileMatrixSet zoom resolutions.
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
            <DialogTitle>Tile Cache Config: {editingLayer?.layer_name}</DialogTitle>
          </DialogHeader>
          {editingLayer && (
            <DialogBody className="space-y-4">
              <Switch
                checked={editingLayer.enabled}
                onCheckedChange={(v) => setEditingLayer({ ...editingLayer, enabled: v })}
                label="Enable Tile Caching"
              />

              <div>
                <FieldLabel>Enabled GridSets</FieldLabel>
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
                          'rounded-full border px-2.5 py-0.5 font-mono text-xs cursor-pointer',
                          active
                            ? 'border-accent bg-accent-soft text-accent font-semibold'
                            : 'border-border-default bg-bg-surface text-text-secondary',
                        )}
                      >
                        {gs.name} ({gs.crs})
                      </button>
                    );
                  })}
                </div>
              </div>

              <div>
                <FieldLabel>Cached Tile Formats</FieldLabel>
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
                          'rounded-full border px-2.5 py-0.5 font-mono text-xs cursor-pointer',
                          active
                            ? 'border-accent bg-accent-soft text-accent font-semibold'
                            : 'border-border-default bg-bg-surface text-text-secondary',
                        )}
                      >
                        {fmt}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
                <div>
                  <FieldLabel>Meta-Tile X</FieldLabel>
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
                  <FieldLabel>Meta-Tile Y</FieldLabel>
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
                  <FieldLabel>Gutter (px)</FieldLabel>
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
                  <FieldLabel>Client TTL (s)</FieldLabel>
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
                <FieldLabel>Parameter Filters (comma-separated: STYLES, TIME, CQL_FILTER)</FieldLabel>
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
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={updateLayerMutation.isPending}
              onClick={() => editingLayer && updateLayerMutation.mutate(editingLayer)}
            >
              Save Tile Layer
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
              Launch Tile Cache Job: {seedLayer?.layer_name}
            </DialogTitle>
            <DialogDescription>
              Runs asynchronously in the Background Task Center with live progress tracking and cancellation.
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3.5">
            <div className="grid grid-cols-3 gap-2">
              {(['SEED', 'RESEED', 'TRUNCATE'] as const).map((op) => (
                <Button
                  key={op}
                  size="sm"
                  variant={seedOp === op ? (op === 'TRUNCATE' ? 'destructive' : 'primary') : 'outline'}
                  onClick={() => setSeedOp(op)}
                >
                  {op}
                </Button>
              ))}
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <FieldLabel>GridSet</FieldLabel>
                <Select
                  size="sm"
                  value={seedGridSet}
                  onValueChange={setSeedGridSet}
                  options={gridSets.map((g) => ({ value: g.name, label: `${g.name} (${g.crs})` }))}
                />
              </div>
              <div>
                <FieldLabel>Tile Format</FieldLabel>
                <Select
                  size="sm"
                  value={seedFormat}
                  onValueChange={setSeedFormat}
                  options={TILE_FORMATS.map((f) => ({ value: f, label: f }))}
                />
              </div>
            </div>

            <Slider
              label="Zoom Level Range (Start – Stop)"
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
              <FieldLabel>Worker Concurrency Threads</FieldLabel>
              <Input
                inputSize="sm"
                type="number"
                min={1}
                max={32}
                value={seedConcurrency}
                onChange={(e) => setSeedConcurrency(Number(e.target.value))}
              />
            </div>

            <div className="space-y-2 rounded-md border border-border-subtle bg-bg-panel/40 p-3">
              <Switch
                checked={seedUseBbox}
                onCheckedChange={setSeedUseBbox}
                label="Restrict to Custom Bounding Box"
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
              Cancel
            </Button>
            <Button
              variant={seedOp === 'TRUNCATE' ? 'destructive' : 'primary'}
              loading={seedMutation.isPending}
              onClick={() => seedMutation.mutate()}
            >
              Start {seedOp} Task
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Create GridSet Dialog (incl. CGCS2000 presets) */}
      <Dialog open={gridModalOpen} onOpenChange={setGridModalOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>Create Custom GridSet (TileMatrixSet)</DialogTitle>
            <DialogDescription>
              Pick a CGCS2000 / WebMercator preset or define custom CRS bounds and zoom pyramid depth.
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
                  {p.label}
                </Button>
              ))}
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <FieldLabel required>GridSet Name</FieldLabel>
                <Input
                  className="font-mono"
                  value={newGrid.name}
                  onChange={(e) => setNewGrid({ ...newGrid, name: e.target.value })}
                />
              </div>
              <div>
                <FieldLabel required>CRS Code</FieldLabel>
                <Input
                  className="font-mono"
                  value={newGrid.crs}
                  onChange={(e) => setNewGrid({ ...newGrid, crs: e.target.value })}
                />
              </div>
              <div>
                <FieldLabel>Tile Width × Height</FieldLabel>
                <div className="flex items-center gap-1.5">
                  <Input
                    inputSize="sm"
                    type="number"
                    value={newGrid.tile_width}
                    onChange={(e) => setNewGrid({ ...newGrid, tile_width: Number(e.target.value) })}
                  />
                  <span>×</span>
                  <Input
                    inputSize="sm"
                    type="number"
                    value={newGrid.tile_height}
                    onChange={(e) => setNewGrid({ ...newGrid, tile_height: Number(e.target.value) })}
                  />
                </div>
              </div>
              <div>
                <FieldLabel>Zoom Levels</FieldLabel>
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
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={createGridSetMutation.isPending}
              disabled={!newGrid.name.trim() || !newGrid.crs.trim()}
              onClick={() => createGridSetMutation.mutate()}
            >
              Create GridSet
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
