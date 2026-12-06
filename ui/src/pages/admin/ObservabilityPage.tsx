import { useEffect, useMemo, useState } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import {
  Activity,
  ChevronRight,
  Clock,
  Cpu,
  Download,
  FileSearch,
  Flame,
  Gauge,
  LayoutDashboard,
  Pause,
  Play,
  Search,
  ShieldAlert,
  SlidersHorizontal,
  Terminal,
  Trash2,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  useLiveLogStream,
  useLiveRequestStream,
  type AuditLogEntry,
  type LiveRequestEvent,
  type LogEntry,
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
  DataTable,
  Input,
  Select,
  StatCard,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  cn,
  formatBytes,
  formatDurationMs,
  type ColumnDef,
} from '@/components/ui';
import { AdminPageHeader, RefreshButton, formatTimestamp } from './shared';

const LOG_LEVELS: Array<LogEntry['level']> = ['TRACE', 'DEBUG', 'INFO', 'WARN', 'ERROR'];
const PROTOCOLS: Array<'ALL' | LiveRequestEvent['protocol']> = [
  'ALL',
  'WMS',
  'WFS',
  'WMTS',
  'WCS',
  'OGCAPI',
  'MVT',
  'ADMIN',
];

interface PhaseBreakdown {
  authMs: number;
  queryMs: number;
  renderMs: number;
  encodeMs: number;
  totalMs: number;
  authPct: number;
  queryPct: number;
  renderPct: number;
  encodePct: number;
}

function computePhaseBreakdown(ev: LiveRequestEvent): PhaseBreakdown {
  const totalMs = Math.max(ev.duration_ms, 0.1);
  const queryMs = Math.max(0, ev.phases?.query_ms ?? 0);
  const renderMs = Math.max(0, ev.phases?.render_ms ?? 0);
  const encodeMs = Math.max(0, ev.phases?.encode_ms ?? 0);
  const rawPhases = ev.phases as { auth_ms?: number } | undefined;
  const accounted = queryMs + renderMs + encodeMs;

  const authMs =
    rawPhases?.auth_ms !== undefined
      ? Math.max(0, rawPhases.auth_ms)
      : accounted > 0
        ? Math.max(0, totalMs - accounted)
        : totalMs;

  const sum = Math.max(authMs + queryMs + renderMs + encodeMs, 0.1);
  return {
    authMs,
    queryMs,
    renderMs,
    encodeMs,
    totalMs,
    authPct: (authMs / sum) * 100,
    queryPct: (queryMs / sum) * 100,
    renderPct: (renderMs / sum) * 100,
    encodePct: (encodeMs / sum) * 100,
  };
}

function renderStatusBadge(status: number) {
  if (status === 409) {
    return (
      <Badge variant="warning" className="font-mono text-[10px]">
        409 R15
      </Badge>
    );
  }
  return (
    <Badge
      variant={status < 300 ? 'success' : status < 500 ? 'warning' : 'destructive'}
      className="font-mono text-[10px]"
    >
      {status}
    </Badge>
  );
}

function renderCacheBadge(cacheStatus?: LiveRequestEvent['cache_status']) {
  if (!cacheStatus) return null;
  if (cacheStatus === 'L1_HIT') {
    return (
      <Badge variant="success" className="font-mono text-[10px]">
        HIT L1
      </Badge>
    );
  }
  if (cacheStatus === 'L2_HIT') {
    return (
      <Badge variant="info" className="font-mono text-[10px]">
        HIT L2
      </Badge>
    );
  }
  if (cacheStatus === 'MISS') {
    return (
      <Badge variant="warning" className="font-mono text-[10px]">
        MISS
      </Badge>
    );
  }
  return (
    <Badge variant="secondary" className="font-mono text-[10px]">
      {cacheStatus}
    </Badge>
  );
}

function PhaseLegend() {
  return (
    <div className="flex flex-wrap items-center gap-3 text-[11px] text-text-secondary">
      <span className="inline-flex items-center gap-1.5">
        <span className="h-2.5 w-2.5 rounded-full bg-status-sync" />
        <span>Auth</span>
      </span>
      <span className="inline-flex items-center gap-1.5">
        <span className="h-2.5 w-2.5 rounded-full bg-accent" />
        <span>Query</span>
      </span>
      <span className="inline-flex items-center gap-1.5">
        <span className="h-2.5 w-2.5 rounded-full bg-status-warn" />
        <span>Render</span>
      </span>
      <span className="inline-flex items-center gap-1.5">
        <span className="h-2.5 w-2.5 rounded-full bg-status-ok" />
        <span>Encode</span>
      </span>
    </div>
  );
}

function StackedPhaseBar({
  ev,
  maxDurationMs,
  compact = false,
}: {
  ev: LiveRequestEvent;
  maxDurationMs: number;
  compact?: boolean;
}) {
  const b = computePhaseBreakdown(ev);
  const scaleRef = Math.max(maxDurationMs, 50);
  const relativeWidth = Math.min(100, Math.max(12, (ev.duration_ms / scaleRef) * 100));
  const titleText = `Auth ${formatDurationMs(b.authMs)} · Query ${formatDurationMs(b.queryMs)} · Render ${formatDurationMs(b.renderMs)} · Encode ${formatDurationMs(b.encodeMs)}`;

  return (
    <div className="flex items-center gap-2 min-w-0" title={titleText}>
      <div
        className={cn(
          'flex items-center overflow-hidden rounded-full bg-bg-panel border border-border-subtle shrink-0',
          compact ? 'h-2 w-28' : 'h-2.5 w-32 sm:w-40',
        )}
      >
        <div
          className="flex h-full overflow-hidden rounded-full transition-all"
          style={{ width: `${relativeWidth}%` }}
        >
          {b.authPct > 0 && (
            <div style={{ width: `${b.authPct}%` }} className="h-full bg-status-sync" />
          )}
          {b.queryPct > 0 && (
            <div style={{ width: `${b.queryPct}%` }} className="h-full bg-accent" />
          )}
          {b.renderPct > 0 && (
            <div style={{ width: `${b.renderPct}%` }} className="h-full bg-status-warn" />
          )}
          {b.encodePct > 0 && (
            <div style={{ width: `${b.encodePct}%` }} className="h-full bg-status-ok" />
          )}
        </div>
      </div>
      <span
        className={cn(
          'font-mono text-[11px] tabular-nums shrink-0 w-16 text-right',
          ev.duration_ms >= 300 ? 'text-status-warn font-semibold' : 'text-text-secondary',
        )}
      >
        {formatDurationMs(ev.duration_ms)}
      </span>
    </div>
  );
}

export function ObservabilityPage() {
  const platform = usePlatform();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [activeTab, setActiveTab] = useState('overview');

  // Waterfall state
  const [waterfallPaused, setWaterfallPaused] = useState(false);
  const [events, setEvents] = useState<LiveRequestEvent[]>([]);
  const [protocolFilter, setProtocolFilter] = useState<'ALL' | LiveRequestEvent['protocol']>('ALL');
  const [statusFilter, setStatusFilter] = useState<'ALL' | '2xx' | '4xx' | '5xx' | 'SLOW'>('ALL');
  const [waterfallSearch, setWaterfallSearch] = useState('');
  const [selectedEvent, setSelectedEvent] = useState<LiveRequestEvent | null>(null);

  // Live logs state
  const [logsPaused, setLogsPaused] = useState(false);
  const [logEntries, setLogEntries] = useState<LogEntry[]>([]);
  const [enabledLevels, setEnabledLevels] = useState<Set<LogEntry['level']>>(
    () => new Set(LOG_LEVELS),
  );
  const [logSearch, setLogSearch] = useState('');
  const [serverLogFilter, setServerLogFilter] = useState('info,gs_render=debug');
  const [activeServerLevel, setActiveServerLevel] = useState<LogEntry['level']>('INFO');

  // Audit state
  const [auditPage, setAuditPage] = useState(1);
  const [auditActor, setAuditActor] = useState('');
  const [auditAction, setAuditAction] = useState('');
  const [auditQuery, setAuditQuery] = useState('');
  const [selectedAudit, setSelectedAudit] = useState<AuditLogEntry | null>(null);

  const metricsQuery = useQuery({
    queryKey: queryKeys.systemMetrics(activeInstanceId),
    queryFn: () => apiClient.system.metricsSummary(),
    refetchInterval: 5000,
    retry: false,
  });

  const statusQuery = useQuery({
    queryKey: queryKeys.systemStatus(activeInstanceId),
    queryFn: () => apiClient.system.status({ silent: true }),
    refetchInterval: 5000,
    retry: false,
  });

  const auditListQuery = useQuery({
    queryKey: [
      ...queryKeys.audit(activeInstanceId, {
        page: auditPage,
        page_size: 100,
        q: auditQuery || undefined,
      }),
      auditActor,
      auditAction,
    ],
    queryFn: () =>
      apiClient.audit.list({
        page: auditPage,
        page_size: 100,
        q: auditQuery || undefined,
        actor: auditActor || undefined,
        action: auditAction || undefined,
      }),
    enabled: activeTab === 'overview' || activeTab === 'audit',
    retry: false,
  });

  const setLogLevelMutation = useMutation({
    mutationFn: (filter: string) => apiClient.system.setLogLevel(filter),
    onSuccess: (_data, appliedFilter) => {
      toast.success('运行时日志级别已热更新（免重启）', appliedFilter);
    },
  });

  const { status: reqSseStatus } = useLiveRequestStream((ev) => {
    if (waterfallPaused) return;
    setEvents((prev) => [ev, ...prev].slice(0, 500));
  }, true);

  const { status: logSseStatus } = useLiveLogStream((entry) => {
    if (logsPaused) return;
    setLogEntries((prev) => [entry, ...prev].slice(0, 800));
  }, !platform.isDesktop());

  // Desktop engine sidecar logs loader
  useEffect(() => {
    if (!platform.isDesktop() || (activeTab !== 'overview' && activeTab !== 'logs')) return;
    let mounted = true;
    const load = () => {
      void platform.getEngineLogs(250).then((lines) => {
        if (!mounted || lines.length === 0) return;
        setLogEntries(
          lines.reverse().map((line) => ({
            timestamp: new Date().toISOString(),
            level: line.includes('ERROR')
              ? 'ERROR'
              : line.includes('WARN')
                ? 'WARN'
                : line.includes('DEBUG')
                  ? 'DEBUG'
                  : line.includes('TRACE')
                    ? 'TRACE'
                    : 'INFO',
            target: 'gs-server',
            message: line,
          })),
        );
      });
    };
    load();
    const timer = window.setInterval(() => {
      if (!logsPaused) load();
    }, 3000);
    return () => {
      mounted = false;
      window.clearInterval(timer);
    };
  }, [platform, activeTab, logsPaused]);

  const metrics = metricsQuery.data;
  const sysStatus = statusQuery.data;
  const auditItems = auditListQuery.data?.items ?? [];

  const filteredEvents = useMemo(() => {
    const q = waterfallSearch.trim().toLowerCase();
    return events.filter((ev) => {
      if (protocolFilter !== 'ALL' && ev.protocol !== protocolFilter) return false;
      if (statusFilter === '2xx' && (ev.status < 200 || ev.status >= 300)) return false;
      if (statusFilter === '4xx' && (ev.status < 400 || ev.status >= 500)) return false;
      if (statusFilter === '5xx' && ev.status < 500) return false;
      if (statusFilter === 'SLOW' && ev.duration_ms < 300) return false;
      if (!q) return true;
      return (
        ev.path.toLowerCase().includes(q) ||
        (ev.layer ?? '').toLowerCase().includes(q) ||
        (ev.operation ?? '').toLowerCase().includes(q) ||
        (ev.principal ?? '').toLowerCase().includes(q)
      );
    });
  }, [events, protocolFilter, statusFilter, waterfallSearch]);

  const maxVisibleDurationMs = useMemo(() => {
    let maxMs = 100;
    for (const ev of filteredEvents) {
      if (ev.duration_ms > maxMs) maxMs = ev.duration_ms;
    }
    return maxMs;
  }, [filteredEvents]);

  const filteredLogs = useMemo(() => {
    const q = logSearch.trim().toLowerCase();
    return logEntries.filter((entry) => {
      if (!enabledLevels.has(entry.level)) return false;
      if (!q) return true;
      return (
        entry.message.toLowerCase().includes(q) ||
        entry.target.toLowerCase().includes(q)
      );
    });
  }, [logEntries, enabledLevels, logSearch]);

  const handleHotLevelSelect = (lvl: LogEntry['level']) => {
    setActiveServerLevel(lvl);
    const nextFilter = lvl === 'DEBUG' ? 'info,gs_render=debug,gs_ogc=debug' : lvl.toLowerCase();
    setServerLogFilter(nextFilter);
    setLogLevelMutation.mutate(nextFilter);
  };

  const handleExportLogs = () => {
    void platform.saveFileDialog({
      defaultFileName: `geoserver-rs-logs-${Date.now()}.log`,
      content: filteredLogs
        .map((l) => `${l.timestamp} [${l.level}] ${l.target}: ${l.message}`)
        .join('\n'),
      mimeType: 'text/plain',
    });
  };

  const handleExportAudit = () => {
    void platform.saveFileDialog({
      defaultFileName: `geoserver-rs-audit-p${auditPage}.json`,
      content: JSON.stringify(auditItems, null, 2),
      mimeType: 'application/json',
    });
  };

  const handleRefreshAll = () => {
    void metricsQuery.refetch();
    void statusQuery.refetch();
    if (activeTab === 'overview' || activeTab === 'audit') {
      void auditListQuery.refetch();
    }
  };

  const waterfallColumns = useMemo<ColumnDef<LiveRequestEvent, unknown>[]>(
    () => [
      {
        accessorKey: 'timestamp',
        header: '时间',
        size: 88,
        cell: ({ row }) => (
          <span className="font-mono text-[11px] text-text-muted tabular-nums">
            {row.original.timestamp.slice(11, 23)}
          </span>
        ),
      },
      {
        accessorKey: 'protocol',
        header: '协议',
        size: 74,
        cell: ({ row }) => <Badge variant="default">{row.original.protocol}</Badge>,
      },
      {
        accessorKey: 'method',
        header: '方法',
        size: 64,
        cell: ({ row }) => (
          <span className="font-mono text-[11px] font-semibold text-text-primary">
            {row.original.method}
          </span>
        ),
      },
      {
        accessorKey: 'status',
        header: '状态',
        size: 82,
        cell: ({ row }) => renderStatusBadge(row.original.status),
      },
      {
        accessorKey: 'path',
        header: '端点 / 图层',
        cell: ({ row }) => (
          <div className="min-w-0 font-mono text-[11px] truncate">
            <span className="text-text-primary">{row.original.path}</span>
            {row.original.layer && (
              <Badge variant="outline" className="ml-1.5 text-[9px] py-0">
                {row.original.layer}
              </Badge>
            )}
          </div>
        ),
      },
      {
        id: 'breakdown',
        header: '四阶段耗时 (Auth / Query / Render / Encode)',
        enableSorting: false,
        size: 220,
        cell: ({ row }) => (
          <StackedPhaseBar ev={row.original} maxDurationMs={maxVisibleDurationMs} compact />
        ),
      },
      {
        accessorKey: 'cache_status',
        header: '缓存',
        size: 84,
        cell: ({ row }) =>
          renderCacheBadge(row.original.cache_status) ?? (
            <span className="text-text-subtle">—</span>
          ),
      },
      {
        accessorKey: 'response_bytes',
        header: '体积',
        size: 78,
        cell: ({ row }) => (
          <span className="font-mono text-[11px] text-text-muted tabular-nums">
            {formatBytes(row.original.response_bytes)}
          </span>
        ),
      },
    ],
    [maxVisibleDurationMs],
  );

  const auditColumns = useMemo<ColumnDef<AuditLogEntry, unknown>[]>(
    () => [
      {
        accessorKey: 'timestamp',
        header: '时间戳',
        cell: ({ row }) => (
          <span className="font-mono text-[11px] text-text-muted tabular-nums">
            {formatTimestamp(row.original.timestamp)}
          </span>
        ),
      },
      {
        accessorKey: 'actor',
        header: '操作者',
        cell: ({ row }) => <Badge variant="outline">{row.original.actor}</Badge>,
      },
      {
        accessorKey: 'action',
        header: '操作类型',
        cell: ({ row }) => (
          <Badge
            variant={
              row.original.action.includes('DELETE') || row.original.action.includes('DENY')
                ? 'destructive'
                : row.original.action.includes('CREATE')
                  ? 'success'
                  : 'info'
            }
          >
            {row.original.action}
          </Badge>
        ),
      },
      {
        accessorKey: 'entity_type',
        header: '目标实体',
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-primary">
            {row.original.entity_type}
            {row.original.entity_id ? `:${row.original.entity_id.slice(0, 8)}` : ''}
          </span>
        ),
      },
      {
        accessorKey: 'client_ip',
        header: '来源 IP',
        cell: ({ row }) => (
          <span className="font-mono text-[11px] text-text-muted">
            {row.original.client_ip ?? '—'}
          </span>
        ),
      },
      {
        accessorKey: 'summary',
        header: '变更摘要',
        cell: ({ row }) => <span className="text-text-secondary">{row.original.summary}</span>,
      },
    ],
    [],
  );

  const rssMemoryBytes = sysStatus?.memory_rss_bytes ?? metrics?.memory_budget_used_bytes;
  const errorRatePct = metrics ? metrics.error_rate * 100 : undefined;
  const selectedBreakdown = selectedEvent ? computePhaseBreakdown(selectedEvent) : null;

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="实时请求瀑布流监控与审计追踪"
        subtitle="实时 SSE 四阶段请求耗时剖析、免重启 Rust tracing 日志热调级与不可篡改操作审计时间线。"
        icon={<Activity className="h-4 w-4" />}
        badge={
          <div className="flex items-center gap-1.5">
            <Badge variant={reqSseStatus === 'open' ? 'success' : 'warning'} dot>
              SSE {reqSseStatus === 'open' ? '实时流在线' : reqSseStatus}
            </Badge>
            <Badge variant="outline" className="font-mono text-[10px]">
              Prometheus · /metrics
            </Badge>
          </div>
        }
        actions={
          <RefreshButton
            loading={metricsQuery.isFetching || statusQuery.isFetching || auditListQuery.isFetching}
            onClick={handleRefreshAll}
            label="刷新遥测"
          />
        }
      />

      {/* Top 4-Column Telemetry KPI StatCard Row (Figma Screen 13) */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3 border-b border-border-subtle bg-bg-panel/45 px-4 py-3 shrink-0">
        <StatCard
          label="实时 QPS"
          tone="accent"
          value={metrics ? `${metrics.requests_per_sec.toFixed(1)} req/s` : '—'}
          sublabel={
            metrics
              ? `L1 ${(metrics.tile_l1_hit_ratio * 100).toFixed(0)}% · L2 ${(metrics.tile_l2_hit_ratio * 100).toFixed(0)}% 瓦片命中`
              : 'Prometheus 实时吞吐量'
          }
          icon={<Activity className="h-4 w-4" />}
        />
        <StatCard
          label="RSS 常驻内存"
          tone="info"
          value={rssMemoryBytes !== undefined ? formatBytes(rssMemoryBytes) : '—'}
          sublabel={
            metrics
              ? `渲染配额 ${formatBytes(metrics.memory_budget_used_bytes)} / ${formatBytes(metrics.memory_budget_max_bytes)} · ${metrics.active_db_connections} DB`
              : '纯 Rust 零 JVM 常驻占用'
          }
          icon={<Cpu className="h-4 w-4" />}
        />
        <StatCard
          label="P99 渲染耗时"
          tone={metrics && metrics.p99_ms >= 300 ? 'warn' : 'ok'}
          value={metrics ? formatDurationMs(metrics.p99_ms) : '—'}
          sublabel={
            metrics
              ? `P50 ${metrics.p50_ms.toFixed(0)} ms · P95 ${metrics.p95_ms.toFixed(0)} ms`
              : '全协议端到端分位耗时'
          }
          icon={<Gauge className="h-4 w-4" />}
        />
        <StatCard
          label="5xx 错误率"
          tone={errorRatePct !== undefined && errorRatePct >= 1 ? 'err' : 'ok'}
          value={errorRatePct !== undefined ? `${errorRatePct.toFixed(2)}%` : '—'}
          sublabel={
            sysStatus
              ? `活跃请求 ${sysStatus.active_requests} · 瓦片缓存 ${formatBytes(metrics?.tile_cache_bytes ?? 0)}`
              : '异常与背压健康度'
          }
          icon={<ShieldAlert className="h-4 w-4" />}
        />
      </div>

      <Tabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <div className="shrink-0 border-b border-border-subtle bg-bg-surface/80 px-4 py-2 flex flex-wrap items-center justify-between gap-2">
          <TabsList variant="segmented">
            <TabsTrigger value="overview" variant="segmented">
              <LayoutDashboard className="h-3.5 w-3.5" />
              全景监控台
            </TabsTrigger>
            <TabsTrigger value="waterfall" variant="segmented">
              <Flame className="h-3.5 w-3.5" />
              请求瀑布流明细 ({filteredEvents.length})
            </TabsTrigger>
            <TabsTrigger value="logs" variant="segmented">
              <Terminal className="h-3.5 w-3.5" />
              全屏实时日志 ({filteredLogs.length})
            </TabsTrigger>
            <TabsTrigger value="audit" variant="segmented">
              <FileSearch className="h-3.5 w-3.5" />
              操作审计台账 ({auditListQuery.data?.total ?? auditItems.length})
            </TabsTrigger>
          </TabsList>

          <PhaseLegend />
        </div>

        {/* TAB 0: SCREEN 13 COMMAND CENTER (Left: Request Waterfall | Right: Live Logs + Audit Timeline) */}
        <TabsContent value="overview" className="flex-1 overflow-auto p-4">
          <div className="grid grid-cols-1 xl:grid-cols-12 gap-4 xl:h-[calc(100vh-295px)] xl:min-h-[540px]">
            {/* LEFT COLUMN: Real-Time Request Latency Waterfall Card */}
            <Card className="gs-card-elevated xl:col-span-7 flex flex-col min-h-[460px] xl:min-h-0 overflow-hidden">
              <CardHeader className="py-3 flex-wrap gap-2 shrink-0">
                <div className="flex items-center gap-2 min-w-0">
                  <Flame className="h-4 w-4 text-status-warn shrink-0" />
                  <CardTitle className="text-xs">实时请求耗时瀑布流</CardTitle>
                  <Badge variant="default" className="tabular-nums">
                    {filteredEvents.length} 条
                  </Badge>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <PhaseLegend />
                  <div className="h-3.5 w-px bg-border-default hidden sm:block" />
                  <Button
                    size="xs"
                    variant={waterfallPaused ? 'primary' : 'outline'}
                    leftIcon={
                      waterfallPaused ? <Play className="h-3 w-3" /> : <Pause className="h-3 w-3" />
                    }
                    onClick={() => setWaterfallPaused((p) => !p)}
                  >
                    {waterfallPaused ? '恢复' : '暂停'}
                  </Button>
                  <Button
                    size="xs"
                    variant="ghost"
                    leftIcon={<Trash2 className="h-3 w-3" />}
                    onClick={() => {
                      setEvents([]);
                      setSelectedEvent(null);
                    }}
                  >
                    清空
                  </Button>
                </div>
              </CardHeader>

              {/* Waterfall Filters */}
              <div className="flex flex-wrap items-center gap-2 border-b border-border-subtle bg-bg-panel/45 px-3.5 py-2 shrink-0">
                <div className="w-48 flex-1 min-w-[160px]">
                  <Input
                    inputSize="sm"
                    leftIcon={<Search className="h-3.5 w-3.5" />}
                    placeholder="过滤路径、图层、操作或主体..."
                    value={waterfallSearch}
                    clearable
                    onClear={() => setWaterfallSearch('')}
                    onChange={(e) => setWaterfallSearch(e.target.value)}
                  />
                </div>
                <div className="flex flex-wrap items-center gap-0.5 rounded-lg border border-border-subtle bg-bg-surface p-0.5">
                  {PROTOCOLS.map((p) => (
                    <Button
                      key={p}
                      size="xs"
                      variant={protocolFilter === p ? 'primary' : 'ghost'}
                      onClick={() => setProtocolFilter(p)}
                    >
                      {p}
                    </Button>
                  ))}
                </div>
                <div className="w-32 shrink-0">
                  <Select
                    size="sm"
                    value={statusFilter}
                    onValueChange={(v) => setStatusFilter(v as typeof statusFilter)}
                    options={[
                      { value: 'ALL', label: '全部状态' },
                      { value: '2xx', label: '2xx 成功' },
                      { value: '4xx', label: '4xx 客户端' },
                      { value: '5xx', label: '5xx 服务端' },
                      { value: 'SLOW', label: '慢请求 >=300ms' },
                    ]}
                  />
                </div>
              </div>

              {/* Waterfall Rows Stream */}
              <div className="flex-1 overflow-auto divide-y divide-border-subtle/70">
                {filteredEvents.length === 0 ? (
                  <div className="flex h-full flex-col items-center justify-center gap-2 p-8 text-center">
                    <Activity className="h-7 w-7 text-text-subtle" />
                    <p className="text-xs font-medium text-text-primary">
                      正在监听实时请求瀑布流…
                    </p>
                    <p className="max-w-md text-[11px] text-text-muted font-mono">
                      /api/v1/observability/live-stream ({reqSseStatus})
                    </p>
                  </div>
                ) : (
                  filteredEvents.map((ev) => {
                    const isSelected = selectedEvent?.request_id === ev.request_id;
                    return (
                      <button
                        key={ev.request_id}
                        type="button"
                        onClick={() => setSelectedEvent(ev)}
                        className={cn(
                          'flex w-full flex-wrap items-center justify-between gap-2.5 px-3.5 py-2.5 text-left transition-colors cursor-pointer',
                          isSelected
                            ? 'bg-accent-soft/70'
                            : 'hover:bg-bg-hover/65',
                        )}
                      >
                        <div className="flex items-center gap-2 min-w-0 flex-1">
                          <span className="font-mono text-[10px] text-text-muted tabular-nums shrink-0">
                            {ev.timestamp.slice(11, 23)}
                          </span>
                          <Badge variant="default" className="font-mono text-[10px] shrink-0">
                            {ev.protocol}
                          </Badge>
                          <span className="font-mono text-[11px] font-semibold text-text-primary shrink-0">
                            {ev.method}
                          </span>
                          {renderStatusBadge(ev.status)}
                          <div className="min-w-0 flex-1 flex items-center gap-1.5">
                            <span className="font-mono text-[11px] text-text-primary truncate">
                              {ev.path}
                            </span>
                            {ev.layer && (
                              <Badge variant="outline" className="font-mono text-[9px] shrink-0">
                                {ev.layer}
                              </Badge>
                            )}
                          </div>
                        </div>

                        <div className="flex items-center gap-2 shrink-0">
                          {renderCacheBadge(ev.cache_status)}
                          <StackedPhaseBar ev={ev} maxDurationMs={maxVisibleDurationMs} />
                          <span className="hidden sm:inline-block w-14 text-right font-mono text-[10px] text-text-muted tabular-nums">
                            {formatBytes(ev.response_bytes)}
                          </span>
                        </div>
                      </button>
                    );
                  })
                )}
              </div>

              {/* Selected Request Breakdown Footer */}
              {selectedEvent && selectedBreakdown && (
                <div className="shrink-0 border-t border-border-default bg-bg-panel/70 px-3.5 py-2.5 space-y-2">
                  <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                    <div className="flex items-center gap-2 min-w-0 font-mono">
                      {renderStatusBadge(selectedEvent.status)}
                      <span className="font-semibold text-text-primary truncate">
                        {selectedEvent.method} {selectedEvent.path}
                      </span>
                      <span className="text-[10px] text-text-muted">
                        #{selectedEvent.request_id.slice(0, 8)}
                      </span>
                    </div>
                    <div className="flex flex-wrap items-center gap-2.5 font-mono text-[11px] tabular-nums">
                      <span className="text-status-sync">
                        Auth {formatDurationMs(selectedBreakdown.authMs)}
                      </span>
                      <span className="text-accent">
                        Query {formatDurationMs(selectedBreakdown.queryMs)}
                      </span>
                      <span className="text-status-warn">
                        Render {formatDurationMs(selectedBreakdown.renderMs)}
                      </span>
                      <span className="text-status-ok">
                        Encode {formatDurationMs(selectedBreakdown.encodeMs)}
                      </span>
                      <span className="font-semibold text-text-primary">
                        总计 {formatDurationMs(selectedEvent.duration_ms)}
                      </span>
                    </div>
                  </div>
                  {selectedEvent.query && (
                    <div className="gs-code-surface rounded-md px-2.5 py-1.5 text-[10px] text-text-secondary break-all">
                      ?{selectedEvent.query}
                    </div>
                  )}
                </div>
              )}
            </Card>

            {/* RIGHT COLUMN: Top = Live Log Stream (Hot Level Switcher) | Bottom = Audit Timeline */}
            <div className="xl:col-span-5 flex flex-col gap-4 min-h-0">
              {/* Live Log Stream Card */}
              <Card className="gs-card-elevated flex-1 flex flex-col min-h-[260px] overflow-hidden">
                <CardHeader className="py-2.5 flex-wrap gap-2 shrink-0">
                  <div className="flex items-center gap-2 min-w-0">
                    <Terminal className="h-3.5 w-3.5 text-accent shrink-0" />
                    <CardTitle className="text-xs">实时日志流</CardTitle>
                    <Badge
                      variant={
                        platform.isDesktop() || logSseStatus === 'open' ? 'success' : 'warning'
                      }
                      dot
                      className="text-[10px]"
                    >
                      {platform.isDesktop() ? 'Sidecar' : logSseStatus}
                    </Badge>
                  </div>

                  {/* Runtime Hot Log-Level Switcher (No Restart) */}
                  <div className="flex items-center gap-0.5 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                    {LOG_LEVELS.map((lvl) => (
                      <Button
                        key={lvl}
                        size="xs"
                        variant={activeServerLevel === lvl ? 'primary' : 'ghost'}
                        disabled={setLogLevelMutation.isPending}
                        onClick={() => handleHotLevelSelect(lvl)}
                        title={`免重启切换服务端日志级别至 ${lvl}`}
                      >
                        {lvl}
                      </Button>
                    ))}
                  </div>
                </CardHeader>

                <div className="flex flex-wrap items-center gap-1.5 border-b border-border-subtle bg-bg-panel/45 px-3 py-2 shrink-0">
                  <div className="flex-1 min-w-[140px]">
                    <Input
                      inputSize="sm"
                      className="font-mono"
                      leftIcon={<SlidersHorizontal className="h-3 w-3" />}
                      value={serverLogFilter}
                      onChange={(e) => setServerLogFilter(e.target.value)}
                      placeholder="info,gs_render=debug"
                    />
                  </div>
                  <Button
                    size="xs"
                    variant="secondary"
                    loading={setLogLevelMutation.isPending}
                    onClick={() => setLogLevelMutation.mutate(serverLogFilter.trim())}
                  >
                    热调级
                  </Button>
                  <Button
                    size="xs"
                    variant={logsPaused ? 'primary' : 'outline'}
                    onClick={() => setLogsPaused((p) => !p)}
                  >
                    {logsPaused ? '继续' : '暂停'}
                  </Button>
                  <Button
                    size="xs"
                    variant="outline"
                    leftIcon={<Download className="h-3 w-3" />}
                    onClick={handleExportLogs}
                  >
                    导出
                  </Button>
                  <Button size="xs" variant="ghost" onClick={() => setLogEntries([])}>
                    清空
                  </Button>
                </div>

                <div className="flex-1 overflow-hidden p-2.5 flex flex-col gap-2">
                  <div className="flex items-center gap-1.5 shrink-0">
                    <div className="flex-1">
                      <Input
                        inputSize="sm"
                        leftIcon={<Search className="h-3 w-3" />}
                        placeholder="过滤日志目标或关键字..."
                        value={logSearch}
                        clearable
                        onClear={() => setLogSearch('')}
                        onChange={(e) => setLogSearch(e.target.value)}
                      />
                    </div>
                    <div className="flex items-center gap-0.5">
                      {LOG_LEVELS.map((lvl) => {
                        const active = enabledLevels.has(lvl);
                        return (
                          <button
                            key={lvl}
                            type="button"
                            onClick={() =>
                              setEnabledLevels((prev) => {
                                const next = new Set(prev);
                                if (next.has(lvl)) next.delete(lvl);
                                else next.add(lvl);
                                return next;
                              })
                            }
                            className={cn(
                              'rounded px-1.5 py-0.5 font-mono text-[9px] font-medium cursor-pointer transition-colors border',
                              active
                                ? 'border-accent/40 bg-accent-soft text-accent'
                                : 'border-transparent bg-bg-panel text-text-subtle hover:text-text-secondary',
                            )}
                          >
                            {lvl.slice(0, 1)}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <div className="gs-code-surface flex-1 overflow-auto rounded-lg p-2.5 font-mono text-[11px] space-y-1">
                    {filteredLogs.length === 0 ? (
                      <div className="py-8 text-center font-sans text-xs text-text-muted">
                        暂无匹配日志条目（免重启热调级可即时输出 DEBUG / TRACE 诊断）。
                      </div>
                    ) : (
                      filteredLogs.slice(0, 150).map((entry, idx) => (
                        <div key={idx} className="flex items-start gap-2 leading-relaxed">
                          <span className="text-text-subtle shrink-0 tabular-nums">
                            {entry.timestamp.slice(11, 23)}
                          </span>
                          <span
                            className={cn(
                              'w-11 shrink-0 font-semibold',
                              entry.level === 'ERROR'
                                ? 'text-status-err'
                                : entry.level === 'WARN'
                                  ? 'text-status-warn'
                                  : entry.level === 'INFO'
                                    ? 'text-status-info'
                                    : entry.level === 'DEBUG'
                                      ? 'text-accent'
                                      : 'text-text-muted',
                            )}
                          >
                            {entry.level}
                          </span>
                          <span className="text-status-sync shrink-0 max-w-[110px] truncate">
                            {entry.target}
                          </span>
                          <span className="text-text-secondary break-all flex-1">
                            {entry.message}
                          </span>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              </Card>

              {/* Audit Log Timeline Card */}
              <Card className="gs-card-elevated flex-1 flex flex-col min-h-[250px] overflow-hidden">
                <CardHeader className="py-2.5 shrink-0">
                  <div className="flex items-center gap-2 min-w-0">
                    <FileSearch className="h-3.5 w-3.5 text-status-sync shrink-0" />
                    <CardTitle className="text-xs">操作审计日志时间线</CardTitle>
                    <Badge variant="sync" className="tabular-nums">
                      {auditListQuery.data?.total ?? auditItems.length}
                    </Badge>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="xs"
                      variant="ghost"
                      rightIcon={<ChevronRight className="h-3 w-3" />}
                      onClick={() => setActiveTab('audit')}
                    >
                      完整台账
                    </Button>
                  </div>
                </CardHeader>

                <div className="flex-1 overflow-auto p-3.5">
                  {auditListQuery.isLoading && auditItems.length === 0 ? (
                    <div className="py-8 text-center text-xs text-text-muted">正在加载审计时间线…</div>
                  ) : auditItems.length === 0 ? (
                    <div className="py-8 text-center text-xs text-text-muted">
                      暂无操作审计记录；所有配置修改与权限变更将自动写入防篡改日志。
                    </div>
                  ) : (
                    <div className="relative ml-1 pl-4 border-l border-border-default space-y-3">
                      {auditItems.slice(0, 20).map((entry) => {
                        const isDestructive =
                          entry.action.includes('DELETE') || entry.action.includes('DENY');
                        const isCreate = entry.action.includes('CREATE');
                        const isSelected = selectedAudit?.id === entry.id;
                        return (
                          <div key={entry.id} className="relative">
                            <span
                              className={cn(
                                'absolute -left-[21px] top-1.5 h-2.5 w-2.5 rounded-full ring-4 ring-bg-surface',
                                isDestructive
                                  ? 'bg-status-err'
                                  : isCreate
                                    ? 'bg-status-ok'
                                    : 'bg-accent',
                              )}
                            />
                            <button
                              type="button"
                              onClick={() =>
                                setSelectedAudit(isSelected ? null : entry)
                              }
                              className={cn(
                                'w-full rounded-lg border p-2.5 text-left transition-colors cursor-pointer space-y-1',
                                isSelected
                                  ? 'border-accent/50 bg-accent-soft/50'
                                  : 'border-border-subtle bg-bg-panel/45 hover:border-border-default',
                              )}
                            >
                              <div className="flex flex-wrap items-center justify-between gap-1.5">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <Badge
                                    variant={
                                      isDestructive
                                        ? 'destructive'
                                        : isCreate
                                          ? 'success'
                                          : 'info'
                                    }
                                    className="text-[10px]"
                                  >
                                    {entry.action}
                                  </Badge>
                                  <Badge variant="outline" className="text-[10px]">
                                    {entry.actor}
                                  </Badge>
                                  <span className="font-mono text-[10px] text-text-muted">
                                    {entry.entity_type}
                                    {entry.entity_id ? `:${entry.entity_id.slice(0, 8)}` : ''}
                                  </span>
                                </div>
                                <span className="inline-flex items-center gap-1 font-mono text-[10px] text-text-subtle tabular-nums">
                                  <Clock className="h-2.5 w-2.5" />
                                  {formatTimestamp(entry.timestamp)}
                                </span>
                              </div>
                              <p className="text-[11px] text-text-secondary line-clamp-2">
                                {entry.summary}
                              </p>
                              {isSelected && entry.diff_json && (
                                <pre className="gs-code-surface mt-2 max-h-28 overflow-auto rounded-md p-2 font-mono text-[10px] text-text-secondary">
                                  {JSON.stringify(entry.diff_json, null, 2)}
                                </pre>
                              )}
                            </button>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              </Card>
            </div>
          </div>
        </TabsContent>

        {/* TAB 1: FULL-SCREEN LIVE SSE REQUEST WATERFALL TABLE */}
        <TabsContent value="waterfall" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
            <div className="flex flex-wrap items-center gap-2">
              <div className="w-60">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="过滤路径、图层、主体..."
                  value={waterfallSearch}
                  clearable
                  onClear={() => setWaterfallSearch('')}
                  onChange={(e) => setWaterfallSearch(e.target.value)}
                />
              </div>
              <div className="flex items-center gap-0.5 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                {PROTOCOLS.map((p) => (
                  <Button
                    key={p}
                    size="xs"
                    variant={protocolFilter === p ? 'primary' : 'ghost'}
                    onClick={() => setProtocolFilter(p)}
                  >
                    {p}
                  </Button>
                ))}
              </div>
              <div className="w-36">
                <Select
                  size="sm"
                  value={statusFilter}
                  onValueChange={(v) => setStatusFilter(v as typeof statusFilter)}
                  options={[
                    { value: 'ALL', label: '全部状态' },
                    { value: '2xx', label: '2xx 成功' },
                    { value: '4xx', label: '4xx 客户端错误' },
                    { value: '5xx', label: '5xx 服务端错误' },
                    { value: 'SLOW', label: '慢请求 (>=300ms)' },
                  ]}
                />
              </div>
            </div>

            <div className="flex items-center gap-1.5">
              <Button
                size="xs"
                variant={waterfallPaused ? 'primary' : 'outline'}
                leftIcon={
                  waterfallPaused ? <Play className="h-3 w-3" /> : <Pause className="h-3 w-3" />
                }
                onClick={() => setWaterfallPaused((p) => !p)}
              >
                {waterfallPaused ? '恢复流' : '暂停流'}
              </Button>
              <Button
                size="xs"
                variant="ghost"
                leftIcon={<Trash2 className="h-3 w-3" />}
                onClick={() => {
                  setEvents([]);
                  setSelectedEvent(null);
                }}
              >
                清空
              </Button>
            </div>
          </div>

          <div className="flex-1 overflow-hidden">
            <DataTable
              data={filteredEvents}
              columns={waterfallColumns}
              virtualized
              selectedRowId={selectedEvent?.request_id}
              getRowId={(r) => r.request_id}
              onRowClick={(ev) => setSelectedEvent(ev)}
              emptyMessage="等待来自 /api/v1/observability/live-stream 的实时 OGC / REST 请求事件..."
            />
          </div>

          {selectedEvent && selectedBreakdown && (
            <Card className="gs-card-elevated shrink-0">
              <CardHeader className="py-2.5 flex-wrap gap-2">
                <div className="flex items-center gap-2 font-mono text-xs min-w-0">
                  {renderStatusBadge(selectedEvent.status)}
                  {renderCacheBadge(selectedEvent.cache_status)}
                  <CardTitle className="font-mono text-xs truncate">
                    Request {selectedEvent.request_id} — {selectedEvent.method} {selectedEvent.path}
                  </CardTitle>
                </div>
                <div className="flex flex-wrap items-center gap-3 font-mono text-[11px] tabular-nums">
                  <span className="text-status-sync">
                    Auth: {formatDurationMs(selectedBreakdown.authMs)}
                  </span>
                  <span className="text-accent">
                    Query: {formatDurationMs(selectedBreakdown.queryMs)}
                  </span>
                  <span className="text-status-warn">
                    Render: {formatDurationMs(selectedBreakdown.renderMs)}
                  </span>
                  <span className="text-status-ok">
                    Encode: {formatDurationMs(selectedBreakdown.encodeMs)}
                  </span>
                  <span className="font-semibold text-text-primary">
                    Total: {formatDurationMs(selectedEvent.duration_ms)}
                  </span>
                </div>
              </CardHeader>
              {selectedEvent.query && (
                <CardContent className="py-2.5 px-4">
                  <div className="gs-code-surface rounded-lg px-3 py-1.5 font-mono text-[11px] text-text-secondary break-all">
                    ?{selectedEvent.query}
                  </div>
                </CardContent>
              )}
            </Card>
          )}
        </TabsContent>

        {/* TAB 2: FULL-SCREEN LIVE STREAMING LOGS */}
        <TabsContent value="logs" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
            <div className="flex flex-wrap items-center gap-2">
              <div className="w-60">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="搜索目标模块或日志内容..."
                  value={logSearch}
                  clearable
                  onClear={() => setLogSearch('')}
                  onChange={(e) => setLogSearch(e.target.value)}
                />
              </div>
              <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                {LOG_LEVELS.map((lvl) => {
                  const active = enabledLevels.has(lvl);
                  return (
                    <Button
                      key={lvl}
                      size="xs"
                      variant={active ? 'subtle' : 'ghost'}
                      onClick={() =>
                        setEnabledLevels((prev) => {
                          const next = new Set(prev);
                          if (next.has(lvl)) next.delete(lvl);
                          else next.add(lvl);
                          return next;
                        })
                      }
                    >
                      {lvl}
                    </Button>
                  );
                })}
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              <div className="flex items-center gap-0.5 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                {LOG_LEVELS.map((lvl) => (
                  <Button
                    key={`hot-${lvl}`}
                    size="xs"
                    variant={activeServerLevel === lvl ? 'primary' : 'ghost'}
                    disabled={setLogLevelMutation.isPending}
                    onClick={() => handleHotLevelSelect(lvl)}
                  >
                    {lvl}
                  </Button>
                ))}
              </div>
              <Input
                inputSize="sm"
                className="w-52 font-mono"
                leftIcon={<SlidersHorizontal className="h-3 w-3" />}
                value={serverLogFilter}
                onChange={(e) => setServerLogFilter(e.target.value)}
                placeholder="info,gs_render=debug"
              />
              <Button
                size="xs"
                variant="secondary"
                loading={setLogLevelMutation.isPending}
                onClick={() => setLogLevelMutation.mutate(serverLogFilter.trim())}
              >
                应用热调级
              </Button>
              <Button
                size="xs"
                variant={logsPaused ? 'primary' : 'outline'}
                onClick={() => setLogsPaused((p) => !p)}
              >
                {logsPaused ? '继续' : '暂停'}
              </Button>
              <Button
                size="xs"
                variant="outline"
                leftIcon={<Download className="h-3 w-3" />}
                onClick={handleExportLogs}
              >
                导出日志
              </Button>
              <Button size="xs" variant="ghost" onClick={() => setLogEntries([])}>
                清空
              </Button>
            </div>
          </div>

          <div className="gs-code-surface flex-1 overflow-auto rounded-xl p-3.5 font-mono text-[11px] space-y-1">
            {filteredLogs.length === 0 ? (
              <div className="py-10 text-center font-sans text-xs text-text-muted">
                暂无匹配当前过滤条件的日志（流状态：{platform.isDesktop() ? 'desktop sidecar' : logSseStatus}）。
              </div>
            ) : (
              filteredLogs.map((entry, idx) => (
                <div key={idx} className="flex items-start gap-2.5 leading-relaxed">
                  <span className="text-text-subtle shrink-0 tabular-nums">
                    {entry.timestamp.slice(11, 23)}
                  </span>
                  <span
                    className={cn(
                      'w-12 shrink-0 font-semibold',
                      entry.level === 'ERROR'
                        ? 'text-status-err'
                        : entry.level === 'WARN'
                          ? 'text-status-warn'
                          : entry.level === 'INFO'
                            ? 'text-status-info'
                            : entry.level === 'DEBUG'
                              ? 'text-accent'
                              : 'text-text-muted',
                    )}
                  >
                    {entry.level}
                  </span>
                  <span className="text-status-sync shrink-0 max-w-[170px] truncate">
                    {entry.target}
                  </span>
                  <span className="text-text-secondary break-all flex-1">{entry.message}</span>
                </div>
              ))
            )}
          </div>
        </TabsContent>

        {/* TAB 3: FULL AUDIT LOG LEDGER */}
        <TabsContent value="audit" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
            <div className="flex flex-wrap items-center gap-2">
              <div className="w-44">
                <Input
                  inputSize="sm"
                  placeholder="过滤操作者..."
                  value={auditActor}
                  onChange={(e) => {
                    setAuditActor(e.target.value);
                    setAuditPage(1);
                  }}
                />
              </div>
              <div className="w-48">
                <Input
                  inputSize="sm"
                  placeholder="过滤动作 (例如 UPDATE)..."
                  value={auditAction}
                  onChange={(e) => {
                    setAuditAction(e.target.value);
                    setAuditPage(1);
                  }}
                />
              </div>
              <div className="w-56">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="搜索实体或变更摘要..."
                  value={auditQuery}
                  clearable
                  onClear={() => setAuditQuery('')}
                  onChange={(e) => {
                    setAuditQuery(e.target.value);
                    setAuditPage(1);
                  }}
                />
              </div>
            </div>
            <div className="flex items-center gap-1.5">
              <Button
                size="xs"
                variant="outline"
                leftIcon={<Download className="h-3 w-3" />}
                onClick={handleExportAudit}
              >
                导出 JSON
              </Button>
              <RefreshButton
                loading={auditListQuery.isFetching}
                onClick={() => void auditListQuery.refetch()}
                label="刷新"
              />
            </div>
          </div>

          <div className="flex-1 overflow-hidden">
            <DataTable
              data={auditItems}
              columns={auditColumns}
              loading={auditListQuery.isLoading}
              selectedRowId={selectedAudit?.id}
              getRowId={(r) => r.id}
              onRowClick={(entry) => setSelectedAudit(entry)}
              emptyMessage="暂无操作审计日志记录。"
            />
          </div>

          <div className="flex items-center justify-between text-xs text-text-muted shrink-0">
            <span className="tabular-nums">
              共 {auditListQuery.data?.total ?? 0} 条记录 · 第 {auditPage} 页
            </span>
            <div className="flex items-center gap-1.5">
              <Button
                size="xs"
                variant="outline"
                disabled={auditPage <= 1}
                onClick={() => setAuditPage((p) => Math.max(1, p - 1))}
              >
                上一页
              </Button>
              <Button
                size="xs"
                variant="outline"
                disabled={
                  !auditListQuery.data ||
                  auditPage * auditListQuery.data.page_size >= auditListQuery.data.total
                }
                onClick={() => setAuditPage((p) => p + 1)}
              >
                下一页
              </Button>
            </div>
          </div>

          {selectedAudit?.diff_json && (
            <Card className="gs-card-elevated shrink-0">
              <CardHeader className="py-2.5">
                <CardTitle className="text-xs">
                  变更差异明细 — {selectedAudit.action} · {selectedAudit.entity_type}（操作者：{selectedAudit.actor}）
                </CardTitle>
              </CardHeader>
              <CardContent className="p-3">
                <pre className="gs-code-surface max-h-36 overflow-auto rounded-lg p-2.5 font-mono text-[11px] text-text-secondary">
                  {JSON.stringify(selectedAudit.diff_json, null, 2)}
                </pre>
              </CardContent>
            </Card>
          )}
        </TabsContent>
      </Tabs>
    </div>
  );
}
