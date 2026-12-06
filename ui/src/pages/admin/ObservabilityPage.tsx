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
import { useStudioTr } from '@/pages/studio/studioUtils';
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
      <Badge variant="warning" className="font-mono">
        409 R15
      </Badge>
    );
  }
  return (
    <Badge
      variant={status < 300 ? 'success' : status < 500 ? 'warning' : 'destructive'}
      className="font-mono"
    >
      {status}
    </Badge>
  );
}

function renderCacheBadge(cacheStatus?: LiveRequestEvent['cache_status']) {
  if (!cacheStatus) return null;
  if (cacheStatus === 'L1_HIT') {
    return (
      <Badge variant="success" className="font-mono">
        HIT L1
      </Badge>
    );
  }
  if (cacheStatus === 'L2_HIT') {
    return (
      <Badge variant="info" className="font-mono">
        HIT L2
      </Badge>
    );
  }
  if (cacheStatus === 'MISS') {
    return (
      <Badge variant="warning" className="font-mono">
        MISS
      </Badge>
    );
  }
  return (
    <Badge variant="secondary" className="font-mono">
      {cacheStatus}
    </Badge>
  );
}

function PhaseLegend() {
  return (
    <div className="flex flex-wrap items-center gap-3.5 text-xs text-text-secondary">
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
    <div className="flex items-center gap-2.5 min-w-0" title={titleText}>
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
          'font-mono text-xs tabular-nums shrink-0 w-18 text-right',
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
  const tr = useStudioTr();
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
      toast.success(
        tr('Runtime log level hot-reloaded (no restart)', '运行时日志级别已热更新（免重启）'),
        appliedFilter,
      );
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
        header: tr('Time', '时间'),
        size: 96,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-muted tabular-nums">
            {row.original.timestamp.slice(11, 23)}
          </span>
        ),
      },
      {
        accessorKey: 'protocol',
        header: tr('Protocol', '协议'),
        size: 80,
        cell: ({ row }) => <Badge variant="default">{row.original.protocol}</Badge>,
      },
      {
        accessorKey: 'method',
        header: tr('Method', '方法'),
        size: 68,
        cell: ({ row }) => (
          <span className="font-mono text-xs font-semibold text-text-primary">
            {row.original.method}
          </span>
        ),
      },
      {
        accessorKey: 'status',
        header: tr('Status', '状态'),
        size: 90,
        cell: ({ row }) => renderStatusBadge(row.original.status),
      },
      {
        accessorKey: 'path',
        header: tr('Endpoint / Layer', '端点 / 图层'),
        cell: ({ row }) => (
          <div className="min-w-0 font-mono text-xs truncate">
            <span className="text-text-primary">{row.original.path}</span>
            {row.original.layer && (
              <Badge variant="outline" className="ml-2">
                {row.original.layer}
              </Badge>
            )}
          </div>
        ),
      },
      {
        id: 'breakdown',
        header: tr(
          '4-Phase Latency (Auth / Query / Render / Encode)',
          '四阶段耗时 (Auth / Query / Render / Encode)',
        ),
        enableSorting: false,
        size: 240,
        cell: ({ row }) => (
          <StackedPhaseBar ev={row.original} maxDurationMs={maxVisibleDurationMs} compact />
        ),
      },
      {
        accessorKey: 'cache_status',
        header: tr('Cache', '缓存'),
        size: 90,
        cell: ({ row }) =>
          renderCacheBadge(row.original.cache_status) ?? (
            <span className="text-text-subtle">—</span>
          ),
      },
      {
        accessorKey: 'response_bytes',
        header: tr('Size', '体积'),
        size: 86,
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-muted tabular-nums">
            {formatBytes(row.original.response_bytes)}
          </span>
        ),
      },
    ],
    [maxVisibleDurationMs, tr],
  );

  const auditColumns = useMemo<ColumnDef<AuditLogEntry, unknown>[]>(
    () => [
      {
        accessorKey: 'timestamp',
        header: tr('Timestamp', '时间戳'),
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-muted tabular-nums">
            {formatTimestamp(row.original.timestamp)}
          </span>
        ),
      },
      {
        accessorKey: 'actor',
        header: tr('Actor', '操作者'),
        cell: ({ row }) => <Badge variant="outline">{row.original.actor}</Badge>,
      },
      {
        accessorKey: 'action',
        header: tr('Action', '操作类型'),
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
        header: tr('Entity', '目标实体'),
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-primary">
            {row.original.entity_type}
            {row.original.entity_id ? `:${row.original.entity_id.slice(0, 8)}` : ''}
          </span>
        ),
      },
      {
        accessorKey: 'client_ip',
        header: tr('Client IP', '来源 IP'),
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-muted">
            {row.original.client_ip ?? '—'}
          </span>
        ),
      },
      {
        accessorKey: 'summary',
        header: tr('Summary', '变更摘要'),
        cell: ({ row }) => <span className="text-text-secondary">{row.original.summary}</span>,
      },
    ],
    [tr],
  );

  const rssMemoryBytes = sysStatus?.memory_rss_bytes ?? metrics?.memory_budget_used_bytes;
  const errorRatePct = metrics ? metrics.error_rate * 100 : undefined;
  const selectedBreakdown = selectedEvent ? computePhaseBreakdown(selectedEvent) : null;

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title={tr('Live Request Waterfall & Audit Observability', '实时请求瀑布流监控与审计追踪')}
        subtitle={tr(
          'Real-time SSE 4-phase latency profiling, no-restart Rust tracing hot log levels, and tamper-evident audit timeline.',
          '实时 SSE 四阶段请求耗时剖析、免重启 Rust tracing 日志热调级与不可篡改操作审计时间线。',
        )}
        icon={<Activity className="h-5 w-5" />}
        badge={
          <div className="flex items-center gap-2">
            <Badge variant={reqSseStatus === 'open' ? 'success' : 'warning'} dot>
              SSE {reqSseStatus === 'open' ? tr('Stream Online', '实时流在线') : reqSseStatus}
            </Badge>
            <Badge variant="outline" className="font-mono">
              Prometheus · /metrics
            </Badge>
          </div>
        }
        actions={
          <RefreshButton
            loading={metricsQuery.isFetching || statusQuery.isFetching || auditListQuery.isFetching}
            onClick={handleRefreshAll}
            label={tr('Refresh Telemetry', '刷新遥测')}
          />
        }
      />

      {/* Top 4-Column Telemetry KPI StatCard Row (Figma Screen 13) */}
      <div className="border-b border-border-subtle bg-bg-panel/45 px-6 py-4 shrink-0">
        <div className="mx-auto max-w-[1600px] grid grid-cols-2 lg:grid-cols-4 gap-4">
          <StatCard
            label={tr('Live QPS', '实时 QPS')}
            tone="accent"
            value={metrics ? `${metrics.requests_per_sec.toFixed(1)} req/s` : '—'}
            sublabel={
              metrics
                ? tr(
                    `L1 ${(metrics.tile_l1_hit_ratio * 100).toFixed(0)}% · L2 ${(metrics.tile_l2_hit_ratio * 100).toFixed(0)}% tile hit`,
                    `L1 ${(metrics.tile_l1_hit_ratio * 100).toFixed(0)}% · L2 ${(metrics.tile_l2_hit_ratio * 100).toFixed(0)}% 瓦片命中`,
                  )
                : tr('Prometheus live throughput', 'Prometheus 实时吞吐量')
            }
            icon={<Activity className="h-4 w-4" />}
          />
          <StatCard
            label={tr('RSS Memory', 'RSS 常驻内存')}
            tone="info"
            value={rssMemoryBytes !== undefined ? formatBytes(rssMemoryBytes) : '—'}
            sublabel={
              metrics
                ? tr(
                    `Render budget ${formatBytes(metrics.memory_budget_used_bytes)} / ${formatBytes(metrics.memory_budget_max_bytes)} · ${metrics.active_db_connections} DB`,
                    `渲染配额 ${formatBytes(metrics.memory_budget_used_bytes)} / ${formatBytes(metrics.memory_budget_max_bytes)} · ${metrics.active_db_connections} DB`,
                  )
                : tr('Pure Rust zero-JVM footprint', '纯 Rust 零 JVM 常驻占用')
            }
            icon={<Cpu className="h-4 w-4" />}
          />
          <StatCard
            label={tr('P99 Render Latency', 'P99 渲染耗时')}
            tone={metrics && metrics.p99_ms >= 300 ? 'warn' : 'ok'}
            value={metrics ? formatDurationMs(metrics.p99_ms) : '—'}
            sublabel={
              metrics
                ? `P50 ${metrics.p50_ms.toFixed(0)} ms · P95 ${metrics.p95_ms.toFixed(0)} ms`
                : tr('End-to-end latency across protocols', '全协议端到端分位耗时')
            }
            icon={<Gauge className="h-4 w-4" />}
          />
          <StatCard
            label={tr('5xx Error Rate', '5xx 错误率')}
            tone={errorRatePct !== undefined && errorRatePct >= 1 ? 'err' : 'ok'}
            value={errorRatePct !== undefined ? `${errorRatePct.toFixed(2)}%` : '—'}
            sublabel={
              sysStatus
                ? tr(
                    `Active ${sysStatus.active_requests} · Tile cache ${formatBytes(metrics?.tile_cache_bytes ?? 0)}`,
                    `活跃请求 ${sysStatus.active_requests} · 瓦片缓存 ${formatBytes(metrics?.tile_cache_bytes ?? 0)}`,
                  )
                : tr('Errors & backpressure health', '异常与背压健康度')
            }
            icon={<ShieldAlert className="h-4 w-4" />}
          />
        </div>
      </div>

      <Tabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <div className="shrink-0 border-b border-border-subtle bg-bg-surface/80 px-6 py-3">
          <div className="mx-auto max-w-[1600px] flex flex-wrap items-center justify-between gap-3">
            <TabsList variant="segmented">
              <TabsTrigger value="overview" variant="segmented">
                <LayoutDashboard className="h-4 w-4" />
                {tr('Overview', '全景监控台')}
              </TabsTrigger>
              <TabsTrigger value="waterfall" variant="segmented">
                <Flame className="h-4 w-4" />
                {tr(
                  `Request Waterfall (${filteredEvents.length})`,
                  `请求瀑布流明细 (${filteredEvents.length})`,
                )}
              </TabsTrigger>
              <TabsTrigger value="logs" variant="segmented">
                <Terminal className="h-4 w-4" />
                {tr(`Live Logs (${filteredLogs.length})`, `全屏实时日志 (${filteredLogs.length})`)}
              </TabsTrigger>
              <TabsTrigger value="audit" variant="segmented">
                <FileSearch className="h-4 w-4" />
                {tr(
                  `Audit Ledger (${auditListQuery.data?.total ?? auditItems.length})`,
                  `操作审计台账 (${auditListQuery.data?.total ?? auditItems.length})`,
                )}
              </TabsTrigger>
            </TabsList>

            <PhaseLegend />
          </div>
        </div>

        {/* TAB 0: SCREEN 13 COMMAND CENTER (Left: Request Waterfall | Right: Live Logs + Audit Timeline) */}
        <TabsContent value="overview" className="flex-1 overflow-auto p-6">
          <div className="mx-auto max-w-[1600px] grid grid-cols-1 xl:grid-cols-12 gap-5 xl:h-[calc(100vh-315px)] xl:min-h-[560px]">
            {/* LEFT COLUMN: Real-Time Request Latency Waterfall Card */}
            <Card className="gs-card-elevated xl:col-span-7 flex flex-col min-h-[480px] xl:min-h-0 overflow-hidden">
              <CardHeader className="flex-wrap gap-2.5 shrink-0">
                <div className="flex items-center gap-2.5 min-w-0">
                  <Flame className="h-4 w-4 text-status-warn shrink-0" />
                  <CardTitle>{tr('Live Request Latency Waterfall', '实时请求耗时瀑布流')}</CardTitle>
                  <Badge variant="default" className="tabular-nums">
                    {tr(`${filteredEvents.length} reqs`, `${filteredEvents.length} 条`)}
                  </Badge>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <PhaseLegend />
                  <div className="h-4 w-px bg-border-default hidden sm:block" />
                  <Button
                    size="sm"
                    variant={waterfallPaused ? 'primary' : 'outline'}
                    leftIcon={
                      waterfallPaused ? <Play className="h-3.5 w-3.5" /> : <Pause className="h-3.5 w-3.5" />
                    }
                    onClick={() => setWaterfallPaused((p) => !p)}
                  >
                    {waterfallPaused ? tr('Resume', '恢复') : tr('Pause', '暂停')}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    leftIcon={<Trash2 className="h-3.5 w-3.5" />}
                    onClick={() => {
                      setEvents([]);
                      setSelectedEvent(null);
                    }}
                  >
                    {tr('Clear', '清空')}
                  </Button>
                </div>
              </CardHeader>

              {/* Waterfall Filters */}
              <div className="flex flex-wrap items-center gap-2.5 border-b border-border-subtle bg-bg-panel/45 px-4 py-2.5 shrink-0">
                <div className="w-48 flex-1 min-w-[180px]">
                  <Input
                    inputSize="sm"
                    leftIcon={<Search className="h-4 w-4" />}
                    placeholder={tr(
                      'Filter path, layer, operation, or principal...',
                      '过滤路径、图层、操作或主体...',
                    )}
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
                <div className="w-36 shrink-0">
                  <Select
                    size="sm"
                    value={statusFilter}
                    onValueChange={(v) => setStatusFilter(v as typeof statusFilter)}
                    options={[
                      { value: 'ALL', label: tr('All Status', '全部状态') },
                      { value: '2xx', label: tr('2xx Success', '2xx 成功') },
                      { value: '4xx', label: tr('4xx Client', '4xx 客户端') },
                      { value: '5xx', label: tr('5xx Server', '5xx 服务端') },
                      { value: 'SLOW', label: tr('Slow >=300ms', '慢请求 >=300ms') },
                    ]}
                  />
                </div>
              </div>

              {/* Waterfall Rows Stream */}
              <div className="flex-1 overflow-auto divide-y divide-border-subtle/70">
                {filteredEvents.length === 0 ? (
                  <div className="flex h-full flex-col items-center justify-center gap-3 p-10 text-center">
                    <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                      <Activity className="h-6 w-6" />
                    </div>
                    <p className="text-sm font-semibold text-text-primary">
                      {tr('Listening for live request waterfall…', '正在监听实时请求瀑布流…')}
                    </p>
                    <p className="max-w-md text-xs text-text-muted font-mono">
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
                          'flex w-full flex-wrap items-center justify-between gap-3 px-4 py-3 text-left transition-colors cursor-pointer',
                          isSelected
                            ? 'bg-accent-soft/70'
                            : 'hover:bg-bg-hover/65',
                        )}
                      >
                        <div className="flex items-center gap-2 min-w-0 flex-1">
                          <span className="font-mono text-xs text-text-muted tabular-nums shrink-0">
                            {ev.timestamp.slice(11, 23)}
                          </span>
                          <Badge variant="default" className="font-mono shrink-0">
                            {ev.protocol}
                          </Badge>
                          <span className="font-mono text-xs font-semibold text-text-primary shrink-0">
                            {ev.method}
                          </span>
                          {renderStatusBadge(ev.status)}
                          <div className="min-w-0 flex-1 flex items-center gap-1.5">
                            <span className="font-mono text-xs text-text-primary truncate">
                              {ev.path}
                            </span>
                            {ev.layer && (
                              <Badge variant="outline" className="font-mono shrink-0">
                                {ev.layer}
                              </Badge>
                            )}
                          </div>
                        </div>

                        <div className="flex items-center gap-2.5 shrink-0">
                          {renderCacheBadge(ev.cache_status)}
                          <StackedPhaseBar ev={ev} maxDurationMs={maxVisibleDurationMs} />
                          <span className="hidden sm:inline-block w-16 text-right font-mono text-xs text-text-muted tabular-nums">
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
                <div className="shrink-0 border-t border-border-default bg-bg-panel/70 px-4 py-3 space-y-2">
                  <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                    <div className="flex items-center gap-2 min-w-0 font-mono">
                      {renderStatusBadge(selectedEvent.status)}
                      <span className="font-semibold text-text-primary truncate">
                        {selectedEvent.method} {selectedEvent.path}
                      </span>
                      <span className="text-xs text-text-muted">
                        #{selectedEvent.request_id.slice(0, 8)}
                      </span>
                    </div>
                    <div className="flex flex-wrap items-center gap-3 font-mono text-xs tabular-nums">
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
                        {tr('Total', '总计')} {formatDurationMs(selectedEvent.duration_ms)}
                      </span>
                    </div>
                  </div>
                  {selectedEvent.query && (
                    <div className="gs-code-surface rounded-lg px-3 py-2 text-xs text-text-secondary break-all">
                      ?{selectedEvent.query}
                    </div>
                  )}
                </div>
              )}
            </Card>

            {/* RIGHT COLUMN: Top = Live Log Stream (Hot Level Switcher) | Bottom = Audit Timeline */}
            <div className="xl:col-span-5 flex flex-col gap-5 min-h-0">
              {/* Live Log Stream Card */}
              <Card className="gs-card-elevated flex-1 flex flex-col min-h-[270px] overflow-hidden">
                <CardHeader className="flex-wrap gap-2.5 shrink-0">
                  <div className="flex items-center gap-2 min-w-0">
                    <Terminal className="h-4 w-4 text-accent shrink-0" />
                    <CardTitle>{tr('Live Log Stream', '实时日志流')}</CardTitle>
                    <Badge
                      variant={
                        platform.isDesktop() || logSseStatus === 'open' ? 'success' : 'warning'
                      }
                      dot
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
                        title={tr(
                          `Hot-switch server log level to ${lvl} (no restart)`,
                          `免重启切换服务端日志级别至 ${lvl}`,
                        )}
                      >
                        {lvl}
                      </Button>
                    ))}
                  </div>
                </CardHeader>

                <div className="flex flex-wrap items-center gap-2 border-b border-border-subtle bg-bg-panel/45 px-4 py-2.5 shrink-0">
                  <div className="flex-1 min-w-[150px]">
                    <Input
                      inputSize="sm"
                      className="font-mono"
                      leftIcon={<SlidersHorizontal className="h-3.5 w-3.5" />}
                      value={serverLogFilter}
                      onChange={(e) => setServerLogFilter(e.target.value)}
                      placeholder="info,gs_render=debug"
                    />
                  </div>
                  <Button
                    size="sm"
                    variant="secondary"
                    loading={setLogLevelMutation.isPending}
                    onClick={() => setLogLevelMutation.mutate(serverLogFilter.trim())}
                  >
                    {tr('Hot Apply', '热调级')}
                  </Button>
                  <Button
                    size="sm"
                    variant={logsPaused ? 'primary' : 'outline'}
                    onClick={() => setLogsPaused((p) => !p)}
                  >
                    {logsPaused ? tr('Resume', '继续') : tr('Pause', '暂停')}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    leftIcon={<Download className="h-3.5 w-3.5" />}
                    onClick={handleExportLogs}
                  >
                    {tr('Export', '导出')}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setLogEntries([])}>
                    {tr('Clear', '清空')}
                  </Button>
                </div>

                <div className="flex-1 overflow-hidden p-3.5 flex flex-col gap-2.5">
                  <div className="flex items-center gap-2 shrink-0">
                    <div className="flex-1">
                      <Input
                        inputSize="sm"
                        leftIcon={<Search className="h-3.5 w-3.5" />}
                        placeholder={tr('Filter log target or keyword...', '过滤日志目标或关键字...')}
                        value={logSearch}
                        clearable
                        onClear={() => setLogSearch('')}
                        onChange={(e) => setLogSearch(e.target.value)}
                      />
                    </div>
                    <div className="flex items-center gap-1">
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
                              'rounded-md px-2 py-1 font-mono text-xs font-medium cursor-pointer transition-colors border',
                              active
                                ? 'border-accent/40 bg-accent-soft text-accent'
                                : 'border-transparent bg-bg-panel text-text-subtle hover:text-text-secondary',
                            )}
                            title={lvl}
                          >
                            {lvl.slice(0, 1)}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <div className="gs-code-surface flex-1 overflow-auto rounded-xl p-3 font-mono text-xs space-y-1.5">
                    {filteredLogs.length === 0 ? (
                      <div className="py-10 text-center font-sans text-sm text-text-muted">
                        {tr(
                          'No matching log entries yet (hot-switch level without restart to stream DEBUG / TRACE diagnostics).',
                          '暂无匹配日志条目（免重启热调级可即时输出 DEBUG / TRACE 诊断）。',
                        )}
                      </div>
                    ) : (
                      filteredLogs.slice(0, 150).map((entry, idx) => (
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
                          <span className="text-status-sync shrink-0 max-w-[120px] truncate">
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
              <Card className="gs-card-elevated flex-1 flex flex-col min-h-[260px] overflow-hidden">
                <CardHeader className="shrink-0">
                  <div className="flex items-center gap-2 min-w-0">
                    <FileSearch className="h-4 w-4 text-status-sync shrink-0" />
                    <CardTitle>{tr('Audit Log Timeline', '操作审计日志时间线')}</CardTitle>
                    <Badge variant="sync" className="tabular-nums">
                      {auditListQuery.data?.total ?? auditItems.length}
                    </Badge>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="sm"
                      variant="ghost"
                      rightIcon={<ChevronRight className="h-4 w-4" />}
                      onClick={() => setActiveTab('audit')}
                    >
                      {tr('Full Ledger', '完整台账')}
                    </Button>
                  </div>
                </CardHeader>

                <div className="flex-1 overflow-auto p-4">
                  {auditListQuery.isLoading && auditItems.length === 0 ? (
                    <div className="py-10 text-center text-sm text-text-muted">
                      {tr('Loading audit timeline…', '正在加载审计时间线…')}
                    </div>
                  ) : auditItems.length === 0 ? (
                    <div className="py-10 text-center text-sm text-text-muted">
                      {tr(
                        'No audit entries yet; all configuration and permission changes are automatically written to the tamper-evident log.',
                        '暂无操作审计记录；所有配置修改与权限变更将自动写入防篡改日志。',
                      )}
                    </div>
                  ) : (
                    <div className="relative ml-1 pl-4 border-l border-border-default space-y-3.5">
                      {auditItems.slice(0, 20).map((entry) => {
                        const isDestructive =
                          entry.action.includes('DELETE') || entry.action.includes('DENY');
                        const isCreate = entry.action.includes('CREATE');
                        const isSelected = selectedAudit?.id === entry.id;
                        return (
                          <div key={entry.id} className="relative">
                            <span
                              className={cn(
                                'absolute -left-[21px] top-2 h-2.5 w-2.5 rounded-full ring-4 ring-bg-surface',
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
                                'w-full rounded-xl border p-3 text-left transition-colors cursor-pointer space-y-1.5',
                                isSelected
                                  ? 'border-accent/50 bg-accent-soft/50'
                                  : 'border-border-subtle bg-bg-panel/45 hover:border-border-default',
                              )}
                            >
                              <div className="flex flex-wrap items-center justify-between gap-2">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <Badge
                                    variant={
                                      isDestructive
                                        ? 'destructive'
                                        : isCreate
                                          ? 'success'
                                          : 'info'
                                    }
                                  >
                                    {entry.action}
                                  </Badge>
                                  <Badge variant="outline">{entry.actor}</Badge>
                                  <span className="font-mono text-xs text-text-muted">
                                    {entry.entity_type}
                                    {entry.entity_id ? `:${entry.entity_id.slice(0, 8)}` : ''}
                                  </span>
                                </div>
                                <span className="inline-flex items-center gap-1 font-mono text-xs text-text-subtle tabular-nums">
                                  <Clock className="h-3 w-3" />
                                  {formatTimestamp(entry.timestamp)}
                                </span>
                              </div>
                              <p className="text-xs text-text-secondary line-clamp-2 leading-relaxed">
                                {entry.summary}
                              </p>
                              {isSelected && entry.diff_json && (
                                <pre className="gs-code-surface mt-2 max-h-32 overflow-auto rounded-lg p-2.5 font-mono text-xs text-text-secondary">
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
        <TabsContent value="waterfall" className="flex-1 flex flex-col overflow-hidden p-6">
          <div className="mx-auto flex h-full w-full max-w-[1600px] flex-col gap-4 overflow-hidden">
            <div className="flex flex-wrap items-center justify-between gap-3 shrink-0">
              <div className="flex flex-wrap items-center gap-2.5">
                <div className="w-64">
                  <Input
                    leftIcon={<Search className="h-4 w-4" />}
                    placeholder={tr('Filter path, layer, or principal...', '过滤路径、图层、主体...')}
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
                      size="sm"
                      variant={protocolFilter === p ? 'primary' : 'ghost'}
                      onClick={() => setProtocolFilter(p)}
                    >
                      {p}
                    </Button>
                  ))}
                </div>
                <div className="w-40">
                  <Select
                    value={statusFilter}
                    onValueChange={(v) => setStatusFilter(v as typeof statusFilter)}
                    options={[
                      { value: 'ALL', label: tr('All Status', '全部状态') },
                      { value: '2xx', label: tr('2xx Success', '2xx 成功') },
                      { value: '4xx', label: tr('4xx Client Error', '4xx 客户端错误') },
                      { value: '5xx', label: tr('5xx Server Error', '5xx 服务端错误') },
                      { value: 'SLOW', label: tr('Slow (>=300ms)', '慢请求 (>=300ms)') },
                    ]}
                  />
                </div>
              </div>

              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant={waterfallPaused ? 'primary' : 'outline'}
                  leftIcon={
                    waterfallPaused ? <Play className="h-4 w-4" /> : <Pause className="h-4 w-4" />
                  }
                  onClick={() => setWaterfallPaused((p) => !p)}
                >
                  {waterfallPaused ? tr('Resume Stream', '恢复流') : tr('Pause Stream', '暂停流')}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  leftIcon={<Trash2 className="h-4 w-4" />}
                  onClick={() => {
                    setEvents([]);
                    setSelectedEvent(null);
                  }}
                >
                  {tr('Clear', '清空')}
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
                emptyMessage={tr(
                  'Waiting for live OGC / REST request events from /api/v1/observability/live-stream...',
                  '等待来自 /api/v1/observability/live-stream 的实时 OGC / REST 请求事件...',
                )}
              />
            </div>

            {selectedEvent && selectedBreakdown && (
              <Card className="gs-card-elevated shrink-0">
                <CardHeader className="flex-wrap gap-2.5">
                  <div className="flex items-center gap-2.5 font-mono text-sm min-w-0">
                    {renderStatusBadge(selectedEvent.status)}
                    {renderCacheBadge(selectedEvent.cache_status)}
                    <CardTitle className="font-mono truncate">
                      Request {selectedEvent.request_id} — {selectedEvent.method} {selectedEvent.path}
                    </CardTitle>
                  </div>
                  <div className="flex flex-wrap items-center gap-3.5 font-mono text-xs tabular-nums">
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
                  <CardContent className="py-3 px-5">
                    <div className="gs-code-surface rounded-lg px-3.5 py-2 font-mono text-xs text-text-secondary break-all">
                      ?{selectedEvent.query}
                    </div>
                  </CardContent>
                )}
              </Card>
            )}
          </div>
        </TabsContent>

        {/* TAB 2: FULL-SCREEN LIVE STREAMING LOGS */}
        <TabsContent value="logs" className="flex-1 flex flex-col overflow-hidden p-6">
          <div className="mx-auto flex h-full w-full max-w-[1600px] flex-col gap-4 overflow-hidden">
            <div className="flex flex-wrap items-center justify-between gap-3 shrink-0">
              <div className="flex flex-wrap items-center gap-2.5">
                <div className="w-64">
                  <Input
                    leftIcon={<Search className="h-4 w-4" />}
                    placeholder={tr(
                      'Search target module or log message...',
                      '搜索目标模块或日志内容...',
                    )}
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
                        size="sm"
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

              <div className="flex flex-wrap items-center gap-2">
                <div className="flex items-center gap-0.5 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                  {LOG_LEVELS.map((lvl) => (
                    <Button
                      key={`hot-${lvl}`}
                      size="sm"
                      variant={activeServerLevel === lvl ? 'primary' : 'ghost'}
                      disabled={setLogLevelMutation.isPending}
                      onClick={() => handleHotLevelSelect(lvl)}
                      title={tr(
                        `Hot-switch server log level to ${lvl} (no restart)`,
                        `免重启切换服务端日志级别至 ${lvl}`,
                      )}
                    >
                      {lvl}
                    </Button>
                  ))}
                </div>
                <Input
                  className="w-56 font-mono"
                  leftIcon={<SlidersHorizontal className="h-4 w-4" />}
                  value={serverLogFilter}
                  onChange={(e) => setServerLogFilter(e.target.value)}
                  placeholder="info,gs_render=debug"
                />
                <Button
                  size="sm"
                  variant="secondary"
                  loading={setLogLevelMutation.isPending}
                  onClick={() => setLogLevelMutation.mutate(serverLogFilter.trim())}
                >
                  {tr('Apply Level', '应用热调级')}
                </Button>
                <Button
                  size="sm"
                  variant={logsPaused ? 'primary' : 'outline'}
                  onClick={() => setLogsPaused((p) => !p)}
                >
                  {logsPaused ? tr('Resume', '继续') : tr('Pause', '暂停')}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  leftIcon={<Download className="h-4 w-4" />}
                  onClick={handleExportLogs}
                >
                  {tr('Export Logs', '导出日志')}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setLogEntries([])}>
                  {tr('Clear', '清空')}
                </Button>
              </div>
            </div>

            <div className="gs-code-surface flex-1 overflow-auto rounded-xl p-4 font-mono text-xs space-y-1.5">
              {filteredLogs.length === 0 ? (
                <div className="py-12 text-center font-sans text-sm text-text-muted">
                  {tr(
                    `No logs match the current filter (stream status: ${platform.isDesktop() ? 'desktop sidecar' : logSseStatus}).`,
                    `暂无匹配当前过滤条件的日志（流状态：${platform.isDesktop() ? 'desktop sidecar' : logSseStatus}）。`,
                  )}
                </div>
              ) : (
                filteredLogs.map((entry, idx) => (
                  <div key={idx} className="flex items-start gap-3 leading-relaxed">
                    <span className="text-text-subtle shrink-0 tabular-nums">
                      {entry.timestamp.slice(11, 23)}
                    </span>
                    <span
                      className={cn(
                        'w-14 shrink-0 font-semibold',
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
                    <span className="text-status-sync shrink-0 max-w-[180px] truncate">
                      {entry.target}
                    </span>
                    <span className="text-text-secondary break-all flex-1">{entry.message}</span>
                  </div>
                ))
              )}
            </div>
          </div>
        </TabsContent>

        {/* TAB 3: FULL AUDIT LOG LEDGER */}
        <TabsContent value="audit" className="flex-1 flex flex-col overflow-hidden p-6">
          <div className="mx-auto flex h-full w-full max-w-7xl flex-col gap-4 overflow-hidden">
            <div className="flex flex-wrap items-center justify-between gap-3 shrink-0">
              <div className="flex flex-wrap items-center gap-2.5">
                <div className="w-48">
                  <Input
                    placeholder={tr('Filter actor...', '过滤操作者...')}
                    value={auditActor}
                    onChange={(e) => {
                      setAuditActor(e.target.value);
                      setAuditPage(1);
                    }}
                  />
                </div>
                <div className="w-52">
                  <Input
                    placeholder={tr('Filter action (e.g. UPDATE)...', '过滤动作 (例如 UPDATE)...')}
                    value={auditAction}
                    onChange={(e) => {
                      setAuditAction(e.target.value);
                      setAuditPage(1);
                    }}
                  />
                </div>
                <div className="w-64">
                  <Input
                    leftIcon={<Search className="h-4 w-4" />}
                    placeholder={tr('Search entity or summary...', '搜索实体或变更摘要...')}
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
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="outline"
                  leftIcon={<Download className="h-4 w-4" />}
                  onClick={handleExportAudit}
                >
                  {tr('Export JSON', '导出 JSON')}
                </Button>
                <RefreshButton
                  loading={auditListQuery.isFetching}
                  onClick={() => void auditListQuery.refetch()}
                  label={tr('Refresh', '刷新')}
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
                emptyMessage={tr('No audit log records yet.', '暂无操作审计日志记录。')}
              />
            </div>

            <div className="flex items-center justify-between text-sm text-text-muted shrink-0">
              <span className="tabular-nums">
                {tr(
                  `${auditListQuery.data?.total ?? 0} records · Page ${auditPage}`,
                  `共 ${auditListQuery.data?.total ?? 0} 条记录 · 第 ${auditPage} 页`,
                )}
              </span>
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="outline"
                  disabled={auditPage <= 1}
                  onClick={() => setAuditPage((p) => Math.max(1, p - 1))}
                >
                  {tr('Previous', '上一页')}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={
                    !auditListQuery.data ||
                    auditPage * auditListQuery.data.page_size >= auditListQuery.data.total
                  }
                  onClick={() => setAuditPage((p) => p + 1)}
                >
                  {tr('Next', '下一页')}
                </Button>
              </div>
            </div>

            {selectedAudit?.diff_json && (
              <Card className="gs-card-elevated shrink-0">
                <CardHeader>
                  <CardTitle>
                    {tr(
                      `Change Diff Details — ${selectedAudit.action} · ${selectedAudit.entity_type} (Actor: ${selectedAudit.actor})`,
                      `变更差异明细 — ${selectedAudit.action} · ${selectedAudit.entity_type}（操作者：${selectedAudit.actor}）`,
                    )}
                  </CardTitle>
                </CardHeader>
                <CardContent className="p-4">
                  <pre className="gs-code-surface max-h-40 overflow-auto rounded-xl p-3 font-mono text-xs text-text-secondary">
                    {JSON.stringify(selectedAudit.diff_json, null, 2)}
                  </pre>
                </CardContent>
              </Card>
            )}
          </div>
        </TabsContent>
      </Tabs>
    </div>
  );
}
