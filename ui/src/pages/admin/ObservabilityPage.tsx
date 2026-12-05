import { useEffect, useMemo, useState } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import {
  Activity,
  Cpu,
  Download,
  FileSearch,
  Gauge,
  Pause,
  Play,
  Search,
  SlidersHorizontal,
  Terminal,
  Trash2,
  Zap,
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

export function ObservabilityPage() {
  const platform = usePlatform();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [activeTab, setActiveTab] = useState('waterfall');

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
    enabled: activeTab === 'audit',
    retry: false,
  });

  const setLogLevelMutation = useMutation({
    mutationFn: (filter: string) => apiClient.system.setLogLevel(filter),
    onSuccess: () => toast.success('Runtime log filter updated', serverLogFilter),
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
    if (!platform.isDesktop() || activeTab !== 'logs') return;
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

  const waterfallColumns = useMemo<ColumnDef<LiveRequestEvent, unknown>[]>(
    () => [
      {
        accessorKey: 'timestamp',
        header: 'Time',
        size: 86,
        cell: ({ row }) => (
          <span className="font-mono text-[11px] text-text-muted">
            {row.original.timestamp.slice(11, 23)}
          </span>
        ),
      },
      {
        accessorKey: 'protocol',
        header: 'Proto',
        size: 74,
        cell: ({ row }) => <Badge variant="default">{row.original.protocol}</Badge>,
      },
      {
        accessorKey: 'method',
        header: 'Method',
        size: 68,
        cell: ({ row }) => <span className="font-mono font-semibold">{row.original.method}</span>,
      },
      {
        accessorKey: 'status',
        header: 'Status',
        size: 68,
        cell: ({ row }) => (
          <Badge
            variant={
              row.original.status < 300
                ? 'success'
                : row.original.status < 500
                  ? 'warning'
                  : 'destructive'
            }
          >
            {row.original.status}
          </Badge>
        ),
      },
      {
        accessorKey: 'path',
        header: 'Endpoint / Layer',
        cell: ({ row }) => (
          <div className="min-w-0 font-mono text-[11px]">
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
        header: 'Latency Breakdown (Q / R / E)',
        enableSorting: false,
        size: 180,
        cell: ({ row }) => {
          const ev = row.original;
          const total = Math.max(ev.duration_ms, 0.1);
          const qPct = ((ev.phases?.query_ms ?? 0) / total) * 100;
          const rPct = ((ev.phases?.render_ms ?? 0) / total) * 100;
          const ePct = ((ev.phases?.encode_ms ?? 0) / total) * 100;
          return (
            <div className="flex items-center gap-2">
              <div className="flex h-2 w-24 overflow-hidden rounded-full bg-bg-active shrink-0">
                {qPct > 0 && <div style={{ width: `${qPct}%` }} className="bg-status-info" title="Query" />}
                {rPct > 0 && <div style={{ width: `${rPct}%` }} className="bg-status-warn" title="Render" />}
                {ePct > 0 && <div style={{ width: `${ePct}%` }} className="bg-status-ok" title="Encode" />}
              </div>
              <span
                className={cn(
                  'font-mono text-[11px] tabular-nums',
                  ev.duration_ms >= 300 ? 'text-status-warn font-semibold' : 'text-text-secondary',
                )}
              >
                {formatDurationMs(ev.duration_ms)}
              </span>
            </div>
          );
        },
      },
      {
        accessorKey: 'cache_status',
        header: 'Cache',
        size: 86,
        cell: ({ row }) => {
          const c = row.original.cache_status;
          if (!c) return <span className="text-text-muted">—</span>;
          return (
            <Badge
              variant={
                c === 'L1_HIT' || c === 'L2_HIT' ? 'success' : c === 'MISS' ? 'warning' : 'secondary'
              }
            >
              {c}
            </Badge>
          );
        },
      },
      {
        accessorKey: 'response_bytes',
        header: 'Size',
        size: 76,
        cell: ({ row }) => (
          <span className="font-mono text-[11px] tabular-nums">
            {formatBytes(row.original.response_bytes)}
          </span>
        ),
      },
    ],
    [],
  );

  const auditColumns = useMemo<ColumnDef<AuditLogEntry, unknown>[]>(
    () => [
      {
        accessorKey: 'timestamp',
        header: 'Timestamp',
        cell: ({ row }) => (
          <span className="font-mono text-[11px] text-text-muted">
            {formatTimestamp(row.original.timestamp)}
          </span>
        ),
      },
      {
        accessorKey: 'actor',
        header: 'Actor',
        cell: ({ row }) => <Badge variant="outline">{row.original.actor}</Badge>,
      },
      {
        accessorKey: 'action',
        header: 'Action',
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
        header: 'Entity',
        cell: ({ row }) => (
          <span className="font-mono text-xs">
            {row.original.entity_type}
            {row.original.entity_id ? `:${row.original.entity_id.slice(0, 8)}` : ''}
          </span>
        ),
      },
      {
        accessorKey: 'client_ip',
        header: 'Client IP',
        cell: ({ row }) => (
          <span className="font-mono text-[11px] text-text-muted">{row.original.client_ip ?? '—'}</span>
        ),
      },
      {
        accessorKey: 'summary',
        header: 'Summary',
        cell: ({ row }) => <span className="text-text-secondary">{row.original.summary}</span>,
      },
    ],
    [],
  );

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Live Profiler, Logs & Audit"
        subtitle="Real-time SSE request waterfall with query/render/encode phase breakdown, dynamic tracing log filter, and tamper-evident audit log."
        icon={<Activity className="h-4 w-4" />}
        badge={
          <Badge variant={reqSseStatus === 'open' ? 'success' : 'warning'} dot>
            SSE {reqSseStatus}
          </Badge>
        }
        actions={
          <RefreshButton
            loading={metricsQuery.isFetching}
            onClick={() => void metricsQuery.refetch()}
          />
        }
      />

      {/* Metrics Summary */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3 border-b border-border-subtle bg-bg-panel/40 px-4 py-3 shrink-0">
        <StatCard
          label="Throughput / Error Rate"
          value={metrics ? `${metrics.requests_per_sec.toFixed(1)} req/s` : '—'}
          sublabel={metrics ? `Error rate: ${(metrics.error_rate * 100).toFixed(2)}%` : 'Live Prometheus summary'}
          icon={<Activity className="h-4 w-4" />}
        />
        <StatCard
          label="Latency P50 / P95 / P99"
          value={metrics ? `${metrics.p50_ms.toFixed(0)} / ${metrics.p95_ms.toFixed(0)} ms` : '—'}
          sublabel={metrics ? `P99: ${metrics.p99_ms.toFixed(1)} ms` : 'All OGC & API routes'}
          icon={<Gauge className="h-4 w-4" />}
        />
        <StatCard
          label="Tile Cache L1 / L2 Hit"
          value={
            metrics
              ? `${(metrics.tile_l1_hit_ratio * 100).toFixed(0)}% / ${(metrics.tile_l2_hit_ratio * 100).toFixed(0)}%`
              : '—'
          }
          sublabel={metrics ? `Cache size: ${formatBytes(metrics.tile_cache_bytes)}` : 'Rust GWC cache'}
          icon={<Zap className="h-4 w-4" />}
        />
        <StatCard
          label="Memory Budget / DB Conns"
          value={metrics ? formatBytes(metrics.memory_budget_used_bytes) : '—'}
          sublabel={
            metrics
              ? `Cap: ${formatBytes(metrics.memory_budget_max_bytes)} · ${metrics.active_db_connections} DB conns`
              : 'Global render memory governor'
          }
          icon={<Cpu className="h-4 w-4" />}
        />
      </div>

      <Tabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <TabsList className="shrink-0">
          <TabsTrigger value="waterfall">
            <Activity className="h-3.5 w-3.5" />
            Live Request Waterfall ({filteredEvents.length})
          </TabsTrigger>
          <TabsTrigger value="logs">
            <Terminal className="h-3.5 w-3.5" />
            Streaming Logs ({filteredLogs.length})
          </TabsTrigger>
          <TabsTrigger value="audit">
            <FileSearch className="h-3.5 w-3.5" />
            Audit Log
          </TabsTrigger>
        </TabsList>

        {/* TAB 1: LIVE SSE REQUEST WATERFALL */}
        <TabsContent value="waterfall" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
            <div className="flex flex-wrap items-center gap-2">
              <div className="w-60">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="Filter path, layer, user..."
                  value={waterfallSearch}
                  clearable
                  onClear={() => setWaterfallSearch('')}
                  onChange={(e) => setWaterfallSearch(e.target.value)}
                />
              </div>
              <div className="flex items-center gap-0.5 rounded border border-border-subtle bg-bg-panel p-0.5">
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
              <div className="w-32">
                <Select
                  size="sm"
                  value={statusFilter}
                  onValueChange={(v) => setStatusFilter(v as typeof statusFilter)}
                  options={[
                    { value: 'ALL', label: 'All Status' },
                    { value: '2xx', label: '2xx Success' },
                    { value: '4xx', label: '4xx Client Err' },
                    { value: '5xx', label: '5xx Server Err' },
                    { value: 'SLOW', label: 'Slow (>=300ms)' },
                  ]}
                />
              </div>
            </div>

            <div className="flex items-center gap-1.5">
              <Button
                size="xs"
                variant={waterfallPaused ? 'primary' : 'outline'}
                leftIcon={waterfallPaused ? <Play className="h-3 w-3" /> : <Pause className="h-3 w-3" />}
                onClick={() => setWaterfallPaused((p) => !p)}
              >
                {waterfallPaused ? 'Resume' : 'Pause'}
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
                Clear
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
              emptyMessage="Waiting for live OGC / REST requests on /api/v1/observability/live-stream..."
            />
          </div>

          {selectedEvent && (
            <Card className="shrink-0">
              <CardHeader className="py-2">
                <CardTitle className="font-mono text-xs">
                  Request {selectedEvent.request_id} — {selectedEvent.method} {selectedEvent.path}
                </CardTitle>
                <div className="flex items-center gap-2 text-[11px]">
                  <span className="text-status-info">
                    Query: {formatDurationMs(selectedEvent.phases?.query_ms ?? 0)}
                  </span>
                  <span className="text-status-warn">
                    Render: {formatDurationMs(selectedEvent.phases?.render_ms ?? 0)}
                  </span>
                  <span className="text-status-ok">
                    Encode: {formatDurationMs(selectedEvent.phases?.encode_ms ?? 0)}
                  </span>
                  <span className="font-semibold">
                    Total: {formatDurationMs(selectedEvent.duration_ms)}
                  </span>
                </div>
              </CardHeader>
              {selectedEvent.query && (
                <CardContent className="py-2 px-4 font-mono text-[11px] text-text-muted break-all">
                  ?{selectedEvent.query}
                </CardContent>
              )}
            </Card>
          )}
        </TabsContent>

        {/* TAB 2: LIVE STREAMING LOGS */}
        <TabsContent value="logs" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
            <div className="flex flex-wrap items-center gap-2">
              <div className="w-60">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="Search target or log message..."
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
                Apply Server Filter
              </Button>
              <Button
                size="xs"
                variant={logsPaused ? 'primary' : 'outline'}
                onClick={() => setLogsPaused((p) => !p)}
              >
                {logsPaused ? 'Resume' : 'Pause'}
              </Button>
              <Button
                size="xs"
                variant="outline"
                leftIcon={<Download className="h-3 w-3" />}
                onClick={() =>
                  void platform.saveFileDialog({
                    defaultFileName: `geoserver-rs-logs-${Date.now()}.log`,
                    content: filteredLogs
                      .map((l) => `${l.timestamp} [${l.level}] ${l.target}: ${l.message}`)
                      .join('\n'),
                    mimeType: 'text/plain',
                  })
                }
              >
                Export
              </Button>
              <Button size="xs" variant="ghost" onClick={() => setLogEntries([])}>
                Clear
              </Button>
            </div>
          </div>

          <div className="flex-1 overflow-auto rounded-md border border-border-subtle bg-bg-input p-3 font-mono text-[11px] space-y-1">
            {filteredLogs.length === 0 ? (
              <div className="py-10 text-center font-sans text-xs text-text-muted">
                No log entries matching filters (stream status: {platform.isDesktop() ? 'desktop sidecar' : logSseStatus}).
              </div>
            ) : (
              filteredLogs.map((entry, idx) => (
                <div key={idx} className="flex items-start gap-2 leading-relaxed">
                  <span className="text-text-muted shrink-0">{entry.timestamp.slice(11, 23)}</span>
                  <span
                    className={cn(
                      'w-12 shrink-0 font-semibold',
                      entry.level === 'ERROR'
                        ? 'text-status-err'
                        : entry.level === 'WARN'
                          ? 'text-status-warn'
                          : entry.level === 'INFO'
                            ? 'text-status-info'
                            : 'text-text-muted',
                    )}
                  >
                    {entry.level}
                  </span>
                  <span className="text-accent/80 shrink-0 max-w-[160px] truncate">{entry.target}</span>
                  <span className="text-text-secondary break-all flex-1">{entry.message}</span>
                </div>
              ))
            )}
          </div>
        </TabsContent>

        {/* TAB 3: AUDIT LOG VIEWER */}
        <TabsContent value="audit" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
            <div className="flex flex-wrap items-center gap-2">
              <div className="w-44">
                <Input
                  inputSize="sm"
                  placeholder="Filter actor..."
                  value={auditActor}
                  onChange={(e) => {
                    setAuditActor(e.target.value);
                    setAuditPage(1);
                  }}
                />
              </div>
              <div className="w-44">
                <Input
                  inputSize="sm"
                  placeholder="Filter action (e.g. UPDATE)..."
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
                  placeholder="Search summary / entity..."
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
                onClick={() =>
                  void platform.saveFileDialog({
                    defaultFileName: `geoserver-rs-audit-p${auditPage}.json`,
                    content: JSON.stringify(auditListQuery.data?.items ?? [], null, 2),
                    mimeType: 'application/json',
                  })
                }
              >
                Export JSON
              </Button>
              <RefreshButton
                loading={auditListQuery.isFetching}
                onClick={() => void auditListQuery.refetch()}
              />
            </div>
          </div>

          <div className="flex-1 overflow-hidden">
            <DataTable
              data={auditListQuery.data?.items ?? []}
              columns={auditColumns}
              loading={auditListQuery.isLoading}
              selectedRowId={selectedAudit?.id}
              getRowId={(r) => r.id}
              onRowClick={(entry) => setSelectedAudit(entry)}
              emptyMessage="No audit log entries recorded."
            />
          </div>

          <div className="flex items-center justify-between text-xs text-text-muted shrink-0">
            <span>
              Total: {auditListQuery.data?.total ?? 0} entries · Page {auditPage}
            </span>
            <div className="flex items-center gap-1.5">
              <Button
                size="xs"
                variant="outline"
                disabled={auditPage <= 1}
                onClick={() => setAuditPage((p) => Math.max(1, p - 1))}
              >
                Previous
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
                Next
              </Button>
            </div>
          </div>

          {selectedAudit?.diff_json && (
            <Card className="shrink-0">
              <CardHeader className="py-2">
                <CardTitle className="text-xs">
                  Change Diff — {selectedAudit.action} on {selectedAudit.entity_type} by {selectedAudit.actor}
                </CardTitle>
              </CardHeader>
              <CardContent className="p-2.5">
                <pre className="max-h-36 overflow-auto rounded bg-bg-input p-2 font-mono text-[11px] text-text-secondary">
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
