import { useEffect, useMemo, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowRight,
  Check,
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
  Sparkles,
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

const UPLOAD_STATUS_LABELS: Record<UploadQueueItem['status'], string> = {
  queued: '待上传',
  hashing: '校验文件指纹',
  uploading: '分片上传中',
  completed: '已发布',
  error: '上传失败',
};

const IMPORT_GUIDE_STEPS = [
  {
    num: 1,
    title: '1. 选择/拖入空间文件',
    desc: '拖放或选取矢量、影像与瓦片文件',
  },
  {
    num: 2,
    title: '2. 确认工作区与坐标系',
    desc: '选择工作区，坐标系自动识别',
  },
  {
    num: 3,
    title: '3. 一键自动建层并预览',
    desc: '自动发布标准 OGC 图层并在地图查看',
  },
] as const;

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
      toast.error('请先选择目标工作区');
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
        '数据导入并发布完成',
        `${item.file.name}：已自动发布 ${report.published_layers.length} 个图层`,
      );
      invalidateCatalog();
    } catch (err) {
      const msg = err instanceof Error ? err.message : '上传失败';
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
      if (!workspaceId) throw new Error('请先选择目标工作区');
      if (localPaths.length === 0) throw new Error('请至少添加一个本地空间文件或目录路径');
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
        '零拷贝直连挂载完成',
        `已接入 ${report.imported_stores.length} 个存储，自动发布 ${report.published_layers.length} 个图层`,
      );
      invalidateCatalog();
    },
  });

  const handleBrowseUploadFiles = async () => {
    const res = await platform.openFileDialog({
      title: '选择要导入的空间数据文件',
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
      title: directory ? '选择空间数据目录' : '选择本地空间数据文件',
      multiple: !directory,
      directory,
    });
    if (res.cancelled) return;
    if (res.paths.length > 0) {
      setLocalPaths((prev) => Array.from(new Set([...prev, ...res.paths])));
    } else if (res.files.length > 0) {
      // Browser fallback cannot obtain absolute OS paths -> route to chunked upload
      toast.info('检测到浏览器模式', '已自动切换为断点续传分片上传模式。');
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

  // Derive active visual step for the 3-step onboarding bar
  const hasQueuedSource = modeTab === 'local' ? localPaths.length > 0 : queue.length > 0;
  const hasPublishedResult =
    Boolean(localReport && localReport.published_layers.length > 0) ||
    queue.some((q) => q.status === 'completed');
  const currentStep = hasPublishedResult ? 3 : hasQueuedSource ? 2 : 1;

  const renderImportReport = (report: ImportReport) => {
    const primaryLayer = report.published_layers[0];
    return (
      <Card className="border-status-ok/40 bg-bg-surface shadow-sm">
        <CardHeader className="bg-status-ok-soft/45 border-b border-status-ok/25 flex-wrap gap-3">
          <div className="flex items-center gap-3">
            <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-status-ok text-text-inverse shadow-xs">
              <CheckCircle2 className="h-5 w-5" />
            </span>
            <div>
              <CardTitle className="text-base font-semibold text-text-primary">
                导入与建层完成
              </CardTitle>
              <p className="text-sm text-text-secondary mt-0.5">
                已注册 {report.imported_stores.length} 个数据存储，自动发布{' '}
                {report.published_layers.length} 个地图图层
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Badge variant="info">{report.imported_stores.length} 个存储</Badge>
            <Badge variant="success" dot>
              {report.published_layers.length} 个图层
            </Badge>
            {report.warnings.length > 0 && (
              <Badge variant="warning">{report.warnings.length} 条提示</Badge>
            )}
            {report.errors.length > 0 && (
              <Badge variant="destructive">{report.errors.length} 条错误</Badge>
            )}
          </div>
        </CardHeader>

        <CardContent className="p-6 space-y-5 text-sm">
          {report.published_layers.length > 0 && (
            <div className="space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-status-ok/30 bg-status-ok-soft/25 p-4">
                <div className="space-y-1">
                  <div className="text-sm font-semibold text-text-primary">
                    图层已就绪，可直接打开地图查看渲染效果
                  </div>
                  <div className="text-xs text-text-secondary">
                    点击右侧按钮立即在地图工作台预览，支持缩放、属性点选与样式微调
                  </div>
                </div>
                <Button
                  size="lg"
                  variant="primary"
                  leftIcon={<MapIcon className="h-4 w-4" />}
                  onClick={() =>
                    navigate(
                      primaryLayer
                        ? `/map?layer=${encodeURIComponent(primaryLayer)}`
                        : '/map',
                    )
                  }
                >
                  在地图工作台立即预览 →
                </Button>
              </div>

              <div className="space-y-2">
                <div className="text-xs font-medium text-text-secondary">
                  本次发布的图层列表（点击可定位预览单个图层）：
                </div>
                <div className="flex flex-wrap gap-2">
                  {report.published_layers.map((layerName) => (
                    <Button
                      key={layerName}
                      size="sm"
                      variant="subtle"
                      leftIcon={<MapIcon className="h-3.5 w-3.5" />}
                      onClick={() => navigate(`/map?layer=${encodeURIComponent(layerName)}`)}
                    >
                      {layerName}
                    </Button>
                  ))}
                </div>
              </div>
            </div>
          )}

          {report.warnings.length > 0 && (
            <div className="rounded-xl border border-status-warn/40 bg-status-warn-soft p-4 space-y-2 text-sm text-status-warn">
              {report.warnings.map((w, i) => (
                <div key={i} className="flex items-start gap-2.5">
                  <AlertTriangle className="h-4 w-4 shrink-0 mt-0.5" />
                  <span>{w}</span>
                </div>
              ))}
            </div>
          )}

          {report.errors.length > 0 && (
            <div className="rounded-xl border border-status-err/40 bg-status-err-soft p-4 space-y-2 text-sm text-status-err">
              {report.errors.map((e, i) => (
                <div key={i} className="flex items-start gap-2.5">
                  <AlertTriangle className="h-4 w-4 shrink-0 mt-0.5" />
                  <span>{e}</span>
                </div>
              ))}
            </div>
          )}
        </CardContent>
      </Card>
    );
  };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="数据导入与一键发布"
        subtitle="把本地 Shapefile、GeoPackage、GeoJSON 或 GeoTIFF 影像直接拖进来，系统将自动识别格式、建立图层并开放标准地图服务。"
        icon={<Upload className="h-5 w-5" />}
        badge={
          <Badge variant={platform.isDesktop() ? 'success' : 'info'} dot>
            {platform.isDesktop() ? '桌面零拷贝直连 + 断点上传' : 'SHA-256 断点续传'}
          </Badge>
        }
      />

      {/* Main Scrollable Workspace */}
      <div className="flex-1 overflow-auto">
        <div className="max-w-5xl mx-auto p-6 space-y-6">
          {/* Top 3-Step Clear Onboarding Progress Strip */}
          <div className="rounded-2xl border border-border-subtle bg-bg-surface p-5 shadow-xs">
            <div className="grid grid-cols-1 md:grid-cols-3 gap-4 items-center">
              {IMPORT_GUIDE_STEPS.map((st, idx) => {
                const isDone = currentStep > st.num || (st.num === 3 && hasPublishedResult);
                const isActive = currentStep === st.num && !isDone;
                return (
                  <div key={st.num} className="flex items-center gap-3">
                    <div
                      className={cn(
                        'flex flex-1 items-center gap-3.5 rounded-xl border px-4 py-3.5 transition-colors',
                        isDone
                          ? 'border-status-ok/40 bg-status-ok-soft/45'
                          : isActive
                            ? 'border-accent/55 bg-accent-soft/45 shadow-2xs'
                            : 'border-border-subtle bg-bg-panel/60',
                      )}
                    >
                      <div
                        className={cn(
                          'flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-sm font-bold',
                          isDone
                            ? 'bg-status-ok text-text-inverse'
                            : isActive
                              ? 'bg-accent text-text-inverse'
                              : 'bg-bg-elevated text-text-muted border border-border-default',
                        )}
                      >
                        {isDone ? <Check className="h-4 w-4" /> : st.num}
                      </div>
                      <div className="min-w-0">
                        <div
                          className={cn(
                            'text-sm font-semibold leading-snug',
                            isDone
                              ? 'text-status-ok'
                              : isActive
                                ? 'text-text-primary'
                                : 'text-text-secondary',
                          )}
                        >
                          {st.title}
                        </div>
                        <p className="text-xs text-text-muted mt-0.5 leading-normal">
                          {st.desc}
                        </p>
                      </div>
                    </div>
                    {idx < IMPORT_GUIDE_STEPS.length - 1 && (
                      <ArrowRight className="hidden md:block h-4 w-4 shrink-0 text-text-subtle" />
                    )}
                  </div>
                );
              })}
            </div>
          </div>

          {/* Mode Switch Bar + Plain-Chinese Desktop Zero-Copy Tip */}
          <div className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-border-subtle bg-bg-surface px-5 py-4 shadow-xs">
            <div
              role="tablist"
              aria-label="数据导入模式"
              className="inline-flex flex-wrap items-center gap-1.5 rounded-xl border border-border-default bg-bg-panel p-1"
            >
              <button
                type="button"
                role="tab"
                aria-selected={modeTab === 'local'}
                onClick={() => setModeTab('local')}
                className={cn(
                  'inline-flex items-center gap-2 rounded-lg px-4 py-2 text-sm font-medium transition-all cursor-pointer select-none',
                  modeTab === 'local'
                    ? 'bg-bg-elevated text-text-primary border border-accent/45 shadow-xs'
                    : 'border border-transparent text-text-muted hover:text-text-primary hover:bg-bg-hover/70',
                )}
              >
                <HardDrive
                  className={cn(
                    'h-4 w-4 shrink-0',
                    modeTab === 'local' ? 'text-accent' : 'text-text-muted',
                  )}
                />
                <span>桌面直连模式（零拷贝）</span>
                <Badge variant="success">不占空间</Badge>
                {localPaths.length > 0 && (
                  <span className="rounded-full bg-accent-soft px-2 py-0.5 font-mono text-xs font-semibold text-accent tabular-nums">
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
                  'inline-flex items-center gap-2 rounded-lg px-4 py-2 text-sm font-medium transition-all cursor-pointer select-none',
                  modeTab === 'upload'
                    ? 'bg-bg-elevated text-text-primary border border-accent/45 shadow-xs'
                    : 'border border-transparent text-text-muted hover:text-text-primary hover:bg-bg-hover/70',
                )}
              >
                <FileUp
                  className={cn(
                    'h-4 w-4 shrink-0',
                    modeTab === 'upload' ? 'text-accent' : 'text-text-muted',
                  )}
                />
                <span>网页分片上传（断点续传）</span>
                <Badge variant="info">SHA-256</Badge>
                {queue.length > 0 && (
                  <span className="rounded-full bg-accent-soft px-2 py-0.5 font-mono text-xs font-semibold text-accent tabular-nums">
                    {queue.length}
                  </span>
                )}
              </button>
            </div>

            <div className="flex items-center gap-2 text-sm text-text-secondary">
              <ShieldCheck className="h-4 w-4 text-status-ok shrink-0" />
              <span>
                {modeTab === 'local'
                  ? '桌面模式直接读取原文件，不占用额外磁盘空间'
                  : '大文件自动按 2 MiB 分片校验，网络中断后可续传'}
              </span>
            </div>
          </div>

          {/* STEP 1: LARGE AIRY DROPZONE / FILE PICKER */}
          {modeTab === 'upload' && (
            <div className="space-y-6">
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
                  'group relative flex flex-col items-center justify-center rounded-2xl border-2 border-dashed py-12 px-8 text-center transition-all duration-150',
                  dragActive
                    ? 'border-accent bg-accent-soft/40 ring-4 ring-accent/15'
                    : 'border-border-default bg-bg-surface hover:border-accent hover:bg-accent-soft/15',
                )}
              >
                <div
                  className={cn(
                    'mb-4 flex h-16 w-16 items-center justify-center rounded-2xl border transition-all duration-150',
                    dragActive
                      ? 'border-accent/60 bg-accent text-text-inverse shadow-sm scale-105'
                      : 'border-accent/30 bg-accent-soft text-accent group-hover:border-accent/55 group-hover:scale-105',
                  )}
                >
                  <Upload className="h-7 w-7" />
                </div>

                <div className="text-base font-semibold tracking-tight text-text-primary">
                  将空间数据文件拖放到此处，或点击下方按钮选择文件
                </div>
                <p className="mt-2 text-sm text-text-secondary max-w-2xl leading-relaxed">
                  支持 Shapefile (.shp / .zip)、GeoPackage (.gpkg)、GeoJSON、GeoTIFF 遥感影像 (.tif / .cog)、FlatGeobuf、GeoParquet、PMTiles / MBTiles 瓦片包及 CSV 点位表。系统会自动识别格式与坐标系并建层发布。
                </p>

                <div className="mt-5 flex flex-wrap items-center justify-center gap-2 max-w-2xl">
                  {FORMAT_CHIPS.map((ext) => (
                    <span
                      key={ext}
                      className="rounded-full border border-border-subtle bg-bg-panel px-3 py-1 font-mono text-xs font-medium text-text-secondary"
                    >
                      {ext}
                    </span>
                  ))}
                </div>

                <div className="mt-7 flex flex-wrap items-center justify-center gap-3">
                  <Button
                    size="lg"
                    variant="primary"
                    leftIcon={<FolderOpen className="h-4 w-4" />}
                    onClick={() => void handleBrowseUploadFiles()}
                  >
                    选择本地文件
                  </Button>
                  {queue.some((q) => q.status === 'queued' || q.status === 'error') && (
                    <Button
                      size="lg"
                      variant="secondary"
                      leftIcon={<Play className="h-4 w-4" />}
                      onClick={() => void runAllUploads()}
                    >
                      开始上传并发布 ({queueStats.pending + queueStats.failed})
                    </Button>
                  )}
                </div>
              </div>
            </div>
          )}

          {modeTab === 'local' && (
            <div className="space-y-6">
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
                    setModeTab('upload');
                    enqueueFiles(Array.from(e.dataTransfer.files));
                  }
                }}
                className={cn(
                  'group relative flex flex-col items-center justify-center rounded-2xl border-2 border-dashed py-12 px-8 text-center transition-all duration-150',
                  dragActive
                    ? 'border-accent bg-accent-soft/40 ring-4 ring-accent/15'
                    : 'border-border-default bg-bg-surface hover:border-accent hover:bg-accent-soft/15',
                )}
              >
                <div className="mb-4 flex h-16 w-16 items-center justify-center rounded-2xl border border-status-ok/35 bg-status-ok-soft text-status-ok transition-transform group-hover:scale-105">
                  <HardDrive className="h-7 w-7" />
                </div>

                <div className="text-base font-semibold tracking-tight text-text-primary">
                  选择或拖入本地空间文件与目录，直接挂载建层
                </div>
                <p className="mt-2 text-sm text-text-secondary max-w-2xl leading-relaxed">
                  桌面模式直接读取原文件，不占用额外磁盘空间。支持 Shapefile、GeoPackage、GeoJSON、GeoTIFF / COG 影像、GeoParquet、FlatGeobuf 及整个数据文件夹批量接入。
                </p>

                <div className="mt-5 flex flex-wrap items-center justify-center gap-2 max-w-2xl">
                  {FORMAT_CHIPS.map((ext) => (
                    <span
                      key={ext}
                      className="rounded-full border border-border-subtle bg-bg-panel px-3 py-1 font-mono text-xs font-medium text-text-secondary"
                    >
                      {ext}
                    </span>
                  ))}
                </div>

                <div className="mt-7 flex flex-wrap items-center justify-center gap-3">
                  <Button
                    size="lg"
                    variant="primary"
                    leftIcon={<FolderOpen className="h-4 w-4" />}
                    onClick={() => void handleBrowseLocalPaths(false)}
                  >
                    选择本地文件
                  </Button>
                  <Button
                    size="lg"
                    variant="secondary"
                    leftIcon={<Layers className="h-4 w-4" />}
                    onClick={() => void handleBrowseLocalPaths(true)}
                  >
                    选择整个文件夹
                  </Button>
                </div>

                {/* Manual Path Quick Input */}
                <div className="mt-7 w-full max-w-2xl border-t border-border-subtle pt-5">
                  <div className="flex flex-col sm:flex-row items-stretch sm:items-center gap-2.5">
                    <Input
                      className="font-mono flex-1"
                      placeholder="也可直接粘贴本地绝对路径，例如 D:/geodata/cities.shp"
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
                      size="md"
                      variant="outline"
                      leftIcon={<Plus className="h-4 w-4" />}
                      onClick={() => {
                        if (!manualPath.trim()) return;
                        setLocalPaths((prev) => Array.from(new Set([...prev, manualPath.trim()])));
                        setManualPath('');
                      }}
                    >
                      添加路径
                    </Button>
                  </div>
                </div>
              </div>
            </div>
          )}

          {/* STEP 2: TARGET WORKSPACE & AUTO-PUBLISH OPTIONS */}
          <Card elevated>
            <CardHeader>
              <div className="flex items-center gap-2.5">
                <Sparkles className="h-4 w-4 text-accent" />
                <CardTitle>步骤 2 · 确认工作区与发布选项</CardTitle>
              </div>
              {workspaces.length === 0 && !workspacesQuery.isLoading && (
                <Button size="sm" variant="outline" onClick={() => navigate('/workspaces')}>
                  先去创建工作区
                </Button>
              )}
            </CardHeader>
            <CardContent className="p-6 space-y-5">
              <div className="grid grid-cols-1 md:grid-cols-2 gap-5">
                <div>
                  <FieldLabel required hint="图层将发布到此工作区下">
                    目标工作区
                  </FieldLabel>
                  <Select
                    value={workspaceId}
                    onValueChange={setWorkspaceId}
                    placeholder="请选择工作区..."
                    options={workspaces.map((w) => ({ value: w.id, label: w.name }))}
                  />
                </div>
                <div>
                  <FieldLabel hint="留空则自动读取 .prj / GeoTIFF 坐标系">
                    强制指定坐标系（可选）
                  </FieldLabel>
                  <Input
                    className="font-mono"
                    placeholder="默认自动识别（也可填 EPSG:4490 / EPSG:4326）"
                    value={declaredSrs}
                    onChange={(e) => setDeclaredSrs(e.target.value)}
                  />
                </div>
              </div>

              <div className="grid grid-cols-1 md:grid-cols-2 gap-5">
                <div className="rounded-xl border border-border-subtle bg-bg-panel/70 px-4 py-3.5">
                  <Switch
                    checked={autoPublish}
                    onCheckedChange={setAutoPublish}
                    label="导入后自动发布为地图图层"
                    description="自动创建数据存储与 OGC 图层，无需再手动逐个配置"
                  />
                </div>
                <div className="rounded-xl border border-border-subtle bg-bg-panel/70 px-4 py-3.5">
                  <Switch
                    checked={autoStyle}
                    onCheckedChange={setAutoStyle}
                    label="自动匹配默认样式并计算边界"
                    description="根据点/线/面/栅格类型自动赋予美观样式与地图缩放范围"
                  />
                </div>
              </div>
            </CardContent>
          </Card>

          {/* STEP 3A: UPLOAD QUEUE LIST (14px legible typography) */}
          {modeTab === 'upload' && queue.length > 0 && (
            <div className="space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2.5">
                  <h2 className="text-base font-semibold text-text-primary">
                    待传输与发布列表
                  </h2>
                  <Badge variant="default" className="font-mono tabular-nums">
                    共 {queue.length} 个文件 · {formatBytes(queueStats.totalBytes)}
                  </Badge>
                  {queueStats.completed > 0 && (
                    <Badge variant="success" dot>
                      已完成 {queueStats.completed}
                    </Badge>
                  )}
                  {queueStats.failed > 0 && (
                    <Badge variant="destructive" dot>
                      失败 {queueStats.failed}
                    </Badge>
                  )}
                </div>

                <div className="flex items-center gap-2">
                  {queueStats.completed > 0 && (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() =>
                        setQueue((prev) => prev.filter((item) => item.status !== 'completed'))
                      }
                    >
                      清理已完成项
                    </Button>
                  )}
                  {queue.some((q) => q.status === 'queued' || q.status === 'error') && (
                    <Button
                      size="md"
                      variant="primary"
                      leftIcon={<Play className="h-4 w-4" />}
                      onClick={() => void runAllUploads()}
                    >
                      一键上传并建层 ({queueStats.pending + queueStats.failed})
                    </Button>
                  )}
                </div>
              </div>

              <div className="space-y-4">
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
                      <CardContent className="p-5 space-y-4 text-sm">
                        <div className="flex flex-wrap items-center justify-between gap-4">
                          <div className="flex items-center gap-3.5 min-w-0 flex-1">
                            <div
                              className={cn(
                                'flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border',
                                iconTone,
                              )}
                            >
                              <FileCode2 className="h-5 w-5" />
                            </div>
                            <div className="min-w-0 flex-1">
                              <div className="flex flex-wrap items-center gap-2.5">
                                <span className="font-mono text-sm font-semibold text-text-primary truncate">
                                  {item.file.name}
                                </span>
                                <Badge variant="outline" className="font-mono tabular-nums">
                                  {formatBytes(item.file.size)}
                                </Badge>
                                <Badge variant={statusVariant} dot>
                                  {UPLOAD_STATUS_LABELS[item.status]}
                                </Badge>
                              </div>
                              <div className="mt-1.5 flex flex-wrap items-center gap-4 text-xs text-text-muted font-mono tabular-nums">
                                <span>进度 {item.progress}%</span>
                                {item.chunksTotal > 0 && (
                                  <span>
                                    分片 {item.chunksDone} / {item.chunksTotal}
                                  </span>
                                )}
                                {item.uploadId && (
                                  <span className="truncate max-w-[240px]">
                                    会话 ID: {item.uploadId}
                                  </span>
                                )}
                              </div>
                            </div>
                          </div>

                          <div className="flex items-center gap-2 shrink-0">
                            {(item.status === 'queued' || item.status === 'error') && (
                              <Button
                                size="sm"
                                variant="primary"
                                leftIcon={
                                  item.status === 'error' ? (
                                    <RotateCcw className="h-3.5 w-3.5" />
                                  ) : (
                                    <Play className="h-3.5 w-3.5" />
                                  )
                                }
                                onClick={() => void runChunkedUpload(item)}
                              >
                                {item.status === 'error' ? '断点续传' : '立即上传'}
                              </Button>
                            )}
                            <Button
                              size="icon"
                              variant="ghost"
                              title="从队列移除"
                              className="text-status-err hover:bg-status-err-soft"
                              onClick={() =>
                                setQueue((prev) => prev.filter((q) => q.id !== item.id))
                              }
                            >
                              <Trash2 className="h-4 w-4" />
                            </Button>
                          </div>
                        </div>

                        {/* Progress Track */}
                        <div className="h-2.5 w-full rounded-full bg-bg-active overflow-hidden">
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
                          <div className="gs-code-surface flex items-center justify-between gap-3 rounded-lg px-3 py-2 text-xs">
                            <span className="text-text-muted shrink-0">SHA-256 指纹</span>
                            <span className="truncate text-text-secondary font-mono">
                              {item.sha256}
                            </span>
                          </div>
                        )}

                        {item.error && (
                          <div className="flex items-start gap-2.5 rounded-xl border border-status-err/40 bg-status-err-soft px-4 py-3 text-sm text-status-err">
                            <AlertTriangle className="h-4 w-4 shrink-0 mt-0.5" />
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

          {/* STEP 3B: ZERO-COPY LOCAL QUEUE LIST (14px legible typography) */}
          {modeTab === 'local' && (
            <div className="space-y-5">
              {localPaths.length > 0 && (
                <Card elevated>
                  <CardHeader>
                    <div className="flex items-center gap-2.5">
                      <HardDrive className="h-4 w-4 text-status-ok" />
                      <CardTitle>待挂载本地文件列表 ({localPaths.length})</CardTitle>
                    </div>
                    <Button size="sm" variant="ghost" onClick={() => setLocalPaths([])}>
                      清空列表
                    </Button>
                  </CardHeader>

                  <CardContent className="p-6 space-y-4">
                    <div className="space-y-3">
                      {localPaths.map((p) => (
                        <div
                          key={p}
                          className="flex items-center justify-between gap-4 rounded-xl border border-border-subtle bg-bg-panel/60 px-4 py-3.5 text-sm transition-colors hover:border-border-default"
                        >
                          <div className="flex items-center gap-3 min-w-0 flex-1">
                            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-status-ok/30 bg-status-ok-soft text-status-ok">
                              <HardDrive className="h-4 w-4" />
                            </span>
                            <code className="font-mono text-sm text-text-primary truncate">
                              {p}
                            </code>
                          </div>
                          <div className="flex items-center gap-2.5 shrink-0">
                            <Badge variant="success">零拷贝直读</Badge>
                            <Button
                              size="icon"
                              variant="ghost"
                              title="移除路径"
                              className="text-status-err hover:bg-status-err-soft"
                              onClick={() =>
                                setLocalPaths((prev) => prev.filter((x) => x !== p))
                              }
                            >
                              <Trash2 className="h-4 w-4" />
                            </Button>
                          </div>
                        </div>
                      ))}
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-4 border-t border-border-subtle pt-5">
                      <span className="text-sm text-text-secondary">
                        已就绪 {localPaths.length} 个本地路径，桌面模式直接读取原文件，不占用额外磁盘空间
                      </span>
                      <Button
                        size="lg"
                        variant="primary"
                        loading={localRegisterMutation.isPending}
                        disabled={localPaths.length === 0 || !workspaceId}
                        leftIcon={<Play className="h-4 w-4" />}
                        onClick={() => localRegisterMutation.mutate()}
                      >
                        一键挂载并自动建层 ({localPaths.length})
                      </Button>
                    </div>
                  </CardContent>
                </Card>
              )}

              {localReport && renderImportReport(localReport)}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
