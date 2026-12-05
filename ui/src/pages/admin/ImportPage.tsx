import { useEffect, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  CheckCircle2,
  FileUp,
  FolderOpen,
  HardDrive,
  Layers,
  Map as MapIcon,
  Play,
  Plus,
  RotateCcw,
  Trash2,
  Upload,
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
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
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

const SUPPORTED_FORMATS = '.shp, .zip, .gpkg, .geojson, .fgb, .parquet, .csv, .tif, .tiff, .cog, .pmtiles, .mbtiles';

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
          extensions: ['shp', 'zip', 'gpkg', 'geojson', 'json', 'fgb', 'parquet', 'csv', 'tif', 'tiff', 'pmtiles', 'mbtiles'],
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

  const renderImportReport = (report: ImportReport) => (
    <Card>
      <CardHeader className="py-2.5">
        <CardTitle className="flex items-center gap-1.5 text-xs">
          <CheckCircle2 className="h-3.5 w-3.5 text-status-ok" />
          Import Report
        </CardTitle>
        <div className="flex items-center gap-1.5">
          <Badge variant="info">{report.imported_stores.length} store(s)</Badge>
          <Badge variant="success">{report.published_layers.length} layer(s)</Badge>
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
            <div className="text-[11px] font-medium text-text-muted">Published Layers</div>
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
          <div className="rounded border border-status-warn/40 bg-status-warn/10 p-2.5 space-y-1 text-status-warn">
            {report.warnings.map((w, i) => (
              <div key={i} className="flex items-start gap-1.5">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                <span>{w}</span>
              </div>
            ))}
          </div>
        )}
        {report.errors.length > 0 && (
          <div className="rounded border border-status-err/40 bg-status-err/10 p-2.5 space-y-1 text-status-err">
            {report.errors.map((e, i) => (
              <div key={i}>{e}</div>
            ))}
          </div>
        )}
      </CardContent>
    </Card>
  );

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Spatial Import Center"
        subtitle="Drag-and-drop resumable SHA-256 chunked upload or zero-copy local path registration with auto format sniffing & publishing."
        icon={<Upload className="h-4 w-4" />}
        badge={
          <Badge variant={platform.isDesktop() ? 'success' : 'secondary'}>
            {platform.isDesktop() ? 'Zero-Copy Local + Upload' : 'Chunked Resumable Upload'}
          </Badge>
        }
      />

      {/* Shared Target Workspace & Auto-Publish Options */}
      <div className="grid grid-cols-1 md:grid-cols-4 gap-3 border-b border-border-subtle bg-bg-panel/40 px-4 py-3 shrink-0 items-end">
        <div>
          <FieldLabel required>Target Workspace</FieldLabel>
          <Select
            size="sm"
            value={workspaceId}
            onValueChange={setWorkspaceId}
            placeholder="Select workspace..."
            options={workspaces.map((w) => ({ value: w.id, label: w.name }))}
          />
        </div>
        <div>
          <FieldLabel hint="Leave blank to sniff from .prj / GeoKeys">Declared SRS Override</FieldLabel>
          <Input
            inputSize="sm"
            className="font-mono"
            placeholder="Auto-detect (or EPSG:4490)"
            value={declaredSrs}
            onChange={(e) => setDeclaredSrs(e.target.value)}
          />
        </div>
        <div className="pb-1">
          <Switch
            checked={autoPublish}
            onCheckedChange={setAutoPublish}
            label="Auto-Publish Layers"
          />
        </div>
        <div className="pb-1">
          <Switch
            checked={autoStyle}
            onCheckedChange={setAutoStyle}
            label="Auto Default Style & BBox"
          />
        </div>
      </div>

      <Tabs
        value={modeTab}
        onValueChange={(v) => setModeTab(v as 'upload' | 'local')}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <TabsList className="shrink-0">
          <TabsTrigger value="upload">
            <FileUp className="h-3.5 w-3.5" />
            Resumable Chunked Upload ({queue.length})
          </TabsTrigger>
          <TabsTrigger value="local">
            <HardDrive className="h-3.5 w-3.5" />
            Zero-Copy Local Path Register ({localPaths.length})
          </TabsTrigger>
        </TabsList>

        {/* TAB 1: CHUNKED RESUMABLE UPLOAD */}
        <TabsContent value="upload" className="flex-1 overflow-auto p-4 space-y-4">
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
              'flex flex-col items-center justify-center rounded-lg border-2 border-dashed px-6 py-8 text-center transition-colors',
              dragActive
                ? 'border-accent bg-accent-soft/40'
                : 'border-border-default bg-bg-surface hover:border-border-strong',
            )}
          >
            <Upload className="h-8 w-8 text-accent mb-2" />
            <div className="text-xs font-semibold text-text-primary">
              Drop spatial archives or files here for resumable SHA-256 chunked upload
            </div>
            <p className="mt-1 text-[11px] text-text-muted max-w-lg">
              Supported: {SUPPORTED_FORMATS}. Interrupted transfers automatically skip already-verified chunks on retry (IMP-02 / IMP-03).
            </p>
            <div className="mt-3 flex items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                leftIcon={<FolderOpen className="h-3.5 w-3.5" />}
                onClick={() => void handleBrowseUploadFiles()}
              >
                Choose Files
              </Button>
              {queue.some((q) => q.status === 'queued' || q.status === 'error') && (
                <Button
                  size="sm"
                  variant="primary"
                  leftIcon={<Play className="h-3.5 w-3.5" />}
                  onClick={() => void runAllUploads()}
                >
                  Start / Resume Queue
                </Button>
              )}
            </div>
          </div>

          {queue.length > 0 && (
            <div className="space-y-2.5">
              {queue.map((item) => (
                <Card key={item.id}>
                  <CardContent className="p-3 space-y-2">
                    <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="font-mono font-medium text-text-primary truncate">
                          {item.file.name}
                        </span>
                        <Badge variant="outline" className="tabular-nums">
                          {formatBytes(item.file.size)}
                        </Badge>
                        <Badge
                          variant={
                            item.status === 'completed'
                              ? 'success'
                              : item.status === 'error'
                                ? 'destructive'
                                : item.status === 'uploading' || item.status === 'hashing'
                                  ? 'info'
                                  : 'secondary'
                          }
                        >
                          {item.status.toUpperCase()}
                        </Badge>
                        {item.chunksTotal > 0 && (
                          <span className="font-mono text-[11px] text-text-muted">
                            {item.chunksDone}/{item.chunksTotal} chunks
                          </span>
                        )}
                      </div>
                      <div className="flex items-center gap-1">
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
                          className="text-status-err"
                          onClick={() => setQueue((prev) => prev.filter((q) => q.id !== item.id))}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                    </div>

                    <div className="h-1.5 w-full rounded-full bg-bg-active overflow-hidden">
                      <div
                        style={{ width: `${item.progress}%` }}
                        className={cn(
                          'h-full rounded-full transition-all',
                          item.status === 'error'
                            ? 'bg-status-err'
                            : item.status === 'completed'
                              ? 'bg-status-ok'
                              : 'bg-accent',
                        )}
                      />
                    </div>

                    {item.sha256 && (
                      <div className="font-mono text-[10px] text-text-muted">
                        SHA-256: {item.sha256}
                      </div>
                    )}
                    {item.error && (
                      <div className="text-[11px] text-status-err">{item.error}</div>
                    )}
                    {item.report && renderImportReport(item.report)}
                  </CardContent>
                </Card>
              ))}
            </div>
          )}
        </TabsContent>

        {/* TAB 2: ZERO-COPY LOCAL PATH REGISTER */}
        <TabsContent value="local" className="flex-1 overflow-auto p-4 space-y-4">
          <Card>
            <CardHeader className="py-2.5">
              <CardTitle className="flex items-center gap-1.5 text-xs">
                <Layers className="h-3.5 w-3.5 text-accent" />
                Zero-Copy Local Dataset Registration (IMP-01 / SEC-08)
              </CardTitle>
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
                  leftIcon={<FolderOpen className="h-3 w-3" />}
                  onClick={() => void handleBrowseLocalPaths(true)}
                >
                  Pick Directory
                </Button>
              </div>
            </CardHeader>
            <CardContent className="space-y-3">
              <p className="text-xs text-text-muted">
                Registers local files or whole directories in place without copying gigabytes of data. Server enforces configured allowed root directories (SEC-08).
              </p>

              <div className="flex items-center gap-2">
                <Input
                  inputSize="sm"
                  className="font-mono"
                  placeholder="Enter absolute file or folder path (e.g. D:/geodata/sample_dem.tif)"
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

              <div className="rounded-md border border-border-subtle divide-y divide-border-subtle bg-bg-panel/40">
                {localPaths.length === 0 ? (
                  <div className="p-6 text-center text-xs text-text-muted">
                    No local paths queued yet. Pick files/directories or drop spatial files onto the window.
                  </div>
                ) : (
                  localPaths.map((p) => (
                    <div key={p} className="flex items-center justify-between gap-2 px-3 py-2 text-xs">
                      <code className="font-mono text-text-primary truncate">{p}</code>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        className="text-status-err"
                        onClick={() => setLocalPaths((prev) => prev.filter((x) => x !== p))}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  ))
                )}
              </div>

              <div className="flex justify-end">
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
            </CardContent>
          </Card>

          {localReport && renderImportReport(localReport)}
        </TabsContent>
      </Tabs>
    </div>
  );
}
