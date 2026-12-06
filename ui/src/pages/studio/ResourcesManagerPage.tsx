import React, { Suspense, useEffect, useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Code2,
  Copy,
  FileCode2,
  FileText,
  FolderOpen,
  Image as ImageIcon,
  LayoutGrid,
  List,
  Plus,
  RefreshCw,
  Save,
  Search,
  Sparkles,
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
  StatCard,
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
type BrowserViewMode = 'grid' | 'list';
type IconStageBackdrop = 'checker' | 'canvas' | 'surface';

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

const MINIJINJA_SNIPPETS = [
  '{{ feature.id }}',
  '{{ feature.properties }}',
  '{{ layer.name }}',
  '{{ layer.title | default(layer.name) }}',
  '{% for key, val in feature.properties | items %}',
];

const CHECKERBOARD_STYLE: React.CSSProperties = {
  backgroundColor: 'var(--gs-bg-panel)',
  backgroundImage:
    'linear-gradient(45deg, var(--gs-bg-active) 25%, transparent 25%), linear-gradient(-45deg, var(--gs-bg-active) 25%, transparent 25%), linear-gradient(45deg, transparent 75%, var(--gs-bg-active) 75%), linear-gradient(-45deg, transparent 75%, var(--gs-bg-active) 75%)',
  backgroundSize: '14px 14px',
  backgroundPosition: '0 0, 0 7px, 7px -7px, -7px 0px',
};

function categoryIcon(cat: ManagedResourceFile['category'], className = 'h-4 w-4') {
  switch (cat) {
    case 'icons':
      return <ImageIcon className={cn(className, 'text-accent')} />;
    case 'fonts':
      return <Type className={cn(className, 'text-status-warn')} />;
    case 'templates':
      return <FileCode2 className={cn(className, 'text-status-ok')} />;
    case 'styles':
      return <Code2 className={cn(className, 'text-status-info')} />;
    default:
      return <FileText className={cn(className, 'text-text-muted')} />;
  }
}

function categoryBadgeVariant(
  cat: ManagedResourceFile['category'],
): 'default' | 'warning' | 'success' | 'info' | 'secondary' {
  switch (cat) {
    case 'icons':
      return 'default';
    case 'fonts':
      return 'warning';
    case 'templates':
      return 'success';
    case 'styles':
      return 'info';
    default:
      return 'secondary';
  }
}

function getFileBasename(path: string): string {
  const parts = path.split('/');
  return parts[parts.length - 1] ?? path;
}

function getFileExtension(path: string): string {
  const base = getFileBasename(path);
  const idx = base.lastIndexOf('.');
  if (idx <= 0) return '';
  return base.slice(idx + 1).toUpperCase();
}

interface ResourceIconThumbnailProps {
  path: string;
  mimeType: string;
  updatedAt: string;
  compact?: boolean;
}

function ResourceIconThumbnail({
  path,
  mimeType,
  updatedAt,
  compact = false,
}: ResourceIconThumbnailProps) {
  const [thumbUrl, setThumbUrl] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    let objectUrl: string | null = null;
    setThumbUrl(null);

    const isSvg = mimeType.includes('svg') || path.toLowerCase().endsWith('.svg');
    const isImage = isSvg || mimeType.startsWith('image/');
    if (!isImage) return;

    void (async () => {
      try {
        if (isSvg) {
          const txt = await apiClient.request<string>('/api/v1/resources/content', {
            query: { path },
            responseType: 'text',
            silent: true,
          });
          if (!active || !txt.trim()) return;
          objectUrl = URL.createObjectURL(new Blob([txt], { type: 'image/svg+xml' }));
          setThumbUrl(objectUrl);
        } else {
          const blob = await apiClient.request<Blob>('/api/v1/resources/content', {
            query: { path },
            responseType: 'blob',
            silent: true,
          });
          if (!active || blob.size === 0) return;
          objectUrl = URL.createObjectURL(blob);
          setThumbUrl(objectUrl);
        }
      } catch {
        // Fallback gracefully to icon glyph
      }
    })();

    return () => {
      active = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [path, mimeType, updatedAt]);

  if (thumbUrl) {
    return (
      <img
        src={thumbUrl}
        alt={path}
        className={cn(
          'object-contain drop-shadow-xs',
          compact ? 'h-6 w-6' : 'max-h-14 max-w-14',
        )}
      />
    );
  }

  return (
    <ImageIcon
      className={cn('text-accent/70', compact ? 'h-4 w-4' : 'h-7 w-7')}
    />
  );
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
  const [viewMode, setViewMode] = useState<BrowserViewMode>('grid');

  // Preview & editing state
  const [previewText, setPreviewText] = useState('');
  const [previewBlobUrl, setPreviewBlobUrl] = useState<string | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [templateDirty, setTemplateDirty] = useState(false);
  const [iconStageBackdrop, setIconStageBackdrop] = useState<IconStageBackdrop>('checker');
  const [iconZoom, setIconZoom] = useState<1 | 2 | 3>(1);
  const [fontSampleText, setFontSampleText] = useState(
    'GeoServer-RS 空间标注 12345 · 北京市朝阳区 · 1:50,000',
  );
  const [fontSampleSize, setFontSampleSize] = useState(20);

  // Author new SVG / MiniJinja template dialog
  const [authorOpen, setAuthorOpen] = useState(false);
  const [authorKind, setAuthorKind] = useState<'svg' | 'jinja'>('svg');
  const [authorFileName, setAuthorFileName] = useState('poi_marker.svg');
  const [authorContent, setAuthorContent] = useState(DEFAULT_SVG_STARTER);
  const [authorSvgPreviewUrl, setAuthorSvgPreviewUrl] = useState<string | null>(null);

  // Deduplicates automatically with resourcesQuery when category === 'all'
  const allResourcesQuery = useQuery({
    queryKey: queryKeys.resources(activeInstanceId),
    queryFn: () => apiClient.resources.list(undefined),
    retry: false,
  });

  const resourcesQuery = useQuery({
    queryKey: queryKeys.resources(activeInstanceId, category === 'all' ? undefined : category),
    queryFn: () => apiClient.resources.list(category === 'all' ? undefined : category),
    retry: false,
  });

  const allItems = resourcesQuery.data ?? [];
  const allCatalogItems = allResourcesQuery.data ?? allItems;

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

  // Live SVG preview in the Author modal
  useEffect(() => {
    if (!authorOpen || authorKind !== 'svg' || !authorContent.trim()) {
      setAuthorSvgPreviewUrl(null);
      return;
    }
    const url = URL.createObjectURL(new Blob([authorContent], { type: 'image/svg+xml' }));
    setAuthorSvgPreviewUrl(url);
    return () => {
      URL.revokeObjectURL(url);
    };
  }, [authorOpen, authorKind, authorContent]);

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
      void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'resources'] });
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (path: string) => apiClient.resources.delete(path),
    onSuccess: () => {
      toast.success(tr('Resource deleted', '资源已删除'));
      setSelectedPath(null);
      void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'resources'] });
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
    let iconBytes = 0;
    let fonts = 0;
    let fontBytes = 0;
    let templates = 0;
    let templateBytes = 0;
    let other = 0;
    for (const item of allCatalogItems) {
      totalBytes += item.size_bytes;
      if (item.category === 'icons') {
        icons += 1;
        iconBytes += item.size_bytes;
      } else if (item.category === 'fonts') {
        fonts += 1;
        fontBytes += item.size_bytes;
      } else if (item.category === 'templates') {
        templates += 1;
        templateBytes += item.size_bytes;
      } else {
        other += 1;
      }
    }
    return {
      totalCount: allCatalogItems.length,
      totalBytes,
      icons,
      iconBytes,
      fonts,
      fontBytes,
      templates,
      templateBytes,
      other,
    };
  }, [allCatalogItems]);

  const copySnippet = async (label: string, text: string) => {
    await platform.copyToClipboard(text);
    toast.success(tr('Copied snippet', '已复制引用片段'), label);
  };

  const saveSelectedTextResource = (contentToSave: string, mimeFallback: string) => {
    if (!selectedResource) return;
    uploadMutation.mutate({
      path: selectedResource.path,
      blob: new Blob([contentToSave], { type: selectedResource.mime_type || mimeFallback }),
    });
  };

  const openAuthorModal = (kind: 'svg' | 'jinja') => {
    setAuthorKind(kind);
    setAuthorFileName(kind === 'svg' ? 'poi_marker.svg' : 'feature_info.jinja');
    setAuthorContent(kind === 'svg' ? DEFAULT_SVG_STARTER : DEFAULT_MINIJINJA_STARTER);
    setAuthorOpen(true);
  };

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
      {/* Studio 2.0 Unified Page Header */}
      <header className="flex flex-wrap items-center justify-between gap-4 border-b border-border-subtle bg-bg-surface px-6 py-4 shrink-0">
        <div className="flex items-center gap-3.5 min-w-0">
          <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-accent/25 bg-accent-soft text-accent">
            <FolderOpen className="h-5 w-5" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-lg font-semibold tracking-tight text-text-primary truncate">
                {tr('Offline Resources & Asset Library', '离线资源资产库')}
              </h1>
              <Badge variant="success" dot>
                {tr('Air-Gapped · 0 CDN', '离线存储 · 0 CDN')}
              </Badge>
              <Badge variant="secondary" className="tabular-nums">
                {stats.totalCount} {tr('assets', '项资产')} · {formatBytes(stats.totalBytes)}
              </Badge>
            </div>
            <p className="text-[13px] text-text-secondary truncate mt-1">
              {tr(
                'Browse, preview, and edit locally stored SVG symbol icons, CJK/Latin font stacks, and MiniJinja GetFeatureInfo templates.',
                '统一管理完全离线存储的 SVG 符号图标、中英文字体库与 MiniJinja GetFeatureInfo 响应模板。',
              )}
            </p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2.5 shrink-0">
          <Button
            size="sm"
            variant="outline"
            leftIcon={<Plus className="h-3.5 w-3.5" />}
            onClick={() => openAuthorModal('svg')}
          >
            {tr('New SVG / Template', '新建 SVG / 模板')}
          </Button>
          <Button
            size="sm"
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
            onClick={() => {
              void allResourcesQuery.refetch();
              void resourcesQuery.refetch();
            }}
            title={tr('Refresh resources', '刷新资源列表')}
          >
            <RefreshCw
              className={cn(
                'h-4 w-4',
                (resourcesQuery.isFetching || allResourcesQuery.isFetching) && 'animate-spin',
              )}
            />
          </Button>
        </div>
      </header>

      {/* Classification KPI Bar (Icons / Fonts / Templates / Total) */}
      <div className="grid grid-cols-2 lg:grid-cols-4 gap-4 border-b border-border-subtle bg-bg-panel/65 px-6 py-4 shrink-0">
        <button
          type="button"
          onClick={() => setCategory('all')}
          className="text-left rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60"
        >
          <StatCard
            tone="info"
            label={tr('All Offline Assets', '全部离线资产')}
            value={stats.totalCount}
            sublabel={formatBytes(stats.totalBytes)}
            icon={<FolderOpen className="h-4 w-4" />}
            className={cn(
              'p-4 h-full',
              category === 'all' && 'border-accent/60 ring-1 ring-accent/35',
            )}
          />
        </button>

        <button
          type="button"
          onClick={() => setCategory('icons')}
          className="text-left rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60"
        >
          <StatCard
            tone="accent"
            label={tr('SVG & Raster Icons', 'SVG 符号图标')}
            value={stats.icons}
            sublabel={formatBytes(stats.iconBytes)}
            icon={<ImageIcon className="h-4 w-4" />}
            className={cn(
              'p-4 h-full',
              category === 'icons' && 'border-accent/60 ring-1 ring-accent/35',
            )}
          />
        </button>

        <button
          type="button"
          onClick={() => setCategory('fonts')}
          className="text-left rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60"
        >
          <StatCard
            tone="warn"
            label={tr('Offline Font Stacks', '离线字体库')}
            value={stats.fonts}
            sublabel={formatBytes(stats.fontBytes)}
            icon={<Type className="h-4 w-4" />}
            className={cn(
              'p-4 h-full',
              category === 'fonts' && 'border-accent/60 ring-1 ring-accent/35',
            )}
          />
        </button>

        <button
          type="button"
          onClick={() => setCategory('templates')}
          className="text-left rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60"
        >
          <StatCard
            tone="ok"
            label={tr('MiniJinja Templates', 'MiniJinja 模板')}
            value={stats.templates}
            sublabel={formatBytes(stats.templateBytes)}
            icon={<FileCode2 className="h-4 w-4" />}
            className={cn(
              'p-4 h-full',
              category === 'templates' && 'border-accent/60 ring-1 ring-accent/35',
            )}
          />
        </button>
      </div>

      {/* Category Filter Capsule + Search + View Mode Switcher */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle bg-bg-surface/85 px-6 py-3 shrink-0">
        <Tabs value={category} onValueChange={(v) => setCategory(v as CategoryFilter)}>
          <TabsList
            variant="segmented"
            className="rounded-full bg-bg-panel p-1 border border-border-default/80 gap-0.5"
          >
            <TabsTrigger
              variant="segmented"
              value="all"
              className="rounded-full px-3.5 py-1.5 text-[13px] data-[state=active]:bg-accent data-[state=active]:text-text-inverse data-[state=active]:border-transparent"
            >
              {tr('All', '全部')} ({stats.totalCount})
            </TabsTrigger>
            <TabsTrigger
              variant="segmented"
              value="icons"
              className="rounded-full px-3.5 py-1.5 text-[13px] data-[state=active]:bg-accent data-[state=active]:text-text-inverse data-[state=active]:border-transparent"
            >
              <ImageIcon className="h-3.5 w-3.5" />
              <span>
                {tr('SVG Icons', 'SVG 图标')} ({stats.icons})
              </span>
            </TabsTrigger>
            <TabsTrigger
              variant="segmented"
              value="fonts"
              className="rounded-full px-3.5 py-1.5 text-[13px] data-[state=active]:bg-accent data-[state=active]:text-text-inverse data-[state=active]:border-transparent"
            >
              <Type className="h-3.5 w-3.5" />
              <span>
                {tr('Fonts', '字体库')} ({stats.fonts})
              </span>
            </TabsTrigger>
            <TabsTrigger
              variant="segmented"
              value="templates"
              className="rounded-full px-3.5 py-1.5 text-[13px] data-[state=active]:bg-accent data-[state=active]:text-text-inverse data-[state=active]:border-transparent"
            >
              <FileCode2 className="h-3.5 w-3.5" />
              <span>
                {tr('MiniJinja Templates', 'MiniJinja 模板')} ({stats.templates})
              </span>
            </TabsTrigger>
            <TabsTrigger
              variant="segmented"
              value="other"
              className="rounded-full px-3.5 py-1.5 text-[13px] data-[state=active]:bg-accent data-[state=active]:text-text-inverse data-[state=active]:border-transparent"
            >
              {tr('Other', '其他')} ({stats.other})
            </TabsTrigger>
          </TabsList>
        </Tabs>

        <div className="flex items-center gap-2.5">
          <div className="w-64 sm:w-72">
            <Input
              inputSize="sm"
              leftIcon={<Search className="h-4 w-4" />}
              placeholder={tr('Filter by path or MIME type...', '按路径或 MIME 类型检索...')}
              value={search}
              clearable
              onClear={() => setSearch('')}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>

          <div className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-panel p-0.5">
            <button
              type="button"
              onClick={() => setViewMode('grid')}
              title={tr('Card grid view', '卡片网格视图')}
              className={cn(
                'inline-flex h-8 w-8 items-center justify-center rounded-md transition-colors cursor-pointer',
                viewMode === 'grid'
                  ? 'bg-bg-surface text-accent shadow-xs'
                  : 'text-text-muted hover:text-text-primary',
              )}
            >
              <LayoutGrid className="h-4 w-4" />
            </button>
            <button
              type="button"
              onClick={() => setViewMode('list')}
              title={tr('Compact list view', '紧凑列表视图')}
              className={cn(
                'inline-flex h-8 w-8 items-center justify-center rounded-md transition-colors cursor-pointer',
                viewMode === 'list'
                  ? 'bg-bg-surface text-accent shadow-xs'
                  : 'text-text-muted hover:text-text-primary',
              )}
            >
              <List className="h-4 w-4" />
            </button>
          </div>
        </div>
      </div>

      {/* SplitPane: Left Card-Based Offline Asset Browser + Dropzone | Right Live Inspector & Dual-Theme Monaco Editor */}
      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          primary="first"
          defaultSize={484}
          minSize={320}
          maxSize={680}
          first={
            <div className="flex h-full flex-col bg-bg-panel/60 overflow-hidden p-4 gap-4">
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
                  'rounded-xl border-2 border-dashed p-4 transition-all space-y-2.5',
                  dropActive
                    ? 'border-accent bg-accent-soft/80 gs-glow-accent'
                    : 'border-border-default bg-bg-surface/80 hover:border-border-strong',
                )}
              >
                <div className="flex items-center justify-between gap-2.5">
                  <div className="flex items-center gap-2.5 text-sm font-medium text-text-primary min-w-0">
                    <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
                      <Upload className="h-4 w-4" />
                    </div>
                    <span className="truncate">
                      {tr('Drop SVG, Font, or Template', '拖拽上传图标 / 字体 / 模板')}
                    </span>
                  </div>
                  <Select
                    size="sm"
                    className="w-32 shrink-0"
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
                <p className="text-xs text-text-secondary leading-relaxed">
                  {tr(
                    'Extensions .svg, .png, .ttf, .otf, .woff2, .pbf, and .jinja are routed to their folder automatically.',
                    '支持 .svg / .png / .ttf / .otf / .woff2 / .pbf / .jinja，系统自动归类目录。',
                  )}
                </p>
              </div>

              {/* Card Grid / List Asset Browser */}
              <div className="flex-1 overflow-auto pr-0.5">
                {filteredItems.length === 0 ? (
                  <Card className="p-7 text-center space-y-3.5">
                    <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl bg-bg-panel text-text-muted">
                      <FolderOpen className="h-6 w-6" />
                    </div>
                    <p className="text-sm text-text-secondary leading-relaxed">
                      {tr(
                        'No offline resources match the current filter. Upload files or author a new SVG/template.',
                        '当前分类下暂无资源文件，可拖拽上传或点击下方按钮新建 SVG 图标与模板。',
                      )}
                    </p>
                    <div className="flex flex-wrap items-center justify-center gap-2.5 pt-1">
                      <Button size="sm" variant="outline" onClick={() => openAuthorModal('svg')}>
                        {tr('New SVG', '新建 SVG')}
                      </Button>
                      <Button size="sm" variant="subtle" onClick={() => openAuthorModal('jinja')}>
                        {tr('New Template', '新建模板')}
                      </Button>
                    </div>
                  </Card>
                ) : viewMode === 'grid' ? (
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5 pb-1">
                    {filteredItems.map((item) => {
                      const active = selectedResource?.path === item.path;
                      const ext = getFileExtension(item.path);
                      const baseName = getFileBasename(item.path);
                      return (
                        <button
                          key={item.path}
                          type="button"
                          onClick={() => setSelectedPath(item.path)}
                          className={cn(
                            'group flex flex-col rounded-xl border p-3.5 text-left transition-all cursor-pointer gs-card-elevated',
                            active
                              ? 'border-accent bg-accent-soft/40 ring-1 ring-accent/40'
                              : 'border-border-subtle bg-bg-surface hover:border-border-strong hover:bg-bg-hover/50',
                          )}
                        >
                          {/* Asset Visual Preview Thumbnail */}
                          <div
                            className={cn(
                              'relative mb-3 flex h-24 w-full items-center justify-center overflow-hidden rounded-lg border border-border-subtle',
                              item.category === 'templates' || item.category === 'styles'
                                ? 'gs-code-surface'
                                : item.category !== 'icons'
                                  ? 'bg-bg-panel'
                                  : undefined,
                            )}
                            style={item.category === 'icons' ? CHECKERBOARD_STYLE : undefined}
                          >
                            {item.category === 'icons' ? (
                              <ResourceIconThumbnail
                                path={item.path}
                                mimeType={item.mime_type}
                                updatedAt={item.updated_at}
                              />
                            ) : item.category === 'fonts' ? (
                              <div className="flex flex-col items-center justify-center gap-1 select-none">
                                <span className="text-2xl font-semibold tracking-tight text-text-primary">
                                  Aa 字
                                </span>
                                <span className="font-mono text-xs text-text-muted">
                                  SDF / Offline Glyph
                                </span>
                              </div>
                            ) : item.category === 'templates' ? (
                              <div className="flex flex-col items-center justify-center gap-1.5 px-3 text-center">
                                <FileCode2 className="h-5 w-5 text-status-ok" />
                                <code className="font-mono text-xs text-text-secondary">
                                  {'{{ feature.properties }}'}
                                </code>
                              </div>
                            ) : item.category === 'styles' ? (
                              <div className="flex flex-col items-center justify-center gap-1.5 px-3 text-center">
                                <Code2 className="h-5 w-5 text-status-info" />
                                <code className="font-mono text-xs text-text-secondary">
                                  {'<StyleIR />'}
                                </code>
                              </div>
                            ) : (
                              <FileText className="h-7 w-7 text-text-muted/70" />
                            )}

                            {ext && (
                              <span className="gs-glass-hud absolute right-2 top-2 rounded-full px-2 py-0.5 font-mono text-xs font-semibold text-text-secondary">
                                {ext}
                              </span>
                            )}
                          </div>

                          {/* Card Metadata */}
                          <div className="min-w-0 space-y-1">
                            <div className="font-mono text-[13px] font-semibold text-text-primary truncate">
                              {baseName}
                            </div>
                            <div className="font-mono text-xs text-text-muted truncate">
                              {item.path}
                            </div>
                            <div className="flex items-center justify-between gap-2 pt-1.5">
                              <span className="text-xs text-text-muted tabular-nums truncate">
                                {formatBytes(item.size_bytes)} · {formatRelativeTime(item.updated_at)}
                              </span>
                              <Badge
                                variant={categoryBadgeVariant(item.category)}
                                className="text-xs uppercase shrink-0"
                              >
                                {item.category}
                              </Badge>
                            </div>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                ) : (
                  <div className="space-y-2 pb-1">
                    {filteredItems.map((item) => {
                      const active = selectedResource?.path === item.path;
                      return (
                        <button
                          key={item.path}
                          type="button"
                          onClick={() => setSelectedPath(item.path)}
                          className={cn(
                            'flex w-full items-center justify-between gap-3 rounded-xl border p-3 text-left transition-all cursor-pointer',
                            active
                              ? 'border-accent bg-accent-soft/50 ring-1 ring-accent/30'
                              : 'border-border-subtle bg-bg-surface hover:border-border-default hover:bg-bg-hover/60',
                          )}
                        >
                          <div className="flex items-center gap-3 min-w-0">
                            <div
                              className={cn(
                                'flex h-10 w-10 shrink-0 items-center justify-center rounded-lg border border-border-subtle overflow-hidden',
                                item.category !== 'icons' && 'bg-bg-panel',
                              )}
                              style={item.category === 'icons' ? CHECKERBOARD_STYLE : undefined}
                            >
                              {item.category === 'icons' ? (
                                <ResourceIconThumbnail
                                  path={item.path}
                                  mimeType={item.mime_type}
                                  updatedAt={item.updated_at}
                                  compact
                                />
                              ) : (
                                categoryIcon(item.category)
                              )}
                            </div>
                            <div className="min-w-0">
                              <div className="font-mono text-[13px] font-medium text-text-primary truncate">
                                {item.path}
                              </div>
                              <div className="mt-0.5 flex flex-wrap items-center gap-1.5 text-xs text-text-muted">
                                <span className="truncate">{item.mime_type}</span>
                                <span>·</span>
                                <span className="tabular-nums">{formatBytes(item.size_bytes)}</span>
                                <span>·</span>
                                <span>{formatRelativeTime(item.updated_at)}</span>
                              </div>
                            </div>
                          </div>
                          <Badge
                            variant={categoryBadgeVariant(item.category)}
                            className="text-xs shrink-0 uppercase"
                          >
                            {item.category}
                          </Badge>
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>
            </div>
          }
          second={
            <div className="flex h-full flex-col overflow-auto bg-bg-canvas p-5 gap-5">
              {!selectedResource ? (
                <div className="flex h-full flex-col items-center justify-center p-6">
                  <Card elevated className="max-w-md p-7 text-center space-y-4">
                    <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl border border-accent/25 bg-accent-soft text-accent">
                      <FolderOpen className="h-6 w-6" />
                    </div>
                    <div className="space-y-1.5">
                      <h2 className="text-base font-semibold text-text-primary">
                        {tr('Offline Asset Inspector', '离线资产预览与编辑器')}
                      </h2>
                      <p className="text-sm text-text-secondary leading-relaxed">
                        {tr(
                          'Select an SVG icon, font stack, or MiniJinja template from the browser on the left to inspect, preview, copy style references, or edit live.',
                          '从左侧卡片浏览器选择任意 SVG 图标、字体库或 MiniJinja 模板，即可进行双主题预览、引用复制或实时源码编辑。',
                        )}
                      </p>
                    </div>
                    <div className="flex flex-wrap items-center justify-center gap-2.5 pt-1">
                      <Button
                        size="md"
                        variant="outline"
                        leftIcon={<Plus className="h-4 w-4" />}
                        onClick={() => openAuthorModal('svg')}
                      >
                        {tr('New SVG Icon', '新建 SVG 图标')}
                      </Button>
                      <Button
                        size="md"
                        variant="primary"
                        leftIcon={<FileCode2 className="h-4 w-4" />}
                        onClick={() => openAuthorModal('jinja')}
                      >
                        {tr('New MiniJinja Template', '新建 MiniJinja 模板')}
                      </Button>
                    </div>
                  </Card>
                </div>
              ) : (
                <>
                  {/* Selected Resource Header Card */}
                  <Card elevated>
                    <CardContent className="p-5 flex flex-wrap items-center justify-between gap-4">
                      <div className="flex items-center gap-3.5 min-w-0">
                        <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl border border-border-subtle bg-bg-panel">
                          {categoryIcon(selectedResource.category, 'h-5 w-5')}
                        </div>
                        <div className="min-w-0">
                          <div className="font-mono text-base font-semibold text-text-primary truncate">
                            {selectedResource.path}
                          </div>
                          <div className="flex flex-wrap items-center gap-2 text-xs text-text-muted mt-1">
                            <Badge variant={categoryBadgeVariant(selectedResource.category)}>
                              {selectedResource.category}
                            </Badge>
                            <span className="font-mono">{selectedResource.mime_type}</span>
                            <span className="text-text-subtle">·</span>
                            <span className="tabular-nums">{formatBytes(selectedResource.size_bytes)}</span>
                            <span className="text-text-subtle">·</span>
                            <span>{formatRelativeTime(selectedResource.updated_at)}</span>
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center gap-2 shrink-0">
                        <Button
                          size="sm"
                          variant="outline"
                          leftIcon={<Copy className="h-3.5 w-3.5" />}
                          onClick={() => void copySnippet('Resource Path', selectedResource.path)}
                        >
                          {tr('Copy Path', '复制路径')}
                        </Button>
                        <Button
                          size="sm"
                          variant="destructive"
                          loading={deleteMutation.isPending}
                          leftIcon={<Trash2 className="h-3.5 w-3.5" />}
                          onClick={() => deleteMutation.mutate(selectedResource.path)}
                        >
                          {tr('Delete', '删除')}
                        </Button>
                      </div>
                    </CardContent>
                  </Card>

                  {/* Category-Specific Live Inspector */}
                  {selectedResource.category === 'icons' && (
                    <div className="space-y-5 flex-1 flex flex-col min-h-0">
                      {/* Dual-Theme Adaptive Checkerboard Preview Card */}
                      <Card elevated className="overflow-hidden">
                        <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-border-subtle bg-bg-panel/75 px-5 py-3">
                          <div className="flex items-center gap-2 text-sm font-semibold text-text-primary">
                            <Sparkles className="h-4 w-4 text-accent" />
                            <span>{tr('Dual-Theme Icon Stage', '矢量图标双主题棋盘格预览')}</span>
                          </div>
                          <div className="flex flex-wrap items-center gap-2">
                            {/* Backdrop switcher */}
                            <div className="inline-flex items-center rounded-full border border-border-subtle bg-bg-surface p-0.5 text-xs">
                              {(['checker', 'canvas', 'surface'] as const).map((mode) => (
                                <button
                                  key={mode}
                                  type="button"
                                  onClick={() => setIconStageBackdrop(mode)}
                                  className={cn(
                                    'rounded-full px-2.5 py-0.5 font-medium transition-colors cursor-pointer',
                                    iconStageBackdrop === mode
                                      ? 'bg-accent text-text-inverse'
                                      : 'text-text-muted hover:text-text-primary',
                                  )}
                                >
                                  {mode === 'checker'
                                    ? tr('Checker', '棋盘格')
                                    : mode === 'canvas'
                                      ? tr('Canvas', '画布')
                                      : tr('Surface', '卡片面')}
                                </button>
                              ))}
                            </div>
                            {/* Zoom switcher */}
                            <div className="inline-flex items-center rounded-full border border-border-subtle bg-bg-surface p-0.5 font-mono text-xs">
                              {([1, 2, 3] as const).map((scale) => (
                                <button
                                  key={scale}
                                  type="button"
                                  onClick={() => setIconZoom(scale)}
                                  className={cn(
                                    'rounded-full px-2.5 py-0.5 font-medium transition-colors cursor-pointer',
                                    iconZoom === scale
                                      ? 'bg-accent-soft text-accent'
                                      : 'text-text-muted hover:text-text-primary',
                                  )}
                                >
                                  {scale}×
                                </button>
                              ))}
                            </div>
                          </div>
                        </div>

                        <div
                          className={cn(
                            'flex min-h-[200px] items-center justify-center p-6 overflow-hidden transition-colors',
                            iconStageBackdrop === 'canvas' && 'bg-bg-canvas',
                            iconStageBackdrop === 'surface' && 'bg-bg-surface',
                          )}
                          style={iconStageBackdrop === 'checker' ? CHECKERBOARD_STYLE : undefined}
                        >
                          {previewLoading ? (
                            <span className="gs-glass-hud rounded-full px-3.5 py-1.5 text-xs text-text-muted">
                              {tr('Loading icon preview...', '正在加载图标预览...')}
                            </span>
                          ) : previewBlobUrl ? (
                            <img
                              src={previewBlobUrl}
                              alt={selectedResource.path}
                              style={{ transform: `scale(${iconZoom})` }}
                              className="max-h-28 max-w-28 object-contain drop-shadow transition-transform duration-150"
                            />
                          ) : (
                            <ImageIcon className="h-12 w-12 text-accent/70" />
                          )}
                        </div>

                        <div className="flex flex-wrap items-center justify-between gap-2.5 border-t border-border-subtle bg-bg-panel/60 px-5 py-3">
                          <span className="text-xs text-text-secondary">
                            {tr('Quick style snippets:', '样式引用快捷复制：')}
                          </span>
                          <div className="flex flex-wrap items-center gap-2">
                            <Button
                              size="sm"
                              variant="secondary"
                              leftIcon={<Copy className="h-3.5 w-3.5" />}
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
                              size="sm"
                              variant="secondary"
                              leftIcon={<Copy className="h-3.5 w-3.5" />}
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
                        </div>
                      </Card>

                      {previewText && (
                        <div className="gs-code-surface flex flex-1 min-h-[260px] flex-col rounded-xl overflow-hidden">
                          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2.5 font-sans">
                            <div className="flex items-center gap-2">
                              <span className="text-sm font-semibold text-text-primary">
                                {tr('SVG Source Editor', 'SVG 源码编辑器')}
                              </span>
                              <Badge variant="outline" className="font-mono text-xs">
                                XML / SVG
                              </Badge>
                              {templateDirty && (
                                <Badge variant="warning" dot className="text-xs">
                                  {tr('Unsaved', '未保存')}
                                </Badge>
                              )}
                            </div>
                            <Button
                              size="sm"
                              variant="primary"
                              disabled={!templateDirty}
                              loading={uploadMutation.isPending}
                              leftIcon={<Save className="h-3.5 w-3.5" />}
                              onClick={() => saveSelectedTextResource(previewText, 'image/svg+xml')}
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
                                className="border-0 rounded-none bg-transparent"
                                onSaveShortcut={(val) =>
                                  saveSelectedTextResource(val, 'image/svg+xml')
                                }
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
                    <Card elevated>
                      <CardContent className="p-5 space-y-4">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex items-center gap-2">
                            <Type className="h-4 w-4 text-status-warn" />
                            <span className="text-sm font-semibold text-text-primary">
                              {tr('Offline Font Specimen & Map Styling Reference', '离线字体样本预览与样式引用')}
                            </span>
                          </div>
                          <Button
                            size="sm"
                            variant="secondary"
                            leftIcon={<Copy className="h-3.5 w-3.5" />}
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

                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 items-center">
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

                        <div className="rounded-xl border border-border-subtle bg-bg-panel p-5 space-y-3">
                          <div
                            className="text-text-primary break-words"
                            style={{ fontSize: `${fontSampleSize}px`, lineHeight: 1.4 }}
                          >
                            {fontSampleText}
                          </div>
                          <div className="flex flex-wrap items-center gap-3 border-t border-border-subtle pt-3 text-xs text-text-muted">
                            <span className="font-mono">ABCDEFGHIJKLMNOPQRSTUVWXYZ</span>
                            <span className="font-mono">0123456789</span>
                            <span>东经 116°23′ · 北纬 39°54′</span>
                          </div>
                        </div>

                        <div className="gs-code-surface flex flex-wrap items-center justify-between gap-3 rounded-lg p-3.5 text-xs">
                          <div className="min-w-0 space-y-1">
                            <div className="text-text-muted">
                              # Local SDF Glyph URL (Zero External CDN):
                            </div>
                            <div className="text-accent truncate select-all">
                              {apiClient.ogc.fontsGlyphsUrl()}
                            </div>
                          </div>
                          <Button
                            size="sm"
                            variant="outline"
                            leftIcon={<Copy className="h-3.5 w-3.5" />}
                            onClick={() =>
                              void copySnippet('SDF Glyph URL', apiClient.ogc.fontsGlyphsUrl())
                            }
                          >
                            {tr('Copy URL', '复制地址')}
                          </Button>
                        </div>
                      </CardContent>
                    </Card>
                  )}

                  {(selectedResource.category === 'templates' ||
                    selectedResource.category === 'styles' ||
                    selectedResource.category === 'other') && (
                    <div className="gs-code-surface flex flex-1 flex-col rounded-xl overflow-hidden min-h-[380px]">
                      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-3 font-sans">
                        <div className="flex flex-wrap items-center gap-2">
                          <FileCode2 className="h-4 w-4 text-status-ok" />
                          <span className="text-sm font-semibold text-text-primary">
                            {tr('MiniJinja Template & Source Editor', 'MiniJinja 模板与源码编辑器')}
                          </span>
                          <Badge variant="outline" className="font-mono text-xs">
                            {selectedResource.path.endsWith('.json')
                              ? 'JSON'
                              : selectedResource.path.endsWith('.xml') ||
                                  selectedResource.path.endsWith('.html')
                                ? 'XML / HTML'
                                : 'MINIJINJA'}
                          </Badge>
                          {templateDirty && (
                            <Badge variant="warning" dot className="text-xs">
                              {tr('Unsaved', '未保存')}
                            </Badge>
                          )}
                        </div>
                        <Button
                          size="sm"
                          variant="primary"
                          disabled={!templateDirty}
                          loading={uploadMutation.isPending}
                          leftIcon={<Save className="h-3.5 w-3.5" />}
                          onClick={() => saveSelectedTextResource(previewText, 'text/plain')}
                        >
                          {tr('Save Changes', '保存更新')}
                        </Button>
                      </div>

                      {selectedResource.category === 'templates' && (
                        <div className="flex flex-wrap items-center gap-2 border-b border-border-subtle bg-bg-panel/75 px-4 py-2.5 font-sans">
                          <span className="text-xs font-medium text-text-muted mr-1">
                            {tr('Click to copy template token:', '点击复制模板变量：')}
                          </span>
                          {MINIJINJA_SNIPPETS.map((token) => (
                            <button
                              key={token}
                              type="button"
                              onClick={() => void copySnippet('MiniJinja Token', token)}
                              className="inline-flex items-center gap-1 rounded-full border border-border-default bg-bg-surface px-2.5 py-1 font-mono text-xs text-text-secondary hover:border-accent/50 hover:text-accent transition-colors cursor-pointer"
                            >
                              <span>{token}</span>
                            </button>
                          ))}
                        </div>
                      )}

                      <div className="flex-1 min-h-[280px]">
                        {previewLoading ? (
                          <div className="flex h-full items-center justify-center text-sm text-text-muted">
                            {tr('Loading resource content...', '正在加载资源内容...')}
                          </div>
                        ) : (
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
                              className="border-0 rounded-none bg-transparent"
                              onSaveShortcut={(val) =>
                                saveSelectedTextResource(val, 'text/plain')
                              }
                              onChange={(v) => {
                                setPreviewText(v);
                                setTemplateDirty(true);
                              }}
                            />
                          </Suspense>
                        )}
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
            <DialogTitle>
              {tr('Author Offline SVG Icon or MiniJinja Template', '在线新建离线 SVG 图标或 MiniJinja 模板')}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'Write clean SVG symbol markers or GetFeatureInfo templates and save directly into the server data directory.',
                '编写自定义矢量图标或 GetFeatureInfo 响应模板并直接持久化至服务器数据目录。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-4">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div className="space-y-1.5">
                <label className="text-[13px] font-medium text-text-secondary">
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
              <div className="space-y-1.5">
                <label className="text-[13px] font-medium text-text-secondary">
                  {tr('Filename', '文件名')}
                </label>
                <Input
                  className="font-mono"
                  value={authorFileName}
                  onChange={(e) => setAuthorFileName(e.target.value)}
                />
              </div>
            </div>

            {authorKind === 'svg' && (
              <div className="flex items-center gap-3.5 rounded-xl border border-border-subtle bg-bg-panel p-4">
                <div
                  className="flex h-14 w-14 shrink-0 items-center justify-center rounded-lg border border-border-default overflow-hidden"
                  style={CHECKERBOARD_STYLE}
                >
                  {authorSvgPreviewUrl ? (
                    <img
                      src={authorSvgPreviewUrl}
                      alt="SVG Live Preview"
                      className="max-h-10 max-w-10 object-contain"
                    />
                  ) : (
                    <ImageIcon className="h-5 w-5 text-text-muted" />
                  )}
                </div>
                <div className="min-w-0">
                  <div className="text-sm font-semibold text-text-primary">
                    {tr('Live Checkerboard Preview', '实时棋盘格矢量预览')}
                  </div>
                  <div className="text-xs text-text-secondary mt-0.5">
                    {tr(
                      'Updates instantaneously as you edit the SVG markup below.',
                      '编辑下方 SVG 源码时将实时渲染双主题棋盘格预览效果。',
                    )}
                  </div>
                </div>
              </div>
            )}

            <div className="gs-code-surface h-64 rounded-xl overflow-hidden">
              <Suspense fallback={null}>
                <LazyMonacoCodeEditor
                  value={authorContent}
                  language={authorKind === 'svg' ? 'xml' : 'plaintext'}
                  height="100%"
                  className="border-0 rounded-none bg-transparent"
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
              leftIcon={<Upload className="h-4 w-4" />}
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
