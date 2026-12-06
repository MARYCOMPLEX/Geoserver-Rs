import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useQuery } from '@tanstack/react-query';
import {
  Activity,
  FileWarning,
  Filter,
  Table2,
  Terminal,
  Trash2,
  X,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  useLiveLogStream,
  useLiveRequestStream,
  type LiveRequestEvent,
  type LogEntry,
  type StyleConversionReport,
} from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore, type BottomDrawerTab } from '@/store/workbenchStore';
import {
  Badge,
  Button,
  DataTable,
  Input,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  formatBytes,
  formatDurationMs,
  type ColumnDef,
} from '@/components/ui';

export interface BottomDrawerProps {
  conversionReport?: StyleConversionReport | null;
}

export function BottomDrawer({ conversionReport }: BottomDrawerProps) {
  const { t } = useTranslation();
  const platform = usePlatform();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const selectedEntity = useWorkbenchStore((s) => s.selectedEntity);
  const drawerTab = useWorkbenchStore((s) => s.bottomDrawerTab);
  const setDrawerTab = useWorkbenchStore((s) => s.setBottomDrawerTab);
  const setBottomDrawerOpen = useWorkbenchStore((s) => s.setBottomDrawerOpen);

  const [cqlDraft, setCqlDraft] = useState('');
  const [appliedCql, setAppliedCql] = useState('');
  const [waterfallEvents, setWaterfallEvents] = useState<LiveRequestEvent[]>([]);
  const [logEntries, setLogEntries] = useState<LogEntry[]>([]);

  const selectedLayerName = selectedEntity?.kind === 'layer' ? selectedEntity.name : null;

  const featuresQuery = useQuery({
    queryKey: queryKeys.layerFeatures(activeInstanceId, selectedLayerName ?? '', appliedCql),
    queryFn: () =>
      apiClient.layers.queryFeatures(selectedLayerName!, {
        limit: 500,
        filter: appliedCql || undefined,
      }),
    enabled: Boolean(selectedLayerName) && drawerTab === 'attributes',
    retry: false,
  });

  const { status: waterfallStatus } = useLiveRequestStream(
    (ev) => setWaterfallEvents((prev) => [ev, ...prev].slice(0, 200)),
    drawerTab === 'waterfall',
  );

  useLiveLogStream(
    (entry) => setLogEntries((prev) => [entry, ...prev].slice(0, 300)),
    drawerTab === 'logs' && !platform.isDesktop(),
  );

  useEffect(() => {
    if (drawerTab !== 'logs' || !platform.isDesktop()) return;
    let active = true;
    void platform.getEngineLogs(150).then((lines) => {
      if (!active || lines.length === 0) return;
      setLogEntries(
        lines.map((line) => ({
          timestamp: new Date().toISOString(),
          level: line.includes('ERROR') ? 'ERROR' : line.includes('WARN') ? 'WARN' : 'INFO',
          target: 'gs-server',
          message: line,
        })),
      );
    });
    return () => {
      active = false;
    };
  }, [drawerTab, platform]);

  const featureRows = useMemo<Record<string, unknown>[]>(() => {
    const features = featuresQuery.data?.features ?? [];
    return features.map((f, idx) => ({
      __fid: f.id ?? idx + 1,
      ...f.properties,
    }));
  }, [featuresQuery.data]);

  const featureColumns = useMemo<ColumnDef<Record<string, unknown>, unknown>[]>(() => {
    const first = featureRows[0];
    if (!first) return [];
    return Object.keys(first).map((key) => ({
      accessorKey: key,
      header: key === '__fid' ? 'FID' : key,
      cell: ({ getValue }) => {
        const val = getValue();
        if (val === null || val === undefined) {
          return <span className="text-text-muted italic">null</span>;
        }
        if (typeof val === 'object') return JSON.stringify(val);
        return String(val);
      },
    }));
  }, [featureRows]);

  return (
    <section className="flex h-full w-full flex-col bg-bg-panel border-t border-border-subtle">
      <Tabs
        value={drawerTab}
        onValueChange={(v) => setDrawerTab(v as BottomDrawerTab)}
        className="flex h-full flex-col overflow-hidden"
      >
        <div className="flex items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-2.5 py-1">
          <TabsList variant="segmented" className="bg-bg-panel border-border-subtle">
            <TabsTrigger variant="segmented" value="attributes">
              <Table2 className="h-3.5 w-3.5" />
              <span>{t('drawer.attributes')}</span>
              {selectedLayerName && (
                <Badge variant="default" className="text-[10px] py-0">
                  {selectedLayerName}
                </Badge>
              )}
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="waterfall">
              <Activity className="h-3.5 w-3.5" />
              <span>{t('drawer.waterfall')}</span>
              {waterfallStatus === 'open' && (
                <Badge variant="success" dot className="text-[10px] py-0">
                  LIVE
                </Badge>
              )}
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="logs">
              <Terminal className="h-3.5 w-3.5" />
              <span>{t('drawer.logs')}</span>
              {logEntries.length > 0 && (
                <Badge variant="secondary" className="text-[10px] py-0 tabular-nums">
                  {logEntries.length}
                </Badge>
              )}
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="report">
              <FileWarning className="h-3.5 w-3.5" />
              <span>{t('drawer.report')}</span>
              {conversionReport && conversionReport.issues.length > 0 && (
                <Badge variant="warning" className="text-[10px] py-0 tabular-nums">
                  {conversionReport.issues.length}
                </Badge>
              )}
            </TabsTrigger>
          </TabsList>

          <Button
            size="icon-sm"
            variant="ghost"
            aria-label={t('common.close')}
            onClick={() => setBottomDrawerOpen(false)}
          >
            <X className="h-3.5 w-3.5" />
          </Button>
        </div>

        {/* Attributes Tab */}
        <TabsContent value="attributes" className="flex-1 flex flex-col overflow-hidden p-2.5 gap-2">
          {selectedLayerName ? (
            <>
              <form
                className="flex items-center gap-2 shrink-0"
                onSubmit={(e) => {
                  e.preventDefault();
                  setAppliedCql(cqlDraft.trim());
                }}
              >
                <Badge variant="info" className="font-mono shrink-0">
                  CQL2
                </Badge>
                <Input
                  inputSize="sm"
                  className="font-mono"
                  leftIcon={<Filter className="h-3 w-3" />}
                  placeholder={t('drawer.cqlPlaceholder')}
                  value={cqlDraft}
                  clearable
                  onClear={() => {
                    setCqlDraft('');
                    setAppliedCql('');
                  }}
                  onChange={(e) => setCqlDraft(e.target.value)}
                />
                <Badge variant="success" className="shrink-0 tabular-nums">
                  {featureRows.length} {t('drawer.featureCount')}
                </Badge>
                <Button size="sm" variant="primary" type="submit">
                  {t('drawer.filterApply')}
                </Button>
              </form>
              <div className="flex-1 overflow-hidden">
                <DataTable
                  data={featureRows}
                  columns={featureColumns}
                  loading={featuresQuery.isLoading}
                  virtualized
                  maxHeight="100%"
                  emptyMessage={t('drawer.noAttributeLayer')}
                />
              </div>
            </>
          ) : (
            <div className="flex h-full flex-col items-center justify-center gap-2.5 text-center px-4">
              <div className="flex h-10 w-10 items-center justify-center rounded-xl border border-border-subtle bg-bg-surface text-text-muted">
                <Table2 className="h-4 w-4" />
              </div>
              <span className="text-xs text-text-muted">{t('drawer.noAttributeLayer')}</span>
            </div>
          )}
        </TabsContent>

        {/* Live Request Waterfall Tab */}
        <TabsContent value="waterfall" className="flex-1 flex flex-col overflow-hidden p-2.5 gap-2">
          <div className="flex items-center justify-between shrink-0 text-[11px] text-text-muted">
            <div className="flex items-center gap-2">
              <span className="inline-flex items-center gap-1.5 rounded-full border border-border-subtle bg-bg-surface px-2.5 py-0.5 font-mono text-[10.5px] text-text-secondary">
                <span
                  className={
                    waterfallStatus === 'open'
                      ? 'h-1.5 w-1.5 rounded-full bg-status-ok'
                      : 'h-1.5 w-1.5 rounded-full bg-status-warn'
                  }
                />
                <span>/api/v1/observability/live-stream</span>
                <span className="text-text-muted">({waterfallStatus})</span>
              </span>
            </div>
            <Button
              size="xs"
              variant="ghost"
              leftIcon={<Trash2 className="h-3 w-3" />}
              onClick={() => setWaterfallEvents([])}
            >
              {t('drawer.clearLogs')}
            </Button>
          </div>
          <div className="flex-1 overflow-auto rounded-xl border border-border-subtle bg-bg-surface font-mono text-[11px]">
            {waterfallEvents.length === 0 ? (
              <div className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center text-text-muted font-sans text-xs">
                <Activity className="h-4 w-4 text-accent opacity-70" />
                <span>{t('drawer.noWaterfallEvents')}</span>
              </div>
            ) : (
              waterfallEvents.map((ev) => (
                <div
                  key={ev.request_id}
                  className="flex items-center gap-2.5 border-b border-border-subtle/70 px-3 py-1.5 hover:bg-bg-hover/70 transition-colors tabular-nums"
                >
                  <Badge variant={ev.status < 400 ? 'success' : 'destructive'}>{ev.status}</Badge>
                  <span className="font-semibold text-accent w-12 shrink-0">{ev.protocol}</span>
                  <span className="truncate flex-1 text-text-primary">
                    {ev.method} {ev.path}
                    {ev.query ? `?${ev.query}` : ''}
                  </span>
                  <span className="text-text-secondary shrink-0">
                    {formatDurationMs(ev.duration_ms)}
                  </span>
                  {ev.cache_status && (
                    <Badge
                      variant={
                        ev.cache_status === 'L1_HIT' || ev.cache_status === 'L2_HIT'
                          ? 'success'
                          : 'secondary'
                      }
                    >
                      {ev.cache_status}
                    </Badge>
                  )}
                  <span className="text-text-muted w-16 text-right shrink-0">
                    {formatBytes(ev.response_bytes)}
                  </span>
                </div>
              ))
            )}
          </div>
        </TabsContent>

        {/* Engine Logs Tab */}
        <TabsContent value="logs" className="flex-1 flex flex-col overflow-hidden p-2.5 gap-2">
          <div className="flex items-center justify-between shrink-0 text-[11px] text-text-muted">
            <span className="font-mono text-[10.5px] text-text-secondary">
              {platform.isDesktop() ? 'sidecar::gs-server' : 'sse::logs'} · {logEntries.length}
            </span>
            <Button
              size="xs"
              variant="ghost"
              leftIcon={<Trash2 className="h-3 w-3" />}
              onClick={() => setLogEntries([])}
            >
              {t('drawer.clearLogs')}
            </Button>
          </div>
          <div className="flex-1 overflow-auto rounded-xl border border-border-subtle gs-code-surface p-2.5 font-mono text-[11px] space-y-1">
            {logEntries.length === 0 ? (
              <div className="flex h-full flex-col items-center justify-center gap-2 py-6 text-center text-text-muted font-sans text-xs">
                <Terminal className="h-4 w-4 opacity-60" />
                <span>{t('drawer.noLogsYet')}</span>
              </div>
            ) : (
              logEntries.map((entry, idx) => (
                <div
                  key={idx}
                  className="flex items-start gap-2.5 rounded px-1.5 py-0.5 hover:bg-bg-hover/60 leading-relaxed"
                >
                  <span className="text-text-subtle shrink-0 tabular-nums">
                    {entry.timestamp.slice(11, 19)}
                  </span>
                  <span
                    className={
                      entry.level === 'ERROR'
                        ? 'text-status-err font-semibold shrink-0 w-11'
                        : entry.level === 'WARN'
                          ? 'text-status-warn font-semibold shrink-0 w-11'
                          : 'text-status-info font-medium shrink-0 w-11'
                    }
                  >
                    {entry.level}
                  </span>
                  <span className="text-text-secondary break-all">{entry.message}</span>
                </div>
              ))
            )}
          </div>
        </TabsContent>

        {/* Style Conversion Report Tab (B5 / UIX-14) */}
        <TabsContent value="report" className="flex-1 overflow-auto p-3">
          {!conversionReport ? (
            <div className="flex h-full flex-col items-center justify-center gap-2.5 text-center px-4">
              <div className="flex h-10 w-10 items-center justify-center rounded-xl border border-border-subtle bg-bg-surface text-text-muted">
                <FileWarning className="h-4 w-4" />
              </div>
              <span className="text-xs text-text-muted">{t('drawer.noConversionReport')}</span>
            </div>
          ) : (
            <div className="space-y-2.5">
              <div
                className={`flex flex-wrap items-center gap-2 rounded-xl border px-3 py-2 text-xs ${
                  conversionReport.lossy
                    ? 'border-status-warn/45 bg-status-warn-soft'
                    : 'border-status-ok/35 bg-status-ok-soft'
                }`}
              >
                <Badge variant="secondary">{conversionReport.source_format}</Badge>
                <span className="text-text-muted">→</span>
                <Badge variant="default">{conversionReport.target_format}</Badge>
                <Badge variant={conversionReport.lossy ? 'warning' : 'success'} dot>
                  {conversionReport.lossy ? 'Lossy Conversion' : 'Exact'}
                </Badge>
              </div>
              <div className="space-y-2">
                {conversionReport.issues.map((issue, idx) => (
                  <div
                    key={idx}
                    className="flex items-start gap-2.5 rounded-xl border border-border-subtle bg-bg-surface p-2.5 text-xs shadow-xs"
                  >
                    <Badge
                      variant={
                        issue.severity === 'lost'
                          ? 'destructive'
                          : issue.severity === 'approximated'
                            ? 'warning'
                            : 'info'
                      }
                    >
                      {issue.severity}
                    </Badge>
                    <div className="min-w-0 flex-1">
                      <div className="font-mono text-[11px] font-semibold text-text-primary">
                        {issue.element}
                      </div>
                      <div className="text-text-secondary mt-0.5">{issue.message}</div>
                      {issue.suggestion && (
                        <div className="text-[11px] text-text-muted mt-1">{issue.suggestion}</div>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}
        </TabsContent>
      </Tabs>
    </section>
  );
}
