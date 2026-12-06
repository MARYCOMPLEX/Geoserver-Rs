import { useEffect, useMemo, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  CheckCircle2,
  FileCode2,
  FileUp,
  FolderOpen,
  HardDrive,
  Layers,
  Map as MapIcon,
  Play,
  Plus,
  RotateCcw,
  ShieldCheck,
  Trash2,
  Upload,
  Zap,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type ImportReport,
} from '@/api';
import { usePlatform, type NativeFileDropEvent } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Input,
  Select,
  Switch,
  cn,
  formatBytes,
} from '@/components/ui';
import {
  AdminPageHeader,
  FieldLabel,
  computeSha256Hex,
  createIdempotencyKey,
} from './shared';

interface UploadQueueItem {
  id: string;
  file: File;
  status: 'queued' | 'hashing' | 'uploading' | 'completed' | 'error';
  progress: number;
  sha256?: string;
  uploadId?: string;
  chunksDone: number;
  chunksTotal: number;
  error?: string;
  report?: ImportReport;
}

const FORMAT_CHIPS = [
  '.shp',
  '.zip',
  '.gpkg',
  '.geojson',
  '.fgb',
  '.parquet',
  '.csv',
  '.tif / .cog',
  '.pmtiles',
  '.mbtiles',
];

export function ImportPage() {
  const location = useLocation();
  const navigate = useNavigate();
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [modeTab, setModeTab] = useState<'upload' | 'local'>(() =>
    platform.isDesktop() ? 'local' : 'upload',
  );
  const [workspaceId, setWorkspaceId] = useState('');
  const [declaredSrs, setDeclaredSrs] = useState('');
  const [autoPublish, setAutoPublish] = useState(true);
  const [autoStyle, setAutoStyle] = useState(true);

  // Chunked resumable upload queue
  const [queue, setQueue] = useState<UploadQueueItem[]>([]);
  const [dragActive, setDragActive] = useState(false);

  // Zero-copy local paths list
  const [localPaths, setLocalPaths] = useState<string[]>([]);
  const [manualPath, setManualPath] = useState('');
  const [localReport, setLocalReport] = useState<ImportReport | null>(null);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const workspaces = workspacesQuery.data?.items ?? [];

  useEffect(() => {
    if (!workspaceId && workspaces.length > 0) {
      const def = workspaces.find((w) => w.is_default) ?? workspaces[0];
      if (def) setWorkspaceId(def.id);
    }
  }, [workspaces, workspaceId]);

  // Consume global AppShell drag-and-drop navigation payload
  useEffect(() => {
    const state = location.state as { droppedEvent?: NativeFileDropEvent } | null;
    const ev = state?.droppedEvent;
    if (!ev) return;
    if (ev.paths.length > 0) {
      setModeTab('local');
      setLocalPaths((prev) => Array.from(new Set([...prev, ...ev.paths])));
    } else if (ev.files.length > 0) {
      setModeTab('upload');
      enqueueFiles(ev.files);
    }
  }, [location.state]);

  const invalidateCatalog = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'stores'] });
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'layers'] });
    void queryClient.invalidateQueries({ queryKey: queryKeys.systemStatus(activeInstanceId) });
  };

  const enqueueFiles = (files: File[]) => {
    if (files.length === 0) return;
    const items: UploadQueueItem[] = files.map((file, idx) => ({
      id: `${Date.now()}-${idx}-${file.name}`,
      file,
      status: 'queued',
      progress: 0,
      chunksDone: 0,
      chunksTotal: 0,
    }));
    setQueue((prev) => [...prev, ...items]);
  };

  const updateQueueItem = (id: string, patch: Partial<UploadQueueItem>) => {
    setQueue((prev) => prev.map((it) => (it.id === id ? { ...it, ...patch } : it)));
  };

  const runChunkedUpload = async (item: UploadQueueItem) => {
    if (!workspaceId) {
      toast.error('Select target workspace first');
      return;
    }
    try {
      updateQueueItem(item.id, { status: 'hashing', error: undefined, progress: 2 });
      const sha256 = item.sha256 ?? (await computeSha256Hex(item.file));
      const defaultChunkBytes = 2 * 1024 * 1024; // 2 MiB chunks

      const init = await apiClient.import.initUpload(
        {
          filename: item.file.name,
          size_bytes: item.file.size,
          sha256,
          chunk_size_bytes: defaultChunkBytes,
          workspace_id: workspaceId,
        },
        `upload-${sha256.slice(0, 16)}`,
      );

      const chunkSize = Math.max(64 * 1024, init.chunk_size_bytes || defaultChunkBytes);
      const totalChunks = Math.max(1, Math.ceil(item.file.size / chunkSize));
      const alreadyUploaded = new Set(init.uploaded_chunks ?? []);

      updateQueueItem(item.id, {
        status: 'uploading',
        sha256,
        uploadId: init.upload_id,
        chunksTotal: totalChunks,
        chunksDone: alreadyUploaded.size,
        progress: Math.round((alreadyUploaded.size / totalChunks) * 90),
      });

      let completedChunks = alreadyUploaded.size;
      for (let i = 0; i < totalChunks; i++) {
        if (alreadyUploaded.has(i)) continue;
        const start = i * chunkSize;
        const end = Math.min(item.file.size, start + chunkSize);
        const slice = item.file.slice(start, end);
        await apiClient.import.uploadChunk(init.upload_id, i, slice);
        completedChunks += 1;
        updateQueueItem(item.id, {
          chunksDone: completedChunks,
          progress: Math.min(95, Math.round((completedChunks / totalChunks) * 95)),
        });
      }

      const report = await apiClient.import.completeUpload(init.upload_id, {
        workspace_id: workspaceId,
        auto_publish: autoPublish,
        declared_srs: declaredSrs.trim() || undefined,
      });

      updateQueueItem(item.id, {
        status: 'completed',
        progress: 100,
        report,
      });
      toast.success(
        'Upload imported',
        `${item.file.name}: ${report.published_layers.length} layer(s) published`,
      );
      invalidateCatalog();
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Upload failed';
      updateQueueItem(item.id, { status: 'error', error: msg });
    }
  };

  const runAllUploads = async () => {
    for (const item of queue) {
      if (item.status === 'queued' || item.status === 'error') {
        await runChunkedUpload(item);
      }
    }
  };

  const localRegisterMutation = useMutation({
    mutationFn: () => {
      if (!workspaceId) throw new Error('Select a target workspace');
      if (localPaths.length === 0) throw new Error('Add at least one local spatial file or directory path');
      return apiClient.import.registerLocalPaths(
        {
          paths: localPaths,
          workspace_id: workspaceId,
          auto_publish: autoPublish,
          auto_style: autoStyle,
          declared_srs: declaredSrs.trim() || undefined,
        },
        createIdempotencyKey('local-register'),
      );
    },
    onSuccess: (report) => {
      setLocalReport(report);
      toast.success(
        'Zero-copy registration completed',
        `${report.imported_stores.length} store(s), ${report.published_layers.length} layer(s) published`,
      );
      invalidateCatalog();
    },
  });

  const handleBrowseUploadFiles = async () => {
    const res = await platform.openFileDialog({
      title: 'Select Spatial Data Files to Upload',
      multiple: true,
      filters: [
        {
          name: 'Spatial Files',
          extensions: [
            'shp',
            'zip',
            'gpkg',
            'geojson',
            'json',
            'fgb',
            'parquet',
            'csv',
            'tif',
            'tiff',
            'pmtiles',
            'mbtiles',
          ],
        },
      ],
    });
    if (res.cancelled) return;
    if (res.files.length > 0) {
      enqueueFiles(res.files);
    } else if (res.paths.length > 0) {
      // Desktop native dialog returns paths -> switch to zero-copy local registration
      setModeTab('local');
      setLocalPaths((prev) => Array.from(new Set([...prev, ...res.paths])));
    }
  };

  const handleBrowseLocalPaths = async (directory: boolean) => {
    const res = await platform.openFileDialog({
      title: directory ? 'Select Spatial Dataset Directory' : 'Select Local Spatial Files',
      multiple: !directory,
      directory,
    });
    if (res.cancelled) return;
    if (res.paths.length > 0) {
      setLocalPaths((prev) => Array.from(new Set([...prev, ...res.paths])));
    } else if (res.files.length > 0) {
      // Browser fallback cannot obtain absolute OS paths -> route to chunked upload
      toast.info('Browser runtime detected', 'Switched selected files to Resumable Chunked Upload.');
      setModeTab('upload');
      enqueueFiles(res.files);
    }
  };

  const queueStats = useMemo(() => {
    let totalBytes = 0;
    let completed = 0;
    let pending = 0;
    let failed = 0;
    for (const item of queue) {
      totalBytes += item.file.size;
      if (item.status === 'completed') completed += 1;
      else if (item.status === 'error') failed += 1;
      else pending += 1;
    }
    return { totalBytes, completed, pending, failed };
  }, [queue]);

  const renderImportReport = (report: ImportReport) => (
    <Card className="border-status-ok/35 bg-bg-surface">
      <CardHeader className="py-2.5 bg-status-ok-soft/45">
        <CardTitle className="flex items-center gap-2 text-xs">
          <span className="flex h-5 w-5 items-center justify-center rounded-full bg-status-ok-soft text-status-ok border border-status-ok/35">
            <CheckCircle2 className="h-3.5 w-3.5" />
          </span>
          Import Report
        </CardTitle>
        <div className="flex flex-wrap items-center gap-1.5">
          <Badge variant="info">{report.imported_stores.length} store(s)</Badge>
          <Badge variant="success" dot>
            {report.published_layers.length} layer(s)
          </Badge>
          {report.warnings.length > 0 && (
            <Badge variant="warning">{report.warnings.length} warn</Badge>
          )}
          {report.errors.length > 0 && (
            <Badge variant="destructive">{report.errors.length} err</Badge>
          )}
        </div>
      </CardHeader>
      <CardContent className="space-y-3 text-xs">
        {report.published_layers.length > 0 && (
          <div className="space-y-1.5">
            <div className="text-[11px] font-medium uppercase tracking-wider text-text-muted">
              Published Layers — Open in Map Studio
            </div>
            <div className="flex flex-wrap gap-1.5">
              {report.published_layers.map((layerName) => (
                <Button
                  key={layerName}
                  size="xs"
                  variant="subtle"
                  leftIcon={<MapIcon className="h-3 w-3" />}
                  onClick={() => navigate(`/map?layer=${encodeURIComponent(layerName)}`)}
                >
                  {layerName}
                </Button>
              ))}
            </div>
          </div>
        )}
        {report.warnings.length > 0 && (
          <div className="rounded-lg border border-status-warn/40 bg-status-warn-soft p-3 space-y-1.5 text-status-warn">
            {report.warnings.map((w, i) => (
              <div key={i} className="flex items-start gap-2">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                <span>{w}</span>
              </div>
            ))}
          </div>
        )}
        {report.errors.length > 0 && (
          <div className="rounded-lg border border-status-err/40 bg-status-err-soft p-3 space-y-1 text-status-err">
            {report.errors.map((e, i) => (
              <div key={i}>{e}</div>
            ))}
          </div>
        )}
      </CardContent>
    </Card>
  );

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="Spatial Import Center"
        subtitle="Zero-copy local path mounting (0 MB copy) or resumable SHA-256 chunked upload with automatic format sniffing & layer publishing."
        icon={<Upload className="h-4 w-4" />}
        badge={
          <Badge variant={platform.isDesktop() ? 'success' : 'info'} dot>
            {platform.isDesktop() ? 'Desktop Zero-Copy + Upload' : 'Chunked Resumable Upload'}
          </Badge>
        }
      />

      {/* Mode Switch Capsule Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle bg-bg-surface/90 px-4 py-3 shrink-0">
        <div
          role="tablist"
          aria-label="Import transfer mode"
          className="inline-flex flex-wrap items-center gap-1 rounded-full border border-border-default bg-bg-panel p-1 shadow-2xs"
        >
          <button
            type="button"
            role="tab"
            aria-selected={modeTab === 'local'}
            onClick={() => setModeTab('local')}
            className={cn(
              'inline-flex items-center gap-2 rounded-full px-3.5 py-1.5 text-xs font-medium transition-all cursor-pointer select-none',
              modeTab === 'local'
                ? 'bg-bg-elevated text-text-primary border border-accent/45 shadow-xs gs-glow-accent'
                : 'border border-transparent text-text-muted hover:text-text-primary hover:bg-bg-hover/70',
            )}
          >
            <HardDrive
              className={cn(
                'h-3.5 w-3.5 shrink-0',
                modeTab === 'local' ? 'text-accent' : 'text-text-muted',
              )}
            />
            <span>Desktop Zero-Copy Mount</span>
            <Badge variant="success" className="text-[10px] px-1.5 py-0">
              0 MB Copy
            </Badge>
            {localPaths.length > 0 && (
              <span className="rounded-full bg-accent-soft px-1.5 py-0.5 font-mono text-[10px] font-semibold text-accent tabular-nums">
                {localPaths.length}
              </span>
            )}
          </button>

          <button
            type="button"
            role="tab"
            aria-selected={modeTab === 'upload'}
            onClick={() => setModeTab('upload')}
            className={cn(
              'inline-flex items-center gap-2 rounded-full px-3.5 py-1.5 text-xs font-medium transition-all cursor-pointer select-none',
              modeTab === 'upload'
                ? 'bg-bg-elevated text-text-primary border border-accent/45 shadow-xs gs-glow-accent'
                : 'border border-transparent text-text-muted hover:text-text-primary hover:bg-bg-hover/70',
            )}
          >
            <FileUp
              className={cn(
                'h-3.5 w-3.5 shrink-0',
                modeTab === 'upload' ? 'text-accent' : 'text-text-muted',
              )}
            />
            <span>Resumable Chunked Upload</span>
            <Badge variant="info" className="text-[10px] px-1.5 py-0">
              SHA-256
            </Badge>
            {queue.length > 0 && (
              <span className="rounded-full bg-accent-soft px-1.5 py-0.5 font-mono text-[10px] font-semibold text-accent tabular-nums">
                {queue.length}
              </span>
            )}
          </button>
        </div>

        <div className="flex items-center gap-2 text-[11px] text-text-muted">
          <ShieldCheck className="h-3.5 w-3.5 text-status-ok shrink-0" />
          <span>
            {modeTab === 'local'
              ? 'IMP-01 / SEC-08 · Mounts datasets in-place without disk duplication'
              : 'IMP-02 / IMP-03 · 2 MiB resumable slices with client SHA-256 verification'}
          </span>
        </div>
      </div>

      {/* Main Scrollable Workspace */}
      <div className="flex-1 overflow-auto p-4 md:p-5">
        <div className="mx-auto max-w-6xl space-y-4">
          {/* Shared Target Workspace & Auto-Publish Options */}
          <Card elevated>
            <CardContent className="p-4">
              <div className="grid grid-cols-1 md:grid-cols-12 gap-3.5 items-end">
                <div className="md:col-span-3">
                  <FieldLabel required>Target Workspace</FieldLabel>
                  <Select
                    size="sm"
                    value={workspaceId}
                    onValueChange={setWorkspaceId}
                    placeholder="Select workspace..."
                    options={workspaces.map((w) => ({ value: w.id, label: w.name }))}
                  />
                </div>
                <div className="md:col-span-3">
                  <FieldLabel hint="Blank = sniff .prj / GeoKeys">Declared SRS Override</FieldLabel>
                  <Input
                    inputSize="sm"
                    className="font-mono"
                    placeholder="Auto-detect (or EPSG:4490)"
                    value={declaredSrs}
                    onChange={(e) => setDeclaredSrs(e.target.value)}
                  />
                </div>
                <div className="md:col-span-3 rounded-lg border border-border-subtle bg-bg-panel/70 px-3 py-2">
                  <Switch
                    checked={autoPublish}
                    onCheckedChange={setAutoPublish}
                    label="Auto-Publish Layers"
                  />
                </div>
                <div className="md:col-span-3 rounded-lg border border-border-subtle bg-bg-panel/70 px-3 py-2">
                  <Switch
                    checked={autoStyle}
                    onCheckedChange={setAutoStyle}
                    label="Auto Style & BBox"
                  />
                </div>
              </div>
            </CardContent>
          </Card>

          {/* MODE 1: RESUMABLE CHUNKED UPLOAD */}
          {modeTab === 'upload' && (
            <div className="space-y-4">
              {/* Large Rounded Dashed Dropzone with Cyan Hover Highlight */}
              <div
                onDragOver={(e) => {
                  e.preventDefault();
                  setDragActive(true);
                }}
                onDragLeave={() => setDragActive(false)}
                onDrop={(e) => {
                  e.preventDefault();
                  setDragActive(false);
                  if (e.dataTransfer.files && e.dataTransfer.files.length > 0) {
                    enqueueFiles(Array.from(e.dataTransfer.files));
                  }
                }}
                className={cn(
                  'group relative flex flex-col items-center justify-center rounded-2xl border-2 border-dashed px-6 py-10 text-center transition-all duration-150',
                  dragActive
                    ? 'border-accent bg-accent-soft/40 ring-4 ring-accent/15'
                    : 'border-border-default bg-bg-surface hover:border-accent hover:bg-accent-soft/20',
                )}
              >
                <div
                  className={cn(
                    'mb-3.5 flex h-14 w-14 items-center justify-center rounded-2xl border transition-all duration-150',
                    dragActive
                      ? 'border-accent/60 bg-accent text-text-inverse shadow-sm scale-105'
                      : 'border-accent/30 bg-accent-soft text-accent group-hover:border-accent/55 group-hover:scale-105',
                  )}
                >
                  <Upload className="h-6 w-6" />
                </div>

                <div className="text-sm font-semibold tracking-tight text-text-primary">
                  Drop spatial files or archives here for resumable SHA-256 upload
                </div>
                <p className="mt-1.5 text-xs text-text-muted max-w-xl">
                  Interrupted transfers automatically skip already-verified 2 MiB chunks on retry (IMP-02 / IMP-03). Formats are auto-sniffed and published to the selected workspace.
                </p>

                <div className="mt-4 flex flex-wrap items-center justify-center gap-1.5 max-w-2xl">
                  {FORMAT_CHIPS.map((ext) => (
                    <span
                      key={ext}
                      className="rounded-full border border-border-subtle bg-bg-panel px-2.5 py-0.5 font-mono text-[10px] font-medium text-text-secondary"
                    >
                      {ext}
                    </span>
                  ))}
                </div>

                <div className="mt-5 flex flex-wrap items-center justify-center gap-2.5">
                  <Button
                    size="sm"
                    variant="secondary"
                    leftIcon={<FolderOpen className="h-3.5 w-3.5" />}
                    onClick={() => void handleBrowseUploadFiles()}
                  >
                    Choose Spatial Files
                  </Button>
                  {queue.some((q) => q.status === 'queued' || q.status === 'error') && (
                    <Button
                      size="sm"
                      variant="primary"
                      leftIcon={<Play className="h-3.5 w-3.5" />}
                      onClick={() => void runAllUploads()}
                    >
                      Start / Resume Queue ({queueStats.pending + queueStats.failed})
                    </Button>
                  )}
                </div>
              </div>

              {/* File Transfer Queue Cards */}
              {queue.length > 0 && (
                <div className="space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <h2 className="text-xs font-semibold uppercase tracking-wider text-text-secondary">
                        File Transfer Queue
                      </h2>
                      <Badge variant="default" className="font-mono tabular-nums">
                        {queue.length} file(s) · {formatBytes(queueStats.totalBytes)}
                      </Badge>
                      {queueStats.completed > 0 && (
                        <Badge variant="success" dot>
                          {queueStats.completed} completed
                        </Badge>
                      )}
                      {queueStats.failed > 0 && (
                        <Badge variant="destructive" dot>
                          {queueStats.failed} failed
                        </Badge>
                      )}
                    </div>
                    {queueStats.completed > 0 && (
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() =>
                          setQueue((prev) => prev.filter((item) => item.status !== 'completed'))
                        }
                      >
                        Clear Completed
                      </Button>
                    )}
                  </div>

                  <div className="space-y-2.5">
                    {queue.map((item) => {
                      const statusVariant =
                        item.status === 'completed'
                          ? 'success'
                          : item.status === 'error'
                            ? 'destructive'
                            : item.status === 'uploading'
                              ? 'default'
                              : item.status === 'hashing'
                                ? 'info'
                                : 'secondary';

                      const iconTone =
                        item.status === 'completed'
                          ? 'bg-status-ok-soft text-status-ok border-status-ok/30'
                          : item.status === 'error'
                            ? 'bg-status-err-soft text-status-err border-status-err/30'
                            : item.status === 'uploading' || item.status === 'hashing'
                              ? 'bg-accent-soft text-accent border-accent/30'
                              : 'bg-bg-panel text-text-muted border-border-subtle';

                      return (
                        <Card key={item.id} elevated className="overflow-hidden">
                          <CardContent className="p-3.5 space-y-3">
                            <div className="flex flex-wrap items-center justify-between gap-3">
                              <div className="flex items-center gap-3 min-w-0 flex-1">
                                <div
                                  className={cn(
                                    'flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border',
                                    iconTone,
                                  )}
                                >
                                  <FileCode2 className="h-4 w-4" />
                                </div>
                                <div className="min-w-0 flex-1">
                                  <div className="flex flex-wrap items-center gap-2">
                                    <span className="font-mono text-xs font-semibold text-text-primary truncate">
                                      {item.file.name}
                                    </span>
                                    <Badge variant="outline" className="font-mono tabular-nums">
                                      {formatBytes(item.file.size)}
                                    </Badge>
                                    <Badge variant={statusVariant} dot>
                                      {item.status.toUpperCase()}
                                    </Badge>
                                  </div>
                                  <div className="mt-1 flex flex-wrap items-center gap-3 text-[11px] text-text-muted font-mono tabular-nums">
                                    <span>{item.progress}%</span>
                                    {item.chunksTotal > 0 && (
                                      <span>
                                        {item.chunksDone} / {item.chunksTotal} chunks
                                      </span>
                                    )}
                                    {item.uploadId && (
                                      <span className="truncate max-w-[200px]">
                                        id: {item.uploadId}
                                      </span>
                                    )}
                                  </div>
                                </div>
                              </div>

                              <div className="flex items-center gap-1.5 shrink-0">
                                {(item.status === 'queued' || item.status === 'error') && (
                                  <Button
                                    size="xs"
                                    variant="primary"
                                    leftIcon={
                                      item.status === 'error' ? (
                                        <RotateCcw className="h-3 w-3" />
                                      ) : (
                                        <Play className="h-3 w-3" />
                                      )
                                    }
                                    onClick={() => void runChunkedUpload(item)}
                                  >
                                    {item.status === 'error' ? 'Resume' : 'Upload'}
                                  </Button>
                                )}
                                <Button
                                  size="icon-sm"
                                  variant="ghost"
                                  title="Remove from queue"
                                  className="text-status-err hover:bg-status-err-soft"
                                  onClick={() =>
                                    setQueue((prev) => prev.filter((q) => q.id !== item.id))
                                  }
                                >
                                  <Trash2 className="h-3.5 w-3.5" />
                                </Button>
                              </div>
                            </div>

                            {/* Progress Track */}
                            <div className="h-2 w-full rounded-full bg-bg-active overflow-hidden">
                              <div
                                style={{ width: `${item.progress}%` }}
                                className={cn(
                                  'h-full rounded-full transition-all duration-200',
                                  item.status === 'error'
                                    ? 'bg-status-err'
                                    : item.status === 'completed'
                                      ? 'bg-status-ok'
                                      : 'bg-accent',
                                )}
                              />
                            </div>

                            {item.sha256 && (
                              <div className="gs-code-surface flex items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-[11px]">
                                <span className="text-text-muted shrink-0">SHA-256</span>
                                <span className="truncate text-text-secondary">{item.sha256}</span>
                              </div>
                            )}

                            {item.error && (
                              <div className="flex items-start gap-2 rounded-lg border border-status-err/40 bg-status-err-soft px-3 py-2 text-xs text-status-err">
                                <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                                <span>{item.error}</span>
                              </div>
                            )}

                            {item.report && renderImportReport(item.report)}
                          </CardContent>
                        </Card>
                      );
                    })}
                  </div>
                </div>
              )}
            </div>
          )}

          {/* MODE 2: ZERO-COPY LOCAL PATH REGISTER */}
          {modeTab === 'local' && (
            <div className="space-y-4">
              <Card elevated>
                <CardHeader className="py-3">
                  <div className="flex flex-wrap items-center gap-2">
                    <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-status-ok-soft text-status-ok border border-status-ok/30">
                      <Zap className="h-3.5 w-3.5" />
                    </div>
                    <div>
                      <CardTitle className="text-xs">
                        Zero-Copy Local Dataset Mount (IMP-01 / SEC-08)
                      </CardTitle>
                      <p className="text-[11px] text-text-muted mt-0.5">
                        Registers local files or whole directories in-place with 0 MB copied. Enforces server allowed root directories (SEC-08).
                      </p>
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="xs"
                      variant="secondary"
                      leftIcon={<FolderOpen className="h-3 w-3" />}
                      onClick={() => void handleBrowseLocalPaths(false)}
                    >
                      Pick Files
                    </Button>
                    <Button
                      size="xs"
                      variant="outline"
                      leftIcon={<Layers className="h-3 w-3" />}
                      onClick={() => void handleBrowseLocalPaths(true)}
                    >
                      Pick Directory
                    </Button>
                  </div>
                </CardHeader>

                <CardContent className="space-y-4">
                  {/* Manual Path Entry */}
                  <div className="flex items-center gap-2">
                    <Input
                      inputSize="sm"
                      className="font-mono"
                      placeholder="Enter absolute file or directory path (e.g. D:/geodata/sample_dem.tif)"
                      value={manualPath}
                      onChange={(e) => setManualPath(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' && manualPath.trim()) {
                          e.preventDefault();
                          setLocalPaths((prev) => Array.from(new Set([...prev, manualPath.trim()])));
                          setManualPath('');
                        }
                      }}
                    />
                    <Button
                      size="sm"
                      variant="secondary"
                      leftIcon={<Plus className="h-3.5 w-3.5" />}
                      onClick={() => {
                        if (!manualPath.trim()) return;
                        setLocalPaths((prev) => Array.from(new Set([...prev, manualPath.trim()])));
                        setManualPath('');
                      }}
                    >
                      Add Path
                    </Button>
                  </div>

                  {/* Queued Mount Paths / Empty Drop Hint */}
                  {localPaths.length === 0 ? (
                    <div className="flex flex-col items-center justify-center rounded-2xl border-2 border-dashed border-border-default bg-bg-panel/50 px-6 py-8 text-center transition-colors hover:border-accent hover:bg-accent-soft/15">
                      <div className="mb-2.5 flex h-11 w-11 items-center justify-center rounded-xl border border-status-ok/30 bg-status-ok-soft text-status-ok">
                        <HardDrive className="h-5 w-5" />
                      </div>
                      <div className="text-xs font-semibold text-text-primary">
                        No local dataset paths queued yet
                      </div>
                      <p className="mt-1 text-[11px] text-text-muted max-w-md">
                        Pick local spatial files/directories above, paste an absolute path, or drop files anywhere onto the desktop window for instant zero-copy registration.
                      </p>
                      <div className="mt-3 flex flex-wrap items-center justify-center gap-1.5">
                        {FORMAT_CHIPS.slice(0, 7).map((ext) => (
                          <span
                            key={ext}
                            className="rounded-full border border-border-subtle bg-bg-surface px-2 py-0.5 font-mono text-[10px] text-text-muted"
                          >
                            {ext}
                          </span>
                        ))}
                      </div>
                    </div>
                  ) : (
                    <div className="space-y-2">
                      {localPaths.map((p) => (
                        <div
                          key={p}
                          className="flex items-center justify-between gap-3 rounded-xl border border-border-subtle bg-bg-panel/60 px-3.5 py-2.5 text-xs transition-colors hover:border-border-default"
                        >
                          <div className="flex items-center gap-2.5 min-w-0 flex-1">
                            <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-status-ok/30 bg-status-ok-soft text-status-ok">
                              <HardDrive className="h-3.5 w-3.5" />
                            </span>
                            <code className="font-mono text-text-primary truncate">{p}</code>
                          </div>
                          <div className="flex items-center gap-2 shrink-0">
                            <Badge variant="success" className="text-[10px]">
                              0 MB · In-Place
                            </Badge>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              title="Remove path"
                              className="text-status-err hover:bg-status-err-soft"
                              onClick={() =>
                                setLocalPaths((prev) => prev.filter((x) => x !== p))
                              }
                            >
                              <Trash2 className="h-3.5 w-3.5" />
                            </Button>
                          </div>
                        </div>
                      ))}
                    </div>
                  )}

                  <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border-subtle pt-3">
                    <span className="text-[11px] text-text-muted">
                      {localPaths.length > 0
                        ? `${localPaths.length} local path(s) ready for zero-copy catalog registration`
                        : 'Select at least one local file or folder to register'}
                    </span>
                    <div className="flex items-center gap-2">
                      {localPaths.length > 0 && (
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() => setLocalPaths([])}
                        >
                          Clear All
                        </Button>
                      )}
                      <Button
                        variant="primary"
                        loading={localRegisterMutation.isPending}
                        disabled={localPaths.length === 0 || !workspaceId}
                        leftIcon={<Play className="h-3.5 w-3.5" />}
                        onClick={() => localRegisterMutation.mutate()}
                      >
                        Register {localPaths.length} Path(s) Zero-Copy
                      </Button>
                    </div>
                  </div>
                </CardContent>
              </Card>

              {localReport && renderImportReport(localReport)}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
