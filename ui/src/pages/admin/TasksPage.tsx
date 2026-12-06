import { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Activity,
  ArrowDownToLine,
  CheckCircle2,
  Clock,
  Gauge,
  Grid2x2,
  LayoutGrid,
  List,
  ListChecks,
  Loader2,
  Pause,
  Play,
  Search,
  StopCircle,
  Terminal,
  Timer,
  XCircle,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type BackgroundTask,
  type TaskStatus,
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
  Input,
  SplitPane,
  StatCard,
  cn,
  type ColumnDef,
} from '@/components/ui';
import { AdminPageHeader, CopyInlineButton, RefreshButton, formatTimestamp } from './shared';

const STATUS_FILTERS: ReadonlyArray<'ALL' | TaskStatus> = [
  'ALL',
  'RUNNING',
  'PENDING',
  'SUCCEEDED',
  'FAILED',
  'CANCELLED',
];

function taskStatusBadge(status: TaskStatus) {
  switch (status) {
    case 'RUNNING':
      return (
        <Badge variant="info" dot>
          <Loader2 className="h-3 w-3 animate-spin" />
          RUNNING
        </Badge>
      );
    case 'PENDING':
      return (
        <Badge variant="warning" dot>
          <Clock className="h-3 w-3" />
          PENDING
        </Badge>
      );
    case 'SUCCEEDED':
      return (
        <Badge variant="success" dot>
          <CheckCircle2 className="h-3 w-3" />
          SUCCEEDED
        </Badge>
      );
    case 'FAILED':
      return (
        <Badge variant="destructive" dot>
          <XCircle className="h-3 w-3" />
          FAILED
        </Badge>
      );
    case 'CANCELLED':
      return (
        <Badge variant="secondary">
          <StopCircle className="h-3 w-3" />
          CANCELLED
        </Badge>
      );
  }
}

function progressBarClass(status: TaskStatus): string {
  switch (status) {
    case 'RUNNING':
      return 'bg-gradient-to-r from-accent via-status-info to-accent';
    case 'PENDING':
      return 'bg-status-warn/80';
    case 'SUCCEEDED':
      return 'bg-status-ok';
    case 'FAILED':
      return 'bg-status-err';
    case 'CANCELLED':
      return 'bg-text-muted/60';
  }
}

function formatCompactDuration(totalSecs: number): string {
  if (!Number.isFinite(totalSecs) || totalSecs < 0) return '—';
  const secs = Math.round(totalSecs);
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  const remSecs = secs % 60;
  if (mins < 60) return `${mins}m ${String(remSecs).padStart(2, '0')}s`;
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  return `${hours}h ${String(remMins).padStart(2, '0')}m`;
}

interface TaskTelemetry {
  elapsedLabel: string;
  rateLabel: string;
  etaLabel: string;
}

function readNumericResultField(
  result: Record<string, unknown> | undefined,
  keys: readonly string[],
): number | null {
  if (!result) return null;
  for (const key of keys) {
    const val = result[key];
    if (typeof val === 'number' && Number.isFinite(val) && val > 0) {
      return val;
    }
  }
  return null;
}

function computeTaskTelemetry(task: BackgroundTask, nowMs: number): TaskTelemetry {
  const startRaw = task.started_at ?? task.created_at;
  const startMs = Date.parse(startRaw);
  const endMs = task.finished_at ? Date.parse(task.finished_at) : nowMs;
  const elapsedSecs =
    Number.isFinite(startMs) && Number.isFinite(endMs)
      ? Math.max(0, (endMs - startMs) / 1000)
      : null;

  const elapsedLabel = elapsedSecs !== null ? formatCompactDuration(elapsedSecs) : '—';
  const pct = Math.max(0, Math.min(100, task.progress));

  const explicitTilesRate = readNumericResultField(task.result, [
    'tiles_per_sec',
    'items_per_sec',
    'rate_per_sec',
  ]);

  if (task.status === 'PENDING') {
    return {
      elapsedLabel,
      rateLabel: 'Queued',
      etaLabel: 'Waiting for worker',
    };
  }

  if (task.status === 'RUNNING') {
    let rateLabel = 'Warming up';
    if (explicitTilesRate !== null) {
      rateLabel = `${explicitTilesRate >= 10 ? Math.round(explicitTilesRate).toLocaleString() : explicitTilesRate.toFixed(1)} tiles/s`;
    } else if (elapsedSecs !== null && elapsedSecs >= 1 && pct > 0) {
      const pctPerSec = pct / elapsedSecs;
      rateLabel =
        pctPerSec >= 0.1
          ? `${pctPerSec.toFixed(1)}%/s`
          : `${(pctPerSec * 60).toFixed(1)}%/min`;
    }

    let etaLabel = `Elapsed ${elapsedLabel}`;
    if (elapsedSecs !== null && elapsedSecs >= 1 && pct > 0 && pct < 100) {
      const remainingSecs = ((100 - pct) / pct) * elapsedSecs;
      etaLabel = `ETA ~${formatCompactDuration(remainingSecs)}`;
    } else if (pct >= 100) {
      etaLabel = 'Finalizing';
    }

    return { elapsedLabel, rateLabel, etaLabel };
  }

  const finalRate =
    explicitTilesRate !== null
      ? `${Math.round(explicitTilesRate).toLocaleString()} tiles/s`
      : task.status === 'SUCCEEDED'
        ? '100% done'
        : task.status === 'FAILED'
          ? 'Halted'
          : 'Aborted';

  const finalEta =
    task.status === 'SUCCEEDED'
      ? `Done in ${elapsedLabel}`
      : task.status === 'FAILED'
        ? `Failed at ${elapsedLabel}`
        : `Stopped at ${elapsedLabel}`;

  return {
    elapsedLabel,
    rateLabel: finalRate,
    etaLabel: finalEta,
  };
}

function classifyLogLineClass(line: string): string {
  const upper = line.toUpperCase();
  if (upper.includes('ERROR') || upper.includes('FATAL') || upper.includes('FAILED')) {
    return 'text-status-err';
  }
  if (upper.includes('WARN') || upper.includes('CANCEL')) {
    return 'text-status-warn';
  }
  if (upper.includes('SUCCEEDED') || upper.includes('COMPLETED') || upper.includes('DONE')) {
    return 'text-status-ok';
  }
  if (upper.includes('SEED') || upper.includes('TILE') || upper.includes('PROGRESS')) {
    return 'text-accent';
  }
  return 'text-text-secondary';
}

export function TasksPage() {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [statusFilter, setStatusFilter] = useState<'ALL' | TaskStatus>('ALL');
  const [search, setSearch] = useState('');
  const [viewMode, setViewMode] = useState<'cards' | 'table'>('cards');
  const [pollingPaused, setPollingPaused] = useState(false);
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(null);
  const [cancellingId, setCancellingId] = useState<string | null>(null);
  const [logFilter, setLogFilter] = useState('');
  const [autoScrollLogs, setAutoScrollLogs] = useState(true);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const logViewportRef = useRef<HTMLDivElement>(null);

  const tasksQuery = useQuery({
    queryKey: queryKeys.tasks(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.tasks.list({ page_size: 200 }),
    refetchInterval: (q) => {
      if (pollingPaused) return false;
      const items = q.state.data?.items ?? [];
      const hasActive = items.some((t) => t.status === 'RUNNING' || t.status === 'PENDING');
      return hasActive ? 2500 : 12000;
    },
    retry: false,
  });

  const tasks = tasksQuery.data?.items ?? [];
  const selectedTask = useMemo(
    () => tasks.find((t) => t.id === selectedTaskId) ?? tasks[0] ?? null,
    [tasks, selectedTaskId],
  );

  const isSelectedActive =
    selectedTask?.status === 'RUNNING' || selectedTask?.status === 'PENDING';

  const taskLogsQuery = useQuery({
    queryKey: ['instance', activeInstanceId, 'tasks', selectedTask?.id ?? '', 'logs'],
    queryFn: () => apiClient.tasks.logs(selectedTask!.id),
    enabled: Boolean(selectedTask?.id),
    refetchInterval: !pollingPaused && isSelectedActive ? 2000 : false,
    retry: false,
  });

  const cancelMutation = useMutation({
    mutationFn: (id: string) => apiClient.tasks.cancel(id),
    onMutate: (id) => {
      setCancellingId(id);
    },
    onSuccess: (task) => {
      toast.warning('Cancellation requested', task.title);
      void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tasks'] });
    },
    onSettled: () => {
      setCancellingId(null);
    },
  });

  const counts = useMemo(() => {
    let running = 0;
    let pending = 0;
    let succeeded = 0;
    let failed = 0;
    let cancelled = 0;
    let runningProgressSum = 0;
    for (const t of tasks) {
      if (t.status === 'RUNNING') {
        running++;
        runningProgressSum += Math.max(0, Math.min(100, t.progress));
      } else if (t.status === 'PENDING') {
        pending++;
      } else if (t.status === 'SUCCEEDED') {
        succeeded++;
      } else if (t.status === 'FAILED') {
        failed++;
      } else if (t.status === 'CANCELLED') {
        cancelled++;
      }
    }
    const avgRunningProgress = running > 0 ? Math.round(runningProgressSum / running) : null;
    return { running, pending, succeeded, failed, cancelled, avgRunningProgress };
  }, [tasks]);

  // Smooth 1s telemetry clock only while active tasks are running
  useEffect(() => {
    if (counts.running === 0 && counts.pending === 0) return;
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [counts.running, counts.pending]);

  const filteredTasks = useMemo(() => {
    const q = search.trim().toLowerCase();
    return tasks.filter((t) => {
      if (statusFilter !== 'ALL' && t.status !== statusFilter) return false;
      if (!q) return true;
      return (
        t.title.toLowerCase().includes(q) ||
        t.kind.toLowerCase().includes(q) ||
        t.id.toLowerCase().includes(q) ||
        (t.message ?? '').toLowerCase().includes(q)
      );
    });
  }, [tasks, statusFilter, search]);

  const logs = taskLogsQuery.data ?? [];

  const filteredLogs = useMemo(() => {
    const q = logFilter.trim().toLowerCase();
    if (!q) return logs.map((line, idx) => ({ line, lineNo: idx + 1 }));
    return logs
      .map((line, idx) => ({ line, lineNo: idx + 1 }))
      .filter((entry) => entry.line.toLowerCase().includes(q));
  }, [logs, logFilter]);

  // Auto-scroll streaming log viewport to bottom when new lines arrive
  useEffect(() => {
    if (!autoScrollLogs) return;
    const el = logViewportRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [filteredLogs.length, selectedTask?.id, autoScrollLogs]);

  const selectedTelemetry = useMemo(
    () => (selectedTask ? computeTaskTelemetry(selectedTask, nowMs) : null),
    [selectedTask, nowMs],
  );

  const columns = useMemo<ColumnDef<BackgroundTask, unknown>[]>(
    () => [
      {
        accessorKey: 'title',
        header: 'Task',
        cell: ({ row }) => (
          <div className="min-w-0 py-0.5">
            <div className="font-medium text-text-primary truncate">{row.original.title}</div>
            <div className="flex items-center gap-1.5 text-[10px] text-text-muted mt-0.5">
              <Badge variant="outline" className="text-[10px] py-0 font-mono">
                {row.original.kind}
              </Badge>
              <span className="font-mono text-text-secondary">#{row.original.id.slice(0, 8)}</span>
            </div>
          </div>
        ),
      },
      {
        accessorKey: 'status',
        header: 'Status',
        cell: ({ row }) => taskStatusBadge(row.original.status),
      },
      {
        accessorKey: 'progress',
        header: 'Progress & Rate',
        cell: ({ row }) => {
          const pct = Math.max(0, Math.min(100, Math.round(row.original.progress)));
          const telemetry = computeTaskTelemetry(row.original, nowMs);
          return (
            <div className="min-w-[165px] space-y-1">
              <div className="flex items-center gap-2">
                <div className="h-2 flex-1 rounded-full bg-bg-active overflow-hidden">
                  <div
                    style={{ width: `${pct}%` }}
                    className={cn(
                      'h-full rounded-full transition-all duration-300',
                      progressBarClass(row.original.status),
                    )}
                  />
                </div>
                <span className="font-mono text-[11px] font-semibold text-text-primary tabular-nums w-9 text-right">
                  {pct}%
                </span>
              </div>
              <div className="flex items-center justify-between text-[10px] text-text-muted font-mono tabular-nums">
                <span>{telemetry.rateLabel}</span>
                <span>{telemetry.etaLabel}</span>
              </div>
            </div>
          );
        },
      },
      {
        accessorKey: 'created_at',
        header: 'Created',
        cell: ({ row }) => (
          <span className="text-[11px] text-text-muted font-mono tabular-nums">
            {formatTimestamp(row.original.created_at)}
          </span>
        ),
      },
      {
        id: 'actions',
        header: 'Control',
        enableSorting: false,
        cell: ({ row }) => {
          const canCancel = row.original.status === 'RUNNING' || row.original.status === 'PENDING';
          return canCancel ? (
            <Button
              size="xs"
              variant="destructive"
              loading={cancelMutation.isPending && cancellingId === row.original.id}
              leftIcon={<StopCircle className="h-3 w-3" />}
              onClick={(e) => {
                e.stopPropagation();
                cancelMutation.mutate(row.original.id);
              }}
            >
              Cancel
            </Button>
          ) : (
            <span className="text-[11px] text-text-muted">Archived</span>
          );
        },
      },
    ],
    [cancelMutation, cancellingId, nowMs],
  );

  const statusCountMap: Record<'ALL' | TaskStatus, number> = {
    ALL: tasks.length,
    RUNNING: counts.running,
    PENDING: counts.pending,
    SUCCEEDED: counts.succeeded,
    FAILED: counts.failed,
    CANCELLED: counts.cancelled,
  };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="Background Task Queue"
        subtitle="Monitor real-time tile seeding/truncating, spatial imports, OGC API Processes, and migration jobs with streaming logs."
        icon={<ListChecks className="h-4 w-4" />}
        badge={
          <div className="flex items-center gap-1.5 flex-wrap">
            <Badge variant="info" dot>
              {counts.running} running
            </Badge>
            <Badge variant="warning" dot>
              {counts.pending} pending
            </Badge>
            <Badge variant="success">{counts.succeeded} ok</Badge>
            {counts.failed > 0 && (
              <Badge variant="destructive" dot>
                {counts.failed} failed
              </Badge>
            )}
          </div>
        }
        actions={
          <>
            <Button
              size="sm"
              variant="outline"
              leftIcon={<Grid2x2 className="h-3.5 w-3.5" />}
              onClick={() => navigate('/tile-cache')}
            >
              Tile Cache
            </Button>
            <Button
              size="sm"
              variant={pollingPaused ? 'warning' : 'subtle'}
              leftIcon={
                pollingPaused ? (
                  <Play className="h-3.5 w-3.5" />
                ) : (
                  <Pause className="h-3.5 w-3.5" />
                )
              }
              onClick={() => setPollingPaused((p) => !p)}
            >
              {pollingPaused ? 'Paused' : 'Live Sync'}
            </Button>
            <RefreshButton
              loading={tasksQuery.isFetching}
              onClick={() => void tasksQuery.refetch()}
            />
          </>
        }
      />

      {/* Top 4-Column Queue KPI Bar */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-3 border-b border-border-subtle bg-bg-panel/40 px-4 py-3 shrink-0">
        <StatCard
          tone="accent"
          label="Running Workers"
          value={counts.running}
          sublabel={
            counts.avgRunningProgress !== null
              ? `Avg progress ${counts.avgRunningProgress}% · 2.5s live poll`
              : 'No active jobs in progress'
          }
          icon={<Activity className="h-4 w-4" />}
        />
        <StatCard
          tone="warn"
          label="Queued / Pending"
          value={counts.pending}
          sublabel={
            counts.pending > 0 ? 'Waiting for available worker slots' : 'Queue backlog clear'
          }
          icon={<Clock className="h-4 w-4" />}
        />
        <StatCard
          tone="ok"
          label="Succeeded Jobs"
          value={counts.succeeded}
          sublabel={
            tasks.length > 0
              ? `${Math.round((counts.succeeded / tasks.length) * 100)}% completion rate`
              : 'Historical executions'
          }
          icon={<CheckCircle2 className="h-4 w-4" />}
        />
        <StatCard
          tone={counts.failed > 0 ? 'err' : 'sync'}
          label="Failed / Cancelled"
          value={`${counts.failed} / ${counts.cancelled}`}
          sublabel={`${tasks.length} total tasks tracked`}
          icon={<Gauge className="h-4 w-4" />}
        />
      </div>

      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="vertical"
          primary="second"
          defaultSize={285}
          minSize={180}
          maxSize={520}
          first={
            <div className="flex h-full flex-col gap-3 p-4 overflow-hidden">
              {/* Filter & View Switcher Toolbar */}
              <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
                <div className="flex items-center gap-2 flex-wrap">
                  <div className="w-64 sm:w-72">
                    <Input
                      inputSize="sm"
                      leftIcon={<Search className="h-3.5 w-3.5" />}
                      placeholder="Search tasks by title, kind, or ID..."
                      value={search}
                      clearable
                      onClear={() => setSearch('')}
                      onChange={(e) => setSearch(e.target.value)}
                    />
                  </div>
                  <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-0.5 flex-wrap">
                    {STATUS_FILTERS.map((st) => (
                      <Button
                        key={st}
                        size="xs"
                        variant={statusFilter === st ? 'primary' : 'ghost'}
                        onClick={() => setStatusFilter(st)}
                      >
                        <span>{st}</span>
                        <span
                          className={cn(
                            'font-mono text-[10px] tabular-nums',
                            statusFilter === st ? 'opacity-90' : 'text-text-muted',
                          )}
                        >
                          {statusCountMap[st]}
                        </span>
                      </Button>
                    ))}
                  </div>
                </div>

                <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                  <Button
                    size="xs"
                    variant={viewMode === 'cards' ? 'primary' : 'ghost'}
                    leftIcon={<LayoutGrid className="h-3 w-3" />}
                    onClick={() => setViewMode('cards')}
                  >
                    Cards
                  </Button>
                  <Button
                    size="xs"
                    variant={viewMode === 'table' ? 'primary' : 'ghost'}
                    leftIcon={<List className="h-3 w-3" />}
                    onClick={() => setViewMode('table')}
                  >
                    Table
                  </Button>
                </div>
              </div>

              {/* Live Task Cards Grid OR Compact DataTable */}
              {viewMode === 'cards' ? (
                <div className="flex-1 overflow-auto pr-0.5">
                  {tasksQuery.isLoading && tasks.length === 0 ? (
                    <div className="flex h-40 items-center justify-center gap-2 text-xs text-text-muted">
                      <Loader2 className="h-4 w-4 animate-spin text-accent" />
                      <span>Loading background tasks...</span>
                    </div>
                  ) : filteredTasks.length === 0 ? (
                    <div className="flex h-44 flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-border-default bg-bg-surface/60 text-center p-6">
                      <ListChecks className="h-7 w-7 text-text-muted" />
                      <div className="text-xs font-medium text-text-primary">
                        No matching background tasks
                      </div>
                      <p className="text-[11px] text-text-muted max-w-sm">
                        Launch a Tile Cache seed/truncate job or adjust your status filter to inspect
                        executions here.
                      </p>
                      <Button
                        size="xs"
                        variant="subtle"
                        leftIcon={<Grid2x2 className="h-3 w-3" />}
                        onClick={() => navigate('/tile-cache')}
                      >
                        Go to Tile Cache Seeder
                      </Button>
                    </div>
                  ) : (
                    <div className="grid grid-cols-1 lg:grid-cols-2 2xl:grid-cols-3 gap-3 pb-1">
                      {filteredTasks.map((task) => {
                        const isSelected = selectedTask?.id === task.id;
                        const pct = Math.max(0, Math.min(100, Math.round(task.progress)));
                        const canCancel = task.status === 'RUNNING' || task.status === 'PENDING';
                        const telemetry = computeTaskTelemetry(task, nowMs);

                        return (
                          <div
                            key={task.id}
                            role="button"
                            tabIndex={0}
                            onClick={() => setSelectedTaskId(task.id)}
                            onKeyDown={(e) => {
                              if (e.key === 'Enter' || e.key === ' ') {
                                e.preventDefault();
                                setSelectedTaskId(task.id);
                              }
                            }}
                            className={cn(
                              'rounded-xl border p-3.5 transition-all cursor-pointer flex flex-col gap-2.5 text-left',
                              'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
                              isSelected
                                ? 'border-accent bg-accent-soft/15 ring-1 ring-accent/25 shadow-xs'
                                : 'border-border-subtle bg-bg-surface hover:border-border-strong hover:bg-bg-hover/40',
                            )}
                          >
                            {/* Top Row: Status Pill + Kind + Mono ID + Cancel */}
                            <div className="flex items-center justify-between gap-2">
                              <div className="flex items-center gap-1.5 min-w-0 flex-wrap">
                                {taskStatusBadge(task.status)}
                                <Badge variant="outline" className="font-mono text-[10px]">
                                  {task.kind}
                                </Badge>
                              </div>

                              <div
                                className="flex items-center gap-1 shrink-0"
                                onClick={(e) => e.stopPropagation()}
                              >
                                <span
                                  title={task.id}
                                  className="inline-flex items-center rounded-md border border-border-subtle bg-bg-panel px-1.5 py-0.5 font-mono text-[10px] text-text-secondary tabular-nums"
                                >
                                  #{task.id.slice(0, 8)}
                                </span>
                                <CopyInlineButton value={task.id} size="icon-sm" label="Task ID" />
                                {canCancel && (
                                  <Button
                                    size="xs"
                                    variant="destructive"
                                    loading={cancelMutation.isPending && cancellingId === task.id}
                                    leftIcon={<StopCircle className="h-3 w-3" />}
                                    onClick={() => cancelMutation.mutate(task.id)}
                                  >
                                    Cancel
                                  </Button>
                                )}
                              </div>
                            </div>

                            {/* Title & Live Status Message */}
                            <div className="min-w-0 space-y-1">
                              <div className="text-[13px] font-semibold text-text-primary truncate">
                                {task.title}
                              </div>
                              {task.error ? (
                                <div className="rounded-md border border-status-err/35 bg-status-err-soft px-2 py-1 font-mono text-[11px] text-status-err truncate">
                                  {task.error}
                                </div>
                              ) : (
                                <p className="text-[11px] text-text-muted truncate">
                                  {task.message || 'Streaming execution state from worker pool'}
                                </p>
                              )}
                            </div>

                            {/* Refined Gradient / Solid Progress Bar & Rate/ETA */}
                            <div className="space-y-1.5">
                              <div className="flex items-center justify-between text-[11px]">
                                <span className="inline-flex items-center gap-1 text-text-secondary font-mono tabular-nums">
                                  <Gauge className="h-3 w-3 text-accent" />
                                  {telemetry.rateLabel}
                                </span>
                                <span className="inline-flex items-center gap-2 font-mono tabular-nums">
                                  <span className="text-text-muted inline-flex items-center gap-1">
                                    <Timer className="h-3 w-3" />
                                    {telemetry.etaLabel}
                                  </span>
                                  <strong className="text-text-primary font-semibold">
                                    {pct}%
                                  </strong>
                                </span>
                              </div>
                              <div className="h-2 w-full rounded-full bg-bg-active overflow-hidden">
                                <div
                                  style={{ width: `${pct}%` }}
                                  className={cn(
                                    'h-full rounded-full transition-all duration-300',
                                    progressBarClass(task.status),
                                  )}
                                />
                              </div>
                            </div>

                            {/* Card Footer */}
                            <div className="flex items-center justify-between gap-2 pt-1 border-t border-border-subtle/70 text-[10px] text-text-muted">
                              <span className="font-mono tabular-nums">
                                {formatTimestamp(task.created_at)}
                              </span>
                              <span className="truncate">
                                {task.created_by ? `by ${task.created_by}` : 'Click to inspect logs'}
                              </span>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              ) : (
                <div className="flex-1 overflow-hidden">
                  <DataTable
                    data={filteredTasks}
                    columns={columns}
                    loading={tasksQuery.isLoading}
                    rowHeight={46}
                    selectedRowId={selectedTask?.id}
                    getRowId={(r) => r.id}
                    onRowClick={(t) => setSelectedTaskId(t.id)}
                    emptyMessage="No background tasks recorded."
                  />
                </div>
              )}
            </div>
          }
          second={
            <div className="flex h-full flex-col bg-bg-panel border-t border-border-subtle overflow-hidden">
              {/* Log Console Header */}
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2 shrink-0">
                <div className="flex items-center gap-2 min-w-0">
                  <div className="h-6 w-6 rounded-md bg-accent-soft text-accent flex items-center justify-center shrink-0">
                    <Terminal className="h-3.5 w-3.5" />
                  </div>
                  <span className="text-xs font-semibold text-text-primary truncate">
                    {selectedTask
                      ? `Streaming Console · ${selectedTask.title}`
                      : 'Select a Task to Stream Logs'}
                  </span>
                  {selectedTask && taskStatusBadge(selectedTask.status)}
                  {selectedTask && (
                    <Badge
                      variant={isSelectedActive && !pollingPaused ? 'sync' : 'outline'}
                      dot={isSelectedActive && !pollingPaused}
                      className="font-mono text-[10px]"
                    >
                      {isSelectedActive && !pollingPaused ? 'LIVE 2s' : `${logs.length} lines`}
                    </Badge>
                  )}
                </div>

                {selectedTask && (
                  <div className="flex items-center gap-1.5 flex-wrap">
                    <div className="w-44">
                      <Input
                        inputSize="sm"
                        leftIcon={<Search className="h-3 w-3" />}
                        placeholder="Filter logs..."
                        value={logFilter}
                        clearable
                        onClear={() => setLogFilter('')}
                        onChange={(e) => setLogFilter(e.target.value)}
                      />
                    </div>
                    <Button
                      size="xs"
                      variant={autoScrollLogs ? 'subtle' : 'ghost'}
                      leftIcon={<ArrowDownToLine className="h-3 w-3" />}
                      onClick={() => setAutoScrollLogs((v) => !v)}
                    >
                      Follow
                    </Button>
                    <CopyInlineButton value={logs.join('\n')} label="Copy Logs" />
                    <RefreshButton
                      loading={taskLogsQuery.isFetching}
                      label="Refresh"
                      onClick={() => void taskLogsQuery.refetch()}
                    />
                    {isSelectedActive && (
                      <Button
                        size="xs"
                        variant="destructive"
                        loading={cancelMutation.isPending && cancellingId === selectedTask.id}
                        leftIcon={<StopCircle className="h-3 w-3" />}
                        onClick={() => cancelMutation.mutate(selectedTask.id)}
                      >
                        Cancel
                      </Button>
                    )}
                  </div>
                )}
              </div>

              {/* Adaptive .gs-code-surface Log Viewport + Metadata Card */}
              <div className="flex-1 overflow-hidden p-3 grid grid-cols-1 lg:grid-cols-12 gap-3">
                <div
                  ref={logViewportRef}
                  className="lg:col-span-8 xl:col-span-9 gs-code-surface flex flex-col rounded-xl border border-border-subtle p-3 font-mono text-[11px] overflow-auto"
                >
                  {!selectedTask ? (
                    <span className="text-text-muted font-sans text-xs">
                      Click any task card or row above to inspect its streaming execution logs.
                    </span>
                  ) : filteredLogs.length === 0 ? (
                    <span className="text-text-muted">
                      {logFilter.trim()
                        ? `No log lines match "${logFilter}".`
                        : selectedTask.message || 'No log lines emitted yet.'}
                    </span>
                  ) : (
                    filteredLogs.map(({ line, lineNo }) => (
                      <div
                        key={lineNo}
                        className={cn(
                          'flex items-start gap-2.5 leading-relaxed py-0.5 rounded px-1 hover:bg-bg-hover/40 break-all',
                          classifyLogLineClass(line),
                        )}
                      >
                        <span className="text-text-subtle select-none w-8 text-right shrink-0 tabular-nums">
                          {String(lineNo).padStart(3, '0')}
                        </span>
                        <span className="flex-1">{line}</span>
                      </div>
                    ))
                  )}
                </div>

                <Card className="lg:col-span-4 xl:col-span-3 flex flex-col overflow-hidden">
                  <CardHeader className="py-2 shrink-0">
                    <CardTitle className="text-xs">Task Metadata &amp; Result</CardTitle>
                    {selectedTask && (
                      <span className="font-mono text-[10px] text-accent">
                        {Math.round(selectedTask.progress)}%
                      </span>
                    )}
                  </CardHeader>
                  <CardContent className="p-3 text-xs space-y-2.5 overflow-auto flex-1">
                    {selectedTask ? (
                      <>
                        <div className="space-y-1.5 text-[11px]">
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted shrink-0">Task ID</span>
                            <div className="flex items-center gap-1 min-w-0">
                              <code className="font-mono text-text-primary truncate">
                                {selectedTask.id}
                              </code>
                              <CopyInlineButton
                                value={selectedTask.id}
                                size="icon-sm"
                                label="Task ID"
                              />
                            </div>
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted">Rate / ETA</span>
                            <span className="font-mono text-text-primary tabular-nums truncate">
                              {selectedTelemetry
                                ? `${selectedTelemetry.rateLabel} · ${selectedTelemetry.etaLabel}`
                                : '—'}
                            </span>
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted">Started</span>
                            <span className="font-mono text-text-secondary tabular-nums">
                              {formatTimestamp(selectedTask.started_at)}
                            </span>
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted">Finished</span>
                            <span className="font-mono text-text-secondary tabular-nums">
                              {formatTimestamp(selectedTask.finished_at)}
                            </span>
                          </div>
                        </div>

                        {selectedTask.error && (
                          <div className="rounded-lg border border-status-err/35 bg-status-err-soft p-2.5 font-mono text-[11px] text-status-err break-words">
                            {selectedTask.error}
                          </div>
                        )}

                        {selectedTask.result && (
                          <pre className="gs-code-surface rounded-lg border border-border-subtle p-2.5 font-mono text-[10px] text-text-secondary overflow-auto max-h-36">
                            {JSON.stringify(selectedTask.result, null, 2)}
                          </pre>
                        )}
                      </>
                    ) : (
                      <span className="text-text-muted">—</span>
                    )}
                  </CardContent>
                </Card>
              </div>
            </div>
          }
        />
      </div>
    </div>
  );
}
