import React, { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowRight,
  Check,
  Copy,
  Folder,
  FolderInput,
  FolderPlus,
  Gauge,
  Globe,
  Layers,
  Map as MapIcon,
  Palette,
  Plus,
  RotateCcw,
  Share2,
  Shield,
  ShieldAlert,
  Upload,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type CreateWorkspaceRequest,
  type ServiceConfig,
  type ServiceType,
} from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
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
} from '@/components/ui';
import {
  buildGlobalOgcEndpoints,
  formatPct,
  useStudioTr,
} from './studioUtils';

const QUICK_SERVICE_TYPES: readonly ServiceType[] = ['WMS', 'WFS', 'WMTS', 'OGCAPI'];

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

  const [dropActive, setDropActive] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  // Quick Create Workspace dialog state
  const [wsDialogOpen, setWsDialogOpen] = useState(false);
  const [wsName, setWsName] = useState('');
  const [wsNamespace, setWsNamespace] = useState('urn:geoserver-rs:ns:default');
  const [wsDefault, setWsDefault] = useState(false);
  const [wsIsolated, setWsIsolated] = useState(false);
  const [wsDesc, setWsDesc] = useState('');

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const isLocal = activeInstanceId === 'local';
  const activeRemote = remoteProfiles.find((p) => p.id === activeInstanceId);
  const canQueryControlPlane = connectionState !== 'auth_required';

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
    enabled: canQueryControlPlane,
  });

  const tileStatsQuery = useQuery({
    queryKey: queryKeys.tileCacheStats(activeInstanceId),
    queryFn: () => apiClient.tileCache.stats(),
    refetchInterval: 15_000,
    retry: false,
    enabled: canQueryControlPlane,
  });

  const servicesQuery = useQuery({
    queryKey: queryKeys.services(activeInstanceId),
    queryFn: () => apiClient.services.list(),
    retry: false,
    enabled: canQueryControlPlane,
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 8 }),
    queryFn: () => apiClient.layers.list({ page_size: 8 }),
    retry: false,
    enabled: canQueryControlPlane,
  });

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 8 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 8 }),
    retry: false,
    enabled: canQueryControlPlane,
  });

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

  const handleCopyEndpoint = async (key: string, label: string, url: string) => {
    try {
      await platform.copyToClipboard(url);
      setCopiedKey(key);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(() => {
        setCopiedKey(null);
      }, 1800);
      toast.success(tr(`${label} URL copied`, `已复制 ${label} 地址`), url);
    } catch (err) {
      toast.error(
        tr('Copy failed', '复制失败'),
        err instanceof Error ? err.message : String(err),
      );
    }
  };

  const handleRefreshDashboard = () => {
    void statusQuery.refetch();
    void metricsQuery.refetch();
    void tileStatsQuery.refetch();
    void servicesQuery.refetch();
    void layersQuery.refetch();
    void workspacesQuery.refetch();
  };

  const status = statusQuery.data;
  const metrics = metricsQuery.data;
  const tileStats = tileStatsQuery.data;
  const isSafeMode =
    connectionState === 'safe_mode' ||
    Boolean(status?.safe_mode) ||
    Boolean(localSession?.safeMode);

  const serviceConfigMap = useMemo(() => {
    const map = new Map<ServiceType, ServiceConfig>();
    for (const svc of servicesQuery.data ?? []) {
      map.set(svc.service_type, svc);
    }
    return map;
  }, [servicesQuery.data]);

  const ogcEndpoints = useMemo(() => {
    const all = buildGlobalOgcEndpoints();
    return QUICK_SERVICE_TYPES.map((type) => all.find((ep) => ep.serviceType === type)).filter(
      (ep): ep is NonNullable<typeof ep> => Boolean(ep),
    );
  }, [activeInstanceId, localSession?.baseUrl, activeRemote?.baseUrl]);

  const counts = status?.counts ?? {
    workspaces: workspacesQuery.data?.total ?? 0,
    stores: 0,
    layers: layersQuery.data?.total ?? 0,
    layer_groups: 0,
    styles: 0,
    acl_rules: 0,
  };

  const layerItems = layersQuery.data?.items ?? [];

  const rssMemoryText = status
    ? formatBytes(status.memory_rss_bytes)
    : metrics
      ? formatBytes(metrics.memory_budget_used_bytes)
      : '—';

  const cacheHitText = tileStats
    ? formatPct(tileStats.l1_hit_ratio)
    : metrics
      ? formatPct(metrics.tile_l1_hit_ratio)
      : '0.0%';

  const healthTone: 'ok' | 'warn' | 'err' =
    connectionState === 'connected' && !isSafeMode
      ? 'ok'
      : isSafeMode || connectionState === 'connecting' || connectionState === 'reconnecting'
        ? 'warn'
        : 'err';

  const serviceTitle = (type: ServiceType): string => {
    switch (type) {
      case 'WMS':
        return tr('WMS Map Service', 'WMS 地图服务');
      case 'WFS':
        return tr('WFS Feature Service', 'WFS 要素服务');
      case 'WMTS':
        return tr('WMTS Tile Service', 'WMTS 切片服务');
      case 'OGCAPI':
        return tr('OGC API Modern Endpoints', 'OGC API 现代接口');
      default:
        return type;
    }
  };

  return (
    <div className="h-full w-full overflow-y-auto bg-bg-canvas">
      <div className="max-w-7xl mx-auto px-6 py-5 space-y-5">
        {/* Diagnostic Banners (shown only when engine needs attention) */}
        {isSafeMode && (
          <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-status-warn/45 bg-status-warn-soft px-5 py-4">
            <div className="flex items-start gap-3 min-w-0">
              <ShieldAlert className="h-5 w-5 text-status-warn shrink-0 mt-0.5" />
              <div className="min-w-0">
                <div className="text-sm font-semibold text-status-warn">
                  {tr(
                    'Safe Mode Active (Read-Only Recovery)',
                    '安全模式已激活（只读故障恢复）',
                  )}
                </div>
                <p className="text-sm text-text-secondary mt-1">
                  {tr(
                    'Repeated engine restarts triggered the circuit breaker. Inspect logs or restart in normal mode once faulty data stores are isolated.',
                    '检测到本地引擎连续异常退出，熔断保护已自动切换为只读安全模式。排查故障数据源后可点击恢复正常启动。',
                  )}
                </p>
              </div>
            </div>
            {isLocal && platform.isDesktop() && (
              <Button
                size="md"
                variant="warning"
                loading={restarting}
                leftIcon={<RotateCcw className="h-4 w-4" />}
                onClick={() => void handleRestartEngine(false)}
              >
                {tr('Restart Normal Mode', '正常模式重启')}
              </Button>
            )}
          </div>
        )}

        {connectionState === 'disconnected' && (
          <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-status-err/45 bg-status-err-soft px-5 py-4">
            <div className="flex items-start gap-3">
              <AlertTriangle className="h-5 w-5 text-status-err shrink-0 mt-0.5" />
              <div>
                <div className="text-sm font-semibold text-status-err">
                  {tr('Engine Unreachable', '引擎连接中断')}
                </div>
                <p className="text-sm text-text-secondary mt-1">
                  {connectionError ??
                    tr(
                      'Unable to reach the active GeoServer-RS instance. Check that gs-server is running or switch target instance.',
                      '无法连接到当前 GeoServer-RS 实例，请检查 gs-server 进程或切换目标实例。',
                    )}
                </p>
              </div>
            </div>
            <div className="flex items-center gap-2.5">
              {isLocal && platform.isDesktop() && (
                <Button
                  size="md"
                  variant="secondary"
                  loading={restarting}
                  leftIcon={<RotateCcw className="h-4 w-4" />}
                  onClick={() => void handleRestartEngine(false)}
                >
                  {tr('Restart Engine', '重启本地引擎')}
                </Button>
              )}
              <Button size="md" variant="outline" onClick={handleRefreshDashboard}>
                {tr('Retry', '重试连接')}
              </Button>
            </div>
          </div>
        )}

        {connectionState === 'auth_required' && (
          <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-status-info/45 bg-status-info-soft px-5 py-4">
            <div className="flex items-center gap-3 text-sm text-text-primary">
              <Shield className="h-5 w-5 text-status-info shrink-0" />
              <span>
                {tr(
                  'Control plane requires sign-in before reading server metrics and catalog assets.',
                  '当前控制面需要先登录认证后，方可访问服务器状态与图层目录。',
                )}
              </span>
            </div>
            <Button size="md" variant="primary" onClick={() => navigate('/login')}>
              {tr('Sign In', '立即登录')}
            </Button>
          </div>
        )}

        {/* ================================================================ */}
        {/* LAYER 1: Clear Welcome Header + 3-Step Quick Onboarding Guide    */}
        {/* ================================================================ */}
        <section className="space-y-4">
          <div className="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-3">
            <div className="space-y-1 min-w-0">
              <h1 className="text-2xl font-bold tracking-tight text-text-primary">
                {tr('Welcome to GeoServer-RS Studio', '欢迎使用 GeoServer-RS Studio')}
              </h1>
              <p className="text-sm text-text-secondary">
                {tr(
                  'Pure Rust offline spatial workstation · Publish data & craft maps in 3 steps',
                  '纯 Rust 离线空间数据工作站 · 3 步完成数据发布与制图',
                )}
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-2.5 shrink-0">
              <Button
                size="md"
                variant="primary"
                className="gs-glow-accent"
                leftIcon={<Plus className="h-4 w-4" />}
                onClick={() => navigate('/import')}
              >
                {tr('Import Spatial Data', '导入空间数据')}
              </Button>
              <Button
                size="md"
                variant="secondary"
                leftIcon={<FolderInput className="h-4 w-4" />}
                onClick={() => navigate('/migration')}
              >
                {tr('Migrate Data Dir', '原版迁移')}
              </Button>
            </div>
          </div>

          {/* 3 Equal-Width, Equal-Height Step Guide Cards */}
          <div className="grid grid-cols-1 md:grid-cols-3 gap-4 items-stretch">
            {/* Step 01: Import Spatial Data (also supports direct file drag & drop) */}
            <Card
              elevated
              onDragOver={(e) => {
                e.preventDefault();
                setDropActive(true);
              }}
              onDragLeave={() => setDropActive(false)}
              onDrop={handleDropFiles}
              className={cn(
                'p-5 flex flex-col justify-between gap-4 transition-all',
                dropActive
                  ? 'border-accent bg-accent-soft/50 ring-2 ring-accent/30'
                  : 'hover:border-accent/45',
              )}
            >
              <div className="space-y-3">
                <div className="flex items-center justify-between gap-3">
                  <Badge variant="default" className="px-2.5 py-0.5 text-xs font-semibold">
                    {tr('Step 1', '第 1 步')}
                  </Badge>
                  <div className="flex h-9 w-9 items-center justify-center rounded-xl border border-accent/25 bg-accent-soft text-accent shrink-0">
                    <Upload className="h-4.5 w-4.5" />
                  </div>
                </div>

                <div className="space-y-1.5">
                  <h2 className="text-base font-semibold text-text-primary">
                    {tr('Import Local Map Data', '导入本地地图数据')}
                  </h2>
                  <p className="text-sm text-text-secondary leading-relaxed">
                    {dropActive
                      ? tr(
                          'Release files here to open the Import & Publish wizard immediately.',
                          '松开鼠标即可将文件送入导入发布向导，自动识别坐标系与字段。',
                        )
                      : tr(
                          'Drag & drop Shapefile, GeoPackage, GeoTIFF, or FlatGeobuf files to publish layers with zero-copy speed.',
                          '支持拖入 Shapefile、GeoPackage、GeoTIFF、FlatGeobuf 等文件，零拷贝快速发布为图层。',
                        )}
                  </p>
                </div>
              </div>

              <Button
                size="md"
                variant="primary"
                className="w-full"
                rightIcon={<ArrowRight className="h-4 w-4" />}
                onClick={() => navigate('/import')}
              >
                {tr('Import Data Now', '立即导入数据')}
              </Button>
            </Card>

            {/* Step 02: Map Preview & Style Cartography */}
            <Card
              elevated
              className="p-5 flex flex-col justify-between gap-4 transition-all hover:border-status-info/45"
            >
              <div className="space-y-3">
                <div className="flex items-center justify-between gap-3">
                  <Badge variant="info" className="px-2.5 py-0.5 text-xs font-semibold">
                    {tr('Step 2', '第 2 步')}
                  </Badge>
                  <div className="flex h-9 w-9 items-center justify-center rounded-xl border border-status-info/25 bg-status-info-soft text-status-info shrink-0">
                    <MapIcon className="h-4.5 w-4.5" />
                  </div>
                </div>

                <div className="space-y-1.5">
                  <h2 className="text-base font-semibold text-text-primary">
                    {tr('Preview Maps & Craft Styles', '浏览地图与美化样式')}
                  </h2>
                  <p className="text-sm text-text-secondary leading-relaxed">
                    {tr(
                      'Explore layers on an interactive map canvas, swipe-compare styles, or build thematic maps with the classification wizard.',
                      '在交互式地图画布查看图层、卷帘对比不同样式，或使用分级设色向导生成专业专题图。',
                    )}
                  </p>
                </div>
              </div>

              <div className="grid grid-cols-2 gap-2.5">
                <Button
                  size="md"
                  variant="subtle"
                  className="w-full"
                  onClick={() => navigate('/map')}
                >
                  {tr('Map Studio', '打开地图工作台')}
                </Button>
                <Button
                  size="md"
                  variant="secondary"
                  className="w-full"
                  onClick={() => navigate('/styles')}
                >
                  {tr('Style Studio', '样式配图')}
                </Button>
              </div>
            </Card>

            {/* Step 03: Connect QGIS & Cluster Sync */}
            <Card
              elevated
              className="p-5 flex flex-col justify-between gap-4 transition-all hover:border-status-sync/45"
            >
              <div className="space-y-3">
                <div className="flex items-center justify-between gap-3">
                  <Badge variant="sync" className="px-2.5 py-0.5 text-xs font-semibold">
                    {tr('Step 3', '第 3 步')}
                  </Badge>
                  <div className="flex h-9 w-9 items-center justify-center rounded-xl border border-status-sync/25 bg-status-sync-soft text-status-sync shrink-0">
                    <Share2 className="h-4.5 w-4.5" />
                  </div>
                </div>

                <div className="space-y-1.5">
                  <h2 className="text-base font-semibold text-text-primary">
                    {tr('Connect GIS & Sync Clusters', '接入外部 GIS 或同步集群')}
                  </h2>
                  <p className="text-sm text-text-secondary leading-relaxed">
                    {tr(
                      'Copy standard WMS / WFS / WMTS / OGC API URLs below into QGIS, or push updates to remote production servers.',
                      '复制下方标准 WMS / WFS / WMTS / OGC API 地址到 QGIS，或一键推送至远程生产服务器。',
                    )}
                  </p>
                </div>
              </div>

              <div className="grid grid-cols-2 gap-2.5">
                <Button
                  size="md"
                  variant="secondary"
                  className="w-full"
                  onClick={() => navigate('/demo')}
                >
                  {tr('OGC Lab', '协议调试')}
                </Button>
                <Button
                  size="md"
                  variant="secondary"
                  className="w-full"
                  onClick={() => navigate('/sync')}
                >
                  {tr('Cluster Sync', '集群同步')}
                </Button>
              </div>
            </Card>
          </div>
        </section>

        {/* ================================================================ */}
        {/* LAYER 2: 4-Column Strictly Equal-Width Clickable Stat Cards      */}
        {/* ================================================================ */}
        <section className="grid grid-cols-2 lg:grid-cols-4 gap-4 items-stretch">
          <button
            type="button"
            onClick={() => navigate('/workspaces')}
            className="group block w-full h-full text-left rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
          >
            <StatCard
              tone="info"
              label={tr('Workspaces & Stores', '工作区与数据源')}
              value={
                <span className="inline-flex items-baseline gap-1.5 text-[26px] font-bold leading-none">
                  <span>{counts.workspaces}</span>
                  <span className="text-base font-medium text-text-muted">/ {counts.stores}</span>
                </span>
              }
              sublabel={
                <span className="text-[13px] font-normal text-text-secondary">
                  {tr(
                    `${counts.workspaces} workspaces · ${counts.stores} stores`,
                    `${counts.workspaces} 个工作区 · ${counts.stores} 个数据源`,
                  )}
                </span>
              }
              icon={<Folder className="h-5 w-5" />}
              className="h-full p-4 transition-all group-hover:border-accent/50 group-hover:shadow-sm"
            />
          </button>

          <button
            type="button"
            onClick={() => navigate('/layers')}
            className="group block w-full h-full text-left rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
          >
            <StatCard
              tone="accent"
              label={tr('Published Layers', '已发布图层')}
              value={
                <span className="inline-flex items-baseline gap-1.5 text-[26px] font-bold leading-none">
                  <span>{counts.layers}</span>
                  {counts.layer_groups > 0 && (
                    <span className="text-sm font-medium text-text-muted">
                      + {counts.layer_groups} {tr('groups', '图层组')}
                    </span>
                  )}
                </span>
              }
              sublabel={
                <span className="text-[13px] font-normal text-text-secondary">
                  {tr(
                    `${counts.layer_groups} layer groups · rev ${status?.catalog_revision ?? catalogRevision}`,
                    `含 ${counts.layer_groups} 个图层组 · 版本 rev ${status?.catalog_revision ?? catalogRevision}`,
                  )}
                </span>
              }
              icon={<Layers className="h-5 w-5" />}
              className="h-full p-4 transition-all group-hover:border-accent/50 group-hover:shadow-sm"
            />
          </button>

          <button
            type="button"
            onClick={() => navigate('/styles')}
            className="group block w-full h-full text-left rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
          >
            <StatCard
              tone="sync"
              label={tr('Map Style Library', '地图样式库')}
              value={
                <span className="text-[26px] font-bold leading-none">{counts.styles}</span>
              }
              sublabel={
                <span className="text-[13px] font-normal text-text-secondary">
                  {tr('SLD & MapLibre styles ready', 'SLD / MapLibre 双向配图库')}
                </span>
              }
              icon={<Palette className="h-5 w-5" />}
              className="h-full p-4 transition-all group-hover:border-accent/50 group-hover:shadow-sm"
            />
          </button>

          <button
            type="button"
            onClick={() => navigate('/observability')}
            className="group block w-full h-full text-left rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
          >
            <StatCard
              tone={healthTone}
              label={tr('Local Engine Status', '本地引擎状态')}
              value={
                <span className="text-[24px] font-bold leading-none">
                  {connectionState === 'connected' && !isSafeMode
                    ? tr('Running', '运行正常')
                    : isSafeMode
                      ? tr('Safe Mode', '安全模式')
                      : tr('Offline', '未连接')}
                </span>
              }
              sublabel={
                <span className="text-[13px] font-normal text-text-secondary">
                  {tr(
                    `RAM ${rssMemoryText} · Cache ${cacheHitText}`,
                    `内存 ${rssMemoryText} · 命中率 ${cacheHitText}`,
                  )}
                </span>
              }
              icon={<Gauge className="h-5 w-5" />}
              className="h-full p-4 transition-all group-hover:border-accent/50 group-hover:shadow-sm"
            />
          </button>
        </section>

        {/* ================================================================ */}
        {/* LAYER 3: 50/50 Strictly Symmetric Two-Column Main Cards          */}
        {/* ================================================================ */}
        <section className="grid grid-cols-1 lg:grid-cols-2 gap-5 items-stretch">
          {/* Left Card: My Spatial Layers */}
          <Card elevated className="flex flex-col">
            <CardHeader className="px-5 py-3.5">
              <div className="flex items-center gap-2.5 min-w-0">
                <div className="flex h-8 w-8 items-center justify-center rounded-lg border border-accent/25 bg-accent-soft text-accent shrink-0">
                  <Layers className="h-4 w-4" />
                </div>
                <CardTitle className="text-base font-semibold truncate">
                  {tr('My Spatial Layers', '我的空间图层')}
                </CardTitle>
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <Button
                  size="sm"
                  variant="ghost"
                  leftIcon={<FolderPlus className="h-3.5 w-3.5" />}
                  onClick={() => setWsDialogOpen(true)}
                >
                  {tr('New Workspace', '新建工作区')}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  className="text-accent hover:text-accent"
                  rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                  onClick={() => navigate('/layers')}
                >
                  {tr('Manage All Layers', '管理全部图层')}
                </Button>
              </div>
            </CardHeader>

            <CardContent className="p-5 flex-1 flex flex-col">
              {layerItems.length === 0 ? (
                <div className="flex-1 flex flex-col items-center justify-center rounded-xl border border-dashed border-border-default bg-bg-panel/40 px-5 py-6 text-center">
                  <div className="flex h-12 w-12 items-center justify-center rounded-2xl border border-accent/25 bg-accent-soft text-accent mb-3">
                    <Layers className="h-6 w-6" />
                  </div>
                  <h3 className="text-base font-semibold text-text-primary">
                    {tr('No Layers Published Yet', '还没有发布任何图层')}
                  </h3>
                  <p className="text-sm text-text-secondary max-w-md mt-1.5 leading-relaxed">
                    {tr(
                      'Import local spatial files directly, or migrate existing layers from a classic GeoServer data directory with one click.',
                      '您可以直接导入本地空间文件，或从原版 GeoServer 目录一键迁移已有图层。',
                    )}
                  </p>
                  <div className="mt-4 flex flex-wrap items-center justify-center gap-3">
                    <Button
                      size="md"
                      variant="primary"
                      leftIcon={<Plus className="h-4 w-4" />}
                      onClick={() => navigate('/import')}
                    >
                      {tr('Import First Layer', '导入第一个图层')}
                    </Button>
                    <Button
                      size="md"
                      variant="secondary"
                      leftIcon={<FolderInput className="h-4 w-4" />}
                      onClick={() => navigate('/migration')}
                    >
                      {tr('Migrate Data Directory', '迁移原版数据目录')}
                    </Button>
                  </div>
                </div>
              ) : (
                <div className="flex-1 flex flex-col justify-between gap-3">
                  <div className="divide-y divide-border-subtle rounded-xl border border-border-subtle bg-bg-panel/35 overflow-hidden">
                    {layerItems.slice(0, 5).map((layer) => {
                      const qualified = layer.qualified_name || layer.name;
                      return (
                        <div
                          key={layer.id}
                          className="flex items-center justify-between gap-3 py-3 px-4 hover:bg-bg-hover/60 transition-colors"
                        >
                          <div className="flex items-center gap-3 min-w-0 flex-1">
                            <span
                              className={cn(
                                'h-2.5 w-2.5 rounded-full shrink-0',
                                layer.enabled ? 'bg-status-ok' : 'bg-text-subtle',
                              )}
                            />
                            <div className="min-w-0 flex-1 space-y-1">
                              <div
                                className="text-sm font-medium text-text-primary truncate"
                                title={qualified}
                              >
                                {qualified}
                              </div>
                              <div className="flex flex-wrap items-center gap-2">
                                <Badge
                                  variant={
                                    layer.kind === 'RASTER'
                                      ? 'warning'
                                      : layer.kind === 'TILE'
                                        ? 'sync'
                                        : 'info'
                                  }
                                >
                                  {layer.kind}
                                </Badge>
                                <Badge variant="secondary" className="font-mono">
                                  {layer.declared_srs || 'EPSG:4326'}
                                </Badge>
                              </div>
                            </div>
                          </div>

                          <Button
                            size="sm"
                            variant="subtle"
                            className="shrink-0"
                            leftIcon={<MapIcon className="h-3.5 w-3.5" />}
                            onClick={() =>
                              navigate(`/map?layer=${encodeURIComponent(qualified)}`)
                            }
                          >
                            {tr('Preview Map', '预览地图')}
                          </Button>
                        </div>
                      );
                    })}
                  </div>

                  <div className="flex items-center justify-between text-xs text-text-muted pt-0.5">
                    <span>
                      {tr(
                        `Showing ${Math.min(5, layerItems.length)} of ${counts.layers} published layers`,
                        `当前展示 ${Math.min(5, layerItems.length)} / 共 ${counts.layers} 个已发布图层`,
                      )}
                    </span>
                    <button
                      type="button"
                      onClick={() => navigate('/import')}
                      className="font-medium text-accent hover:underline cursor-pointer"
                    >
                      + {tr('Import more data', '继续导入数据')}
                    </button>
                  </div>
                </div>
              )}
            </CardContent>
          </Card>

          {/* Right Card: Standard Map Service URLs (Paste Directly into QGIS) */}
          <Card elevated className="flex flex-col">
            <CardHeader className="px-5 py-3.5">
              <div className="flex items-center gap-2.5 min-w-0">
                <div className="flex h-8 w-8 items-center justify-center rounded-lg border border-status-ok/25 bg-status-ok-soft text-status-ok shrink-0">
                  <Globe className="h-4 w-4" />
                </div>
                <CardTitle className="text-base font-semibold truncate">
                  {tr(
                    'Standard Map Service URLs (Paste into QGIS)',
                    '标准地图服务地址（可直接粘贴到 QGIS）',
                  )}
                </CardTitle>
              </div>

              <Button
                size="sm"
                variant="ghost"
                className="text-accent hover:text-accent shrink-0"
                rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                onClick={() => navigate('/demo')}
              >
                {tr('All Endpoints', '全部端点')}
              </Button>
            </CardHeader>

            <CardContent className="p-5 flex-1 flex flex-col justify-between gap-3">
              <div className="space-y-2.5">
                {ogcEndpoints.map((ep) => {
                  const cfg = serviceConfigMap.get(ep.serviceType);
                  const isDisabledByConfig = cfg !== undefined && !cfg.enabled;
                  const isHealthy =
                    connectionState === 'connected' && !isSafeMode && !isDisabledByConfig;
                  const isCopied = copiedKey === ep.serviceType;

                  return (
                    <div
                      key={ep.serviceType}
                      className="flex items-center justify-between gap-3 rounded-xl border border-border-subtle bg-bg-panel/40 px-3.5 py-2.5 hover:border-border-default hover:bg-bg-hover/40 transition-colors"
                    >
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <div className="flex items-center gap-2">
                          <span
                            className={cn(
                              'h-2 w-2 rounded-full shrink-0',
                              isHealthy
                                ? 'bg-status-ok'
                                : isDisabledByConfig || isSafeMode
                                  ? 'bg-status-warn'
                                  : 'bg-text-subtle',
                            )}
                          />
                          <span className="text-sm font-semibold text-text-primary truncate">
                            {serviceTitle(ep.serviceType)}
                          </span>
                          <span className="hidden sm:inline font-mono text-xs text-text-muted shrink-0">
                            {ep.version}
                          </span>
                        </div>
                        <code
                          className="block font-mono text-[13px] text-text-secondary truncate select-all"
                          title={ep.baseUrl}
                        >
                          {ep.baseUrl}
                        </code>
                      </div>

                      <Button
                        size="sm"
                        variant={isCopied ? 'subtle' : 'outline'}
                        className={cn(
                          'w-24 justify-center shrink-0',
                          isCopied &&
                            'border-status-ok/40 bg-status-ok-soft text-status-ok hover:bg-status-ok-soft',
                        )}
                        leftIcon={
                          isCopied ? (
                            <Check className="h-3.5 w-3.5 text-status-ok" />
                          ) : (
                            <Copy className="h-3.5 w-3.5" />
                          )
                        }
                        onClick={() =>
                          void handleCopyEndpoint(
                            ep.serviceType,
                            serviceTitle(ep.serviceType),
                            ep.baseUrl,
                          )
                        }
                      >
                        {isCopied ? tr('Copied', '已复制') : tr('Copy URL', '复制地址')}
                      </Button>
                    </div>
                  );
                })}
              </div>

              <p className="text-xs text-text-muted leading-relaxed">
                {tr(
                  'Tip: In QGIS open Layer → Add WMS/WMTS or WFS Layer, create a new connection, and paste any service URL above.',
                  '提示：在 QGIS 中点击「图层 → 添加 WMS/WMTS 或 WFS 图层」，新建连接后直接粘贴上方服务地址即可加载。',
                )}
              </p>
            </CardContent>
          </Card>
        </section>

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
              <DialogBody className="space-y-4">
                <div className="space-y-1.5">
                  <label className="text-[13px] font-medium text-text-secondary">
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
                <div className="space-y-1.5">
                  <label className="text-[13px] font-medium text-text-secondary">
                    {tr('Namespace URI', '命名空间 URI')} *
                  </label>
                  <Input
                    className="font-mono"
                    value={wsNamespace}
                    onChange={(e) => setWsNamespace(e.target.value)}
                  />
                </div>
                <div className="space-y-1.5">
                  <label className="text-[13px] font-medium text-text-secondary">
                    {tr('Description', '描述信息')}
                  </label>
                  <Input
                    placeholder={tr('Optional description', '可选描述')}
                    value={wsDesc}
                    onChange={(e) => setWsDesc(e.target.value)}
                  />
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-1">
                  <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3">
                    <Switch
                      checked={wsDefault}
                      onCheckedChange={setWsDefault}
                      label={tr('Default Workspace', '设为默认工作区')}
                    />
                  </div>
                  <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3">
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
    </div>
  );
}
