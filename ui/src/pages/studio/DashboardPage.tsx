import React, { useMemo, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Activity,
  AlertTriangle,
  ArrowUpRight,
  CheckCircle2,
  Cpu,
  Database,
  Folder,
  FolderPlus,
  Gauge,
  Grid2x2,
  HardDrive,
  Layers,
  Map as MapIcon,
  Palette,
  RefreshCw,
  RotateCcw,
  Server,
  Shield,
  ShieldAlert,
  Sparkles,
  Upload,
  WifiOff,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  useCatalogEventStream,
  type CatalogSseEvent,
  type CreateWorkspaceRequest,
} from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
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
  cn,
  formatBytes,
  formatDurationMs,
} from '@/components/ui';
import { formatPct, formatRelativeTime, formatUptime, useStudioTr } from './studioUtils';

interface FeedItem {
  id: string;
  timestamp: string;
  entityType: string;
  op: string;
  summary: string;
  actor?: string;
  revision?: number;
  live?: boolean;
}

export function DashboardPage() {
  const tr = useStudioTr();
  const navigate = useNavigate();
  const platform = usePlatform();
  const queryClient = useQueryClient();

  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const localSession = useInstanceStore((s) => s.localSession);
  const remoteProfiles = useInstanceStore((s) => s.remoteProfiles);
  const connectionState = useInstanceStore((s) => s.connectionState);
  const connectionError = useInstanceStore((s) => s.connectionError);
  const catalogRevision = useInstanceStore((s) => s.catalogRevision);
  const setLocalSession = useInstanceStore((s) => s.setLocalSession);
  const setRemoteModalOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);

  const [liveFeed, setLiveFeed] = useState<FeedItem[]>([]);
  const [dropActive, setDropActive] = useState(false);
  const [restarting, setRestarting] = useState(false);

  // Quick Create Workspace dialog state
  const [wsDialogOpen, setWsDialogOpen] = useState(false);
  const [wsName, setWsName] = useState('');
  const [wsNamespace, setWsNamespace] = useState('urn:geoserver-rs:ns:default');
  const [wsDefault, setWsDefault] = useState(false);
  const [wsIsolated, setWsIsolated] = useState(false);
  const [wsDesc, setWsDesc] = useState('');

  const isLocal = activeInstanceId === 'local';
  const activeRemote = remoteProfiles.find((p) => p.id === activeInstanceId);

  const statusQuery = useQuery({
    queryKey: queryKeys.systemStatus(activeInstanceId),
    queryFn: () => apiClient.system.status({ silent: true }),
    refetchInterval: 10_000,
    retry: false,
  });

  const metricsQuery = useQuery({
    queryKey: queryKeys.systemMetrics(activeInstanceId),
    queryFn: () => apiClient.system.metricsSummary(),
    refetchInterval: 5_000,
    retry: false,
  });

  const modulesQuery = useQuery({
    queryKey: queryKeys.systemModules(activeInstanceId),
    queryFn: () => apiClient.system.modules(),
    retry: false,
  });

  const tileStatsQuery = useQuery({
    queryKey: queryKeys.tileCacheStats(activeInstanceId),
    queryFn: () => apiClient.tileCache.stats(),
    refetchInterval: 15_000,
    retry: false,
  });

  const auditQuery = useQuery({
    queryKey: queryKeys.audit(activeInstanceId, { page_size: 15 }),
    queryFn: () => apiClient.audit.list({ page_size: 15 }),
    retry: false,
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 8 }),
    queryFn: () => apiClient.layers.list({ page_size: 8 }),
    retry: false,
  });

  const tasksQuery = useQuery({
    queryKey: queryKeys.tasks(activeInstanceId, { page_size: 5 }),
    queryFn: () => apiClient.tasks.list({ page_size: 5 }),
    refetchInterval: 8_000,
    retry: false,
  });

  const { status: sseStatus } = useCatalogEventStream((ev: CatalogSseEvent) => {
    setLiveFeed((prev) =>
      [
        {
          id: `sse-${ev.revision}-${ev.entity_id}-${ev.timestamp}`,
          timestamp: ev.timestamp || new Date().toISOString(),
          entityType: ev.entity_type,
          op: ev.op,
          summary: `${ev.entity_type} ${ev.entity_id} (${ev.op})`,
          actor: ev.actor,
          revision: ev.revision,
          live: true,
        },
        ...prev,
      ].slice(0, 25),
    );
  }, connectionState === 'connected' || connectionState === 'safe_mode');

  const createWorkspaceMutation = useMutation({
    mutationFn: (payload: CreateWorkspaceRequest) => apiClient.workspaces.create(payload),
    onSuccess: (created) => {
      toast.success(
        tr('Workspace created', '工作区已创建'),
        `${created.name} (${created.namespace_uri})`,
      );
      void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
      setWsDialogOpen(false);
      setWsName('');
      setWsDesc('');
    },
  });

  const reloadCatalogMutation = useMutation({
    mutationFn: () => apiClient.system.reloadCatalog(),
    onSuccess: (res) => {
      toast.success(tr('Catalog reloaded', '目录已热重载'), `rev ${res.revision}`);
      void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
    },
  });

  const resetCachesMutation = useMutation({
    mutationFn: () => apiClient.system.resetCaches(),
    onSuccess: () => {
      toast.success(tr('Caches cleared', '运行缓存已重置'));
      void queryClient.invalidateQueries({ queryKey: queryKeys.tileCacheStats(activeInstanceId) });
    },
  });

  const handleRestartEngine = async (safeMode: boolean) => {
    setRestarting(true);
    try {
      const next = await platform.restartLocalEngine({ safeMode });
      if (next) {
        setLocalSession(next);
        toast.success(
          safeMode
            ? tr('Engine restarted in Safe Mode', '本地引擎已以安全模式重启')
            : tr('Local engine restarted', '本地引擎已重启'),
          `127.0.0.1:${next.port} (PID ${next.pid})`,
        );
        void queryClient.invalidateQueries({ queryKey: queryKeys.all('local') });
      }
    } catch (err) {
      toast.error(
        tr('Failed to restart engine', '引擎重启失败'),
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setRestarting(false);
    }
  };

  const handleBrowseFiles = async () => {
    const picked = await platform.openFileDialog({
      title: tr('Select Spatial Data Files', '选择空间数据文件'),
      multiple: true,
      filters: [
        {
          name: 'Geospatial',
          extensions: ['gpkg', 'shp', 'geojson', 'json', 'fgb', 'parquet', 'tif', 'tiff', 'pmtiles', 'mbtiles', 'csv'],
        },
      ],
    });
    if (!picked.cancelled) {
      navigate('/import', {
        state: {
          droppedEvent: {
            paths: picked.paths,
            files: picked.files,
          },
        },
      });
    }
  };

  const handleDropFiles = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    setDropActive(false);
    const files = Array.from(e.dataTransfer.files ?? []);
    if (files.length === 0) return;
    navigate('/import', {
      state: {
        droppedEvent: {
          paths: [],
          files,
        },
      },
    });
  };

  const status = statusQuery.data;
  const metrics = metricsQuery.data;
  const tileStats = tileStatsQuery.data;
  const isSafeMode = connectionState === 'safe_mode' || Boolean(status?.safe_mode) || Boolean(localSession?.safeMode);

  const combinedFeed = useMemo<FeedItem[]>(() => {
    const auditItems: FeedItem[] = (auditQuery.data?.items ?? []).map((a) => ({
      id: `audit-${a.id}`,
      timestamp: a.timestamp,
      entityType: a.entity_type,
      op: a.action,
      summary: a.summary || `${a.action} ${a.entity_type}`,
      actor: a.actor,
      live: false,
    }));
    const merged = [...liveFeed, ...auditItems];
    merged.sort((a, b) => Date.parse(b.timestamp) - Date.parse(a.timestamp));
    return merged.slice(0, 20);
  }, [liveFeed, auditQuery.data]);

  const protocolBars = useMemo(() => {
    const map = metrics?.protocol_qps ?? {};
    const entries = Object.entries(map).sort((a, b) => b[1] - a[1]);
    const maxVal = Math.max(0.1, ...entries.map(([, v]) => v));
    return entries.map(([proto, qps]) => ({
      proto,
      qps,
      pct: Math.min(100, Math.round((qps / maxVal) * 100)),
    }));
  }, [metrics]);

  const memoryRatio = useMemo(() => {
    if (!metrics || !metrics.memory_budget_max_bytes) return 0;
    return Math.min(100, Math.round((metrics.memory_budget_used_bytes / metrics.memory_budget_max_bytes) * 100));
  }, [metrics]);

  const counts = status?.counts ?? {
    workspaces: 0,
    stores: 0,
    layers: 0,
    layer_groups: 0,
    styles: 0,
    acl_rules: 0,
  };

  const inventoryItems = [
    { label: tr('Workspaces', '工作区'), count: counts.workspaces, route: '/workspaces', icon: <Folder className="h-4 w-4 text-status-warn" /> },
    { label: tr('Data Stores', '数据源'), count: counts.stores, route: '/stores', icon: <Database className="h-4 w-4 text-status-info" /> },
    { label: tr('Layers', '图层'), count: counts.layers, route: '/layers', icon: <Layers className="h-4 w-4 text-status-ok" /> },
    { label: tr('Layer Groups', '图层组'), count: counts.layer_groups, route: '/layer-groups', icon: <Grid2x2 className="h-4 w-4 text-accent" /> },
    { label: tr('Styles', '样式'), count: counts.styles, route: '/styles', icon: <Palette className="h-4 w-4 text-accent" /> },
    { label: tr('ACL Rules', '空间 ACL 规则'), count: counts.acl_rules, route: '/acl', icon: <Shield className="h-4 w-4 text-status-info" /> },
  ];

  const handleRefreshDashboard = () => {
    void statusQuery.refetch();
    void metricsQuery.refetch();
    void modulesQuery.refetch();
    void tileStatsQuery.refetch();
    void auditQuery.refetch();
    void layersQuery.refetch();
    void tasksQuery.refetch();
  };

  return (
    <div className="flex h-full w-full flex-col overflow-auto bg-bg-canvas p-4 lg:p-5 gap-4">
      {/* Header & Active Instance Banner */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <div className="flex items-center gap-2">
            <h1 className="text-base font-semibold tracking-tight text-text-primary">
              {tr('GeoServer-RS Overview Dashboard', 'GeoServer-RS 运行总览仪表盘')}
            </h1>
            <Badge variant="outline" className="text-[10px]">
              <WifiOff className="h-3 w-3 text-status-ok" />
              <span>{tr('100% Air-Gapped Ready', '100% 离线就绪')}</span>
            </Badge>
          </div>
          <p className="text-xs text-text-muted mt-0.5">
            {tr(
              'Real-time engine telemetry, catalog revision monitor, tile cache efficiency, and quick publishing actions.',
              '实时引擎遥测指标、目录版本变更流、切片缓存命中率与快捷发布入口。',
            )}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            leftIcon={<RefreshCw className={cn('h-3.5 w-3.5', statusQuery.isFetching && 'animate-spin')} />}
            onClick={handleRefreshDashboard}
          >
            {tr('Refresh', '刷新')}
          </Button>
          <Button
            size="sm"
            variant="secondary"
            loading={reloadCatalogMutation.isPending}
            onClick={() => reloadCatalogMutation.mutate()}
          >
            {tr('Reload Catalog', '重载目录')}
          </Button>
          <Button
            size="sm"
            variant="primary"
            leftIcon={<MapIcon className="h-3.5 w-3.5" />}
            onClick={() => navigate('/map')}
          >
            {tr('Open Map Studio', '打开地图预览')}
          </Button>
        </div>
      </div>

      {/* Safe Mode / Connection Diagnostic Banner */}
      {isSafeMode && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-status-warn/50 bg-status-warn/10 px-4 py-3">
          <div className="flex items-start gap-2.5 min-w-0">
            <ShieldAlert className="h-4 w-4 text-status-warn shrink-0 mt-0.5" />
            <div className="min-w-0">
              <div className="text-xs font-semibold text-status-warn">
                {tr(
                  'Safe Mode Active (Read-Only Recovery)',
                  '安全模式已激活（只读故障恢复）',
                )}
              </div>
              <p className="text-xs text-text-secondary mt-0.5">
                {tr(
                  'Repeated engine restarts triggered the circuit breaker. Inspect recent logs or restart in normal mode once faulty data stores or styles are isolated.',
                  '检测到本地引擎连续异常退出，熔断保护已自动切换为只读安全模式。排查故障数据源或样式后可点击恢复正常启动。',
                )}
              </p>
            </div>
          </div>
          {isLocal && platform.isDesktop() && (
            <Button
              size="sm"
              variant="primary"
              loading={restarting}
              leftIcon={<RotateCcw className="h-3.5 w-3.5" />}
              onClick={() => void handleRestartEngine(false)}
            >
              {tr('Restart Normal Mode', '正常模式重启')}
            </Button>
          )}
        </div>
      )}

      {connectionState === 'disconnected' && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-status-err/50 bg-status-err/10 px-4 py-3">
          <div className="flex items-start gap-2.5">
            <AlertTriangle className="h-4 w-4 text-status-err shrink-0 mt-0.5" />
            <div>
              <div className="text-xs font-semibold text-status-err">
                {tr('Engine Unreachable', '引擎连接中断')}
              </div>
              <p className="text-xs text-text-secondary mt-0.5">
                {connectionError ??
                  tr(
                    'Unable to reach the active GeoServer-RS instance. Check that gs-server is running or switch target instance.',
                    '无法连接到当前 GeoServer-RS 实例，请检查 gs-server 进程或切换实例。',
                  )}
              </p>
            </div>
          </div>
          <div className="flex items-center gap-2">
            {isLocal && platform.isDesktop() && (
              <Button
                size="sm"
                variant="secondary"
                loading={restarting}
                leftIcon={<RotateCcw className="h-3.5 w-3.5" />}
                onClick={() => void handleRestartEngine(false)}
              >
                {tr('Restart Sidecar', '重启本地引擎')}
              </Button>
            )}
            <Button size="sm" variant="outline" onClick={handleRefreshDashboard}>
              {tr('Retry', '重试连接')}
            </Button>
          </div>
        </div>
      )}

      {connectionState === 'auth_required' && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-status-info/50 bg-status-info/10 px-4 py-3">
          <div className="flex items-center gap-2.5 text-xs text-text-primary">
            <Shield className="h-4 w-4 text-status-info shrink-0" />
            <span>
              {tr(
                'Zero-trust control plane requires authentication before reading server metrics and catalog.',
                '零信任控制面要求先登录认证后方可访问服务器指标与目录。',
              )}
            </span>
          </div>
          <Button size="sm" variant="primary" onClick={() => navigate('/login')}>
            {tr('Sign In', '立即登录')}
          </Button>
        </div>
      )}

      {/* Active Instance Indicator Card (Local Sidecar vs Remote Server) */}
      <Card>
        <CardContent className="p-3.5 flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-3 min-w-0">
            <div
              className={cn(
                'flex h-10 w-10 items-center justify-center rounded-lg border shrink-0',
                isLocal
                  ? 'bg-accent-soft border-accent/30 text-accent'
                  : 'bg-status-info/15 border-status-info/30 text-status-info',
              )}
            >
              {isLocal ? <HardDrive className="h-5 w-5" /> : <Server className="h-5 w-5" />}
            </div>

            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-sm font-semibold text-text-primary truncate">
                  {isLocal
                    ? platform.isDesktop()
                      ? tr('Local Desktop Sidecar Engine', '桌面端本地嵌入式引擎 (Sidecar)')
                      : tr('Local GeoServer-RS Server', '本地 GeoServer-RS 服务实例')
                    : (activeRemote?.name ?? tr('Remote GeoServer-RS Server', '远程 GeoServer-RS 服务器'))}
                </span>

                <Badge
                  variant={
                    connectionState === 'connected'
                      ? 'success'
                      : isSafeMode
                        ? 'warning'
                        : 'destructive'
                  }
                  dot
                >
                  {connectionState === 'connected'
                    ? tr('Healthy', '运行正常')
                    : isSafeMode
                      ? tr('Safe Mode', '安全模式')
                      : connectionState}
                </Badge>

                {status?.version && (
                  <Badge variant="secondary" className="font-mono">
                    v{status.version}
                  </Badge>
                )}

                {status?.catalog_backend && (
                  <Badge variant="outline" className="font-mono uppercase">
                    {status.catalog_backend}
                  </Badge>
                )}

                {!isLocal && activeRemote?.environment && (
                  <Badge variant={activeRemote.environment === 'production' ? 'warning' : 'info'}>
                    {activeRemote.environment}
                  </Badge>
                )}
              </div>

              <div className="mt-1 flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-text-muted font-mono">
                {isLocal && localSession ? (
                  <>
                    <span>127.0.0.1:{localSession.port}</span>
                    <span>PID {localSession.pid}</span>
                    <span className="truncate max-w-[320px]" title={localSession.dataDir}>
                      dir: {localSession.dataDir}
                    </span>
                    {localSession.lanSharingEnabled && (
                      <Badge variant="info" className="text-[10px] py-0">
                        LAN Sharing ON
                      </Badge>
                    )}
                  </>
                ) : !isLocal && activeRemote ? (
                  <>
                    <span>{activeRemote.baseUrl}</span>
                    <span>auth: {activeRemote.authKind}</span>
                  </>
                ) : (
                  <span>
                    mode: {status?.mode ?? (platform.isDesktop() ? 'desktop_local' : 'server_headless')}
                  </span>
                )}
                <span>rev:{status?.catalog_revision ?? catalogRevision}</span>
                {status && <span>uptime: {formatUptime(status.uptime_secs)}</span>}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {isLocal && platform.isDesktop() && (
              <>
                <Button
                  size="xs"
                  variant="secondary"
                  loading={restarting}
                  leftIcon={<RotateCcw className="h-3 w-3" />}
                  onClick={() => void handleRestartEngine(false)}
                >
                  {tr('Restart Engine', '重启引擎')}
                </Button>
                <Button
                  size="xs"
                  variant="outline"
                  loading={restarting}
                  onClick={() => void handleRestartEngine(!isSafeMode)}
                >
                  {isSafeMode
                    ? tr('Exit Safe Mode', '退出安全模式')
                    : tr('Safe Mode', '安全模式启动')}
                </Button>
              </>
            )}
            <Button size="xs" variant="outline" onClick={() => setRemoteModalOpen(true)}>
              {tr('Manage Remote Servers', '远程服务器管理')}
            </Button>
            <Button
              size="xs"
              variant="subtle"
              rightIcon={<ArrowUpRight className="h-3 w-3" />}
              onClick={() => navigate('/sync')}
            >
              {tr('Sync to Remote', '同步到远程')}
            </Button>
          </div>
        </CardContent>
      </Card>

      {/* Primary KPI Stat Cards */}
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-3">
        <StatCard
          label={tr('Throughput (QPS)', '实时吞吐 (QPS)')}
          value={metrics ? `${metrics.requests_per_sec.toFixed(1)} req/s` : '0.0 req/s'}
          sublabel={
            metrics
              ? `P50 ${formatDurationMs(metrics.p50_ms)} · P95 ${formatDurationMs(metrics.p95_ms)} · err ${formatPct(metrics.error_rate)}`
              : tr('Waiting for telemetry...', '等待遥测指标...')
          }
          icon={<Gauge className="h-4 w-4" />}
        />

        <StatCard
          label={tr('Tile Cache Hit Ratio', '切片缓存命中率')}
          value={
            tileStats
              ? `L1 ${formatPct(tileStats.l1_hit_ratio)}`
              : metrics
                ? `L1 ${formatPct(metrics.tile_l1_hit_ratio)}`
                : '0.0%'
          }
          sublabel={
            tileStats
              ? `L2 ${formatPct(tileStats.l2_hit_ratio)} · ${formatBytes(tileStats.l1_bytes + tileStats.l2_bytes)} (${tileStats.l2_backend})`
              : metrics
                ? `L2 ${formatPct(metrics.tile_l2_hit_ratio)} · ${formatBytes(metrics.tile_cache_bytes)}`
                : tr('L1 RAM + L2 Disk Cache', 'L1 内存 + L2 磁盘切片缓存')
          }
          icon={<Grid2x2 className="h-4 w-4" />}
        />

        <StatCard
          label={tr('Memory & Budget', '进程内存与预算')}
          value={status ? formatBytes(status.memory_rss_bytes) : metrics ? formatBytes(metrics.memory_budget_used_bytes) : '—'}
          sublabel={
            metrics && metrics.memory_budget_max_bytes > 0
              ? `${memoryRatio}% of ${formatBytes(metrics.memory_budget_max_bytes)} budget · DB conns ${metrics.active_db_connections}`
              : tr('Active requests: ', '活跃请求数: ') + String(status?.active_requests ?? 0)
          }
          icon={<Cpu className="h-4 w-4" />}
        />

        <StatCard
          label={tr('Catalog & Health', '目录状态与健康')}
          value={
            <span className="inline-flex items-center gap-1.5">
              {status ? (
                <>
                  <CheckCircle2 className="h-4 w-4 text-status-ok" />
                  <span>{tr('Operational', '服务就绪')}</span>
                </>
              ) : (
                <span>{tr('Standby', '待连接')}</span>
              )}
            </span>
          }
          sublabel={`rev ${status?.catalog_revision ?? catalogRevision} · ${counts.layers} layers · ${counts.styles} styles`}
          icon={<Activity className="h-4 w-4" />}
        />
      </div>

      {/* Catalog Inventory Quick-Jump Strip */}
      <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-6 gap-2.5">
        {inventoryItems.map((item) => (
          <button
            key={item.route}
            type="button"
            onClick={() => navigate(item.route)}
            className="flex items-center justify-between rounded-lg border border-border-subtle bg-bg-surface px-3 py-2.5 text-left transition-colors hover:border-accent/50 hover:bg-bg-hover cursor-pointer"
          >
            <div className="min-w-0">
              <div className="text-[11px] text-text-muted truncate">{item.label}</div>
              <div className="text-base font-semibold text-text-primary tabular-nums mt-0.5">
                {item.count}
              </div>
            </div>
            <div className="shrink-0 opacity-90">{item.icon}</div>
          </button>
        ))}
      </div>

      {/* Main 3-Column Content Area: Quick Actions + Telemetry + Recent Catalog Changes */}
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
        {/* Quick Actions & Drag-Drop Import Card */}
        <Card className="lg:col-span-4 flex flex-col">
          <CardHeader>
            <div className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-accent" />
              <CardTitle>{tr('Quick Actions', '快捷操作')}</CardTitle>
            </div>
            <Badge variant="default">Studio</Badge>
          </CardHeader>
          <CardContent className="flex flex-1 flex-col gap-3">
            {/* Drag-Drop Spatial File Zone */}
            <div
              onDragOver={(e) => {
                e.preventDefault();
                setDropActive(true);
              }}
              onDragLeave={() => setDropActive(false)}
              onDrop={handleDropFiles}
              onClick={() => void handleBrowseFiles()}
              role="button"
              tabIndex={0}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  void handleBrowseFiles();
                }
              }}
              className={cn(
                'flex flex-col items-center justify-center gap-1.5 rounded-lg border-2 border-dashed px-4 py-5 text-center transition-colors cursor-pointer',
                dropActive
                  ? 'border-accent bg-accent-soft'
                  : 'border-border-default bg-bg-panel/60 hover:border-accent/60 hover:bg-bg-hover/60',
              )}
            >
              <Upload className="h-6 w-6 text-accent" />
              <div className="text-xs font-semibold text-text-primary">
                {tr('Drop Spatial Files to Publish', '拖拽空间数据文件一键发布')}
              </div>
              <p className="text-[11px] text-text-muted max-w-[260px]">
                {platform.isDesktop()
                  ? tr(
                      'Zero-copy desktop mount (.gpkg, .shp, .tif, .parquet, .pmtiles, .geojson)',
                      '桌面零拷贝直连挂载（.gpkg / .shp / .tif / .parquet / .pmtiles / .geojson）',
                    )
                  : tr(
                      'Resumable chunked upload with automatic CRS & schema detection',
                      '支持断点续传分片上传与自动坐标系/字段识别',
                    )}
              </p>
            </div>

            {/* Action Buttons Grid */}
            <div className="grid grid-cols-2 gap-2">
              <Button
                variant="secondary"
                size="sm"
                className="justify-start"
                leftIcon={<FolderPlus className="h-3.5 w-3.5 text-status-warn" />}
                onClick={() => setWsDialogOpen(true)}
              >
                {tr('New Workspace', '新建工作区')}
              </Button>
              <Button
                variant="secondary"
                size="sm"
                className="justify-start"
                leftIcon={<MapIcon className="h-3.5 w-3.5 text-status-ok" />}
                onClick={() => navigate('/map')}
              >
                {tr('Open Map', '地图预览')}
              </Button>
              <Button
                variant="secondary"
                size="sm"
                className="justify-start"
                leftIcon={<Palette className="h-3.5 w-3.5 text-accent" />}
                onClick={() => navigate('/styles')}
              >
                {tr('Style Studio', '样式工作台')}
              </Button>
              <Button
                variant="secondary"
                size="sm"
                className="justify-start"
                leftIcon={<ArrowUpRight className="h-3.5 w-3.5 text-status-info" />}
                onClick={() => navigate('/sync')}
              >
                {tr('Sync Remote', '同步至远程')}
              </Button>
            </div>

            {/* Recent Layers Quick Launch */}
            {(layersQuery.data?.items?.length ?? 0) > 0 && (
              <div className="pt-1 border-t border-border-subtle space-y-1.5">
                <div className="text-[11px] font-medium uppercase tracking-wider text-text-muted">
                  {tr('Quick Open Layer on Map', '快速预览图层')}
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {(layersQuery.data?.items ?? []).slice(0, 6).map((layer) => (
                    <button
                      key={layer.id}
                      type="button"
                      onClick={() =>
                        navigate(`/map?layer=${encodeURIComponent(layer.qualified_name || layer.name)}`)
                      }
                      className="inline-flex items-center gap-1 rounded border border-border-subtle bg-bg-panel px-2 py-1 text-[11px] text-text-secondary hover:border-accent hover:text-accent cursor-pointer"
                    >
                      <MapIcon className="h-3 w-3 shrink-0" />
                      <span className="truncate max-w-[140px]">{layer.qualified_name || layer.name}</span>
                    </button>
                  ))}
                </div>
              </div>
            )}
          </CardContent>
        </Card>

        {/* Engine Metrics, Protocol QPS & Modules */}
        <Card className="lg:col-span-4 flex flex-col">
          <CardHeader>
            <div className="flex items-center gap-2">
              <Activity className="h-4 w-4 text-accent" />
              <CardTitle>{tr('Protocol QPS & Cache Health', '协议吞吐与缓存健康')}</CardTitle>
            </div>
            <Button
              size="xs"
              variant="ghost"
              loading={resetCachesMutation.isPending}
              onClick={() => resetCachesMutation.mutate()}
            >
              {tr('Reset Caches', '清缓存')}
            </Button>
          </CardHeader>
          <CardContent className="space-y-4">
            {/* Protocol Breakdown Bars */}
            <div className="space-y-2">
              <div className="flex items-center justify-between text-[11px] text-text-muted">
                <span className="uppercase tracking-wider font-medium">
                  {tr('QPS by Protocol', '各协议实时 QPS')}
                </span>
                <span className="font-mono tabular-nums">
                  P99: {metrics ? formatDurationMs(metrics.p99_ms) : '—'}
                </span>
              </div>
              {protocolBars.length === 0 ? (
                <div className="rounded border border-border-subtle bg-bg-panel/60 px-3 py-3 text-xs text-text-muted text-center">
                  {tr('No active protocol traffic sampled yet.', '暂无活跃协议流量采样。')}
                </div>
              ) : (
                <div className="space-y-1.5">
                  {protocolBars.map((bar) => (
                    <div key={bar.proto} className="space-y-0.5">
                      <div className="flex items-center justify-between text-[11px] font-mono tabular-nums">
                        <span className="text-text-secondary font-medium">{bar.proto}</span>
                        <span className="text-text-muted">{bar.qps.toFixed(1)} req/s</span>
                      </div>
                      <div className="h-1.5 w-full rounded-full bg-bg-active overflow-hidden">
                        <div
                          className="h-full rounded-full bg-accent transition-all"
                          style={{ width: `${Math.max(4, bar.pct)}%` }}
                        />
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* Memory & Tile Cache Gauges */}
            <div className="space-y-2 pt-2 border-t border-border-subtle">
              <div className="space-y-1">
                <div className="flex justify-between text-[11px]">
                  <span className="text-text-muted">{tr('Memory Budget Usage', '渲染内存预算占用')}</span>
                  <span className="font-mono text-text-secondary tabular-nums">{memoryRatio}%</span>
                </div>
                <div className="h-1.5 w-full rounded-full bg-bg-active overflow-hidden">
                  <div
                    className={cn(
                      'h-full rounded-full transition-all',
                      memoryRatio > 85 ? 'bg-status-err' : memoryRatio > 65 ? 'bg-status-warn' : 'bg-status-ok',
                    )}
                    style={{ width: `${Math.max(2, memoryRatio)}%` }}
                  />
                </div>
              </div>

              <div className="grid grid-cols-2 gap-2 pt-1">
                <div className="rounded border border-border-subtle bg-bg-panel/60 p-2">
                  <div className="text-[10px] text-text-muted uppercase">L1 RAM Cache</div>
                  <div className="text-xs font-semibold font-mono text-text-primary tabular-nums mt-0.5">
                    {formatPct(tileStats?.l1_hit_ratio ?? metrics?.tile_l1_hit_ratio ?? 0)}
                  </div>
                  <div className="text-[10px] text-text-muted font-mono">
                    {tileStats ? `${tileStats.l1_entries} entries · ${formatBytes(tileStats.l1_bytes)}` : '—'}
                  </div>
                </div>
                <div className="rounded border border-border-subtle bg-bg-panel/60 p-2">
                  <div className="text-[10px] text-text-muted uppercase">L2 Disk Cache</div>
                  <div className="text-xs font-semibold font-mono text-text-primary tabular-nums mt-0.5">
                    {formatPct(tileStats?.l2_hit_ratio ?? metrics?.tile_l2_hit_ratio ?? 0)}
                  </div>
                  <div className="text-[10px] text-text-muted font-mono">
                    {tileStats ? formatBytes(tileStats.l2_bytes) : '—'}
                  </div>
                </div>
              </div>
            </div>

            {/* Active Engine Modules */}
            {(modulesQuery.data?.length ?? 0) > 0 && (
              <div className="pt-2 border-t border-border-subtle space-y-1.5">
                <div className="text-[11px] font-medium uppercase tracking-wider text-text-muted">
                  {tr('Engine Modules', '引擎功能模块')}
                </div>
                <div className="flex flex-wrap gap-1">
                  {(modulesQuery.data ?? []).slice(0, 14).map((mod) => (
                    <Badge
                      key={mod.id}
                      variant={mod.enabled && mod.available ? 'success' : 'secondary'}
                      className="text-[10px]"
                    >
                      {mod.name}
                    </Badge>
                  ))}
                </div>
              </div>
            )}
          </CardContent>
        </Card>

        {/* Recent Catalog Changes Feed & Background Tasks */}
        <Card className="lg:col-span-4 flex flex-col">
          <CardHeader>
            <div className="flex items-center gap-2">
              <Database className="h-4 w-4 text-accent" />
              <CardTitle>{tr('Recent Catalog Changes', '最近目录变更流')}</CardTitle>
            </div>
            <Badge variant={sseStatus === 'open' ? 'success' : 'secondary'} dot>
              {sseStatus === 'open' ? 'SSE LIVE' : sseStatus}
            </Badge>
          </CardHeader>
          <CardContent className="flex-1 flex flex-col gap-3">
            <div className="max-h-[260px] overflow-auto divide-y divide-border-subtle/70 rounded border border-border-subtle bg-bg-panel/40">
              {combinedFeed.length === 0 ? (
                <div className="p-6 text-center text-xs text-text-muted">
                  {tr(
                    'No recent catalog mutations recorded. Changes stream live via SSE.',
                    '暂无目录变更记录，后续修改将通过 SSE 实时推送。',
                  )}
                </div>
              ) : (
                combinedFeed.map((item) => (
                  <div key={item.id} className="px-2.5 py-2 hover:bg-bg-hover/50 transition-colors">
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <Badge
                          variant={
                            item.op.includes('delete')
                              ? 'destructive'
                              : item.op.includes('create')
                                ? 'success'
                                : 'default'
                          }
                          className="text-[10px] py-0 uppercase"
                        >
                          {item.op}
                        </Badge>
                        <span className="text-[11px] font-mono text-text-muted truncate">
                          {item.entityType}
                        </span>
                        {item.live && (
                          <Badge variant="info" className="text-[9px] py-0">
                            LIVE
                          </Badge>
                        )}
                      </div>
                      <span className="text-[10px] text-text-muted shrink-0 tabular-nums">
                        {formatRelativeTime(item.timestamp)}
                      </span>
                    </div>
                    <div className="text-xs text-text-primary mt-0.5 truncate" title={item.summary}>
                      {item.summary}
                    </div>
                    {(item.actor || item.revision !== undefined) && (
                      <div className="text-[10px] text-text-muted font-mono mt-0.5 flex items-center gap-2">
                        {item.actor && <span>by {item.actor}</span>}
                        {item.revision !== undefined && <span>rev:{item.revision}</span>}
                      </div>
                    )}
                  </div>
                ))
              )}
            </div>

            {/* Active Background Tasks Summary */}
            <div className="pt-1 border-t border-border-subtle space-y-1.5">
              <div className="flex items-center justify-between">
                <span className="text-[11px] font-medium uppercase tracking-wider text-text-muted">
                  {tr('Background Tasks', '后台异步任务')}
                </span>
                <button
                  type="button"
                  onClick={() => navigate('/tasks')}
                  className="text-[11px] text-accent hover:underline cursor-pointer"
                >
                  {tr('View All', '查看全部')}
                </button>
              </div>
              {(tasksQuery.data?.items?.length ?? 0) === 0 ? (
                <CardDescription className="text-[11px]">
                  {tr('No running background seed or import jobs.', '当前无运行中的预切片或导入任务。')}
                </CardDescription>
              ) : (
                <div className="space-y-1.5">
                  {(tasksQuery.data?.items ?? []).slice(0, 3).map((task) => (
                    <div
                      key={task.id}
                      className="rounded border border-border-subtle bg-bg-panel/60 px-2.5 py-1.5 text-[11px]"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-medium text-text-primary truncate">{task.title}</span>
                        <Badge
                          variant={
                            task.status === 'SUCCEEDED'
                              ? 'success'
                              : task.status === 'FAILED'
                                ? 'destructive'
                                : task.status === 'RUNNING'
                                  ? 'info'
                                  : 'secondary'
                          }
                          className="text-[9px] py-0"
                        >
                          {task.status}
                        </Badge>
                      </div>
                      <div className="mt-1 h-1 w-full rounded-full bg-bg-active overflow-hidden">
                        <div
                          className="h-full bg-accent transition-all"
                          style={{ width: `${Math.max(0, Math.min(100, task.progress))}%` }}
                        />
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </CardContent>
        </Card>
      </div>

      {/* Quick Create Workspace Modal */}
      <Dialog open={wsDialogOpen} onOpenChange={setWsDialogOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>{tr('Create Workspace', '新建工作区')}</DialogTitle>
            <DialogDescription>
              {tr(
                'Group related spatial stores, published layers, virtual OGC services, and scoped styles.',
                '用于组织关联的数据源、已发布图层、虚拟 OGC 服务与工作区级样式。',
              )}
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              const trimmed = wsName.trim();
              if (!trimmed) {
                toast.warning(tr('Workspace name required', '请输入工作区名称'));
                return;
              }
              createWorkspaceMutation.mutate({
                name: trimmed,
                namespace_uri: wsNamespace.trim() || `urn:geoserver-rs:ns:${trimmed}`,
                is_default: wsDefault,
                isolated: wsIsolated,
                description: wsDesc.trim() || undefined,
              });
            }}
          >
            <DialogBody className="space-y-3">
              <div className="space-y-1">
                <label className="text-xs font-medium text-text-secondary">
                  {tr('Workspace Name', '工作区名称')} *
                </label>
                <Input
                  autoFocus
                  placeholder="e.g. demo, city_gis, china_basemap"
                  value={wsName}
                  onChange={(e) => {
                    const next = e.target.value;
                    setWsName(next);
                    if (next.trim()) {
                      setWsNamespace(`urn:geoserver-rs:ns:${next.trim()}`);
                    }
                  }}
                />
              </div>
              <div className="space-y-1">
                <label className="text-xs font-medium text-text-secondary">
                  {tr('Namespace URI', '命名空间 URI')} *
                </label>
                <Input
                  className="font-mono text-xs"
                  value={wsNamespace}
                  onChange={(e) => setWsNamespace(e.target.value)}
                />
              </div>
              <div className="space-y-1">
                <label className="text-xs font-medium text-text-secondary">
                  {tr('Description', '描述信息')}
                </label>
                <Input
                  placeholder={tr('Optional description', '可选描述')}
                  value={wsDesc}
                  onChange={(e) => setWsDesc(e.target.value)}
                />
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-1">
                <div className="rounded border border-border-subtle bg-bg-panel/50 p-2.5">
                  <Switch
                    checked={wsDefault}
                    onCheckedChange={setWsDefault}
                    label={tr('Default Workspace', '设为默认工作区')}
                  />
                </div>
                <div className="rounded border border-border-subtle bg-bg-panel/50 p-2.5">
                  <Switch
                    checked={wsIsolated}
                    onCheckedChange={setWsIsolated}
                    label={tr('Isolated Namespace', '独立隔离命名空间')}
                  />
                </div>
              </div>
            </DialogBody>
            <DialogFooter>
              <Button variant="ghost" onClick={() => setWsDialogOpen(false)}>
                {tr('Cancel', '取消')}
              </Button>
              <Button
                type="submit"
                variant="primary"
                loading={createWorkspaceMutation.isPending}
              >
                {tr('Create Workspace', '创建工作区')}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
