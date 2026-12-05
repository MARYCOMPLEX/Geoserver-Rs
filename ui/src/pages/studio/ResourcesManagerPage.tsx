import React, { Suspense, useEffect, useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Code2,
  Copy,
  FileCode2,
  FileText,
  FolderOpen,
  Image as ImageIcon,
  Plus,
  RefreshCw,
  Save,
  Search,
  Trash2,
  Type,
  Upload,
} from 'lucide-react';
import { apiClient, queryKeys, type ManagedResourceFile } from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  Select,
  Slider,
  SplitPane,
  Tabs,
  TabsList,
  TabsTrigger,
  cn,
  formatBytes,
} from '@/components/ui';
import { formatRelativeTime, useStudioTr } from './studioUtils';

const LazyMonacoCodeEditor = React.lazy(() =>
  import('@/components/editor/MonacoCodeEditor').then((m) => ({ default: m.MonacoCodeEditor })),
);

type CategoryFilter = 'all' | ManagedResourceFile['category'];

const DEFAULT_SVG_STARTER = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="32" height="32">
  <circle cx="16" cy="16" r="12" fill="#0284c7" stroke="#ffffff" stroke-width="2.5" />
  <circle cx="16" cy="16" r="4" fill="#ffffff" />
</svg>`;

const DEFAULT_MINIJINJA_STARTER = `{# GeoServer-RS Offline MiniJinja GetFeatureInfo Template #}
<div class="gs-feature-card">
  <h3>{{ layer.title | default(layer.name) }}</h3>
  <dl>
    <dt>Feature ID</dt>
    <dd>{{ feature.id }}</dd>
    {% for key, val in feature.properties | items %}
      <dt>{{ key }}</dt>
      <dd>{{ val }}</dd>
    {% endfor %}
  </dl>
</div>`;

function categoryIcon(cat: ManagedResourceFile['category']) {
  switch (cat) {
    case 'icons':
      return <ImageIcon className="h-4 w-4 text-accent" />;
    case 'fonts':
      return <Type className="h-4 w-4 text-status-warn" />;
    case 'templates':
      return <FileCode2 className="h-4 w-4 text-status-ok" />;
    case 'styles':
      return <Code2 className="h-4 w-4 text-status-info" />;
    default:
      return <FileText className="h-4 w-4 text-text-muted" />;
  }
}

export function ResourcesManagerPage() {
  const tr = useStudioTr();
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [category, setCategory] = useState<CategoryFilter>('all');
  const [search, setSearch] = useState('');
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [uploadPrefix, setUploadPrefix] = useState<'icons' | 'fonts' | 'templates' | 'other'>('icons');
  const [dropActive, setDropActive] = useState(false);

  // Preview & editing state
  const [previewText, setPreviewText] = useState('');
  const [previewBlobUrl, setPreviewBlobUrl] = useState<string | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [templateDirty, setTemplateDirty] = useState(false);
  const [fontSampleText, setFontSampleText] = useState(
    'GeoServer-RS 空间标注 12345 · 北京市朝阳区 · 1:50,000',
  );
  const [fontSampleSize, setFontSampleSize] = useState(20);

  // Author new SVG / MiniJinja template dialog
  const [authorOpen, setAuthorOpen] = useState(false);
  const [authorKind, setAuthorKind] = useState<'svg' | 'jinja'>('svg');
  const [authorFileName, setAuthorFileName] = useState('poi_marker.svg');
  const [authorContent, setAuthorContent] = useState(DEFAULT_SVG_STARTER);

  const resourcesQuery = useQuery({
    queryKey: queryKeys.resources(activeInstanceId, category === 'all' ? undefined : category),
    queryFn: () => apiClient.resources.list(category === 'all' ? undefined : category),
    retry: false,
  });

  const allItems = resourcesQuery.data ?? [];

  const filteredItems = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return allItems;
    return allItems.filter(
      (item) =>
        item.path.toLowerCase().includes(q) ||
        item.mime_type.toLowerCase().includes(q) ||
        item.category.toLowerCase().includes(q),
    );
  }, [allItems, search]);

  const selectedResource = useMemo(
    () => allItems.find((i) => i.path === selectedPath) ?? filteredItems[0] ?? null,
    [allItems, filteredItems, selectedPath],
  );

  // Load selected resource content for live preview (SVG, PNG, MiniJinja template)
  useEffect(() => {
    let active = true;
    let objectUrl: string | null = null;
    setPreviewText('');
    setTemplateDirty(false);
    setPreviewBlobUrl(null);

    if (!selectedResource) return;

    const isTextLike =
      selectedResource.category === 'templates' ||
      selectedResource.category === 'styles' ||
      selectedResource.mime_type.includes('svg') ||
      selectedResource.mime_type.includes('text') ||
      selectedResource.mime_type.includes('json') ||
      selectedResource.mime_type.includes('xml') ||
      selectedResource.path.endsWith('.jinja') ||
      selectedResource.path.endsWith('.ftl') ||
      selectedResource.path.endsWith('.html');

    const isImage =
      selectedResource.category === 'icons' || selectedResource.mime_type.startsWith('image/');

    setPreviewLoading(true);
    void (async () => {
      try {
        if (isImage && !selectedResource.mime_type.includes('svg')) {
          const blob = await apiClient.request<Blob>('/api/v1/resources/content', {
            query: { path: selectedResource.path },
            responseType: 'blob',
            silent: true,
          });
          if (!active) return;
          objectUrl = URL.createObjectURL(blob);
          setPreviewBlobUrl(objectUrl);
        } else if (isTextLike || isImage) {
          const txt = await apiClient.request<string>('/api/v1/resources/content', {
            query: { path: selectedResource.path },
            responseType: 'text',
            silent: true,
          });
          if (!active) return;
          setPreviewText(txt);
          if (selectedResource.mime_type.includes('svg') || selectedResource.path.endsWith('.svg')) {
            const svgBlob = new Blob([txt], { type: 'image/svg+xml' });
            objectUrl = URL.createObjectURL(svgBlob);
            setPreviewBlobUrl(objectUrl);
          }
        }
      } catch {
        // Endpoint may not serve raw bytes yet; fall back gracefully to metadata preview
      } finally {
        if (active) setPreviewLoading(false);
      }
    })();

    return () => {
      active = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [selectedResource]);

  const uploadMutation = useMutation({
    mutationFn: async ({ path, blob }: { path: string; blob: Blob }) =>
      apiClient.resources.upload(path, blob),
    onSuccess: (uploaded) => {
      toast.success(tr('Resource uploaded', '资源已上传'), uploaded.path);
      setSelectedPath(uploaded.path);
      setTemplateDirty(false);
      void queryClient.invalidateQueries({ queryKey: queryKeys.resources(activeInstanceId) });
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (path: string) => apiClient.resources.delete(path),
    onSuccess: () => {
      toast.success(tr('Resource deleted', '资源已删除'));
      setSelectedPath(null);
      void queryClient.invalidateQueries({ queryKey: queryKeys.resources(activeInstanceId) });
    },
  });

  const inferPrefixForFilename = (name: string): string => {
    const lower = name.toLowerCase();
    if (lower.endsWith('.svg') || lower.endsWith('.png') || lower.endsWith('.webp')) return 'icons';
    if (
      lower.endsWith('.ttf') ||
      lower.endsWith('.otf') ||
      lower.endsWith('.woff2') ||
      lower.endsWith('.pbf')
    )
      return 'fonts';
    if (
      lower.endsWith('.jinja') ||
      lower.endsWith('.j2') ||
      lower.endsWith('.html') ||
      lower.endsWith('.ftl')
    )
      return 'templates';
    return uploadPrefix;
  };

  const handleUploadFiles = async (files: File[]) => {
    for (const file of files) {
      const prefix = inferPrefixForFilename(file.name);
      const targetPath = `${prefix}/${file.name}`;
      await uploadMutation.mutateAsync({ path: targetPath, blob: file });
    }
  };

  const handleBrowseUpload = async () => {
    const res = await platform.openFileDialog({
      title: tr('Upload Offline Resource Files', '上传离线资源文件'),
      multiple: true,
      filters: [
        {
          name: 'Studio Resources',
          extensions: ['svg', 'png', 'ttf', 'otf', 'woff2', 'pbf', 'jinja', 'j2', 'html', 'json'],
        },
      ],
    });
    if (res.cancelled) return;
    if (res.files.length > 0) {
      await handleUploadFiles(res.files);
    } else if (res.paths.length > 0) {
      toast.info(
        tr('Desktop path selected', '已选择本地路径'),
        tr(
          'Use browser file drag-and-drop or the inline Create modal to push file bytes to /api/v1/resources/upload.',
          '请直接拖拽文件至上传区域或使用在线创建按钮上传至 /api/v1/resources/upload。',
        ),
      );
    }
  };

  const stats = useMemo(() => {
    let totalBytes = 0;
    let icons = 0;
    let fonts = 0;
    let templates = 0;
    for (const item of allItems) {
      totalBytes += item.size_bytes;
      if (item.category === 'icons') icons += 1;
      else if (item.category === 'fonts') fonts += 1;
      else if (item.category === 'templates') templates += 1;
    }
    return { totalBytes, icons, fonts, templates };
  }, [allItems]);

  const copySnippet = async (label: string, text: string) => {
    await platform.copyToClipboard(text);
    toast.success(tr('Copied snippet', '已复制引用片段'), label);
  };

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
      {/* Header Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2.5 shrink-0">
        <div>
          <div className="flex items-center gap-2">
            <FolderOpen className="h-4 w-4 text-accent" />
            <h1 className="text-sm font-semibold text-text-primary">
              {tr('Offline Resources Manager', '离线资源管理器')}
            </h1>
            <Badge variant="secondary" className="tabular-nums">
              {allItems.length} {tr('files', '个文件')} · {formatBytes(stats.totalBytes)}
            </Badge>
          </div>
          <p className="text-[11px] text-text-muted mt-0.5">
            {tr(
              'Manage locally stored SVG icons, CJK/Latin font stacks, and MiniJinja GetFeatureInfo templates with zero external dependencies.',
              '管理完全离线存储的 SVG 符号图标、中英文字体文件与 MiniJinja GetFeatureInfo 响应模板。',
            )}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            size="xs"
            variant="outline"
            leftIcon={<Plus className="h-3.5 w-3.5" />}
            onClick={() => {
              setAuthorKind('svg');
              setAuthorFileName('poi_marker.svg');
              setAuthorContent(DEFAULT_SVG_STARTER);
              setAuthorOpen(true);
            }}
          >
            {tr('New SVG / Template', '新建 SVG / 模板')}
          </Button>
          <Button
            size="xs"
            variant="primary"
            loading={uploadMutation.isPending}
            leftIcon={<Upload className="h-3.5 w-3.5" />}
            onClick={() => void handleBrowseUpload()}
          >
            {tr('Upload Files', '上传资源文件')}
          </Button>
          <Button
            size="icon-sm"
            variant="ghost"
            onClick={() => void resourcesQuery.refetch()}
            title={tr('Refresh resources', '刷新资源列表')}
          >
            <RefreshCw className={cn('h-3.5 w-3.5', resourcesQuery.isFetching && 'animate-spin')} />
          </Button>
        </div>
      </div>

      {/* Category Filter + Search Strip */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-panel px-4 py-2 shrink-0">
        <Tabs value={category} onValueChange={(v) => setCategory(v as CategoryFilter)}>
          <TabsList variant="segmented">
            <TabsTrigger variant="segmented" value="all">
              {tr('All', '全部')} ({allItems.length})
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="icons">
              <ImageIcon className="h-3 w-3" />
              <span>{tr('SVG Icons', 'SVG 图标')} ({stats.icons})</span>
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="fonts">
              <Type className="h-3 w-3" />
              <span>{tr('Fonts', '字体库')} ({stats.fonts})</span>
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="templates">
              <FileCode2 className="h-3 w-3" />
              <span>{tr('MiniJinja Templates', 'MiniJinja 模板')} ({stats.templates})</span>
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="other">
              {tr('Other', '其他')}
            </TabsTrigger>
          </TabsList>
        </Tabs>

        <div className="w-64">
          <Input
            inputSize="sm"
            leftIcon={<Search className="h-3.5 w-3.5" />}
            placeholder={tr('Filter by path or MIME type...', '按路径或 MIME 类型检索...')}
            value={search}
            clearable
            onClear={() => setSearch('')}
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>
      </div>

      {/* SplitPane: Left Resource List + Dropzone | Right Preview & Editor */}
      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          primary="first"
          defaultSize={380}
          minSize={260}
          maxSize={620}
          first={
            <div className="flex h-full flex-col bg-bg-panel overflow-hidden p-3 gap-3">
              {/* Drag-and-Drop Upload Box */}
              <div
                onDragOver={(e) => {
                  e.preventDefault();
                  setDropActive(true);
                }}
                onDragLeave={() => setDropActive(false)}
                onDrop={(e) => {
                  e.preventDefault();
                  setDropActive(false);
                  const files = Array.from(e.dataTransfer.files ?? []);
                  if (files.length > 0) void handleUploadFiles(files);
                }}
                className={cn(
                  'rounded-lg border-2 border-dashed p-3 transition-colors space-y-2',
                  dropActive
                    ? 'border-accent bg-accent-soft'
                    : 'border-border-default bg-bg-surface/70',
                )}
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 text-xs font-medium text-text-primary">
                    <Upload className="h-3.5 w-3.5 text-accent" />
                    <span>{tr('Drop SVG, Font, or Template', '拖拽上传图标 / 字体 / 模板')}</span>
                  </div>
                  <Select
                    size="sm"
                    className="w-28"
                    value={uploadPrefix}
                    onValueChange={(v) => setUploadPrefix(v as typeof uploadPrefix)}
                    options={[
                      { value: 'icons', label: 'icons/' },
                      { value: 'fonts', label: 'fonts/' },
                      { value: 'templates', label: 'templates/' },
                      { value: 'other', label: 'other/' },
                    ]}
                  />
                </div>
                <p className="text-[11px] text-text-muted">
                  {tr(
                    'Extensions .svg, .png, .ttf, .otf, .woff2, .pbf, and .jinja are routed to their folder automatically.',
                    '支持 .svg / .png / .ttf / .otf / .woff2 / .pbf / .jinja，系统自动归类目录。',
                  )}
                </p>
              </div>

              {/* Resource List */}
              <div className="flex-1 overflow-auto space-y-1.5 pr-0.5">
                {filteredItems.length === 0 ? (
                  <div className="rounded-lg border border-border-subtle bg-bg-surface p-6 text-center text-xs text-text-muted">
                    {tr(
                      'No offline resources match the current filter. Upload files or create a new SVG/template.',
                      '当前分类下暂无资源文件，可拖拽上传或点击新建 SVG/模板。',
                    )}
                  </div>
                ) : (
                  filteredItems.map((item) => {
                    const active = selectedResource?.path === item.path;
                    return (
                      <button
                        key={item.path}
                        type="button"
                        onClick={() => setSelectedPath(item.path)}
                        className={cn(
                          'flex w-full items-start justify-between gap-2 rounded-md border p-2.5 text-left transition-colors cursor-pointer',
                          active
                            ? 'border-accent bg-accent-soft/60'
                            : 'border-border-subtle bg-bg-surface hover:bg-bg-hover',
                        )}
                      >
                        <div className="flex items-start gap-2.5 min-w-0">
                          <div className="mt-0.5 shrink-0">{categoryIcon(item.category)}</div>
                          <div className="min-w-0">
                            <div className="font-mono text-xs font-medium text-text-primary truncate">
                              {item.path}
                            </div>
                            <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[10px] text-text-muted">
                              <span>{item.mime_type}</span>
                              <span>·</span>
                              <span className="tabular-nums">{formatBytes(item.size_bytes)}</span>
                              <span>·</span>
                              <span>{formatRelativeTime(item.updated_at)}</span>
                            </div>
                          </div>
                        </div>
                        <Badge variant="outline" className="text-[9px] py-0 shrink-0 uppercase">
                          {item.category}
                        </Badge>
                      </button>
                    );
                  })
                )}
              </div>
            </div>
          }
          second={
            <div className="flex h-full flex-col overflow-auto bg-bg-canvas p-4 gap-4">
              {!selectedResource ? (
                <div className="flex h-full flex-col items-center justify-center text-center text-xs text-text-muted gap-2">
                  <FolderOpen className="h-8 w-8 opacity-40" />
                  <p>
                    {tr(
                      'Select an icon, font, or MiniJinja template from the list to inspect, preview, or edit.',
                      '从左侧选择任意图标、字体或 MiniJinja 模板进行离线预览、引用复制或源码编辑。',
                    )}
                  </p>
                </div>
              ) : (
                <>
                  {/* Selected Resource Header */}
                  <Card>
                    <CardContent className="p-3.5 flex flex-wrap items-center justify-between gap-3">
                      <div className="flex items-center gap-2.5 min-w-0">
                        {categoryIcon(selectedResource.category)}
                        <div className="min-w-0">
                          <div className="font-mono text-sm font-semibold text-text-primary truncate">
                            {selectedResource.path}
                          </div>
                          <div className="flex flex-wrap items-center gap-2 text-[11px] text-text-muted mt-0.5">
                            <Badge variant="secondary">{selectedResource.category}</Badge>
                            <span className="font-mono">{selectedResource.mime_type}</span>
                            <span className="tabular-nums">{formatBytes(selectedResource.size_bytes)}</span>
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center gap-1.5">
                        <Button
                          size="xs"
                          variant="outline"
                          leftIcon={<Copy className="h-3 w-3" />}
                          onClick={() => void copySnippet('Resource Path', selectedResource.path)}
                        >
                          {tr('Copy Path', '复制路径')}
                        </Button>
                        <Button
                          size="xs"
                          variant="destructive"
                          loading={deleteMutation.isPending}
                          leftIcon={<Trash2 className="h-3 w-3" />}
                          onClick={() => deleteMutation.mutate(selectedResource.path)}
                        >
                          {tr('Delete', '删除')}
                        </Button>
                      </div>
                    </CardContent>
                  </Card>

                  {/* Category-Specific Live Inspector */}
                  {selectedResource.category === 'icons' && (
                    <div className="space-y-3">
                      <Card>
                        <CardContent className="p-4 flex flex-col items-center justify-center gap-3 min-h-[180px] bg-[radial-gradient(#334155_1px,transparent_1px)] [background-size:14px_14px]">
                          {previewLoading ? (
                            <span className="text-xs text-text-muted">
                              {tr('Loading icon preview...', '正在加载图标预览...')}
                            </span>
                          ) : previewBlobUrl ? (
                            <img
                              src={previewBlobUrl}
                              alt={selectedResource.path}
                              className="max-h-32 max-w-32 object-contain drop-shadow"
                            />
                          ) : (
                            <ImageIcon className="h-12 w-12 text-accent/70" />
                          )}
                          <div className="flex flex-wrap items-center gap-2">
                            <Button
                              size="xs"
                              variant="secondary"
                              leftIcon={<Copy className="h-3 w-3" />}
                              onClick={() =>
                                void copySnippet(
                                  'SLD ExternalGraphic',
                                  `<ExternalGraphic><OnlineResource xlink:type="simple" xlink:href="${selectedResource.path}"/><Format>${selectedResource.mime_type}</Format></ExternalGraphic>`,
                                )
                              }
                            >
                              {tr('Copy SLD Reference', '复制 SLD 引用')}
                            </Button>
                            <Button
                              size="xs"
                              variant="secondary"
                              leftIcon={<Copy className="h-3 w-3" />}
                              onClick={() =>
                                void copySnippet(
                                  'MapLibre icon-image',
                                  `"icon-image": "${selectedResource.path.replace(/^icons\//, '').replace(/\.[^.]+$/, '')}"`,
                                )
                              }
                            >
                              {tr('Copy MapLibre Sprite ID', '复制 MapLibre 图标 ID')}
                            </Button>
                          </div>
                        </CardContent>
                      </Card>

                      {previewText && (
                        <div className="h-64 flex flex-col gap-1.5">
                          <div className="flex items-center justify-between">
                            <span className="text-xs font-semibold text-text-secondary">
                              {tr('SVG Source Editor', 'SVG 源码编辑')}
                            </span>
                            <Button
                              size="xs"
                              variant="primary"
                              disabled={!templateDirty}
                              loading={uploadMutation.isPending}
                              leftIcon={<Save className="h-3 w-3" />}
                              onClick={() =>
                                uploadMutation.mutate({
                                  path: selectedResource.path,
                                  blob: new Blob([previewText], { type: 'image/svg+xml' }),
                                })
                              }
                            >
                              {tr('Save SVG', '保存 SVG')}
                            </Button>
                          </div>
                          <div className="flex-1 min-h-0">
                            <Suspense fallback={null}>
                              <LazyMonacoCodeEditor
                                value={previewText}
                                language="xml"
                                height="100%"
                                onChange={(v) => {
                                  setPreviewText(v);
                                  setTemplateDirty(true);
                                }}
                              />
                            </Suspense>
                          </div>
                        </div>
                      )}
                    </div>
                  )}

                  {selectedResource.category === 'fonts' && (
                    <Card>
                      <CardContent className="p-4 space-y-4">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="text-xs font-semibold text-text-primary">
                            {tr('Offline Font Specimen & Map Styling Reference', '离线字体样本预览与样式引用')}
                          </span>
                          <Button
                            size="xs"
                            variant="secondary"
                            leftIcon={<Copy className="h-3 w-3" />}
                            onClick={() =>
                              void copySnippet(
                                'Font Family',
                                selectedResource.path.replace(/^fonts\//, '').replace(/\.[^.]+$/, ''),
                              )
                            }
                          >
                            {tr('Copy Font Name', '复制字体名')}
                          </Button>
                        </div>

                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                          <Input
                            inputSize="sm"
                            value={fontSampleText}
                            onChange={(e) => setFontSampleText(e.target.value)}
                          />
                          <Slider
                            label={tr('Specimen Size', '字号大小')}
                            min={12}
                            max={42}
                            step={2}
                            value={[fontSampleSize]}
                            formatValue={(v) => `${v} px`}
                            onValueChange={([v]) => v !== undefined && setFontSampleSize(v)}
                          />
                        </div>

                        <div
                          className="rounded-lg border border-border-subtle bg-bg-panel p-5 text-text-primary break-words"
                          style={{ fontSize: `${fontSampleSize}px`, lineHeight: 1.4 }}
                        >
                          {fontSampleText}
                        </div>

                        <div className="rounded border border-border-subtle bg-bg-input p-2.5 font-mono text-[11px] text-text-secondary space-y-1">
                          <div># Local SDF Glyph URL (Zero External CDN):</div>
                          <div className="text-accent">{apiClient.ogc.fontsGlyphsUrl()}</div>
                        </div>
                      </CardContent>
                    </Card>
                  )}

                  {(selectedResource.category === 'templates' ||
                    selectedResource.category === 'styles' ||
                    selectedResource.category === 'other') && (
                    <div className="flex flex-1 flex-col gap-2 min-h-[340px]">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-text-muted">
                          <span className="font-semibold text-text-secondary">
                            {tr('Template / Source Editor', 'MiniJinja 模板与文本编辑')}
                          </span>
                          {selectedResource.category === 'templates' && (
                            <>
                              <Badge variant="outline" className="font-mono text-[10px]">
                                {'{{ feature.id }}'}
                              </Badge>
                              <Badge variant="outline" className="font-mono text-[10px]">
                                {'{{ feature.properties }}'}
                              </Badge>
                              <Badge variant="outline" className="font-mono text-[10px]">
                                {'{{ layer.name }}'}
                              </Badge>
                            </>
                          )}
                        </div>
                        <Button
                          size="xs"
                          variant="primary"
                          disabled={!templateDirty}
                          loading={uploadMutation.isPending}
                          leftIcon={<Save className="h-3 w-3" />}
                          onClick={() =>
                            uploadMutation.mutate({
                              path: selectedResource.path,
                              blob: new Blob([previewText], {
                                type: selectedResource.mime_type || 'text/plain',
                              }),
                            })
                          }
                        >
                          {tr('Save Changes', '保存更新')}
                        </Button>
                      </div>

                      <div className="flex-1 min-h-[280px]">
                        <Suspense fallback={null}>
                          <LazyMonacoCodeEditor
                            value={
                              previewText ||
                              tr(
                                '# Resource content preview unavailable or empty. Edit and save to update.',
                                '# 暂无预览内容或文件为空，可直接编辑并保存上传。',
                              )
                            }
                            language={
                              selectedResource.path.endsWith('.json')
                                ? 'json'
                                : selectedResource.path.endsWith('.xml') ||
                                    selectedResource.path.endsWith('.html')
                                  ? 'xml'
                                  : 'plaintext'
                            }
                            height="100%"
                            onChange={(v) => {
                              setPreviewText(v);
                              setTemplateDirty(true);
                            }}
                          />
                        </Suspense>
                      </div>
                    </div>
                  )}
                </>
              )}
            </div>
          }
        />
      </div>

      {/* Author New SVG Icon or MiniJinja Template Dialog */}
      <Dialog open={authorOpen} onOpenChange={setAuthorOpen}>
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>{tr('Author Offline SVG Icon or MiniJinja Template', '在线新建离线 SVG 图标或 MiniJinja 模板')}</DialogTitle>
            <DialogDescription>
              {tr(
                'Write clean SVG symbol markers or GetFeatureInfo templates and save directly into the server data directory.',
                '编写自定义矢量图标或 GetFeatureInfo 响应模板并直接持久化至服务器数据目录。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div className="space-y-1">
                <label className="text-xs font-medium text-text-secondary">
                  {tr('Resource Kind', '资源类型')}
                </label>
                <Select
                  value={authorKind}
                  onValueChange={(v) => {
                    const next = v as 'svg' | 'jinja';
                    setAuthorKind(next);
                    setAuthorFileName(next === 'svg' ? 'poi_marker.svg' : 'feature_info.jinja');
                    setAuthorContent(next === 'svg' ? DEFAULT_SVG_STARTER : DEFAULT_MINIJINJA_STARTER);
                  }}
                  options={[
                    { value: 'svg', label: tr('SVG Vector Icon (icons/)', 'SVG 矢量图标 (icons/)') },
                    { value: 'jinja', label: tr('MiniJinja Template (templates/)', 'MiniJinja 模板 (templates/)') },
                  ]}
                />
              </div>
              <div className="space-y-1">
                <label className="text-xs font-medium text-text-secondary">
                  {tr('Filename', '文件名')}
                </label>
                <Input
                  className="font-mono"
                  value={authorFileName}
                  onChange={(e) => setAuthorFileName(e.target.value)}
                />
              </div>
            </div>

            <div className="h-64">
              <Suspense fallback={null}>
                <LazyMonacoCodeEditor
                  value={authorContent}
                  language={authorKind === 'svg' ? 'xml' : 'plaintext'}
                  height="100%"
                  onChange={setAuthorContent}
                />
              </Suspense>
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setAuthorOpen(false)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="primary"
              loading={uploadMutation.isPending}
              leftIcon={<Upload className="h-3.5 w-3.5" />}
              onClick={() => {
                const name = authorFileName.trim();
                if (!name) return;
                const folder = authorKind === 'svg' ? 'icons' : 'templates';
                const fullPath = name.includes('/') ? name : `${folder}/${name}`;
                const mime = authorKind === 'svg' ? 'image/svg+xml' : 'text/html;charset=utf-8';
                uploadMutation.mutate(
                  { path: fullPath, blob: new Blob([authorContent], { type: mime }) },
                  { onSuccess: () => setAuthorOpen(false) },
                );
              }}
            >
              {tr('Save Resource', '保存资源')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
