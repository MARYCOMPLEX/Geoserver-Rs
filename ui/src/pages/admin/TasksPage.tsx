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
import { useStudioTr } from '@/pages/studio/studioUtils';

type TrFn = (en: string, zh: string) => string;

const STATUS_FILTERS: ReadonlyArray<'ALL' | TaskStatus> = [
  'ALL',
  'RUNNING',
  'PENDING',
  'SUCCEEDED',
  'FAILED',
  'CANCELLED',
];

function statusFilterLabel(status: 'ALL' | TaskStatus, tr: TrFn): string {
  switch (status) {
    case 'ALL':
      return tr('All', '全部');
    case 'RUNNING':
      return tr('Running', '运行中');
    case 'PENDING':
      return tr('Pending', '排队中');
    case 'SUCCEEDED':
      return tr('Succeeded', '已成功');
    case 'FAILED':
      return tr('Failed', '已失败');
    case 'CANCELLED':
      return tr('Cancelled', '已取消');
  }
}

function taskStatusBadge(status: TaskStatus, tr: TrFn) {
  switch (status) {
    case 'RUNNING':
      return (
        <Badge variant="info" dot>
          <Loader2 className="h-3 w-3 animate-spin" />
          {tr('Running', '运行中')}
        </Badge>
      );
    case 'PENDING':
      return (
        <Badge variant="warning" dot>
          <Clock className="h-3 w-3" />
          {tr('Pending', '排队中')}
        </Badge>
      );
    case 'SUCCEEDED':
      return (
        <Badge variant="success" dot>
          <CheckCircle2 className="h-3 w-3" />
          {tr('Succeeded', '已成功')}
        </Badge>
      );
    case 'FAILED':
      return (
        <Badge variant="destructive" dot>
          <XCircle className="h-3 w-3" />
          {tr('Failed', '已失败')}
        </Badge>
      );
    case 'CANCELLED':
      return (
        <Badge variant="secondary">
          <StopCircle className="h-3 w-3" />
          {tr('Cancelled', '已取消')}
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

function computeTaskTelemetry(task: BackgroundTask, nowMs: number, tr: TrFn): TaskTelemetry {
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
      rateLabel: tr('Queued', '排队中'),
      etaLabel: tr('Waiting for worker', '等待工作线程'),
    };
  }

  if (task.status === 'RUNNING') {
    let rateLabel = tr('Warming up', '预热中');
    if (explicitTilesRate !== null) {
      rateLabel = `${explicitTilesRate >= 10 ? Math.round(explicitTilesRate).toLocaleString() : explicitTilesRate.toFixed(1)} ${tr('tiles/s', '瓦片/秒')}`;
    } else if (elapsedSecs !== null && elapsedSecs >= 1 && pct > 0) {
      const pctPerSec = pct / elapsedSecs;
      rateLabel =
        pctPerSec >= 0.1
          ? `${pctPerSec.toFixed(1)}%/s`
          : `${(pctPerSec * 60).toFixed(1)}%/min`;
    }

    let etaLabel = tr(`Elapsed ${elapsedLabel}`, `已耗时 ${elapsedLabel}`);
    if (elapsedSecs !== null && elapsedSecs >= 1 && pct > 0 && pct < 100) {
      const remainingSecs = ((100 - pct) / pct) * elapsedSecs;
      etaLabel = tr(
        `ETA ~${formatCompactDuration(remainingSecs)}`,
        `预计剩余 ~${formatCompactDuration(remainingSecs)}`,
      );
    } else if (pct >= 100) {
      etaLabel = tr('Finalizing', '收尾中');
    }

    return { elapsedLabel, rateLabel, etaLabel };
  }

  const finalRate =
    explicitTilesRate !== null
      ? `${Math.round(explicitTilesRate).toLocaleString()} ${tr('tiles/s', '瓦片/秒')}`
      : task.status === 'SUCCEEDED'
        ? tr('100% done', '已完成 100%')
        : task.status === 'FAILED'
          ? tr('Halted', '已中止')
          : tr('Aborted', '已取消');

  const finalEta =
    task.status === 'SUCCEEDED'
      ? tr(`Done in ${elapsedLabel}`, `耗时 ${elapsedLabel}`)
      : task.status === 'FAILED'
        ? tr(`Failed at ${elapsedLabel}`, `失败于 ${elapsedLabel}`)
        : tr(`Stopped at ${elapsedLabel}`, `终止于 ${elapsedLabel}`);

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
  const tr = useStudioTr();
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
      toast.warning(tr('Cancellation requested', '已请求取消任务'), task.title);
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
    () => (selectedTask ? computeTaskTelemetry(selectedTask, nowMs, tr) : null),
    [selectedTask, nowMs, tr],
  );

  const columns = useMemo<ColumnDef<BackgroundTask, unknown>[]>(
    () => [
      {
        accessorKey: 'title',
        header: tr('Task Name', '任务名称'),
        cell: ({ row }) => (
          <div className="min-w-0 py-0.5">
            <div className="font-medium text-sm text-text-primary truncate">{row.original.title}</div>
            <div className="flex items-center gap-2 text-xs text-text-muted mt-0.5">
              <Badge variant="outline" className="font-mono">
                {row.original.kind}
              </Badge>
              <span className="font-mono text-text-secondary">#{row.original.id.slice(0, 8)}</span>
            </div>
          </div>
        ),
      },
      {
        accessorKey: 'status',
        header: tr('Status', '状态'),
        cell: ({ row }) => taskStatusBadge(row.original.status, tr),
      },
      {
        accessorKey: 'progress',
        header: tr('Progress & Rate', '进度与速率'),
        cell: ({ row }) => {
          const pct = Math.max(0, Math.min(100, Math.round(row.original.progress)));
          const telemetry = computeTaskTelemetry(row.original, nowMs, tr);
          return (
            <div className="min-w-[180px] space-y-1.5">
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
                <span className="font-mono text-xs font-semibold text-text-primary tabular-nums w-10 text-right">
                  {pct}%
                </span>
              </div>
              <div className="flex items-center justify-between text-xs text-text-muted font-mono tabular-nums">
                <span>{telemetry.rateLabel}</span>
                <span>{telemetry.etaLabel}</span>
              </div>
            </div>
          );
        },
      },
      {
        accessorKey: 'created_at',
        header: tr('Created', '创建时间'),
        cell: ({ row }) => (
          <span className="text-xs text-text-muted font-mono tabular-nums">
            {formatTimestamp(row.original.created_at)}
          </span>
        ),
      },
      {
        id: 'actions',
        header: tr('Actions', '控制'),
        enableSorting: false,
        cell: ({ row }) => {
          const canCancel = row.original.status === 'RUNNING' || row.original.status === 'PENDING';
          return canCancel ? (
            <Button
              size="xs"
              variant="destructive"
              loading={cancelMutation.isPending && cancellingId === row.original.id}
              leftIcon={<StopCircle className="h-3.5 w-3.5" />}
              onClick={(e) => {
                e.stopPropagation();
                cancelMutation.mutate(row.original.id);
              }}
            >
              {tr('Cancel', '取消任务')}
            </Button>
          ) : (
            <span className="text-xs text-text-muted">{tr('Archived', '已归档')}</span>
          );
        },
      },
    ],
    [cancelMutation, cancellingId, nowMs, tr],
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
        title={tr('Background Tasks & Live Logs', '后台任务队列与实时日志')}
        subtitle={tr(
          'Monitor tile seeding/truncation, spatial imports, OGC async jobs, and migrations with instant cancellation and live log streaming.',
          '实时监控瓦片切图/清理、空间数据导入、OGC 异步处理与数据迁移任务进度，支持随时终止与在线查看流式日志。',
        )}
        icon={<ListChecks className="h-5 w-5" />}
        badge={
          <div className="flex items-center gap-1.5 flex-wrap">
            <Badge variant="info" dot>
              {tr('Running', '运行中')} {counts.running}
            </Badge>
            <Badge variant="warning" dot>
              {tr('Pending', '排队')} {counts.pending}
            </Badge>
            <Badge variant="success">
              {tr('Succeeded', '成功')} {counts.succeeded}
            </Badge>
            {counts.failed > 0 && (
              <Badge variant="destructive" dot>
                {tr('Failed', '失败')} {counts.failed}
              </Badge>
            )}
          </div>
        }
        actions={
          <>
            <Button
              size="md"
              variant="outline"
              leftIcon={<Grid2x2 className="h-4 w-4" />}
              onClick={() => navigate('/tile-cache')}
            >
              {tr('Tile Cache', '瓦片切图中心')}
            </Button>
            <Button
              size="md"
              variant={pollingPaused ? 'warning' : 'subtle'}
              leftIcon={
                pollingPaused ? (
                  <Play className="h-4 w-4" />
                ) : (
                  <Pause className="h-4 w-4" />
                )
              }
              onClick={() => setPollingPaused((p) => !p)}
            >
              {pollingPaused ? tr('Polling Paused', '已暂停刷新') : tr('Live Polling', '实时轮询中')}
            </Button>
            <RefreshButton
              loading={tasksQuery.isFetching}
              onClick={() => void tasksQuery.refetch()}
              label={tr('Refresh', '刷新')}
            />
          </>
        }
      />

      {/* Top 4-Column Queue KPI Bar */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-5 border-b border-border-subtle bg-bg-panel/40 px-6 py-4 shrink-0">
        <StatCard
          tone="accent"
          label={tr('Running Tasks', '执行中任务')}
          value={counts.running}
          sublabel={
            counts.avgRunningProgress !== null
              ? tr(
                  `Avg progress ${counts.avgRunningProgress}% · 2.5s poll`,
                  `平均进度 ${counts.avgRunningProgress}% · 每 2.5 秒刷新`,
                )
              : tr('No active background tasks', '当前无执行中的后台任务')
          }
          icon={<Activity className="h-5 w-5" />}
        />
        <StatCard
          tone="warn"
          label={tr('Pending Queue', '排队等待中')}
          value={counts.pending}
          sublabel={
            counts.pending > 0
              ? tr('Waiting for available worker threads', '等待空闲工作线程调度执行')
              : tr('Queue clear, no backlog', '任务队列畅通无积压')
          }
          icon={<Clock className="h-5 w-5" />}
        />
        <StatCard
          tone="ok"
          label={tr('Succeeded', '成功完成')}
          value={counts.succeeded}
          sublabel={
            tasks.length > 0
              ? tr(
                  `Success rate ${Math.round((counts.succeeded / tasks.length) * 100)}%`,
                  `总成功率 ${Math.round((counts.succeeded / tasks.length) * 100)}%`,
                )
              : tr('Completed task history', '历史成功任务统计')
          }
          icon={<CheckCircle2 className="h-5 w-5" />}
        />
        <StatCard
          tone={counts.failed > 0 ? 'err' : 'sync'}
          label={tr('Failed / Cancelled', '失败 / 已取消')}
          value={`${counts.failed} / ${counts.cancelled}`}
          sublabel={tr(`${tasks.length} total tasks recorded`, `共记录 ${tasks.length} 条任务`)}
          icon={<Gauge className="h-5 w-5" />}
        />
      </div>

      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="vertical"
          primary="second"
          defaultSize={300}
          minSize={190}
          maxSize={520}
          first={
            <div className="flex h-full flex-col gap-4 p-6 overflow-hidden">
              {/* Filter & View Switcher Toolbar */}
              <div className="flex flex-wrap items-center justify-between gap-3 shrink-0">
                <div className="flex items-center gap-3 flex-wrap">
                  <div className="w-72">
                    <Input
                      leftIcon={<Search className="h-4 w-4" />}
                      placeholder={tr('Search task title, kind, or ID...', '搜索任务标题、类型或 ID...')}
                      value={search}
                      clearable
                      onClear={() => setSearch('')}
                      onChange={(e) => setSearch(e.target.value)}
                    />
                  </div>
                  <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-1 flex-wrap">
                    {STATUS_FILTERS.map((st) => (
                      <Button
                        key={st}
                        size="xs"
                        variant={statusFilter === st ? 'primary' : 'ghost'}
                        onClick={() => setStatusFilter(st)}
                      >
                        <span>{statusFilterLabel(st, tr)}</span>
                        <span
                          className={cn(
                            'font-mono text-xs tabular-nums',
                            statusFilter === st ? 'opacity-90' : 'text-text-muted',
                          )}
                        >
                          {statusCountMap[st]}
                        </span>
                      </Button>
                    ))}
                  </div>
                </div>

                <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-1">
                  <Button
                    size="xs"
                    variant={viewMode === 'cards' ? 'primary' : 'ghost'}
                    leftIcon={<LayoutGrid className="h-3.5 w-3.5" />}
                    onClick={() => setViewMode('cards')}
                  >
                    {tr('Cards', '卡片')}
                  </Button>
                  <Button
                    size="xs"
                    variant={viewMode === 'table' ? 'primary' : 'ghost'}
                    leftIcon={<List className="h-3.5 w-3.5" />}
                    onClick={() => setViewMode('table')}
                  >
                    {tr('Table', '表格')}
                  </Button>
                </div>
              </div>

              {/* Live Task Cards Grid OR Compact DataTable */}
              {viewMode === 'cards' ? (
                <div className="flex-1 overflow-auto pr-0.5">
                  {tasksQuery.isLoading && tasks.length === 0 ? (
                    <div className="flex h-44 items-center justify-center gap-2.5 text-sm text-text-muted">
                      <Loader2 className="h-5 w-5 animate-spin text-accent" />
                      <span>{tr('Loading background tasks...', '正在加载后台任务...')}</span>
                    </div>
                  ) : filteredTasks.length === 0 ? (
                    <div className="flex min-h-[220px] flex-col items-center justify-center gap-3.5 rounded-2xl border border-dashed border-border-default bg-bg-surface/60 text-center p-8">
                      <div className="flex h-14 w-14 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                        <ListChecks className="h-7 w-7" />
                      </div>
                      <div className="space-y-1">
                        <div className="text-base font-semibold text-text-primary">
                          {tr('No matching background tasks', '暂无符合条件的后台任务')}
                        </div>
                        <p className="text-sm text-text-secondary max-w-md leading-relaxed">
                          {tr(
                            'Tile seeding/truncation jobs and bulk spatial imports will appear here with live progress and streaming logs.',
                            '在瓦片切图中心发起预热或清理任务，或在数据导入页批量处理大文件时，都会在这里实时追踪进度与日志。',
                          )}
                        </p>
                      </div>
                      <Button
                        size="md"
                        variant="primary"
                        leftIcon={<Grid2x2 className="h-4 w-4" />}
                        onClick={() => navigate('/tile-cache')}
                      >
                        {tr('Open Tile Cache', '前往瓦片切图中心')}
                      </Button>
                    </div>
                  ) : (
                    <div className="grid grid-cols-1 lg:grid-cols-2 2xl:grid-cols-3 gap-4 pb-1">
                      {filteredTasks.map((task) => {
                        const isSelected = selectedTask?.id === task.id;
                        const pct = Math.max(0, Math.min(100, Math.round(task.progress)));
                        const canCancel = task.status === 'RUNNING' || task.status === 'PENDING';
                        const telemetry = computeTaskTelemetry(task, nowMs, tr);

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
                              'rounded-xl border p-5 transition-all cursor-pointer flex flex-col gap-3.5 text-left',
                              'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
                              isSelected
                                ? 'border-accent bg-accent-soft/15 ring-1 ring-accent/25 shadow-xs'
                                : 'border-border-subtle bg-bg-surface hover:border-border-strong hover:bg-bg-hover/40',
                            )}
                          >
                            {/* Top Row: Status Pill + Kind + Mono ID + Cancel */}
                            <div className="flex items-center justify-between gap-2">
                              <div className="flex items-center gap-2 min-w-0 flex-wrap">
                                {taskStatusBadge(task.status, tr)}
                                <Badge variant="outline" className="font-mono">
                                  {task.kind}
                                </Badge>
                              </div>

                              <div
                                className="flex items-center gap-1.5 shrink-0"
                                onClick={(e) => e.stopPropagation()}
                              >
                                <span
                                  title={task.id}
                                  className="inline-flex items-center rounded-md border border-border-subtle bg-bg-panel px-2 py-0.5 font-mono text-xs text-text-secondary tabular-nums"
                                >
                                  #{task.id.slice(0, 8)}
                                </span>
                                <CopyInlineButton
                                  value={task.id}
                                  size="icon-sm"
                                  label={tr('Task ID', '任务 ID')}
                                />
                                {canCancel && (
                                  <Button
                                    size="xs"
                                    variant="destructive"
                                    loading={cancelMutation.isPending && cancellingId === task.id}
                                    leftIcon={<StopCircle className="h-3.5 w-3.5" />}
                                    onClick={() => cancelMutation.mutate(task.id)}
                                  >
                                    {tr('Cancel', '取消')}
                                  </Button>
                                )}
                              </div>
                            </div>

                            {/* Title & Live Status Message */}
                            <div className="min-w-0 space-y-1.5">
                              <div className="text-sm font-semibold text-text-primary truncate">
                                {task.title}
                              </div>
                              {task.error ? (
                                <div className="rounded-lg border border-status-err/35 bg-status-err-soft px-3 py-1.5 font-mono text-xs text-status-err truncate">
                                  {task.error}
                                </div>
                              ) : (
                                <p className="text-xs text-text-secondary truncate">
                                  {task.message || tr('Receiving worker status...', '正在接收工作池执行状态...')}
                                </p>
                              )}
                            </div>

                            {/* Refined Gradient / Solid Progress Bar & Rate/ETA */}
                            <div className="space-y-2">
                              <div className="flex items-center justify-between text-xs">
                                <span className="inline-flex items-center gap-1.5 text-text-secondary font-mono tabular-nums">
                                  <Gauge className="h-3.5 w-3.5 text-accent" />
                                  {telemetry.rateLabel}
                                </span>
                                <span className="inline-flex items-center gap-2 font-mono tabular-nums">
                                  <span className="text-text-muted inline-flex items-center gap-1">
                                    <Timer className="h-3.5 w-3.5" />
                                    {telemetry.etaLabel}
                                  </span>
                                  <strong className="text-text-primary font-semibold">
                                    {pct}%
                                  </strong>
                                </span>
                              </div>
                              <div className="h-2.5 w-full rounded-full bg-bg-active overflow-hidden">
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
                            <div className="flex items-center justify-between gap-2 pt-2 border-t border-border-subtle/70 text-xs text-text-muted">
                              <span className="font-mono tabular-nums">
                                {formatTimestamp(task.created_at)}
                              </span>
                              <span className="truncate">
                                {task.created_by
                                  ? tr(`Started by ${task.created_by}`, `发起人：${task.created_by}`)
                                  : tr('Click to inspect live logs below', '点击查看下方实时日志')}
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
                    rowHeight={52}
                    selectedRowId={selectedTask?.id}
                    getRowId={(r) => r.id}
                    onRowClick={(t) => setSelectedTaskId(t.id)}
                    emptyMessage={tr('No background tasks recorded.', '暂无后台任务记录。')}
                  />
                </div>
              )}
            </div>
          }
          second={
            <div className="flex h-full flex-col bg-bg-panel border-t border-border-subtle overflow-hidden">
              {/* Log Console Header */}
              <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle bg-bg-surface px-6 py-3 shrink-0">
                <div className="flex items-center gap-2.5 min-w-0">
                  <div className="h-7 w-7 rounded-lg bg-accent-soft text-accent flex items-center justify-center shrink-0">
                    <Terminal className="h-4 w-4" />
                  </div>
                  <span className="text-sm font-semibold text-text-primary truncate">
                    {selectedTask
                      ? tr(`Live Console · ${selectedTask.title}`, `实时控制台 · ${selectedTask.title}`)
                      : tr('Select a task above to inspect live logs', '点击上方任意任务以查看实时日志')}
                  </span>
                  {selectedTask && taskStatusBadge(selectedTask.status, tr)}
                  {selectedTask && (
                    <Badge
                      variant={isSelectedActive && !pollingPaused ? 'sync' : 'outline'}
                      dot={isSelectedActive && !pollingPaused}
                      className="font-mono"
                    >
                      {isSelectedActive && !pollingPaused
                        ? tr('Live 2s', '实时流 2s')
                        : tr(`${logs.length} lines`, `${logs.length} 行日志`)}
                    </Badge>
                  )}
                </div>

                {selectedTask && (
                  <div className="flex items-center gap-2 flex-wrap">
                    <div className="w-52">
                      <Input
                        inputSize="sm"
                        leftIcon={<Search className="h-3.5 w-3.5" />}
                        placeholder={tr('Filter log lines...', '过滤日志关键词...')}
                        value={logFilter}
                        clearable
                        onClear={() => setLogFilter('')}
                        onChange={(e) => setLogFilter(e.target.value)}
                      />
                    </div>
                    <Button
                      size="sm"
                      variant={autoScrollLogs ? 'subtle' : 'ghost'}
                      leftIcon={<ArrowDownToLine className="h-3.5 w-3.5" />}
                      onClick={() => setAutoScrollLogs((v) => !v)}
                    >
                      {tr('Auto-scroll', '自动滚屏')}
                    </Button>
                    <CopyInlineButton value={logs.join('\n')} label={tr('Copy Logs', '复制日志')} />
                    <RefreshButton
                      loading={taskLogsQuery.isFetching}
                      label={tr('Refresh', '刷新')}
                      onClick={() => void taskLogsQuery.refetch()}
                    />
                    {isSelectedActive && (
                      <Button
                        size="sm"
                        variant="destructive"
                        loading={cancelMutation.isPending && cancellingId === selectedTask.id}
                        leftIcon={<StopCircle className="h-3.5 w-3.5" />}
                        onClick={() => cancelMutation.mutate(selectedTask.id)}
                      >
                        {tr('Cancel Task', '终止任务')}
                      </Button>
                    )}
                  </div>
                )}
              </div>

              {/* Adaptive .gs-code-surface Log Viewport + Metadata Card */}
              <div className="flex-1 overflow-hidden p-4 grid grid-cols-1 lg:grid-cols-12 gap-4">
                <div
                  ref={logViewportRef}
                  className="lg:col-span-8 xl:col-span-9 gs-code-surface flex flex-col rounded-xl border border-border-subtle p-4 font-mono text-xs overflow-auto"
                >
                  {!selectedTask ? (
                    <span className="text-text-muted font-sans text-sm">
                      {tr(
                        'Click any task card or table row above to stream execution logs in real time.',
                        '点击上方任意任务卡片或表格行，即可在这里实时追踪执行输出日志。',
                      )}
                    </span>
                  ) : filteredLogs.length === 0 ? (
                    <span className="text-text-muted">
                      {logFilter.trim()
                        ? tr(`No log lines matching "${logFilter}".`, `没有匹配「${logFilter}」的日志行。`)
                        : selectedTask.message ||
                          tr('No log output emitted for this task yet.', '该任务暂未产生日志输出。')}
                    </span>
                  ) : (
                    filteredLogs.map(({ line, lineNo }) => (
                      <div
                        key={lineNo}
                        className={cn(
                          'flex items-start gap-3 leading-relaxed py-0.5 rounded px-1.5 hover:bg-bg-hover/40 break-all',
                          classifyLogLineClass(line),
                        )}
                      >
                        <span className="text-text-subtle select-none w-9 text-right shrink-0 tabular-nums">
                          {String(lineNo).padStart(3, '0')}
                        </span>
                        <span className="flex-1">{line}</span>
                      </div>
                    ))
                  )}
                </div>

                <Card className="lg:col-span-4 xl:col-span-3 flex flex-col overflow-hidden">
                  <CardHeader className="shrink-0">
                    <CardTitle>{tr('Task Details & Result', '任务详情与结果')}</CardTitle>
                    {selectedTask && (
                      <span className="font-mono text-xs font-semibold text-accent">
                        {Math.round(selectedTask.progress)}%
                      </span>
                    )}
                  </CardHeader>
                  <CardContent className="p-4 text-xs space-y-3 overflow-auto flex-1">
                    {selectedTask ? (
                      <>
                        <div className="space-y-2 text-xs">
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted shrink-0">{tr('Task ID', '任务 ID')}</span>
                            <div className="flex items-center gap-1 min-w-0">
                              <code className="font-mono text-text-primary truncate">
                                {selectedTask.id}
                              </code>
                              <CopyInlineButton
                                value={selectedTask.id}
                                size="icon-sm"
                                label={tr('Task ID', '任务 ID')}
                              />
                            </div>
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted">{tr('Rate / ETA', '速率 / 预计')}</span>
                            <span className="font-mono text-text-primary tabular-nums truncate">
                              {selectedTelemetry
                                ? `${selectedTelemetry.rateLabel} · ${selectedTelemetry.etaLabel}`
                                : '—'}
                            </span>
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted">{tr('Started', '开始时间')}</span>
                            <span className="font-mono text-text-secondary tabular-nums">
                              {formatTimestamp(selectedTask.started_at)}
                            </span>
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted">{tr('Finished', '结束时间')}</span>
                            <span className="font-mono text-text-secondary tabular-nums">
                              {formatTimestamp(selectedTask.finished_at)}
                            </span>
                          </div>
                        </div>

                        {selectedTask.error && (
                          <div className="rounded-lg border border-status-err/35 bg-status-err-soft p-3 font-mono text-xs text-status-err break-words">
                            {selectedTask.error}
                          </div>
                        )}

                        {selectedTask.result && (
                          <pre className="gs-code-surface rounded-lg border border-border-subtle p-3 font-mono text-xs text-text-secondary overflow-auto max-h-40">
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
