import React, { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Activity,
  AlertTriangle,
  ArrowLeftRight,
  ArrowUpRight,
  Check,
  CheckCircle2,
  Clock,
  Copy,
  Cpu,
  Database,
  Folder,
  FolderPlus,
  Gauge,
  Globe,
  Grid2x2,
  HardDrive,
  Layers,
  Map as MapIcon,
  Palette,
  Radio,
  RefreshCw,
  RotateCcw,
  Server,
  Shield,
  ShieldAlert,
  Sparkles,
  Terminal,
  Upload,
  WifiOff,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  useCatalogEventStream,
  type CatalogSseEvent,
  type CreateWorkspaceRequest,
  type ServiceConfig,
  type ServiceType,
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
import {
  buildGlobalOgcEndpoints,
  formatPct,
  formatRelativeTime,
  formatUptime,
  getProtocolQps,
  useStudioLocale,
  useStudioTr,
} from './studioUtils';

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

interface WorkflowCardItem {
  id: string;
  title: string;
  description: string;
  icon: React.ReactNode;
  iconClassName: string;
  badgeText?: string;
  onClick: () => void;
}

export function DashboardPage() {
  const tr = useStudioTr();
  const locale = useStudioLocale();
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
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [assetTab, setAssetTab] = useState<'layers' | 'workspaces'>('layers');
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

  const modulesQuery = useQuery({
    queryKey: queryKeys.systemModules(activeInstanceId),
    queryFn: () => apiClient.system.modules(),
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

  const auditQuery = useQuery({
    queryKey: queryKeys.audit(activeInstanceId, { page_size: 15 }),
    queryFn: () => apiClient.audit.list({ page_size: 15 }),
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

  const tasksQuery = useQuery({
    queryKey: queryKeys.tasks(activeInstanceId, { page_size: 5 }),
    queryFn: () => apiClient.tasks.list({ page_size: 5 }),
    refetchInterval: 8_000,
    retry: false,
    enabled: canQueryControlPlane,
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
          extensions: [
            'gpkg',
            'shp',
            'geojson',
            'json',
            'fgb',
            'parquet',
            'tif',
            'tiff',
            'pmtiles',
            'mbtiles',
            'csv',
          ],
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
      toast.success(tr(`${label} URL copied`, `已复制 ${label} 服务地址`), url);
    } catch (err) {
      toast.error(
        tr('Copy failed', '复制失败'),
        err instanceof Error ? err.message : String(err),
      );
    }
  };

  const status = statusQuery.data;
  const metrics = metricsQuery.data;
  const tileStats = tileStatsQuery.data;
  const isSafeMode =
    connectionState === 'safe_mode' ||
    Boolean(status?.safe_mode) ||
    Boolean(localSession?.safeMode);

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

  const serviceConfigMap = useMemo(() => {
    const map = new Map<ServiceType, ServiceConfig>();
    for (const svc of servicesQuery.data ?? []) {
      map.set(svc.service_type, svc);
    }
    return map;
  }, [servicesQuery.data]);

  const ogcEndpoints = useMemo(
    () => buildGlobalOgcEndpoints(),
    // Re-evaluate when active instance changes so baseUrl resolves against active target
    [activeInstanceId, localSession?.baseUrl, activeRemote?.baseUrl],
  );

  const memoryRatio = useMemo(() => {
    if (!metrics || !metrics.memory_budget_max_bytes) return 0;
    return Math.min(
      100,
      Math.round((metrics.memory_budget_used_bytes / metrics.memory_budget_max_bytes) * 100),
    );
  }, [metrics]);

  const counts = status?.counts ?? {
    workspaces: workspacesQuery.data?.total ?? 0,
    stores: 0,
    layers: layersQuery.data?.total ?? 0,
    layer_groups: 0,
    styles: 0,
    acl_rules: 0,
  };

  const inventoryItems = [
    {
      label: tr('Workspaces', '工作区'),
      count: counts.workspaces,
      route: '/workspaces',
      icon: <Folder className="h-4 w-4 text-status-warn" />,
      iconBg: 'bg-status-warn-soft border-status-warn/25',
    },
    {
      label: tr('Data Stores', '数据源'),
      count: counts.stores,
      route: '/stores',
      icon: <Database className="h-4 w-4 text-status-info" />,
      iconBg: 'bg-status-info-soft border-status-info/25',
    },
    {
      label: tr('Layers', '图层'),
      count: counts.layers,
      route: '/layers',
      icon: <Layers className="h-4 w-4 text-status-ok" />,
      iconBg: 'bg-status-ok-soft border-status-ok/25',
    },
    {
      label: tr('Layer Groups', '图层组'),
      count: counts.layer_groups,
      route: '/layer-groups',
      icon: <Grid2x2 className="h-4 w-4 text-accent" />,
      iconBg: 'bg-accent-soft border-accent/25',
    },
    {
      label: tr('Styles', '样式'),
      count: counts.styles,
      route: '/styles',
      icon: <Palette className="h-4 w-4 text-status-sync" />,
      iconBg: 'bg-status-sync-soft border-status-sync/25',
    },
    {
      label: tr('ACL Rules', '空间 ACL'),
      count: counts.acl_rules,
      route: '/acl',
      icon: <Shield className="h-4 w-4 text-status-info" />,
      iconBg: 'bg-status-info-soft border-status-info/25',
    },
  ];

  const workflowCards: WorkflowCardItem[] = [
    {
      id: 'map-studio',
      title: tr('Map Studio', '地图预览工作台'),
      description: tr(
        '2D/2.5D MVT & WMS split swipe, GetFeatureInfo & WFS-T edits',
        '2D/2.5D 矢量与 WMS 卷帘对比、要素查询与 WFS-T 编辑',
      ),
      icon: <MapIcon className="h-4 w-4" />,
      iconClassName: 'bg-accent-soft text-accent border-accent/25',
      badgeText: 'MVT / WMS',
      onClick: () => navigate('/map'),
    },
    {
      id: 'import-publish',
      title: tr('Import & Publish', '空间数据导入发布'),
      description: tr(
        'Zero-copy desktop mount or resumable upload with CRS detection',
        '桌面零拷贝直连挂载或分片上传，自动识别坐标系与字段',
      ),
      icon: <Upload className="h-4 w-4" />,
      iconClassName: 'bg-status-ok-soft text-status-ok border-status-ok/25',
      badgeText: 'Zero-Copy',
      onClick: () => navigate('/import'),
    },
    {
      id: 'style-studio',
      title: tr('Style Studio', '双核样式配图'),
      description: tr(
        'Thematic wizard, SLD ↔ MapLibre JSON compiler & live legend',
        '分级设色向导、SLD 与 MapLibre 双向编译与实时图例预览',
      ),
      icon: <Palette className="h-4 w-4" />,
      iconClassName: 'bg-status-sync-soft text-status-sync border-status-sync/25',
      badgeText: 'StyleIR',
      onClick: () => navigate('/styles'),
    },
    {
      id: 'new-workspace',
      title: tr('New Workspace', '新建隔离工作区'),
      description: tr(
        'Scope stores, layers, styles & virtual OGC service endpoints',
        '创建独立命名空间、数据源边界与虚拟 OGC 服务入口',
      ),
      icon: <FolderPlus className="h-4 w-4" />,
      iconClassName: 'bg-status-warn-soft text-status-warn border-status-warn/25',
      onClick: () => setWsDialogOpen(true),
    },
    {
      id: 'ogc-debugger',
      title: tr('OGC Protocol Lab', 'OGC 协议调试器'),
      description: tr(
        'Build, replay & inspect WMS/WFS/WCS/WMTS/OGC API requests',
        '可视化构建并重放 WMS/WFS/WCS/WMTS 与 OGC API 请求',
      ),
      icon: <Terminal className="h-4 w-4" />,
      iconClassName: 'bg-status-info-soft text-status-info border-status-info/25',
      badgeText: 'cURL',
      onClick: () => navigate('/demo'),
    },
    {
      id: 'publish-sync',
      title: tr('Publish & Sync', '多实例发布同步'),
      description: tr(
        'Three-way catalog diff, remote push & air-gapped sync bundles',
        '三方目录差异对比、远程推送与纯离线数据包导出导入',
      ),
      icon: <ArrowLeftRight className="h-4 w-4" />,
      iconClassName: 'bg-status-sync-soft text-status-sync border-status-sync/25',
      badgeText: 'Diff',
      onClick: () => navigate('/sync'),
    },
  ];

  const handleRefreshDashboard = () => {
    void statusQuery.refetch();
    void metricsQuery.refetch();
    void modulesQuery.refetch();
    void tileStatsQuery.refetch();
    void servicesQuery.refetch();
    void auditQuery.refetch();
    void layersQuery.refetch();
    void workspacesQuery.refetch();
    void tasksQuery.refetch();
  };

  const rssMemoryText = status
    ? formatBytes(status.memory_rss_bytes)
    : metrics
      ? formatBytes(metrics.memory_budget_used_bytes)
      : '—';

  const uptimeText = status ? formatUptime(status.uptime_secs) : '—';

  const healthTone: 'ok' | 'warn' | 'err' =
    connectionState === 'connected' && !isSafeMode
      ? 'ok'
      : isSafeMode || connectionState === 'connecting' || connectionState === 'reconnecting'
        ? 'warn'
        : 'err';

  const runningTaskCount = (tasksQuery.data?.items ?? []).filter(
    (t) => t.status === 'RUNNING' || t.status === 'PENDING',
  ).length;

  const instanceDisplayName = isLocal
    ? platform.isDesktop()
      ? tr('Local Desktop Sidecar Engine', '桌面端本地嵌入式引擎 (Sidecar)')
      : tr('Local GeoServer-RS Engine', '本地 GeoServer-RS 服务实例')
    : (activeRemote?.name ?? tr('Remote GeoServer-RS Cluster', '远程 GeoServer-RS 服务器'));

  return (
    <div className="flex h-full w-full flex-col overflow-auto bg-bg-canvas p-4 lg:p-6 gap-4">
      {/* Safe Mode / Connection / Auth Diagnostic Banners */}
      {isSafeMode && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-status-warn/45 bg-status-warn-soft px-4 py-3">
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
              variant="warning"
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
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-status-err/45 bg-status-err-soft px-4 py-3">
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
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-status-info/45 bg-status-info-soft px-4 py-3">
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

      {/* Studio 2.0 Hero Welcome Strip */}
      <Card elevated className="relative overflow-hidden border-border-default/80">
        {/* Subtle dual-theme decorative corner aura */}
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -top-20 -right-16 h-52 w-52 rounded-full bg-accent/10 blur-3xl"
        />
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -bottom-24 left-1/3 h-44 w-64 rounded-full bg-status-sync/10 blur-3xl"
        />

        <div className="relative p-4 sm:p-5 flex flex-col gap-4">
          <div className="flex flex-col lg:flex-row lg:items-start lg:justify-between gap-4">
            {/* Hero Title & Live Engine Status Badges */}
            <div className="flex items-start gap-3.5 min-w-0">
              <div
                className={cn(
                  'hidden sm:flex h-11 w-11 items-center justify-center rounded-xl border shrink-0 gs-glow-accent',
                  isLocal
                    ? 'bg-accent-soft border-accent/35 text-accent'
                    : 'bg-status-info-soft border-status-info/35 text-status-info',
                )}
              >
                {isLocal ? <HardDrive className="h-5 w-5" /> : <Server className="h-5 w-5" />}
              </div>

              <div className="min-w-0 space-y-2">
                <div className="flex flex-wrap items-center gap-2">
                  <h1 className="text-lg sm:text-xl font-semibold tracking-tight text-text-primary">
                    {tr('GeoServer-RS Studio Workbench', 'GeoServer-RS 空间服务工作台')}
                  </h1>
                  <Badge
                    variant={
                      connectionState === 'connected' && !isSafeMode
                        ? 'success'
                        : isSafeMode
                          ? 'warning'
                          : 'destructive'
                    }
                    dot
                  >
                    {connectionState === 'connected' && !isSafeMode
                      ? tr('Operational', '引擎运行正常')
                      : isSafeMode
                        ? tr('Safe Mode', '安全模式')
                        : connectionState}
                  </Badge>
                  {!isLocal && activeRemote?.environment && (
                    <Badge
                      variant={activeRemote.environment === 'production' ? 'warning' : 'info'}
                    >
                      {activeRemote.environment}
                    </Badge>
                  )}
                </div>

                <p className="text-xs text-text-muted max-w-2xl">
                  {tr(
                    'High-performance pure Rust spatial server — real-time telemetry, OGC service health, catalog assets, and one-click publishing.',
                    '纯 Rust 高性能空间引擎 — 实时引擎遥测、OGC 协议服务健康、目录资产监控与一键发布同步。',
                  )}
                </p>

                {/* Live Engine Status Badge Row: Pure Rust / RSS / Uptime / Air-Gapped 0 CDN */}
                <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                  <Badge variant="default" className="font-mono">
                    <Cpu className="h-3 w-3" />
                    <span>Pure Rust {status?.version ? `v${status.version}` : 'Engine'}</span>
                  </Badge>
                  <Badge variant="secondary" className="font-mono tabular-nums">
                    <HardDrive className="h-3 w-3 text-accent" />
                    <span>
                      {tr('RSS', 'RSS 内存')}: {rssMemoryText}
                    </span>
                  </Badge>
                  <Badge variant="secondary" className="font-mono tabular-nums">
                    <Clock className="h-3 w-3 text-status-info" />
                    <span>
                      {tr('Uptime', '在线时长')}: {uptimeText}
                    </span>
                  </Badge>
                  <Badge variant="success">
                    <WifiOff className="h-3 w-3" />
                    <span>{tr('Air-Gapped · 0 CDN', '纯离线 · 0 CDN')}</span>
                  </Badge>
                  {status?.catalog_backend && (
                    <Badge variant="outline" className="font-mono uppercase">
                      {status.catalog_backend} · rev:{status.catalog_revision ?? catalogRevision}
                    </Badge>
                  )}
                  {isLocal && localSession?.lanSharingEnabled && (
                    <Badge variant="info">LAN Sharing ON</Badge>
                  )}
                </div>
              </div>
            </div>

            {/* Primary CTA Buttons */}
            <div className="flex flex-wrap items-center gap-2 shrink-0">
              <Button
                size="md"
                variant="primary"
                className="gs-glow-accent"
                leftIcon={<MapIcon className="h-4 w-4" />}
                onClick={() => navigate('/map')}
              >
                {tr('Open Map Studio', '打开地图工作台')}
              </Button>
              <Button
                size="md"
                variant="secondary"
                leftIcon={<Upload className="h-4 w-4 text-status-ok" />}
                onClick={() => navigate('/import')}
              >
                {tr('Import Data', '导入数据')}
              </Button>
              <Button
                size="md"
                variant="subtle"
                leftIcon={<ArrowLeftRight className="h-4 w-4" />}
                onClick={() => navigate('/sync')}
              >
                {tr('Publish & Sync', '发布同步')}
              </Button>
            </div>
          </div>

          {/* Secondary Instance Metadata & Engine Lifecycle Control Strip */}
          <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-lg border border-border-subtle bg-bg-panel/80 px-3 py-2">
            <div className="flex flex-wrap items-center gap-x-3.5 gap-y-1 text-[11px] text-text-muted font-mono min-w-0">
              <span className="font-sans font-medium text-text-secondary truncate">
                {instanceDisplayName}
              </span>
              {isLocal && localSession ? (
                <>
                  <span>127.0.0.1:{localSession.port}</span>
                  <span>PID {localSession.pid}</span>
                  <span className="truncate max-w-[260px]" title={localSession.dataDir}>
                    dir: {localSession.dataDir}
                  </span>
                </>
              ) : !isLocal && activeRemote ? (
                <>
                  <span className="truncate max-w-[260px]" title={activeRemote.baseUrl}>
                    {activeRemote.baseUrl}
                  </span>
                  <span>auth: {activeRemote.authKind}</span>
                </>
              ) : (
                <span>
                  mode: {status?.mode ?? (platform.isDesktop() ? 'desktop_local' : 'server_headless')}
                </span>
              )}
              <span className="inline-flex items-center gap-1">
                <Radio
                  className={cn(
                    'h-3 w-3',
                    sseStatus === 'open' ? 'text-status-ok' : 'text-text-subtle',
                  )}
                />
                <span>SSE {sseStatus === 'open' ? 'LIVE' : sseStatus}</span>
              </span>
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                size="xs"
                variant="ghost"
                leftIcon={
                  <RefreshCw
                    className={cn('h-3 w-3', statusQuery.isFetching && 'animate-spin')}
                  />
                }
                onClick={handleRefreshDashboard}
              >
                {tr('Refresh', '刷新')}
              </Button>
              <Button
                size="xs"
                variant="outline"
                loading={reloadCatalogMutation.isPending}
                onClick={() => reloadCatalogMutation.mutate()}
              >
                {tr('Reload Catalog', '重载目录')}
              </Button>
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
                      : tr('Safe Mode', '安全模式')}
                  </Button>
                </>
              )}
              <Button size="xs" variant="outline" onClick={() => setRemoteModalOpen(true)}>
                {tr('Remote Clusters', '远程服务器')}
              </Button>
            </div>
          </div>
        </div>
      </Card>

      {/* 4-Column Core KPI Strip (StatCard with semantic tone) */}
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-3.5">
        <StatCard
          tone="info"
          label={tr('Workspaces & Stores', '工作区与数据源')}
          value={
            <span className="inline-flex items-baseline gap-1.5">
              <span>{counts.workspaces}</span>
              <span className="text-sm font-normal text-text-muted">/ {counts.stores}</span>
            </span>
          }
          sublabel={tr(
            `${counts.styles} styles · ${counts.acl_rules} spatial ACL rules`,
            `${counts.styles} 个样式 · ${counts.acl_rules} 条空间 ACL 规则`,
          )}
          icon={<Database className="h-4 w-4" />}
        />

        <StatCard
          tone="accent"
          label={tr('Published Layers & Groups', '已发布图层与图层组')}
          value={
            <span className="inline-flex items-baseline gap-1.5">
              <span>{counts.layers}</span>
              <span className="text-sm font-normal text-text-muted">
                + {counts.layer_groups} {tr('groups', '图层组')}
              </span>
            </span>
          }
          sublabel={tr(
            `Catalog rev ${status?.catalog_revision ?? catalogRevision} · Live SSE sync`,
            `目录版本 rev ${status?.catalog_revision ?? catalogRevision} · SSE 实时同步`,
          )}
          icon={<Layers className="h-4 w-4" />}
        />

        <StatCard
          tone="sync"
          label={tr('Tile Cache Hit & Size', '切片缓存命中与规模')}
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
          tone={healthTone}
          label={tr('Engine Health & Latency', '实时引擎健康与延迟')}
          value={
            metrics ? (
              `${metrics.requests_per_sec.toFixed(1)} req/s`
            ) : status ? (
              <span className="inline-flex items-center gap-1.5">
                <CheckCircle2 className="h-5 w-5 text-status-ok" />
                <span>{tr('Operational', '服务就绪')}</span>
              </span>
            ) : (
              tr('Standby', '待连接')
            )
          }
          sublabel={
            metrics
              ? `P50 ${formatDurationMs(metrics.p50_ms)} · P95 ${formatDurationMs(metrics.p95_ms)} · err ${formatPct(metrics.error_rate)}`
              : tr(
                  `Active requests: ${status?.active_requests ?? 0} · Waiting telemetry`,
                  `活跃请求 ${status?.active_requests ?? 0} · 等待遥测采样`,
                )
          }
          icon={<Gauge className="h-4 w-4" />}
        />
      </div>

      {/* Catalog Inventory Quick-Jump Strip */}
      <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-6 gap-2.5">
        {inventoryItems.map((item) => (
          <button
            key={item.route}
            type="button"
            onClick={() => navigate(item.route)}
            className="group flex items-center justify-between rounded-xl border border-border-subtle bg-bg-surface px-3.5 py-2.5 text-left shadow-xs transition-all hover:border-accent/50 hover:bg-bg-hover/70 cursor-pointer"
          >
            <div className="min-w-0">
              <div className="text-[11px] font-medium text-text-muted truncate group-hover:text-text-secondary">
                {item.label}
              </div>
              <div className="text-lg font-semibold text-text-primary tabular-nums mt-0.5 leading-tight">
                {item.count}
              </div>
            </div>
            <div
              className={cn(
                'flex h-8 w-8 items-center justify-center rounded-lg border shrink-0 transition-transform group-hover:scale-105',
                item.iconBg,
              )}
            >
              {item.icon}
            </div>
          </button>
        ))}
      </div>

      {/* Middle 2-Column Studio 2.0 Grid */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-4 items-start">
        {/* LEFT COLUMN (7/12): Quick Action Workflows (6 cards) + OGC Service Endpoints Health */}
        <div className="xl:col-span-7 flex flex-col gap-4">
          {/* Card 1: 6-Card Quick Action Workflows + Compact Spatial Drop Zone */}
          <Card>
            <CardHeader>
              <div className="flex items-center gap-2">
                <div className="flex h-6 w-6 items-center justify-center rounded-md bg-accent-soft text-accent">
                  <Sparkles className="h-3.5 w-3.5" />
                </div>
                <div>
                  <CardTitle>{tr('Quick Action Workflows', '快速操作工作流')}</CardTitle>
                </div>
              </div>
              <Badge variant="default">Studio 2.0</Badge>
            </CardHeader>

            <CardContent className="space-y-3.5">
              {/* 6 High-Craft Workflow Entry Cards */}
              <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2.5">
                {workflowCards.map((wf) => (
                  <button
                    key={wf.id}
                    type="button"
                    onClick={wf.onClick}
                    className="group relative flex flex-col justify-between gap-2.5 rounded-xl border border-border-subtle bg-bg-panel/60 p-3.5 text-left transition-all hover:border-accent/50 hover:bg-bg-hover/80 hover:shadow-xs cursor-pointer"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div
                        className={cn(
                          'flex h-9 w-9 items-center justify-center rounded-lg border shrink-0 transition-transform group-hover:scale-105',
                          wf.iconClassName,
                        )}
                      >
                        {wf.icon}
                      </div>
                      <div className="flex items-center gap-1">
                        {wf.badgeText && (
                          <span className="rounded-full border border-border-subtle bg-bg-surface px-1.5 py-0.5 text-[10px] font-mono text-text-muted">
                            {wf.badgeText}
                          </span>
                        )}
                        <ArrowUpRight className="h-3.5 w-3.5 text-text-subtle transition-all group-hover:translate-x-0.5 group-hover:-translate-y-0.5 group-hover:text-accent" />
                      </div>
                    </div>

                    <div className="min-w-0">
                      <div className="text-[13px] font-semibold text-text-primary group-hover:text-accent transition-colors truncate">
                        {wf.title}
                      </div>
                      <p className="mt-0.5 text-[11px] leading-relaxed text-text-muted line-clamp-2">
                        {wf.description}
                      </p>
                    </div>
                  </button>
                ))}
              </div>

              {/* Compact Spatial Drag-and-Drop Publish Zone */}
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
                  'flex flex-col sm:flex-row items-center justify-between gap-3 rounded-xl border-2 border-dashed px-4 py-3.5 transition-all cursor-pointer',
                  dropActive
                    ? 'border-accent bg-accent-soft'
                    : 'border-border-default bg-bg-panel/50 hover:border-accent/60 hover:bg-bg-hover/60',
                )}
              >
                <div className="flex items-center gap-3 min-w-0">
                  <div className="flex h-9 w-9 items-center justify-center rounded-lg bg-accent-soft text-accent border border-accent/25 shrink-0">
                    <Upload className="h-4 w-4" />
                  </div>
                  <div className="min-w-0 text-center sm:text-left">
                    <div className="text-xs font-semibold text-text-primary">
                      {tr('Drop Spatial Files to Publish Instantly', '拖拽空间数据文件一键发布')}
                    </div>
                    <p className="text-[11px] text-text-muted truncate">
                      {platform.isDesktop()
                        ? tr(
                            'Zero-copy desktop mount — click to pick local files',
                            '桌面零拷贝直连挂载 — 点击或拖拽本地空间文件',
                          )
                        : tr(
                            'Resumable chunked upload with automatic CRS & schema detection',
                            '支持断点续传分片上传与自动坐标系、字段结构识别',
                          )}
                    </p>
                  </div>
                </div>
                <div className="flex flex-wrap items-center justify-center gap-1 shrink-0">
                  {['.gpkg', '.shp', '.tif', '.parquet', '.pmtiles'].map((ext) => (
                    <span
                      key={ext}
                      className="rounded-md border border-border-subtle bg-bg-surface px-1.5 py-0.5 text-[10px] font-mono text-text-muted"
                    >
                      {ext}
                    </span>
                  ))}
                </div>
              </div>
            </CardContent>
          </Card>

          {/* Card 2: OGC Protocol Service Endpoints Health + Live Cache & Engine Telemetry */}
          <Card>
            <CardHeader>
              <div className="flex items-center gap-2">
                <div className="flex h-6 w-6 items-center justify-center rounded-md bg-status-ok-soft text-status-ok">
                  <Globe className="h-3.5 w-3.5" />
                </div>
                <div>
                  <CardTitle>
                    {tr('OGC Service Endpoints & Health', 'OGC 协议服务端点健康')}
                  </CardTitle>
                </div>
              </div>
              <div className="flex items-center gap-1.5">
                <Button
                  size="xs"
                  variant="ghost"
                  loading={resetCachesMutation.isPending}
                  onClick={() => resetCachesMutation.mutate()}
                >
                  {tr('Reset Caches', '清缓存')}
                </Button>
                <Button
                  size="xs"
                  variant="outline"
                  rightIcon={<ArrowUpRight className="h-3 w-3" />}
                  onClick={() => navigate('/services')}
                >
                  {tr('Configure', '协议配置')}
                </Button>
              </div>
            </CardHeader>

            <CardContent className="space-y-4">
              {/* 5 OGC Protocol Endpoints (WMS / WFS / WCS / WMTS / OGC API) */}
              <div className="divide-y divide-border-subtle rounded-xl border border-border-subtle bg-bg-panel/45 overflow-hidden">
                {ogcEndpoints.map((ep) => {
                  const cfg = serviceConfigMap.get(ep.serviceType);
                  const isDisabledByConfig = cfg !== undefined && !cfg.enabled;
                  const isHealthy =
                    connectionState === 'connected' && !isSafeMode && !isDisabledByConfig;
                  const isDegraded = isSafeMode || isDisabledByConfig;
                  const protoQps = getProtocolQps(metrics?.protocol_qps, ep.serviceType);
                  const isCopied = copiedKey === ep.serviceType;

                  return (
                    <div
                      key={ep.serviceType}
                      className="flex flex-wrap sm:flex-nowrap items-center justify-between gap-2.5 px-3 py-2.5 hover:bg-bg-hover/60 transition-colors"
                    >
                      <div className="flex items-center gap-2.5 min-w-0 flex-1">
                        {/* Live status dot */}
                        <span
                          title={
                            isHealthy
                              ? tr('Enabled & Healthy', '运行正常')
                              : isDisabledByConfig
                                ? tr('Disabled in Service Settings', '已在协议配置中禁用')
                                : isSafeMode
                                  ? tr('Safe Mode Read-Only', '安全模式只读')
                                  : tr('Unavailable', '不可用')
                          }
                          className={cn(
                            'h-2 w-2 rounded-full shrink-0 ring-4',
                            isHealthy
                              ? 'bg-status-ok ring-status-ok/15'
                              : isDegraded
                                ? 'bg-status-warn ring-status-warn/15'
                                : 'bg-status-err ring-status-err/15',
                          )}
                        />

                        <div className="flex items-center gap-2 shrink-0 w-20">
                          <Badge
                            variant={
                              ep.serviceType === 'OGCAPI'
                                ? 'sync'
                                : ep.serviceType === 'WMTS'
                                  ? 'info'
                                  : 'default'
                            }
                            className="font-mono text-[10px]"
                          >
                            {ep.code}
                          </Badge>
                        </div>

                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-2">
                            <span
                              className="text-xs font-mono text-text-primary truncate"
                              title={ep.baseUrl}
                            >
                              {ep.pathLabel}
                            </span>
                            <span className="hidden md:inline text-[10px] font-mono text-text-subtle shrink-0">
                              {ep.version}
                            </span>
                          </div>
                          {cfg?.cite_compliant && (
                            <span className="text-[10px] text-status-ok">CITE Compliant</span>
                          )}
                        </div>
                      </div>

                      <div className="flex items-center gap-1.5 shrink-0">
                        {protoQps !== null && (
                          <span className="rounded-full border border-border-subtle bg-bg-surface px-2 py-0.5 text-[10px] font-mono text-text-secondary tabular-nums">
                            {protoQps.toFixed(1)} req/s
                          </span>
                        )}
                        <Button
                          size="xs"
                          variant={isCopied ? 'subtle' : 'outline'}
                          leftIcon={
                            isCopied ? (
                              <Check className="h-3 w-3 text-status-ok" />
                            ) : (
                              <Copy className="h-3 w-3" />
                            )
                          }
                          onClick={() =>
                            void handleCopyEndpoint(ep.serviceType, ep.code, ep.capabilitiesUrl)
                          }
                          title={ep.capabilitiesUrl}
                        >
                          {isCopied ? tr('Copied', '已复制') : tr('Copy URL', '复制')}
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          title={tr(`Inspect ${ep.code} in Debugger`, `在协议调试器中打开 ${ep.code}`)}
                          onClick={() => navigate(ep.demoRoute)}
                        >
                          <ArrowUpRight className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>

              {/* Engine Telemetry: Protocol QPS Breakdown + Memory Budget + L1/L2 Cache */}
              <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5 pt-1">
                {/* Protocol QPS Distribution */}
                <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-3 space-y-2.5">
                  <div className="flex items-center justify-between text-[11px] text-text-muted">
                    <span className="uppercase tracking-wider font-medium">
                      {tr('Protocol Throughput', '协议吞吐分布')}
                    </span>
                    <span className="font-mono tabular-nums text-text-secondary">
                      P99 {metrics ? formatDurationMs(metrics.p99_ms) : '—'}
                    </span>
                  </div>
                  {protocolBars.length === 0 ? (
                    <div className="rounded-lg border border-dashed border-border-subtle bg-bg-surface/60 px-3 py-4 text-xs text-text-muted text-center">
                      {tr('No active protocol traffic sampled yet.', '暂无活跃协议流量采样。')}
                    </div>
                  ) : (
                    <div className="space-y-2">
                      {protocolBars.slice(0, 5).map((bar) => (
                        <div key={bar.proto} className="space-y-1">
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

                {/* Memory Budget & L1/L2 Cache Breakdown */}
                <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-3 space-y-2.5">
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between text-[11px]">
                      <span className="text-text-muted uppercase tracking-wider font-medium">
                        {tr('Render Memory Budget', '渲染内存预算')}
                      </span>
                      <span className="font-mono text-text-secondary tabular-nums">
                        {memoryRatio}%
                        {metrics && metrics.memory_budget_max_bytes > 0
                          ? ` · ${formatBytes(metrics.memory_budget_max_bytes)}`
                          : ''}
                      </span>
                    </div>
                    <div className="h-1.5 w-full rounded-full bg-bg-active overflow-hidden">
                      <div
                        className={cn(
                          'h-full rounded-full transition-all',
                          memoryRatio > 85
                            ? 'bg-status-err'
                            : memoryRatio > 65
                              ? 'bg-status-warn'
                              : 'bg-status-ok',
                        )}
                        style={{ width: `${Math.max(2, memoryRatio)}%` }}
                      />
                    </div>
                    <div className="flex items-center justify-between text-[10px] font-mono text-text-muted">
                      <span>
                        {tr('RSS', '常驻')}: {rssMemoryText}
                      </span>
                      <span>
                        {tr('DB Conns', '数据库连接')}: {metrics?.active_db_connections ?? 0}
                      </span>
                    </div>
                  </div>

                  <div className="grid grid-cols-2 gap-2 pt-1">
                    <div className="rounded-lg border border-border-subtle bg-bg-surface p-2">
                      <div className="text-[10px] text-text-muted uppercase font-medium">
                        L1 RAM Cache
                      </div>
                      <div className="text-sm font-semibold font-mono text-text-primary tabular-nums mt-0.5">
                        {formatPct(tileStats?.l1_hit_ratio ?? metrics?.tile_l1_hit_ratio ?? 0)}
                      </div>
                      <div className="text-[10px] text-text-muted font-mono truncate">
                        {tileStats
                          ? `${tileStats.l1_entries} items · ${formatBytes(tileStats.l1_bytes)}`
                          : '—'}
                      </div>
                    </div>
                    <div className="rounded-lg border border-border-subtle bg-bg-surface p-2">
                      <div className="text-[10px] text-text-muted uppercase font-medium">
                        L2 Disk Cache
                      </div>
                      <div className="text-sm font-semibold font-mono text-text-primary tabular-nums mt-0.5">
                        {formatPct(tileStats?.l2_hit_ratio ?? metrics?.tile_l2_hit_ratio ?? 0)}
                      </div>
                      <div className="text-[10px] text-text-muted font-mono truncate">
                        {tileStats ? `${formatBytes(tileStats.l2_bytes)} (${tileStats.l2_backend})` : '—'}
                      </div>
                    </div>
                  </div>
                </div>
              </div>

              {/* Active Engine Modules */}
              {(modulesQuery.data?.length ?? 0) > 0 && (
                <div className="pt-2.5 border-t border-border-subtle space-y-2">
                  <div className="flex items-center justify-between">
                    <span className="text-[11px] font-medium uppercase tracking-wider text-text-muted">
                      {tr('Active Rust Engine Modules', '已启用 Rust 引擎模块')}
                    </span>
                    <button
                      type="button"
                      onClick={() => navigate('/observability')}
                      className="text-[11px] text-accent hover:underline cursor-pointer"
                    >
                      {tr('Observability', '实时观测')}
                    </button>
                  </div>
                  <div className="flex flex-wrap gap-1.5">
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
        </div>

        {/* RIGHT COLUMN (5/12): Recent Catalog Assets + Background Tasks & Live Activity Timeline */}
        <div className="xl:col-span-5 flex flex-col gap-4">
          {/* Card 3: Recent Catalog Assets (Layers & Workspaces) */}
          <Card>
            <CardHeader>
              <div className="flex items-center gap-2">
                <div className="flex h-6 w-6 items-center justify-center rounded-md bg-status-info-soft text-status-info">
                  <Layers className="h-3.5 w-3.5" />
                </div>
                <CardTitle>{tr('Recent Catalog Assets', '最近目录资产')}</CardTitle>
              </div>

              {/* Segmented Pill Toggle for Layers vs Workspaces */}
              <div className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                <button
                  type="button"
                  onClick={() => setAssetTab('layers')}
                  className={cn(
                    'rounded-md px-2 py-0.5 text-[11px] font-medium transition-colors cursor-pointer',
                    assetTab === 'layers'
                      ? 'bg-bg-surface text-text-primary shadow-xs'
                      : 'text-text-muted hover:text-text-secondary',
                  )}
                >
                  {tr('Layers', '图层')} ({layersQuery.data?.items?.length ?? 0})
                </button>
                <button
                  type="button"
                  onClick={() => setAssetTab('workspaces')}
                  className={cn(
                    'rounded-md px-2 py-0.5 text-[11px] font-medium transition-colors cursor-pointer',
                    assetTab === 'workspaces'
                      ? 'bg-bg-surface text-text-primary shadow-xs'
                      : 'text-text-muted hover:text-text-secondary',
                  )}
                >
                  {tr('Workspaces', '工作区')} ({workspacesQuery.data?.items?.length ?? 0})
                </button>
              </div>
            </CardHeader>

            <CardContent className="space-y-2.5">
              {assetTab === 'layers' ? (
                (layersQuery.data?.items?.length ?? 0) === 0 ? (
                  <div className="rounded-xl border border-dashed border-border-subtle bg-bg-panel/45 p-6 text-center space-y-2">
                    <p className="text-xs text-text-muted">
                      {tr(
                        'No published layers yet. Import spatial files or connect a store to publish.',
                        '暂无已发布图层。导入空间数据文件或连接数据源即可发布。',
                      )}
                    </p>
                    <Button size="xs" variant="subtle" onClick={() => navigate('/import')}>
                      {tr('Import Spatial Data', '去导入空间数据')}
                    </Button>
                  </div>
                ) : (
                  <>
                    <div className="divide-y divide-border-subtle rounded-xl border border-border-subtle bg-bg-panel/40 overflow-hidden">
                      {(layersQuery.data?.items ?? []).slice(0, 6).map((layer) => {
                        const qualified = layer.qualified_name || layer.name;
                        return (
                          <div
                            key={layer.id}
                            className="flex items-center justify-between gap-2.5 px-3 py-2.5 hover:bg-bg-hover/65 transition-colors"
                          >
                            <div className="flex items-center gap-2.5 min-w-0">
                              <span
                                className={cn(
                                  'h-2 w-2 rounded-full shrink-0',
                                  layer.enabled ? 'bg-status-ok' : 'bg-text-subtle',
                                )}
                              />
                              <div className="min-w-0">
                                <div className="flex items-center gap-1.5">
                                  <span
                                    className="text-xs font-semibold text-text-primary truncate"
                                    title={qualified}
                                  >
                                    {qualified}
                                  </span>
                                  <Badge
                                    variant={
                                      layer.kind === 'RASTER'
                                        ? 'warning'
                                        : layer.kind === 'TILE'
                                          ? 'sync'
                                          : 'info'
                                    }
                                    className="text-[9px] px-1.5 py-0"
                                  >
                                    {layer.kind}
                                  </Badge>
                                </div>
                                <div className="mt-0.5 flex items-center gap-2 text-[10px] font-mono text-text-muted">
                                  <span>{layer.declared_srs}</span>
                                  {layer.tile_cache_enabled && (
                                    <span className="text-status-sync">GWC ON</span>
                                  )}
                                  {layer.default_style_name && (
                                    <span className="truncate max-w-[110px]">
                                      style: {layer.default_style_name}
                                    </span>
                                  )}
                                </div>
                              </div>
                            </div>

                            <Button
                              size="xs"
                              variant="outline"
                              leftIcon={<MapIcon className="h-3 w-3 text-accent" />}
                              onClick={() =>
                                navigate(`/map?layer=${encodeURIComponent(qualified)}`)
                              }
                            >
                              {tr('Preview', '预览')}
                            </Button>
                          </div>
                        );
                      })}
                    </div>
                    <div className="flex items-center justify-between pt-0.5 text-[11px]">
                      <span className="text-text-muted">
                        {tr(
                          `Showing top ${Math.min(6, layersQuery.data?.items?.length ?? 0)} of ${counts.layers} layers`,
                          `展示最近 ${Math.min(6, layersQuery.data?.items?.length ?? 0)} / 共 ${counts.layers} 个图层`,
                        )}
                      </span>
                      <button
                        type="button"
                        onClick={() => navigate('/layers')}
                        className="text-accent hover:underline font-medium cursor-pointer"
                      >
                        {tr('Manage All Layers', '管理全部图层')} →
                      </button>
                    </div>
                  </>
                )
              ) : (workspacesQuery.data?.items?.length ?? 0) === 0 ? (
                <div className="rounded-xl border border-dashed border-border-subtle bg-bg-panel/45 p-6 text-center space-y-2">
                  <p className="text-xs text-text-muted">
                    {tr('No workspaces configured yet.', '暂无已创建的工作区。')}
                  </p>
                  <Button size="xs" variant="subtle" onClick={() => setWsDialogOpen(true)}>
                    {tr('Create Workspace', '新建工作区')}
                  </Button>
                </div>
              ) : (
                <>
                  <div className="divide-y divide-border-subtle rounded-xl border border-border-subtle bg-bg-panel/40 overflow-hidden">
                    {(workspacesQuery.data?.items ?? []).slice(0, 6).map((ws) => (
                      <button
                        key={ws.id}
                        type="button"
                        onClick={() => navigate('/workspaces')}
                        className="w-full flex items-center justify-between gap-2.5 px-3 py-2.5 text-left hover:bg-bg-hover/65 transition-colors cursor-pointer"
                      >
                        <div className="flex items-center gap-2.5 min-w-0">
                          <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-status-warn-soft text-status-warn border border-status-warn/25 shrink-0">
                            <Folder className="h-3.5 w-3.5" />
                          </div>
                          <div className="min-w-0">
                            <div className="flex items-center gap-1.5">
                              <span className="text-xs font-semibold text-text-primary truncate">
                                {ws.name}
                              </span>
                              {ws.is_default && (
                                <Badge variant="success" className="text-[9px] px-1.5 py-0">
                                  {tr('Default', '默认')}
                                </Badge>
                              )}
                              {ws.isolated && (
                                <Badge variant="sync" className="text-[9px] px-1.5 py-0">
                                  {tr('Isolated', '隔离')}
                                </Badge>
                              )}
                            </div>
                            <div className="text-[10px] font-mono text-text-muted truncate max-w-[240px]">
                              {ws.namespace_uri}
                            </div>
                          </div>
                        </div>
                        <ArrowUpRight className="h-3.5 w-3.5 text-text-subtle shrink-0" />
                      </button>
                    ))}
                  </div>
                  <div className="flex items-center justify-between pt-0.5 text-[11px]">
                    <span className="text-text-muted">
                      {tr(`${counts.workspaces} total workspaces`, `共 ${counts.workspaces} 个工作区`)}
                    </span>
                    <button
                      type="button"
                      onClick={() => navigate('/workspaces')}
                      className="text-accent hover:underline font-medium cursor-pointer"
                    >
                      {tr('Manage Workspaces', '管理工作区')} →
                    </button>
                  </div>
                </>
              )}
            </CardContent>
          </Card>

          {/* Card 4: Background Tasks & Live Activity Timeline */}
          <Card className="flex flex-col">
            <CardHeader>
              <div className="flex items-center gap-2">
                <div className="flex h-6 w-6 items-center justify-center rounded-md bg-status-sync-soft text-status-sync">
                  <Activity className="h-3.5 w-3.5" />
                </div>
                <CardTitle>{tr('Tasks & Activity Timeline', '后台任务与动态时间线')}</CardTitle>
              </div>
              <Badge variant={sseStatus === 'open' ? 'success' : 'secondary'} dot>
                {sseStatus === 'open' ? 'SSE LIVE' : sseStatus}
              </Badge>
            </CardHeader>

            <CardContent className="flex flex-col gap-4">
              {/* Background Tasks Section */}
              <div className="space-y-2">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <span className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                      {tr('Background Tasks', '后台异步任务')}
                    </span>
                    {runningTaskCount > 0 && (
                      <Badge variant="info" className="text-[10px] py-0">
                        {runningTaskCount} {tr('active', '运行中')}
                      </Badge>
                    )}
                  </div>
                  <button
                    type="button"
                    onClick={() => navigate('/tasks')}
                    className="text-[11px] font-medium text-accent hover:underline cursor-pointer"
                  >
                    {tr('View All', '查看全部')}
                  </button>
                </div>

                {(tasksQuery.data?.items?.length ?? 0) === 0 ? (
                  <div className="rounded-xl border border-dashed border-border-subtle bg-bg-panel/45 px-3.5 py-3">
                    <CardDescription className="text-[11px]">
                      {tr(
                        'No running background seed or import jobs.',
                        '当前无运行中的预切片或导入任务。',
                      )}
                    </CardDescription>
                  </div>
                ) : (
                  <div className="space-y-2">
                    {(tasksQuery.data?.items ?? []).slice(0, 4).map((task) => {
                      const pct = Math.max(0, Math.min(100, Math.round(task.progress)));
                      return (
                        <div
                          key={task.id}
                          className="rounded-xl border border-border-subtle bg-bg-panel/60 px-3 py-2 text-[11px]"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="font-medium text-text-primary truncate">
                              {task.title}
                            </span>
                            <div className="flex items-center gap-1.5 shrink-0">
                              <span className="font-mono text-[10px] text-text-muted tabular-nums">
                                {pct}%
                              </span>
                              <Badge
                                variant={
                                  task.status === 'SUCCEEDED'
                                    ? 'success'
                                    : task.status === 'FAILED'
                                      ? 'destructive'
                                      : task.status === 'RUNNING'
                                        ? 'info'
                                        : task.status === 'PENDING'
                                          ? 'warning'
                                          : 'secondary'
                                }
                                className="text-[9px] px-1.5 py-0"
                              >
                                {task.status}
                              </Badge>
                            </div>
                          </div>
                          <div className="mt-1.5 h-1.5 w-full rounded-full bg-bg-active overflow-hidden">
                            <div
                              className={cn(
                                'h-full rounded-full transition-all',
                                task.status === 'SUCCEEDED'
                                  ? 'bg-status-ok'
                                  : task.status === 'FAILED'
                                    ? 'bg-status-err'
                                    : 'bg-accent',
                              )}
                              style={{ width: `${pct}%` }}
                            />
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>

              {/* Catalog Mutation & Audit Timeline */}
              <div className="pt-3 border-t border-border-subtle space-y-2.5">
                <div className="flex items-center justify-between">
                  <span className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                    {tr('Recent Catalog Activity', '最近目录变更时间线')}
                  </span>
                  <span className="text-[10px] font-mono text-text-subtle">
                    rev:{status?.catalog_revision ?? catalogRevision}
                  </span>
                </div>

                <div className="max-h-[300px] overflow-auto rounded-xl border border-border-subtle bg-bg-panel/40 p-3">
                  {combinedFeed.length === 0 ? (
                    <div className="py-6 text-center text-xs text-text-muted">
                      {tr(
                        'No recent catalog mutations recorded. Changes stream live via SSE.',
                        '暂无目录变更记录，后续修改将通过 SSE 实时推送。',
                      )}
                    </div>
                  ) : (
                    <ol className="relative border-l border-border-default ml-2 space-y-3">
                      {combinedFeed.map((item) => {
                        const isDelete = item.op.toLowerCase().includes('delete');
                        const isCreate = item.op.toLowerCase().includes('create');
                        return (
                          <li key={item.id} className="pl-4 relative">
                            <span
                              aria-hidden="true"
                              className={cn(
                                'absolute -left-[5px] top-1.5 h-2.5 w-2.5 rounded-full border-2 border-bg-surface',
                                isDelete
                                  ? 'bg-status-err'
                                  : isCreate
                                    ? 'bg-status-ok'
                                    : 'bg-accent',
                              )}
                            />
                            <div className="flex items-center justify-between gap-2">
                              <div className="flex items-center gap-1.5 min-w-0">
                                <Badge
                                  variant={
                                    isDelete
                                      ? 'destructive'
                                      : isCreate
                                        ? 'success'
                                        : 'default'
                                  }
                                  className="text-[9px] px-1.5 py-0 uppercase"
                                >
                                  {item.op}
                                </Badge>
                                <span className="text-[11px] font-mono text-text-muted truncate">
                                  {item.entityType}
                                </span>
                                {item.live && (
                                  <Badge variant="info" className="text-[9px] px-1.5 py-0">
                                    LIVE
                                  </Badge>
                                )}
                              </div>
                              <span className="text-[10px] text-text-subtle shrink-0 tabular-nums">
                                {formatRelativeTime(item.timestamp, locale)}
                              </span>
                            </div>
                            <div
                              className="text-xs text-text-primary mt-0.5 truncate"
                              title={item.summary}
                            >
                              {item.summary}
                            </div>
                            {(item.actor || item.revision !== undefined) && (
                              <div className="text-[10px] text-text-muted font-mono mt-0.5 flex items-center gap-2">
                                {item.actor && <span>by {item.actor}</span>}
                                {item.revision !== undefined && <span>rev:{item.revision}</span>}
                              </div>
                            )}
                          </li>
                        );
                      })}
                    </ol>
                  )}
                </div>
              </div>
            </CardContent>
          </Card>
        </div>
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
                <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-2.5">
                  <Switch
                    checked={wsDefault}
                    onCheckedChange={setWsDefault}
                    label={tr('Default Workspace', '设为默认工作区')}
                  />
                </div>
                <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-2.5">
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
