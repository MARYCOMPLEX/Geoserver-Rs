import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  CheckCircle2,
  Clock,
  ListChecks,
  Loader2,
  Search,
  StopCircle,
  Terminal,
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
  cn,
  type ColumnDef,
} from '@/components/ui';
import { AdminPageHeader, CopyInlineButton, RefreshButton, formatTimestamp } from './shared';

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
      return <Badge variant="secondary">CANCELLED</Badge>;
  }
}

export function TasksPage() {
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [statusFilter, setStatusFilter] = useState<'ALL' | TaskStatus>('ALL');
  const [search, setSearch] = useState('');
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(null);

  const tasksQuery = useQuery({
    queryKey: queryKeys.tasks(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.tasks.list({ page_size: 200 }),
    refetchInterval: (q) => {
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
    refetchInterval: isSelectedActive ? 2000 : false,
    retry: false,
  });

  const cancelMutation = useMutation({
    mutationFn: (id: string) => apiClient.tasks.cancel(id),
    onSuccess: (task) => {
      toast.warning('Cancellation requested', task.title);
      void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tasks'] });
    },
  });

  const counts = useMemo(() => {
    let running = 0;
    let pending = 0;
    let succeeded = 0;
    let failed = 0;
    for (const t of tasks) {
      if (t.status === 'RUNNING') running++;
      else if (t.status === 'PENDING') pending++;
      else if (t.status === 'SUCCEEDED') succeeded++;
      else if (t.status === 'FAILED') failed++;
    }
    return { running, pending, succeeded, failed };
  }, [tasks]);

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

  const columns = useMemo<ColumnDef<BackgroundTask, unknown>[]>(
    () => [
      {
        accessorKey: 'title',
        header: 'Task',
        cell: ({ row }) => (
          <div className="min-w-0">
            <div className="font-medium text-text-primary truncate">{row.original.title}</div>
            <div className="flex items-center gap-1.5 text-[10px] text-text-muted">
              <Badge variant="outline" className="text-[9px] py-0 font-mono">
                {row.original.kind}
              </Badge>
              <span className="font-mono">{row.original.id.slice(0, 8)}</span>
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
        header: 'Progress',
        cell: ({ row }) => {
          const pct = Math.max(0, Math.min(100, Math.round(row.original.progress)));
          return (
            <div className="flex items-center gap-2 min-w-[120px]">
              <div className="h-2 flex-1 rounded-full bg-bg-active overflow-hidden">
                <div
                  style={{ width: `${pct}%` }}
                  className={cn(
                    'h-full rounded-full transition-all',
                    row.original.status === 'FAILED'
                      ? 'bg-status-err'
                      : row.original.status === 'SUCCEEDED'
                        ? 'bg-status-ok'
                        : 'bg-accent',
                  )}
                />
              </div>
              <span className="font-mono text-[11px] tabular-nums w-9 text-right">{pct}%</span>
            </div>
          );
        },
      },
      {
        accessorKey: 'created_at',
        header: 'Created',
        cell: ({ row }) => (
          <span className="text-[11px] text-text-muted">{formatTimestamp(row.original.created_at)}</span>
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
              loading={cancelMutation.isPending}
              leftIcon={<StopCircle className="h-3 w-3" />}
              onClick={(e) => {
                e.stopPropagation();
                cancelMutation.mutate(row.original.id);
              }}
            >
              Cancel
            </Button>
          ) : (
            <span className="text-[11px] text-text-muted">Done</span>
          );
        },
      },
    ],
    [cancelMutation],
  );

  const logs = taskLogsQuery.data ?? [];

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Background Task Center"
        subtitle="Monitor tile seeding/truncating, spatial imports, OGC API Processes, and migration jobs with real-time progress and logs."
        icon={<ListChecks className="h-4 w-4" />}
        badge={
          <div className="flex items-center gap-1.5">
            <Badge variant="info">{counts.running} running</Badge>
            <Badge variant="warning">{counts.pending} pending</Badge>
            <Badge variant="success">{counts.succeeded} ok</Badge>
            {counts.failed > 0 && <Badge variant="destructive">{counts.failed} failed</Badge>}
          </div>
        }
        actions={
          <RefreshButton
            loading={tasksQuery.isFetching}
            onClick={() => void tasksQuery.refetch()}
          />
        }
      />

      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="vertical"
          primary="second"
          defaultSize={260}
          minSize={160}
          maxSize={480}
          first={
            <div className="flex h-full flex-col gap-3 p-4 overflow-hidden">
              <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
                <div className="w-72">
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
                <div className="flex items-center gap-1 rounded-md border border-border-subtle bg-bg-panel p-0.5">
                  {(['ALL', 'RUNNING', 'PENDING', 'SUCCEEDED', 'FAILED', 'CANCELLED'] as const).map(
                    (st) => (
                      <Button
                        key={st}
                        size="xs"
                        variant={statusFilter === st ? 'primary' : 'ghost'}
                        onClick={() => setStatusFilter(st)}
                      >
                        {st}
                      </Button>
                    ),
                  )}
                </div>
              </div>

              <div className="flex-1 overflow-hidden">
                <DataTable
                  data={filteredTasks}
                  columns={columns}
                  loading={tasksQuery.isLoading}
                  selectedRowId={selectedTask?.id}
                  getRowId={(r) => r.id}
                  onRowClick={(t) => setSelectedTaskId(t.id)}
                  emptyMessage="No background tasks recorded."
                />
              </div>
            </div>
          }
          second={
            <div className="flex h-full flex-col bg-bg-panel border-t border-border-subtle overflow-hidden">
              <div className="flex items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2 shrink-0">
                <div className="flex items-center gap-2 min-w-0">
                  <Terminal className="h-3.5 w-3.5 text-accent shrink-0" />
                  <span className="text-xs font-semibold truncate">
                    {selectedTask ? `Task Output: ${selectedTask.title}` : 'Select a Task to Inspect Logs'}
                  </span>
                  {selectedTask && taskStatusBadge(selectedTask.status)}
                </div>
                {selectedTask && (
                  <div className="flex items-center gap-1.5">
                    <CopyInlineButton value={logs.join('\n')} label="Copy Logs" />
                    <RefreshButton
                      loading={taskLogsQuery.isFetching}
                      label="Refresh Logs"
                      onClick={() => void taskLogsQuery.refetch()}
                    />
                  </div>
                )}
              </div>

              <div className="flex-1 overflow-auto p-3 grid grid-cols-1 lg:grid-cols-3 gap-3">
                <div className="lg:col-span-2 flex flex-col rounded border border-border-subtle bg-bg-input p-2.5 font-mono text-[11px] overflow-auto">
                  {!selectedTask ? (
                    <span className="text-text-muted font-sans text-xs">
                      Click any task row above to stream its execution logs.
                    </span>
                  ) : logs.length === 0 ? (
                    <span className="text-text-muted">
                      {selectedTask.message || 'No log lines emitted yet.'}
                    </span>
                  ) : (
                    logs.map((line, i) => (
                      <div key={i} className="leading-relaxed text-text-secondary break-all">
                        <span className="text-text-muted mr-2 select-none">{String(i + 1).padStart(3, '0')}</span>
                        {line}
                      </div>
                    ))
                  )}
                </div>

                <Card className="overflow-auto">
                  <CardHeader className="py-2">
                    <CardTitle className="text-xs">Metadata &amp; Result</CardTitle>
                  </CardHeader>
                  <CardContent className="p-2.5 text-xs space-y-2">
                    {selectedTask ? (
                      <>
                        <div className="space-y-1 text-[11px]">
                          <div>
                            <span className="text-text-muted">ID: </span>
                            <code className="font-mono">{selectedTask.id}</code>
                          </div>
                          <div>
                            <span className="text-text-muted">Started: </span>
                            <span>{formatTimestamp(selectedTask.started_at)}</span>
                          </div>
                          <div>
                            <span className="text-text-muted">Finished: </span>
                            <span>{formatTimestamp(selectedTask.finished_at)}</span>
                          </div>
                        </div>
                        {selectedTask.error && (
                          <div className="rounded border border-status-err/40 bg-status-err/10 p-2 font-mono text-[11px] text-status-err">
                            {selectedTask.error}
                          </div>
                        )}
                        {selectedTask.result && (
                          <pre className="rounded bg-bg-input p-2 font-mono text-[10px] text-text-secondary overflow-auto max-h-32">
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
