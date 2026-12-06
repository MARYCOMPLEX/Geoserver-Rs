import { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  Calculator,
  CheckCircle2,
  Clock,
  Code2,
  Compass,
  Database,
  ExternalLink,
  Eye,
  FileText,
  Globe,
  Grid2x2,
  Image as ImageIcon,
  Layers,
  Map as MapIcon,
  Palette,
  Play,
  Plus,
  RefreshCw,
  Save,
  Search,
  ShieldCheck,
  Sparkles,
  Table2,
  Trash2,
  XCircle,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type AclTestResult,
  type BoundingBox,
  type CrsInfo,
  type DimensionConfig,
  type FieldDef,
  type Layer,
  type MetadataLink,
  type ProjectionPolicy,
  type SqlViewConfig,
  type TileLayerConfig,
  type UpdateLayerRequest,
} from '@/api';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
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
  SplitPane,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Textarea,
  cn,
  formatBytes,
  type BadgeVariant,
} from '@/components/ui';
import { MonacoCodeEditor } from '@/components/editor';
import {
  AdminPageHeader,
  CopyInlineButton,
  FieldLabel,
  RefreshButton,
  StatusPill,
} from './shared';

const COMMON_CRS: Array<{ code: string; label: string; isCgcs?: boolean }> = [
  { code: 'EPSG:4490', label: 'CGCS2000 地理', isCgcs: true },
  { code: 'EPSG:4525', label: 'CGCS2000 3°带', isCgcs: true },
  { code: 'EPSG:4547', label: 'CGCS2000 高斯', isCgcs: true },
  { code: 'EPSG:4326', label: 'WGS 84' },
  { code: 'EPSG:3857', label: 'Web Mercator' },
  { code: 'EPSG:2154', label: 'RGF93 / Lambert' },
];

const EMPTY_BBOX: BoundingBox = { min_x: -180, min_y: -90, max_x: 180, max_y: 90 };

type LayerKindFilter = 'ALL' | 'VECTOR' | 'RASTER' | 'TILE';

interface LayerDraft {
  name: string;
  title: string;
  abstract_text: string;
  enabled: boolean;
  advertised: boolean;
  queryable: boolean;
  opaque: boolean;
  declared_srs: string;
  projection_policy: ProjectionPolicy;
  native_bbox: BoundingBox;
  latlon_bbox: BoundingBox;
  default_style_id: string;
  alternate_style_ids: string[];
  tile_cache_enabled: boolean;
  keywords: string[];
  metadata_links: MetadataLink[];
  attribution_title: string;
  attribution_href: string;
  attribution_logo_url: string;
  attribution_logo_width: number;
  attribution_logo_height: number;
  dimensions: DimensionConfig[];
  fields: FieldDef[];
  sql_view: SqlViewConfig;
  i18n_zh_title: string;
  i18n_en_title: string;
}

function layerToDraft(layer: Layer): LayerDraft {
  return {
    name: layer.name,
    title: layer.title ?? '',
    abstract_text: layer.abstract_text ?? '',
    enabled: layer.enabled,
    advertised: layer.advertised,
    queryable: layer.queryable,
    opaque: Boolean(layer.opaque),
    declared_srs: layer.declared_srs || 'EPSG:4326',
    projection_policy: layer.projection_policy || 'FORCE_DECLARED',
    native_bbox: layer.native_bbox ? { ...layer.native_bbox } : { ...EMPTY_BBOX },
    latlon_bbox: layer.latlon_bbox ? { ...layer.latlon_bbox } : { ...EMPTY_BBOX },
    default_style_id: layer.default_style_id ?? '',
    alternate_style_ids: [...(layer.alternate_style_ids ?? [])],
    tile_cache_enabled: Boolean(layer.tile_cache_enabled),
    keywords: [...(layer.keywords ?? [])],
    metadata_links: (layer.metadata_links ?? []).map((m) => ({ ...m })),
    attribution_title: layer.attribution?.title ?? '',
    attribution_href: layer.attribution?.href ?? '',
    attribution_logo_url: layer.attribution?.logo_url ?? '',
    attribution_logo_width: layer.attribution?.logo_width ?? 0,
    attribution_logo_height: layer.attribution?.logo_height ?? 0,
    dimensions: (layer.dimensions ?? layer.resource?.dimensions ?? []).map((d) => ({ ...d })),
    fields: (layer.resource?.schema?.fields ?? []).map((f) => ({ ...f })),
    sql_view: layer.resource?.sql_view
      ? {
          ...layer.resource.sql_view,
          params: layer.resource.sql_view.params.map((p) => ({ ...p })),
        }
      : {
          sql: '',
          geometry_column: layer.resource?.schema?.geometry_column ?? 'geom',
          geometry_type: layer.resource?.schema?.geometry_type ?? 'Geometry',
          srid: layer.resource?.schema?.srid ?? 4326,
          params: [],
        },
    i18n_zh_title: layer.title ?? layer.name,
    i18n_en_title: layer.title ?? layer.name,
  };
}

function getLayerGeometryMeta(layer: Layer): {
  label: string;
  shortLabel: string;
  variant: BadgeVariant;
} {
  if (layer.kind === 'RASTER') {
    return { label: '栅格 RASTER', shortLabel: 'RASTER', variant: 'warning' };
  }
  if (layer.kind === 'TILE') {
    return { label: '瓦片 TILE', shortLabel: 'TILE', variant: 'sync' };
  }
  const geom = (layer.resource?.schema?.geometry_type ?? '').toLowerCase();
  if (geom.includes('polygon')) {
    return { label: '多边形 POLYGON', shortLabel: 'POLYGON', variant: 'default' };
  }
  if (geom.includes('line')) {
    return { label: '线要素 LINE', shortLabel: 'LINE', variant: 'info' };
  }
  if (geom.includes('point')) {
    return { label: '点要素 POINT', shortLabel: 'POINT', variant: 'info' };
  }
  return { label: '矢量 VECTOR', shortLabel: 'VECTOR', variant: 'default' };
}

function isValidBbox(bb?: BoundingBox | null): bb is BoundingBox {
  if (!bb) return false;
  return (
    Number.isFinite(bb.min_x) &&
    Number.isFinite(bb.min_y) &&
    Number.isFinite(bb.max_x) &&
    Number.isFinite(bb.max_y) &&
    bb.max_x > bb.min_x &&
    bb.max_y > bb.min_y
  );
}

function formatCoord(n: number): string {
  if (!Number.isFinite(n)) return '—';
  const abs = Math.abs(n);
  if (abs >= 1000) return n.toFixed(1);
  return n.toFixed(4);
}

function buildWmsThumbnailUrl(
  layer: Layer,
  latlonBbox: BoundingBox,
  styleName?: string,
  nonce = 0,
): string {
  const bb = isValidBbox(latlonBbox) ? latlonBbox : EMPTY_BBOX;
  const base = apiClient.ogc.wmsGetMapUrl({
    layers: layer.qualified_name,
    bbox: `${bb.min_x},${bb.min_y},${bb.max_x},${bb.max_y}`,
    width: 520,
    height: 325,
    crs: 'EPSG:4326',
    styles: styleName ?? '',
    format: 'image/png',
    transparent: true,
    version: '1.1.1',
    workspace: layer.workspace_name,
  });
  return nonce > 0 ? `${base}&_r=${nonce}` : base;
}

interface SqlParamCheckResult {
  sampleVal: string;
  emptyRegex: boolean;
  regexOk: boolean;
  regexErr: string;
}

interface SqlViewR16Summary {
  paramResults: SqlParamCheckResult[];
  placeholders: string[];
  undeclaredPlaceholders: string[];
  failedCount: number;
  status: 'idle' | 'pass' | 'fail';
}

function evaluateSqlViewR16(
  sqlView: SqlViewConfig,
  testVals: Record<number, string>,
): SqlViewR16Summary {
  const paramResults: SqlParamCheckResult[] = sqlView.params.map((p, idx) => {
    const sampleVal = testVals[idx] ?? p.default_value;
    const regexStr = p.validation_regex.trim();
    if (!regexStr) {
      return {
        sampleVal,
        emptyRegex: true,
        regexOk: false,
        regexErr: 'R16 要求必须配置参数白名单正则',
      };
    }
    try {
      const ok = new RegExp(regexStr).test(sampleVal);
      return {
        sampleVal,
        emptyRegex: false,
        regexOk: ok,
        regexErr: '',
      };
    } catch (err) {
      return {
        sampleVal,
        emptyRegex: false,
        regexOk: false,
        regexErr: err instanceof Error ? err.message : '无效正则表达式',
      };
    }
  });

  const placeholderSet = new Set<string>();
  const pattern = /%([a-zA-Z0-9_]+)%/g;
  let match: RegExpExecArray | null = pattern.exec(sqlView.sql);
  while (match !== null) {
    const token = match[1];
    if (token) placeholderSet.add(token);
    match = pattern.exec(sqlView.sql);
  }
  const placeholders = Array.from(placeholderSet);
  const declaredNames = new Set(sqlView.params.map((p) => p.name.trim()).filter(Boolean));
  const undeclaredPlaceholders = placeholders.filter((ph) => !declaredNames.has(ph));

  const paramFailCount = paramResults.filter((r) => !r.regexOk).length;
  const failedCount = paramFailCount + undeclaredPlaceholders.length;
  const hasAnyRule = sqlView.params.length > 0 || placeholders.length > 0;
  const status: 'idle' | 'pass' | 'fail' = !hasAnyRule
    ? 'idle'
    : failedCount === 0
      ? 'pass'
      : 'fail';

  return {
    paramResults,
    placeholders,
    undeclaredPlaceholders,
    failedCount,
    status,
  };
}

function LayerWmsThumbnail({
  layer,
  latlonBbox,
  declaredSrs,
  styleName,
  onOpenFullMap,
  compact = false,
}: {
  layer: Layer;
  latlonBbox: BoundingBox;
  declaredSrs: string;
  styleName?: string;
  onOpenFullMap: () => void;
  compact?: boolean;
}) {
  const [nonce, setNonce] = useState(0);
  const [imgState, setImgState] = useState<'loading' | 'loaded' | 'error'>('loading');

  const previewUrl = useMemo(
    () => buildWmsThumbnailUrl(layer, latlonBbox, styleName, nonce),
    [layer, latlonBbox, styleName, nonce],
  );

  useEffect(() => {
    setImgState('loading');
  }, [previewUrl]);

  const geomMeta = getLayerGeometryMeta(layer);

  return (
    <Card className="overflow-hidden">
      <CardHeader className="py-2.5 flex-wrap gap-2">
        <div className="flex items-center gap-1.5 min-w-0 flex-wrap">
          <Eye className="h-3.5 w-3.5 text-accent shrink-0" />
          <CardTitle className="text-xs truncate">实时 WMS 预览缩略图</CardTitle>
          <Badge
            variant="outline"
            className="text-[10px] font-mono shrink-0 whitespace-nowrap"
          >
            WMS 1.1.1
          </Badge>
        </div>
        <div className="flex items-center gap-1 shrink-0 ml-auto">
          <Button
            size="icon-sm"
            variant="ghost"
            title="刷新 WMS 渲染预览"
            onClick={() => setNonce((n) => n + 1)}
          >
            <RefreshCw className={cn('h-3.5 w-3.5', imgState === 'loading' && 'animate-spin')} />
          </Button>
          <Button
            size="xs"
            variant="subtle"
            rightIcon={<ExternalLink className="h-3 w-3" />}
            onClick={onOpenFullMap}
          >
            全屏预览
          </Button>
        </div>
      </CardHeader>

      <CardContent className="p-3 space-y-2.5">
        <div
          className={cn(
            'gs-map-backdrop relative w-full overflow-hidden rounded-lg border border-border-subtle flex items-center justify-center',
            compact ? 'aspect-[16/9]' : 'aspect-[16/10]',
          )}
        >
          {imgState !== 'error' && (
            <img
              src={previewUrl}
              alt={`WMS preview for ${layer.qualified_name}`}
              onLoad={() => setImgState('loaded')}
              onError={() => setImgState('error')}
              className={cn(
                'h-full w-full object-contain transition-opacity duration-200',
                imgState === 'loaded' ? 'opacity-100' : 'opacity-0',
              )}
            />
          )}

          {imgState === 'loading' && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-1.5 text-text-muted">
              <RefreshCw className="h-4 w-4 animate-spin text-accent" />
              <span className="text-[11px]">正在向服务端请求 GetMap 渲染...</span>
            </div>
          )}

          {imgState === 'error' && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 p-4 text-center">
              <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-bg-elevated/90 border border-border-default text-text-muted shadow-xs">
                {layer.kind === 'RASTER' ? (
                  <ImageIcon className="h-4 w-4" />
                ) : (
                  <MapIcon className="h-4 w-4" />
                )}
              </div>
              <div className="space-y-0.5">
                <div className="text-xs font-medium text-text-primary">
                  暂未获取到实时 WMS 出图
                </div>
                <div className="text-[11px] text-text-muted max-w-[260px]">
                  请确认图层已启用、边界范围已计算且后端引擎处于连接状态。
                </div>
              </div>
              <Button
                size="xs"
                variant="secondary"
                leftIcon={<RefreshCw className="h-3 w-3" />}
                onClick={() => setNonce((n) => n + 1)}
              >
                重试渲染
              </Button>
            </div>
          )}

          {/* Floating Glass HUD: Layer & SRS */}
          <div className="gs-glass-hud pointer-events-none absolute top-2 left-2 max-w-[calc(100%-1rem)] flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[10px]">
            <span
              className={cn(
                'h-1.5 w-1.5 rounded-full shrink-0',
                imgState === 'loaded'
                  ? 'bg-status-ok'
                  : imgState === 'error'
                    ? 'bg-status-warn'
                    : 'bg-accent animate-pulse',
              )}
            />
            <span className="font-mono font-semibold text-text-primary truncate min-w-0">
              {layer.qualified_name}
            </span>
            <span className="text-text-subtle shrink-0">·</span>
            <span className="font-mono text-accent shrink-0">{declaredSrs}</span>
          </div>

          {/* Floating Glass HUD: Extent & Style */}
          <div className="gs-glass-hud pointer-events-none absolute bottom-2 left-2 right-2 flex items-center justify-between gap-2 rounded-lg px-2.5 py-1 text-[10px]">
            <span className="font-mono tabular-nums text-text-secondary truncate min-w-0">
              [{formatCoord(latlonBbox.min_x)}, {formatCoord(latlonBbox.min_y)},{' '}
              {formatCoord(latlonBbox.max_x)}, {formatCoord(latlonBbox.max_y)}]
            </span>
            <span className="font-mono text-text-muted shrink-0 truncate max-w-[45%]">
              样式: {styleName || 'default'}
            </span>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-text-muted">
          <div className="flex items-center gap-1.5 flex-wrap">
            <Badge variant={geomMeta.variant} className="text-[10px]">
              {geomMeta.label}
            </Badge>
            {layer.store_name && (
              <Badge variant="secondary" className="font-mono text-[10px]">
                Store: {layer.store_name}
              </Badge>
            )}
          </div>
          <span className="font-mono text-[10px] text-text-subtle">520 × 325 PNG</span>
        </div>
      </CardContent>
    </Card>
  );
}

export function LayersPage() {
  const { '*': routeRest } = useParams();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const selectedEntity = useWorkbenchStore((s) => s.selectedEntity);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);

  const [search, setSearch] = useState('');
  const [workspaceFilter, setWorkspaceFilter] = useState('ALL');
  const [kindFilter, setKindFilter] = useState<LayerKindFilter>('ALL');
  const [selectedLayerId, setSelectedLayerId] = useState<string | null>(null);
  const [activeTab, setActiveTab] = useState('data');
  const [draft, setDraft] = useState<LayerDraft | null>(null);

  // CRS search state
  const [crsQuery, setCrsQuery] = useState('');
  const [crsResults, setCrsResults] = useState<CrsInfo[]>([]);
  const [crsSearching, setCrsSearching] = useState(false);

  // Keywords input
  const [keywordInput, setKeywordInput] = useState('');

  // Tile cache layer config draft
  const [tileConfigDraft, setTileConfigDraft] = useState<TileLayerConfig | null>(null);
  const [tileConfigDirty, setTileConfigDirty] = useState(false);
  const lastAppliedRouteRef = useRef<string | null>(null);

  // Effective ACL preview tester state
  const [aclTestUser, setAclTestUser] = useState('analyst');
  const [aclTestRoles, setAclTestRoles] = useState('ROLE_USER');
  const [aclTestService, setAclTestService] = useState('WMS');
  const [aclTestOp, setAclTestOp] = useState('GetMap');
  const [aclTestIp, setAclTestIp] = useState('10.0.1.25');
  const [aclTestResult, setAclTestResult] = useState<AclTestResult | null>(null);

  // SQL View parameter test value map
  const [sqlParamTestVals, setSqlParamTestVals] = useState<Record<number, string>>({});

  // Legend preview error state
  const [legendError, setLegendError] = useState(false);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.layers.list({ page_size: 1000 }),
  });

  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.styles.list({ page_size: 500 }),
  });

  const tileLayersQuery = useQuery({
    queryKey: queryKeys.tileCacheLayers(activeInstanceId),
    queryFn: () => apiClient.tileCache.listLayers(),
    retry: false,
  });

  const layerDetailQuery = useQuery({
    queryKey: queryKeys.layer(activeInstanceId, selectedLayerId ?? ''),
    queryFn: () => apiClient.layers.get(selectedLayerId!),
    enabled: Boolean(selectedLayerId),
    retry: false,
  });

  const workspaces = workspacesQuery.data?.items ?? [];
  const layers = layersQuery.data?.items ?? [];
  const styles = stylesQuery.data?.items ?? [];
  const tileLayers = tileLayersQuery.data ?? [];

  const activeLayer: Layer | null = useMemo(() => {
    if (layerDetailQuery.data && layerDetailQuery.data.id === selectedLayerId) {
      return layerDetailQuery.data;
    }
    return layers.find((l) => l.id === selectedLayerId) ?? null;
  }, [layerDetailQuery.data, layers, selectedLayerId]);

  // Deep-link `/layers/:id` (applied once per route param) or initial selection
  useEffect(() => {
    const deepId = routeRest?.split('/')[0]?.trim() ?? '';
    if (deepId && layers.length > 0 && lastAppliedRouteRef.current !== deepId) {
      const match = layers.find((l) => l.id === deepId || l.qualified_name === deepId);
      if (match) {
        lastAppliedRouteRef.current = deepId;
        setSelectedLayerId(match.id);
      }
      return;
    }
    if (!deepId) {
      lastAppliedRouteRef.current = null;
    }
    if (!selectedLayerId && selectedEntity?.kind === 'layer') {
      setSelectedLayerId(selectedEntity.id);
    } else if (!selectedLayerId && layers[0]) {
      setSelectedLayerId(layers[0].id);
    }
  }, [routeRest, layers, selectedEntity, selectedLayerId]);

  // Hydrate draft when activeLayer changes
  useEffect(() => {
    if (!activeLayer) {
      setDraft(null);
      setTileConfigDraft(null);
      setTileConfigDirty(false);
      return;
    }
    setDraft(layerToDraft(activeLayer));
    setTileConfigDirty(false);
    setSqlParamTestVals({});
    const existingTile = tileLayers.find((t) => t.layer_id === activeLayer.id);
    setTileConfigDraft(
      existingTile ?? {
        layer_id: activeLayer.id,
        layer_name: activeLayer.qualified_name,
        enabled: activeLayer.tile_cache_enabled,
        gridsets: ['WebMercatorQuad'],
        formats: ['image/png', 'application/vnd.mapbox-vector-tile'],
        meta_tiling_x: 4,
        meta_tiling_y: 4,
        gutter_px: 16,
        expire_cache_secs: 0,
        expire_client_secs: 3600,
        parameter_filters: ['STYLES'],
        disk_usage_bytes: 0,
      },
    );
    setAclTestResult(null);
    setLegendError(false);
  }, [activeLayer, tileLayers]);

  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'layers'] });
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'tile-cache'] });
    void queryClient.invalidateQueries({ queryKey: queryKeys.systemStatus(activeInstanceId) });
  };

  const saveMutation = useMutation({
    mutationFn: async () => {
      if (!activeLayer || !draft) throw new Error('No layer selected');
      const payload: UpdateLayerRequest = {
        name: draft.name.trim(),
        title: draft.title.trim() || undefined,
        abstract_text: draft.abstract_text.trim() || undefined,
        enabled: draft.enabled,
        advertised: draft.advertised,
        queryable: draft.queryable,
        opaque: draft.opaque,
        declared_srs: draft.declared_srs.trim(),
        projection_policy: draft.projection_policy,
        native_bbox: draft.native_bbox,
        latlon_bbox: draft.latlon_bbox,
        default_style_id: draft.default_style_id || undefined,
        alternate_style_ids: draft.alternate_style_ids,
        tile_cache_enabled: draft.tile_cache_enabled,
        keywords: draft.keywords,
        metadata_links: draft.metadata_links,
        attribution:
          draft.attribution_title || draft.attribution_href || draft.attribution_logo_url
            ? {
                title: draft.attribution_title || undefined,
                href: draft.attribution_href || undefined,
                logo_url: draft.attribution_logo_url || undefined,
                logo_width: draft.attribution_logo_width || undefined,
                logo_height: draft.attribution_logo_height || undefined,
              }
            : undefined,
        dimensions: draft.dimensions,
      };
      const updated = await apiClient.layers.update(activeLayer.id, payload, activeLayer.etag);
      if (tileConfigDraft && tileConfigDirty) {
        try {
          await apiClient.tileCache.updateLayer(activeLayer.id, {
            ...tileConfigDraft,
            enabled: draft.tile_cache_enabled,
          });
          setTileConfigDirty(false);
        } catch {
          // Tile cache update optional when tile cache backend disabled
        }
      }
      return updated;
    },
    onSuccess: (updated) => {
      toast.success('图层配置已保存', updated.qualified_name);
      invalidate();
    },
  });

  const computeBoundsMutation = useMutation({
    mutationFn: (id: string) => apiClient.layers.computeBounds(id),
    onSuccess: (updated) => {
      toast.success('空间边界范围已重算', `${updated.qualified_name} (${updated.declared_srs})`);
      setDraft((prev) =>
        prev
          ? {
              ...prev,
              native_bbox: updated.native_bbox ?? prev.native_bbox,
              latlon_bbox: updated.latlon_bbox ?? prev.latlon_bbox,
            }
          : prev,
      );
      invalidate();
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => apiClient.layers.delete(id),
    onSuccess: () => {
      toast.success('已从目录移除图层');
      setSelectedLayerId(null);
      navigate('/layers', { replace: true });
      invalidate();
    },
  });

  const aclTestMutation = useMutation({
    mutationFn: () => {
      if (!activeLayer) throw new Error('No layer selected');
      return apiClient.security.testAcl({
        username: aclTestUser.trim() || undefined,
        roles: aclTestRoles
          .split(',')
          .map((r) => r.trim())
          .filter(Boolean),
        client_ip: aclTestIp.trim() || undefined,
        service: aclTestService,
        operation: aclTestOp,
        workspace: activeLayer.workspace_name,
        layer: activeLayer.name,
      });
    },
    onSuccess: (res) => setAclTestResult(res),
  });

  const runCrsSearch = async () => {
    const q = crsQuery.trim();
    if (!q) return;
    setCrsSearching(true);
    try {
      const results = await apiClient.crs.search(q, 20);
      setCrsResults(results);
    } catch {
      setCrsResults([]);
    } finally {
      setCrsSearching(false);
    }
  };

  const filteredLayers = useMemo(() => {
    const q = search.trim().toLowerCase();
    return layers.filter((l) => {
      if (workspaceFilter !== 'ALL' && l.workspace_id !== workspaceFilter) return false;
      if (kindFilter !== 'ALL' && l.kind !== kindFilter) return false;
      if (!q) return true;
      return (
        l.name.toLowerCase().includes(q) ||
        l.qualified_name.toLowerCase().includes(q) ||
        l.workspace_name.toLowerCase().includes(q) ||
        (l.title ?? '').toLowerCase().includes(q) ||
        l.declared_srs.toLowerCase().includes(q)
      );
    });
  }, [layers, search, workspaceFilter, kindFilter]);

  const enabledCount = useMemo(() => layers.filter((l) => l.enabled).length, [layers]);

  const defaultStyleName = useMemo(() => {
    if (!draft?.default_style_id) return activeLayer?.default_style_name;
    return (
      styles.find((s) => s.id === draft.default_style_id)?.name ?? activeLayer?.default_style_name
    );
  }, [draft?.default_style_id, styles, activeLayer?.default_style_name]);

  useEffect(() => {
    setLegendError(false);
  }, [activeLayer?.id, defaultStyleName]);

  const r16Summary: SqlViewR16Summary = useMemo(() => {
    if (!draft) {
      return {
        paramResults: [],
        placeholders: [],
        undeclaredPlaceholders: [],
        failedCount: 0,
        status: 'idle',
      };
    }
    return evaluateSqlViewR16(draft.sql_view, sqlParamTestVals);
  }, [draft, sqlParamTestVals]);

  const ogcEndpoints = useMemo(() => {
    if (!activeLayer) return [];
    return [
      { label: 'WMS', url: apiClient.ogc.wmsBaseUrl(activeLayer.workspace_name) },
      { label: 'WFS', url: apiClient.ogc.wfsBaseUrl(activeLayer.workspace_name) },
      { label: 'WMTS', url: apiClient.ogc.wmtsBaseUrl(activeLayer.workspace_name) },
      { label: 'XYZ PNG', url: apiClient.ogc.xyzTileUrl(activeLayer.qualified_name, 'png') },
      { label: 'MVT PBF', url: apiClient.ogc.mvtTileUrl(activeLayer.qualified_name) },
      {
        label: 'OGC Features',
        url: `${apiClient.ogc.ogcApiFeaturesUrl(activeLayer.workspace_name)}/collections/${encodeURIComponent(activeLayer.qualified_name)}/items`,
      },
    ];
  }, [activeLayer]);

  const activeGeomMeta = activeLayer ? getLayerGeometryMeta(activeLayer) : null;

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="图层全维配置中心"
        subtitle="管理数据属性、CGCS2000/EPSG 坐标系与范围、样式发布、多维切片、R16 参数化 SQL 视图、GWC 缓存、有效 ACL 与 ISO 元数据。"
        icon={<Layers className="h-4 w-4" />}
        badge={
          <div className="flex items-center gap-1.5">
            <Badge variant="secondary" className="tabular-nums">
              {layers.length} 图层
            </Badge>
            <Badge variant="success" dot className="tabular-nums">
              {enabledCount} 已启用
            </Badge>
          </div>
        }
        actions={
          <>
            <RefreshButton loading={layersQuery.isFetching} onClick={invalidate} label="刷新" />
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={() => navigate('/stores')}
            >
              从数据源发布图层
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          defaultSize={268}
          minSize={220}
          maxSize={440}
          first={
            <div className="flex h-full flex-col border-r border-border-subtle bg-bg-panel/60">
              {/* Left Search & Multi-Facet Filter Bar */}
              <div className="p-3 space-y-2.5 border-b border-border-subtle bg-bg-surface/60">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="搜索工作区、图层名或 EPSG..."
                  value={search}
                  clearable
                  onClear={() => setSearch('')}
                  onChange={(e) => setSearch(e.target.value)}
                />
                <Select
                  size="sm"
                  value={workspaceFilter}
                  onValueChange={setWorkspaceFilter}
                  options={[
                    { value: 'ALL', label: `全部工作区 (${workspaces.length})` },
                    ...workspaces.map((w) => ({ value: w.id, label: w.name })),
                  ]}
                />
                <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                  {(
                    [
                      { value: 'ALL', label: '全部' },
                      { value: 'VECTOR', label: '矢量' },
                      { value: 'RASTER', label: '栅格' },
                      { value: 'TILE', label: '瓦片' },
                    ] as Array<{ value: LayerKindFilter; label: string }>
                  ).map((opt) => (
                    <button
                      key={opt.value}
                      type="button"
                      onClick={() => setKindFilter(opt.value)}
                      className={cn(
                        'flex-1 rounded-md px-2 py-1 text-[11px] font-medium transition-colors cursor-pointer',
                        kindFilter === opt.value
                          ? 'bg-bg-surface text-text-primary shadow-xs'
                          : 'text-text-muted hover:text-text-primary',
                      )}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>

              {/* Left Layer Catalog List */}
              <div className="flex items-center justify-between px-3 py-1.5 text-[11px] text-text-muted border-b border-border-subtle bg-bg-panel/40">
                <span className="tabular-nums">匹配 {filteredLayers.length} 项</span>
                <span className="text-[10px] text-text-subtle">点击编辑配置</span>
              </div>

              <div className="flex-1 overflow-auto p-2 space-y-1.5">
                {filteredLayers.length === 0 ? (
                  <div className="flex flex-col items-center justify-center gap-2 p-8 text-center">
                    <Layers className="h-6 w-6 text-text-subtle" />
                    <div className="text-xs text-text-muted">没有匹配的图层</div>
                    {(search || workspaceFilter !== 'ALL' || kindFilter !== 'ALL') && (
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={() => {
                          setSearch('');
                          setWorkspaceFilter('ALL');
                          setKindFilter('ALL');
                        }}
                      >
                        重置筛选
                      </Button>
                    )}
                  </div>
                ) : (
                  filteredLayers.map((layer) => {
                    const active = layer.id === selectedLayerId;
                    const geomMeta = getLayerGeometryMeta(layer);
                    return (
                      <button
                        key={layer.id}
                        type="button"
                        title={layer.qualified_name}
                        onClick={() => {
                          setSelectedLayerId(layer.id);
                          setSelectedEntity({
                            kind: 'layer',
                            id: layer.id,
                            name: layer.qualified_name,
                            workspaceId: layer.workspace_id,
                            workspaceName: layer.workspace_name,
                          });
                        }}
                        className={cn(
                          'group w-full rounded-xl border px-3 py-2.5 text-left transition-all cursor-pointer',
                          active
                            ? 'border-accent/60 bg-accent-soft/60 shadow-xs'
                            : 'border-transparent bg-bg-surface/40 hover:bg-bg-hover/80 hover:border-border-subtle',
                        )}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex items-center gap-2 min-w-0">
                            <span
                              title={layer.enabled ? '已启用' : '已停用'}
                              className={cn(
                                'h-2 w-2 rounded-full shrink-0 transition-colors',
                                layer.enabled
                                  ? 'bg-status-ok ring-2 ring-status-ok-soft'
                                  : 'bg-text-subtle/70',
                              )}
                            />
                            <div className="flex items-baseline gap-0.5 min-w-0 font-mono text-xs truncate">
                              <span className="text-text-muted shrink-0">
                                {layer.workspace_name}:
                              </span>
                              <span
                                className={cn(
                                  'font-semibold truncate',
                                  active ? 'text-accent' : 'text-text-primary',
                                )}
                              >
                                {layer.name}
                              </span>
                            </div>
                          </div>
                          <Badge
                            variant={layer.enabled ? geomMeta.variant : 'secondary'}
                            className="text-[9px] px-1.5 py-0 shrink-0"
                          >
                            {geomMeta.shortLabel}
                          </Badge>
                        </div>

                        <div className="mt-1.5 flex items-center justify-between gap-2 text-[11px] text-text-muted">
                          <span className="truncate">
                            {layer.title || layer.store_name || layer.name}
                          </span>
                          <div className="flex items-center gap-1 shrink-0">
                            {layer.tile_cache_enabled && (
                              <span className="rounded-full bg-status-ok-soft px-1.5 py-0 text-[9px] font-medium text-status-ok">
                                GWC
                              </span>
                            )}
                            <span className="font-mono text-[10px] text-text-subtle">
                              {layer.declared_srs}
                            </span>
                          </div>
                        </div>
                      </button>
                    );
                  })
                )}
              </div>
            </div>
          }
          second={
            activeLayer && draft ? (
              <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
                {/* Right Editor Top Action Bar */}
                <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle bg-bg-surface px-5 py-3">
                  <div className="flex items-center gap-2 min-w-0 flex-wrap">
                    <div className="flex items-center gap-1 font-mono text-sm min-w-0">
                      <span className="rounded-md bg-bg-panel px-1.5 py-0.5 text-xs text-text-muted border border-border-subtle">
                        {activeLayer.workspace_name}
                      </span>
                      <span className="text-text-subtle">/</span>
                      <span className="font-semibold text-text-primary truncate">
                        {activeLayer.name}
                      </span>
                    </div>
                    <CopyInlineButton value={activeLayer.qualified_name} size="icon-sm" />
                    {activeGeomMeta && (
                      <Badge variant={activeGeomMeta.variant}>{activeGeomMeta.label}</Badge>
                    )}
                    <StatusPill
                      enabled={draft.enabled}
                      trueLabel="已启用"
                      falseLabel="已停用"
                    />
                    <Badge variant="outline" className="font-mono">
                      {draft.declared_srs}
                    </Badge>
                    {r16Summary.status !== 'idle' && (
                      <Badge
                        variant={r16Summary.status === 'pass' ? 'success' : 'destructive'}
                        dot
                      >
                        {r16Summary.status === 'pass'
                          ? `R16 正则守卫通过 (${draft.sql_view.params.length})`
                          : `R16 正则告警 (${r16Summary.failedCount})`}
                      </Badge>
                    )}
                  </div>

                  <div className="flex items-center gap-2 shrink-0">
                    <Button
                      size="sm"
                      variant="outline"
                      leftIcon={<MapIcon className="h-3.5 w-3.5" />}
                      onClick={() =>
                        navigate(`/map?layer=${encodeURIComponent(activeLayer.qualified_name)}`)
                      }
                    >
                      地图预览
                    </Button>
                    <Button
                      size="sm"
                      variant="destructive"
                      loading={deleteMutation.isPending}
                      leftIcon={<Trash2 className="h-3.5 w-3.5" />}
                      onClick={() => deleteMutation.mutate(activeLayer.id)}
                    >
                      删除
                    </Button>
                    <Button
                      size="sm"
                      variant="primary"
                      loading={saveMutation.isPending}
                      leftIcon={<Save className="h-3.5 w-3.5" />}
                      onClick={() => saveMutation.mutate()}
                    >
                      保存配置
                    </Button>
                  </div>
                </div>

                {/* 8-Tab Segmented Navigation (Figma Screen 06) */}
                <Tabs
                  value={activeTab}
                  onValueChange={setActiveTab}
                  className="flex flex-1 flex-col overflow-hidden"
                >
                  <div className="shrink-0 border-b border-border-subtle bg-bg-panel/60 px-5 py-2 overflow-x-auto">
                    <TabsList variant="segmented" className="w-max min-w-full justify-start">
                      <TabsTrigger value="data" variant="segmented">
                        <Database className="h-3.5 w-3.5" />
                        数据
                        {draft.fields.length > 0 && (
                          <Badge variant="secondary" className="text-[9px] px-1.5 py-0">
                            {draft.fields.length}
                          </Badge>
                        )}
                      </TabsTrigger>
                      <TabsTrigger value="crs" variant="segmented">
                        <Compass className="h-3.5 w-3.5" />
                        坐标系与范围
                      </TabsTrigger>
                      <TabsTrigger value="publishing" variant="segmented">
                        <Palette className="h-3.5 w-3.5" />
                        发布与样式
                      </TabsTrigger>
                      <TabsTrigger value="dimensions" variant="segmented">
                        <Clock className="h-3.5 w-3.5" />
                        维度
                        {draft.dimensions.length > 0 && (
                          <Badge variant="secondary" className="text-[9px] px-1.5 py-0">
                            {draft.dimensions.length}
                          </Badge>
                        )}
                      </TabsTrigger>
                      <TabsTrigger value="sqlview" variant="segmented">
                        <Code2 className="h-3.5 w-3.5" />
                        SQL视图
                        {r16Summary.status !== 'idle' && (
                          <span
                            className={cn(
                              'h-1.5 w-1.5 rounded-full',
                              r16Summary.status === 'pass' ? 'bg-status-ok' : 'bg-status-err',
                            )}
                          />
                        )}
                      </TabsTrigger>
                      <TabsTrigger value="tilecache" variant="segmented">
                        <Grid2x2 className="h-3.5 w-3.5" />
                        切片缓存
                        {draft.tile_cache_enabled && (
                          <span className="h-1.5 w-1.5 rounded-full bg-status-ok" />
                        )}
                      </TabsTrigger>
                      <TabsTrigger value="acl" variant="segmented">
                        <ShieldCheck className="h-3.5 w-3.5" />
                        权限摘要
                      </TabsTrigger>
                      <TabsTrigger value="metadata" variant="segmented">
                        <FileText className="h-3.5 w-3.5" />
                        元数据
                      </TabsTrigger>
                    </TabsList>
                  </div>

                  {/* TAB 1: 数据 (Identity + Live WMS Thumbnail + Attribute Schema) */}
                  <TabsContent value="data" className="flex-1 overflow-auto p-5 space-y-4">
                    <div className="grid grid-cols-1 2xl:grid-cols-12 gap-4">
                      <Card className="2xl:col-span-7">
                        <CardHeader className="py-2.5">
                          <CardTitle className="flex items-center gap-1.5 text-xs">
                            <Database className="h-3.5 w-3.5 text-accent" />
                            图层基础标识与服务开关
                          </CardTitle>
                          <Badge variant="outline" className="font-mono text-[10px]">
                            ID: {activeLayer.id.slice(0, 8)}
                          </Badge>
                        </CardHeader>
                        <CardContent className="space-y-4">
                          <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                            <div>
                              <FieldLabel required>发布图层名 (Published Name)</FieldLabel>
                              <Input
                                className="font-mono"
                                value={draft.name}
                                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                              />
                            </div>
                            <div>
                              <FieldLabel>展示标题 (Display Title)</FieldLabel>
                              <Input
                                value={draft.title}
                                placeholder="OGC Capabilities 显示标题..."
                                onChange={(e) => setDraft({ ...draft, title: e.target.value })}
                              />
                            </div>
                          </div>

                          <div>
                            <FieldLabel>图层摘要 (Abstract)</FieldLabel>
                            <Textarea
                              value={draft.abstract_text}
                              onChange={(e) =>
                                setDraft({ ...draft, abstract_text: e.target.value })
                              }
                              placeholder="发布到 OGC GetCapabilities 与 OGC API 的图层描述说明..."
                            />
                          </div>

                          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                            <div className="rounded-lg border border-border-subtle bg-bg-panel/50 p-3">
                              <Switch
                                checked={draft.enabled}
                                onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                                label="启用服务 (Enabled)"
                                description="允许通过 OGC 与 REST 接口对外提供服务。"
                              />
                            </div>
                            <div className="rounded-lg border border-border-subtle bg-bg-panel/50 p-3">
                              <Switch
                                checked={draft.advertised}
                                onCheckedChange={(v) => setDraft({ ...draft, advertised: v })}
                                label="公开宣告 (Advertised)"
                                description="在 GetCapabilities 与 Collections 清单中可见。"
                              />
                            </div>
                            <div className="rounded-lg border border-border-subtle bg-bg-panel/50 p-3">
                              <Switch
                                checked={draft.queryable}
                                onCheckedChange={(v) => setDraft({ ...draft, queryable: v })}
                                label="允许属性查询 (Queryable)"
                                description="支持 WMS GetFeatureInfo 与要素属性探查。"
                              />
                            </div>
                            <div className="rounded-lg border border-border-subtle bg-bg-panel/50 p-3">
                              <Switch
                                checked={draft.opaque}
                                onCheckedChange={(v) => setDraft({ ...draft, opaque: v })}
                                label="不透明底图 (Opaque)"
                                description="提示客户端此影像/底图图层不包含透明通道。"
                              />
                            </div>
                          </div>
                        </CardContent>
                      </Card>

                      <div className="2xl:col-span-5">
                        <LayerWmsThumbnail
                          layer={activeLayer}
                          latlonBbox={draft.latlon_bbox}
                          declaredSrs={draft.declared_srs}
                          styleName={defaultStyleName}
                          onOpenFullMap={() =>
                            navigate(`/map?layer=${encodeURIComponent(activeLayer.qualified_name)}`)
                          }
                        />
                      </div>
                    </div>

                    {/* Feature Type Schema & Field Overrides */}
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="flex items-center gap-1.5 text-xs">
                          <Table2 className="h-3.5 w-3.5 text-accent" />
                          要素属性结构与字段别名覆盖
                        </CardTitle>
                        <div className="flex items-center gap-2">
                          {activeLayer.resource?.schema?.geometry_column && (
                            <Badge variant="default" className="font-mono text-[10px]">
                              geom: {activeLayer.resource.schema.geometry_column}
                            </Badge>
                          )}
                          <Badge variant="secondary" className="tabular-nums">
                            {draft.fields.length} 字段
                          </Badge>
                        </div>
                      </CardHeader>
                      <CardContent className="p-0 overflow-x-auto">
                        <table className="w-full text-left text-xs border-collapse">
                          <thead className="bg-bg-panel/90 border-b border-border-subtle text-[11px] uppercase tracking-wider text-text-muted">
                            <tr>
                              <th className="px-4 py-2.5 font-medium">原始列名</th>
                              <th className="px-4 py-2.5 font-medium">对外公开别名</th>
                              <th className="px-4 py-2.5 font-medium">数据类型</th>
                              <th className="px-4 py-2.5 font-medium">约束 / 主键</th>
                              <th className="px-4 py-2.5 font-medium text-center">隐藏字段</th>
                            </tr>
                          </thead>
                          <tbody className="divide-y divide-border-subtle">
                            {draft.fields.length === 0 ? (
                              <tr>
                                <td colSpan={5} className="p-6 text-center text-text-muted">
                                  当前图层未挂载要素属性结构（可能为栅格/瓦片图层，或数据源 Schema 尚未载入）。
                                </td>
                              </tr>
                            ) : (
                              draft.fields.map((f, idx) => (
                                <tr
                                  key={f.name}
                                  className="hover:bg-bg-hover/60 transition-colors"
                                >
                                  <td className="px-4 py-2 font-mono font-medium text-text-primary">
                                    {f.name}
                                  </td>
                                  <td className="px-4 py-2 w-52">
                                    <Input
                                      inputSize="sm"
                                      placeholder={f.name}
                                      value={f.alias ?? ''}
                                      onChange={(e) => {
                                        const next = [...draft.fields];
                                        next[idx] = { ...f, alias: e.target.value || undefined };
                                        setDraft({ ...draft, fields: next });
                                      }}
                                    />
                                  </td>
                                  <td className="px-4 py-2">
                                    <Badge
                                      variant={f.field_type === 'geometry' ? 'default' : 'outline'}
                                      className="font-mono"
                                    >
                                      {f.field_type}
                                      {f.geometry_type ? ` (${f.geometry_type})` : ''}
                                      {f.srid ? ` · ${f.srid}` : ''}
                                    </Badge>
                                  </td>
                                  <td className="px-4 py-2 space-x-1">
                                    {f.is_primary_key && <Badge variant="success">PK</Badge>}
                                    <Badge variant="secondary">
                                      {f.nullable ? 'NULL' : 'NOT NULL'}
                                    </Badge>
                                  </td>
                                  <td className="px-4 py-2 text-center">
                                    <input
                                      type="checkbox"
                                      aria-label={`隐藏字段 ${f.name}`}
                                      checked={Boolean(f.hidden)}
                                      onChange={(e) => {
                                        const next = [...draft.fields];
                                        next[idx] = { ...f, hidden: e.target.checked };
                                        setDraft({ ...draft, fields: next });
                                      }}
                                      className="accent-accent h-3.5 w-3.5 cursor-pointer"
                                    />
                                  </td>
                                </tr>
                              ))
                            )}
                          </tbody>
                        </table>
                      </CardContent>
                    </Card>
                  </TabsContent>

                  {/* TAB 2: 坐标系与范围 (CRS, CGCS2000 Search & Auto-Compute BBox) */}
                  <TabsContent value="crs" className="flex-1 overflow-auto p-5 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="flex items-center gap-1.5 text-xs">
                          <Compass className="h-3.5 w-3.5 text-accent" />
                          空间参考系统 (SRS) 与投影处理策略
                        </CardTitle>
                        <Badge variant="info" className="text-[10px]">
                          内置离线 EPSG / CGCS2000 词典
                        </Badge>
                      </CardHeader>
                      <CardContent className="space-y-4">
                        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                          <div>
                            <FieldLabel>原生坐标系 (Native SRS)</FieldLabel>
                            <Input
                              readOnly
                              className="font-mono bg-bg-panel"
                              value={activeLayer.native_srs ?? 'UNKNOWN'}
                            />
                          </div>
                          <div>
                            <FieldLabel required>声明坐标系 (Declared SRS)</FieldLabel>
                            <Input
                              className="font-mono"
                              value={draft.declared_srs}
                              onChange={(e) =>
                                setDraft({ ...draft, declared_srs: e.target.value })
                              }
                            />
                          </div>
                          <div>
                            <FieldLabel>投影转换策略 (Projection Policy)</FieldLabel>
                            <Select
                              value={draft.projection_policy}
                              onValueChange={(v) =>
                                setDraft({ ...draft, projection_policy: v as ProjectionPolicy })
                              }
                              options={[
                                { value: 'FORCE_DECLARED', label: '强制使用声明坐标系 (FORCE_DECLARED)' },
                                {
                                  value: 'REPROJECT_TO_DECLARED',
                                  label: '原生重投影至声明坐标系 (REPROJECT)',
                                },
                                { value: 'KEEP_NATIVE', label: '保持原生坐标系 (KEEP_NATIVE)' },
                              ]}
                            />
                          </div>
                        </div>

                        {/* Quick Presets including CGCS2000 */}
                        <div className="space-y-1.5">
                          <div className="text-[11px] font-medium text-text-muted">
                            常用坐标系预设（含 CGCS2000 国家大地坐标系）：
                          </div>
                          <div className="flex flex-wrap items-center gap-1.5">
                            {COMMON_CRS.map((preset) => {
                              const selected = draft.declared_srs === preset.code;
                              return (
                                <button
                                  key={preset.code}
                                  type="button"
                                  onClick={() =>
                                    setDraft({ ...draft, declared_srs: preset.code })
                                  }
                                  className={cn(
                                    'inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] transition-colors cursor-pointer',
                                    selected
                                      ? 'border-accent bg-accent-soft text-accent font-semibold'
                                      : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                                  )}
                                >
                                  <span className="font-mono">{preset.code}</span>
                                  <span className="text-[10px] opacity-80">{preset.label}</span>
                                </button>
                              );
                            })}
                          </div>
                        </div>

                        {/* Live Embedded EPSG / CGCS2000 Search */}
                        <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-3.5 space-y-2.5">
                          <div className="flex items-center gap-2">
                            <Input
                              inputSize="sm"
                              leftIcon={<Search className="h-3.5 w-3.5" />}
                              placeholder="检索离线 EPSG 注册表（例如：CGCS2000、4490、4547、UTM 50N）..."
                              value={crsQuery}
                              clearable
                              onClear={() => {
                                setCrsQuery('');
                                setCrsResults([]);
                              }}
                              onChange={(e) => setCrsQuery(e.target.value)}
                              onKeyDown={(e) => e.key === 'Enter' && void runCrsSearch()}
                            />
                            <Button
                              size="sm"
                              variant="secondary"
                              loading={crsSearching}
                              onClick={() => void runCrsSearch()}
                            >
                              检索坐标系
                            </Button>
                          </div>
                          {crsResults.length > 0 && (
                            <div className="max-h-44 overflow-auto divide-y divide-border-subtle rounded-lg border border-border-subtle bg-bg-surface">
                              {crsResults.map((c) => (
                                <button
                                  key={c.code}
                                  type="button"
                                  onClick={() => {
                                    setDraft({ ...draft, declared_srs: c.code });
                                    toast.info('已选定声明坐标系', `${c.code} — ${c.name}`);
                                  }}
                                  className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-xs hover:bg-bg-hover cursor-pointer transition-colors"
                                >
                                  <span className="font-mono font-semibold text-accent shrink-0">
                                    {c.code}
                                  </span>
                                  <span className="truncate flex-1 text-text-secondary">
                                    {c.name}
                                  </span>
                                  <Badge variant="outline" className="text-[10px] shrink-0">
                                    {c.axis_order} · {c.unit}
                                  </Badge>
                                </button>
                              ))}
                            </div>
                          )}
                        </div>
                      </CardContent>
                    </Card>

                    {/* Native & Lat/Lon Bounding Boxes */}
                    <Card>
                      <CardHeader className="py-2.5">
                        <div className="flex items-center gap-2">
                          <Globe className="h-3.5 w-3.5 text-accent" />
                          <CardTitle className="text-xs">原生与经纬度空间边界范围 (BBox)</CardTitle>
                          <Badge
                            variant={isValidBbox(draft.latlon_bbox) ? 'success' : 'warning'}
                            dot
                          >
                            {isValidBbox(draft.latlon_bbox) ? '范围有效' : '待校准'}
                          </Badge>
                        </div>
                        <Button
                          size="xs"
                          variant="primary"
                          loading={computeBoundsMutation.isPending}
                          leftIcon={<Calculator className="h-3 w-3" />}
                          onClick={() => computeBoundsMutation.mutate(activeLayer.id)}
                        >
                          从数据源自动计算边界
                        </Button>
                      </CardHeader>
                      <CardContent className="space-y-4">
                        <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-3.5 space-y-2.5">
                          <div className="flex items-center justify-between">
                            <span className="text-xs font-semibold text-text-primary">
                              原生边界范围 ({draft.declared_srs})
                            </span>
                            <span className="font-mono text-[11px] text-text-muted tabular-nums">
                              ΔX: {formatCoord(draft.native_bbox.max_x - draft.native_bbox.min_x)} ·
                              ΔY: {formatCoord(draft.native_bbox.max_y - draft.native_bbox.min_y)}
                            </span>
                          </div>
                          <div className="grid grid-cols-2 md:grid-cols-4 gap-2.5">
                            {(['min_x', 'min_y', 'max_x', 'max_y'] as const).map((k) => (
                              <div key={k}>
                                <FieldLabel>{k.toUpperCase()}</FieldLabel>
                                <Input
                                  inputSize="sm"
                                  type="number"
                                  step="any"
                                  className="font-mono tabular-nums"
                                  value={draft.native_bbox[k]}
                                  onChange={(e) =>
                                    setDraft({
                                      ...draft,
                                      native_bbox: {
                                        ...draft.native_bbox,
                                        [k]: Number(e.target.value),
                                      },
                                    })
                                  }
                                />
                              </div>
                            ))}
                          </div>
                        </div>

                        <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-3.5 space-y-2.5">
                          <div className="flex items-center justify-between">
                            <span className="text-xs font-semibold text-text-primary">
                              经纬度地理范围 (EPSG:4326)
                            </span>
                            <span className="font-mono text-[11px] text-text-muted tabular-nums">
                              中心:{' '}
                              {formatCoord((draft.latlon_bbox.min_x + draft.latlon_bbox.max_x) / 2)}
                              ,{' '}
                              {formatCoord((draft.latlon_bbox.min_y + draft.latlon_bbox.max_y) / 2)}
                            </span>
                          </div>
                          <div className="grid grid-cols-2 md:grid-cols-4 gap-2.5">
                            {(['min_x', 'min_y', 'max_x', 'max_y'] as const).map((k) => (
                              <div key={k}>
                                <FieldLabel>{k.toUpperCase()}</FieldLabel>
                                <Input
                                  inputSize="sm"
                                  type="number"
                                  step="any"
                                  className="font-mono tabular-nums"
                                  value={draft.latlon_bbox[k]}
                                  onChange={(e) =>
                                    setDraft({
                                      ...draft,
                                      latlon_bbox: {
                                        ...draft.latlon_bbox,
                                        [k]: Number(e.target.value),
                                      },
                                    })
                                  }
                                />
                              </div>
                            ))}
                          </div>
                        </div>
                      </CardContent>
                    </Card>
                  </TabsContent>

                  {/* TAB 3: 发布与样式 (Style Bindings + Live WMS Preview + Legend + OGC Endpoints) */}
                  <TabsContent value="publishing" className="flex-1 overflow-auto p-5 space-y-4">
                    <div className="grid grid-cols-1 2xl:grid-cols-12 gap-4">
                      <div className="2xl:col-span-7 space-y-4">
                        <Card>
                          <CardHeader className="py-2.5">
                            <CardTitle className="flex items-center gap-1.5 text-xs">
                              <Palette className="h-3.5 w-3.5 text-accent" />
                              样式绑定与备选渲染方案
                            </CardTitle>
                            <Button
                              size="xs"
                              variant="subtle"
                              rightIcon={<ExternalLink className="h-3 w-3" />}
                              onClick={() => navigate('/styles')}
                            >
                              打开配图工作台
                            </Button>
                          </CardHeader>
                          <CardContent className="space-y-4">
                            <div>
                              <FieldLabel>默认渲染样式 (Default Style)</FieldLabel>
                              <Select
                                value={draft.default_style_id || '__none__'}
                                onValueChange={(v) =>
                                  setDraft({
                                    ...draft,
                                    default_style_id: v === '__none__' ? '' : v,
                                  })
                                }
                                options={[
                                  { value: '__none__', label: '服务端自动推断默认样式' },
                                  ...styles.map((s) => ({
                                    value: s.id,
                                    label: s.name,
                                    description: `${s.source_format} · ${s.workspace_name ?? '全局样式'}`,
                                  })),
                                ]}
                              />
                            </div>

                            <div>
                              <FieldLabel hint="点击胶囊开关允许客户端通过 STYLES 参数切换的备选样式">
                                备选样式集合 ({draft.alternate_style_ids.length})
                              </FieldLabel>
                              <div className="flex flex-wrap gap-1.5 rounded-xl border border-border-subtle bg-bg-panel/50 p-3">
                                {styles.length === 0 ? (
                                  <span className="text-xs text-text-muted">暂无可选样式。</span>
                                ) : (
                                  styles.map((st) => {
                                    const checked = draft.alternate_style_ids.includes(st.id);
                                    return (
                                      <button
                                        key={st.id}
                                        type="button"
                                        onClick={() => {
                                          const next = checked
                                            ? draft.alternate_style_ids.filter((id) => id !== st.id)
                                            : [...draft.alternate_style_ids, st.id];
                                          setDraft({ ...draft, alternate_style_ids: next });
                                        }}
                                        className={cn(
                                          'inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs transition-colors cursor-pointer',
                                          checked
                                            ? 'border-accent bg-accent-soft text-accent font-medium'
                                            : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                                        )}
                                      >
                                        {checked && (
                                          <span className="h-1.5 w-1.5 rounded-full bg-accent" />
                                        )}
                                        <span>{st.name}</span>
                                        <span className="text-[10px] opacity-65 font-mono">
                                          {st.source_format === 'MAPLIBRE_JSON' ? 'MB' : 'SLD'}
                                        </span>
                                      </button>
                                    );
                                  })
                                )}
                              </div>
                            </div>
                          </CardContent>
                        </Card>

                        {/* OGC Service Endpoints */}
                        <Card>
                          <CardHeader className="py-2.5">
                            <CardTitle className="flex items-center gap-1.5 text-xs">
                              <Sparkles className="h-3.5 w-3.5 text-accent" />
                              OGC 协议服务端点（一键复制）
                            </CardTitle>
                            <Badge variant="outline" className="text-[10px]">
                              支持虚拟服务工作区隔离
                            </Badge>
                          </CardHeader>
                          <CardContent className="p-3 space-y-2 text-xs">
                            {ogcEndpoints.map((ep) => (
                              <div
                                key={ep.label}
                                className="gs-code-surface flex items-center gap-2 rounded-lg border border-border-subtle px-2.5 py-1.5"
                              >
                                <Badge
                                  variant="default"
                                  className="w-24 justify-center shrink-0 text-[10px]"
                                >
                                  {ep.label}
                                </Badge>
                                <code className="font-mono text-[11px] text-text-secondary truncate flex-1">
                                  {ep.url}
                                </code>
                                <CopyInlineButton value={ep.url} size="icon-sm" />
                              </div>
                            ))}
                          </CardContent>
                        </Card>
                      </div>

                      <div className="2xl:col-span-5 space-y-4">
                        <LayerWmsThumbnail
                          layer={activeLayer}
                          latlonBbox={draft.latlon_bbox}
                          declaredSrs={draft.declared_srs}
                          styleName={defaultStyleName}
                          compact
                          onOpenFullMap={() =>
                            navigate(`/map?layer=${encodeURIComponent(activeLayer.qualified_name)}`)
                          }
                        />

                        <Card>
                          <CardHeader className="py-2.5">
                            <CardTitle className="text-xs">服务端权威图例预览</CardTitle>
                            <Badge variant="outline" className="font-mono text-[10px]">
                              GetLegendGraphic
                            </Badge>
                          </CardHeader>
                          <CardContent className="flex flex-col items-center justify-center min-h-[168px] gap-2.5 bg-bg-panel/40">
                            {legendError ? (
                              <div className="text-center space-y-1.5 py-4">
                                <div className="text-xs text-text-muted">
                                  当前样式暂无可渲染图例图像
                                </div>
                                <Button
                                  size="xs"
                                  variant="outline"
                                  onClick={() => setLegendError(false)}
                                >
                                  重新加载图例
                                </Button>
                              </div>
                            ) : (
                              <div className="rounded-lg border border-border-subtle bg-white/95 p-3 shadow-xs">
                                <img
                                  src={apiClient.ogc.wmsLegendUrl(
                                    activeLayer.qualified_name,
                                    defaultStyleName,
                                    activeLayer.workspace_name,
                                  )}
                                  alt={`Legend for ${activeLayer.qualified_name}`}
                                  onError={() => setLegendError(true)}
                                  className="max-h-44 object-contain"
                                />
                              </div>
                            )}
                            <span className="font-mono text-[10px] text-text-muted">
                              当前绑定样式: {defaultStyleName ?? '(default)'}
                            </span>
                          </CardContent>
                        </Card>
                      </div>
                    </div>
                  </TabsContent>

                  {/* TAB 4: 维度 (Time / Elevation Multidimensional Slices) */}
                  <TabsContent value="dimensions" className="flex-1 overflow-auto p-5 space-y-4">
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-border-subtle bg-bg-surface px-4 py-3">
                      <div className="space-y-0.5">
                        <div className="text-xs font-semibold text-text-primary">
                          时空与多维切片配置 (TIME / ELEVATION / CUSTOM)
                        </div>
                        <p className="text-[11px] text-text-muted">
                          配置 WMS / WCS / OGC API 的时间轴、高程分层及最近邻匹配策略。
                        </p>
                      </div>
                      <div className="flex items-center gap-2">
                        <Button
                          size="xs"
                          variant="secondary"
                          leftIcon={<Plus className="h-3 w-3" />}
                          onClick={() =>
                            setDraft({
                              ...draft,
                              dimensions: [
                                ...draft.dimensions,
                                {
                                  name: 'time',
                                  enabled: true,
                                  attribute: 'timestamp',
                                  presentation: 'LIST',
                                  default_value_strategy: 'MAXIMUM',
                                  nearest_match_enabled: true,
                                  units: 'ISO8601',
                                },
                              ],
                            })
                          }
                        >
                          添加时间维度
                        </Button>
                        <Button
                          size="xs"
                          variant="outline"
                          leftIcon={<Plus className="h-3 w-3" />}
                          onClick={() =>
                            setDraft({
                              ...draft,
                              dimensions: [
                                ...draft.dimensions,
                                {
                                  name: 'elevation',
                                  enabled: true,
                                  attribute: 'elevation',
                                  presentation: 'CONTINUOUS_INTERVAL',
                                  default_value_strategy: 'MINIMUM',
                                  units: 'EPSG:5030',
                                  unit_symbol: 'm',
                                },
                              ],
                            })
                          }
                        >
                          添加高程维度
                        </Button>
                      </div>
                    </div>

                    {draft.dimensions.length === 0 ? (
                      <Card className="p-10 text-center space-y-2">
                        <Clock className="h-7 w-7 text-text-subtle mx-auto" />
                        <div className="text-xs font-medium text-text-primary">
                          当前图层未启用多维切片
                        </div>
                        <p className="text-[11px] text-text-muted max-w-md mx-auto">
                          点击上方按钮可快速挂载 ISO8601 时间维度或垂向高程维度，用于时序影像与气象/水文切片查询。
                        </p>
                      </Card>
                    ) : (
                      draft.dimensions.map((dim, idx) => (
                        <Card key={`${dim.name}-${idx}`}>
                          <CardHeader className="py-2.5">
                            <div className="flex items-center gap-3">
                              <Badge
                                variant={
                                  dim.name.toLowerCase() === 'time'
                                    ? 'default'
                                    : dim.name.toLowerCase() === 'elevation'
                                      ? 'sync'
                                      : 'info'
                                }
                              >
                                {dim.name.toUpperCase()}
                              </Badge>
                              <Switch
                                checked={dim.enabled}
                                onCheckedChange={(v) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = { ...dim, enabled: v };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                                label="启用此维度"
                              />
                            </div>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              className="text-status-err"
                              title="移除此维度"
                              onClick={() =>
                                setDraft({
                                  ...draft,
                                  dimensions: draft.dimensions.filter((_, i) => i !== idx),
                                })
                              }
                            >
                              <Trash2 className="h-3.5 w-3.5" />
                            </Button>
                          </CardHeader>
                          <CardContent className="grid grid-cols-1 md:grid-cols-3 gap-3">
                            <div>
                              <FieldLabel>维度名称 (Name)</FieldLabel>
                              <Input
                                inputSize="sm"
                                value={dim.name}
                                onChange={(e) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = { ...dim, name: e.target.value };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                              />
                            </div>
                            <div>
                              <FieldLabel>起始属性字段 (Start Attribute)</FieldLabel>
                              <Input
                                inputSize="sm"
                                className="font-mono"
                                value={dim.attribute}
                                onChange={(e) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = { ...dim, attribute: e.target.value };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                              />
                            </div>
                            <div>
                              <FieldLabel>结束属性字段 (可选区间)</FieldLabel>
                              <Input
                                inputSize="sm"
                                className="font-mono"
                                value={dim.end_attribute ?? ''}
                                onChange={(e) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = {
                                    ...dim,
                                    end_attribute: e.target.value || undefined,
                                  };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                              />
                            </div>
                            <div>
                              <FieldLabel>呈现方式 (Presentation)</FieldLabel>
                              <Select
                                size="sm"
                                value={dim.presentation}
                                onValueChange={(v) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = {
                                    ...dim,
                                    presentation: v as DimensionConfig['presentation'],
                                  };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                                options={[
                                  { value: 'LIST', label: 'LIST (显式值列表)' },
                                  { value: 'CONTINUOUS_INTERVAL', label: 'CONTINUOUS_INTERVAL' },
                                  { value: 'DISCRETE_INTERVAL', label: 'DISCRETE_INTERVAL' },
                                ]}
                              />
                            </div>
                            <div>
                              <FieldLabel>默认值策略 (Default Strategy)</FieldLabel>
                              <Select
                                size="sm"
                                value={dim.default_value_strategy}
                                onValueChange={(v) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = {
                                    ...dim,
                                    default_value_strategy:
                                      v as DimensionConfig['default_value_strategy'],
                                  };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                                options={[
                                  { value: 'MINIMUM', label: 'MINIMUM (最小值)' },
                                  { value: 'MAXIMUM', label: 'MAXIMUM (最新/最大值)' },
                                  { value: 'NEAREST', label: 'NEAREST (最接近参考值)' },
                                  { value: 'FIXED', label: 'FIXED (固定默认值)' },
                                ]}
                              />
                            </div>
                            <div>
                              <FieldLabel>步长 / 固定默认值</FieldLabel>
                              <Input
                                inputSize="sm"
                                className="font-mono"
                                placeholder={
                                  dim.default_value_strategy === 'FIXED'
                                    ? '2026-01-01T00:00:00Z'
                                    : 'P1D'
                                }
                                value={
                                  dim.default_value_strategy === 'FIXED'
                                    ? (dim.fixed_default ?? '')
                                    : (dim.resolution ?? '')
                                }
                                onChange={(e) => {
                                  const next = [...draft.dimensions];
                                  next[idx] =
                                    dim.default_value_strategy === 'FIXED'
                                      ? { ...dim, fixed_default: e.target.value }
                                      : { ...dim, resolution: e.target.value };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                              />
                            </div>
                            <div className="md:col-span-3 rounded-lg border border-border-subtle bg-bg-panel/50 p-3">
                              <Switch
                                checked={Boolean(dim.nearest_match_enabled)}
                                onCheckedChange={(v) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = { ...dim, nearest_match_enabled: v };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                                label="启用最近邻吸附 (Nearest Match)"
                                description="当客户端请求的维度值不在精确切片列表内时，自动吸附至最邻近的可用切片。"
                              />
                            </div>
                          </CardContent>
                        </Card>
                      ))
                    )}
                  </TabsContent>

                  {/* TAB 5: SQL视图 (Parameterized SQL View & R16 Regex Validation Guard) */}
                  <TabsContent value="sqlview" className="flex-1 overflow-auto p-5 space-y-4">
                    {/* R16 Security Guard Status Banner */}
                    <div
                      className={cn(
                        'flex flex-wrap items-center justify-between gap-3 rounded-xl border px-4 py-3',
                        r16Summary.status === 'pass'
                          ? 'border-status-ok/35 bg-status-ok-soft'
                          : r16Summary.status === 'fail'
                            ? 'border-status-err/40 bg-status-err-soft'
                            : 'border-accent/30 bg-accent-soft',
                      )}
                    >
                      <div className="flex items-start gap-2.5 min-w-0">
                        {r16Summary.status === 'pass' ? (
                          <CheckCircle2 className="h-4 w-4 text-status-ok shrink-0 mt-0.5" />
                        ) : r16Summary.status === 'fail' ? (
                          <AlertTriangle className="h-4 w-4 text-status-err shrink-0 mt-0.5" />
                        ) : (
                          <ShieldCheck className="h-4 w-4 text-accent shrink-0 mt-0.5" />
                        )}
                        <div className="min-w-0 space-y-0.5">
                          <div className="flex items-center gap-2 flex-wrap">
                            <span className="text-xs font-semibold text-text-primary">
                              R16 SQL 视图参数正则校验守卫 (SEC-10)
                            </span>
                            <Badge
                              variant={
                                r16Summary.status === 'pass'
                                  ? 'success'
                                  : r16Summary.status === 'fail'
                                    ? 'destructive'
                                    : 'default'
                              }
                              dot
                            >
                              {r16Summary.status === 'pass'
                                ? `全部通过 · ${draft.sql_view.params.length}/${draft.sql_view.params.length}`
                                : r16Summary.status === 'fail'
                                  ? `校验异常 · ${r16Summary.failedCount} 项拦截`
                                  : 'R16 守卫就绪 · 暂无参数'}
                            </Badge>
                          </div>
                          <p className="text-[11px] text-text-secondary">
                            SQL 中的 <code className="font-mono">%param%</code>{' '}
                            占位符均须声明白名单正则表达式，运行时先通过 R16 正则校验再安全绑定，杜绝 SQL 注入。
                          </p>
                          {r16Summary.undeclaredPlaceholders.length > 0 && (
                            <div className="flex items-center gap-1.5 pt-1 flex-wrap">
                              <span className="text-[11px] font-medium text-status-err">
                                未声明正则守卫的占位符：
                              </span>
                              {r16Summary.undeclaredPlaceholders.map((ph) => (
                                <Badge key={ph} variant="destructive" className="font-mono">
                                  %{ph}%
                                </Badge>
                              ))}
                            </div>
                          )}
                        </div>
                      </div>

                      <Button
                        size="xs"
                        variant="secondary"
                        leftIcon={<Plus className="h-3 w-3" />}
                        onClick={() =>
                          setDraft({
                            ...draft,
                            sql_view: {
                              ...draft.sql_view,
                              params: [
                                ...draft.sql_view.params,
                                {
                                  name:
                                    r16Summary.undeclaredPlaceholders[0] ?? 'min_pop',
                                  default_value: '100000',
                                  validation_regex: '^[0-9]+$',
                                },
                              ],
                            },
                          })
                        }
                      >
                        添加视图参数
                      </Button>
                    </div>

                    {/* SQL Definition & Geometry Metadata */}
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="flex items-center gap-1.5 text-xs">
                          <Code2 className="h-3.5 w-3.5 text-accent" />
                          参数化 SQL 查询与空间几何定义
                        </CardTitle>
                        <div className="flex items-center gap-1.5">
                          {r16Summary.placeholders.map((ph) => (
                            <Badge key={ph} variant="outline" className="font-mono text-[10px]">
                              %{ph}%
                            </Badge>
                          ))}
                        </div>
                      </CardHeader>
                      <CardContent className="space-y-3.5">
                        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                          <div>
                            <FieldLabel>几何列 (Geometry Column)</FieldLabel>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={draft.sql_view.geometry_column ?? ''}
                              onChange={(e) =>
                                setDraft({
                                  ...draft,
                                  sql_view: {
                                    ...draft.sql_view,
                                    geometry_column: e.target.value,
                                  },
                                })
                              }
                            />
                          </div>
                          <div>
                            <FieldLabel>几何类型 (Geometry Type)</FieldLabel>
                            <Select
                              size="sm"
                              value={draft.sql_view.geometry_type ?? 'Geometry'}
                              onValueChange={(v) =>
                                setDraft({
                                  ...draft,
                                  sql_view: { ...draft.sql_view, geometry_type: v },
                                })
                              }
                              options={[
                                { value: 'Geometry', label: 'Geometry' },
                                { value: 'Point', label: 'Point' },
                                { value: 'MultiPoint', label: 'MultiPoint' },
                                { value: 'LineString', label: 'LineString' },
                                { value: 'MultiLineString', label: 'MultiLineString' },
                                { value: 'Polygon', label: 'Polygon' },
                                { value: 'MultiPolygon', label: 'MultiPolygon' },
                              ]}
                            />
                          </div>
                          <div>
                            <FieldLabel>SRID</FieldLabel>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={draft.sql_view.srid ?? 4326}
                              onChange={(e) =>
                                setDraft({
                                  ...draft,
                                  sql_view: {
                                    ...draft.sql_view,
                                    srid: Number(e.target.value),
                                  },
                                })
                              }
                            />
                          </div>
                        </div>

                        <div>
                          <FieldLabel hint="使用 %param_name% 作为参数占位符；自动随暗/亮主题切换语法高亮">
                            SQL 查询语句
                          </FieldLabel>
                          <MonacoCodeEditor
                            language="sql"
                            height={185}
                            value={draft.sql_view.sql}
                            onChange={(sql) =>
                              setDraft({ ...draft, sql_view: { ...draft.sql_view, sql } })
                            }
                          />
                        </div>
                      </CardContent>
                    </Card>

                    {/* View Params & Real-Time R16 Regex Tester */}
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="flex items-center gap-1.5 text-xs">
                          <ShieldCheck className="h-3.5 w-3.5 text-accent" />
                          视图参数白名单与实时正则校验测试仪 (R16)
                        </CardTitle>
                        <Badge variant="secondary" className="tabular-nums">
                          {draft.sql_view.params.length} 个参数
                        </Badge>
                      </CardHeader>
                      <CardContent className="space-y-2.5">
                        {draft.sql_view.params.length === 0 ? (
                          <div className="rounded-lg border border-dashed border-border-default bg-bg-panel/40 p-6 text-center text-xs text-text-muted">
                            暂未定义 SQL 视图参数。点击上方「添加视图参数」即可声明白名单正则并在线测试匹配。
                          </div>
                        ) : (
                          draft.sql_view.params.map((p, idx) => {
                            const check = r16Summary.paramResults[idx] ?? {
                              sampleVal: p.default_value,
                              emptyRegex: false,
                              regexOk: true,
                              regexErr: '',
                            };
                            return (
                              <div
                                key={idx}
                                className={cn(
                                  'rounded-xl border p-3 space-y-2 transition-colors',
                                  check.regexOk
                                    ? 'border-border-subtle bg-bg-panel/40'
                                    : 'border-status-err/40 bg-status-err-soft/50',
                                )}
                              >
                                <div className="grid grid-cols-1 md:grid-cols-12 gap-2.5 items-end">
                                  <div className="md:col-span-2">
                                    <FieldLabel>参数名</FieldLabel>
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      placeholder="min_pop"
                                      value={p.name}
                                      onChange={(e) => {
                                        const params = [...draft.sql_view.params];
                                        params[idx] = { ...p, name: e.target.value };
                                        setDraft({
                                          ...draft,
                                          sql_view: { ...draft.sql_view, params },
                                        });
                                      }}
                                    />
                                  </div>
                                  <div className="md:col-span-2">
                                    <FieldLabel>默认值</FieldLabel>
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      placeholder="100000"
                                      value={p.default_value}
                                      onChange={(e) => {
                                        const params = [...draft.sql_view.params];
                                        params[idx] = { ...p, default_value: e.target.value };
                                        setDraft({
                                          ...draft,
                                          sql_view: { ...draft.sql_view, params },
                                        });
                                      }}
                                    />
                                  </div>
                                  <div className="md:col-span-4">
                                    <FieldLabel>校验正则 (R16 Regex)</FieldLabel>
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      error={Boolean(check.regexErr || check.emptyRegex)}
                                      placeholder="^[0-9]+$"
                                      value={p.validation_regex}
                                      onChange={(e) => {
                                        const params = [...draft.sql_view.params];
                                        params[idx] = { ...p, validation_regex: e.target.value };
                                        setDraft({
                                          ...draft,
                                          sql_view: { ...draft.sql_view, params },
                                        });
                                      }}
                                    />
                                  </div>
                                  <div className="md:col-span-3">
                                    <FieldLabel>模拟入参测试</FieldLabel>
                                    <div className="flex items-center gap-1.5">
                                      <Input
                                        inputSize="sm"
                                        className="font-mono"
                                        placeholder="输入测试值..."
                                        value={check.sampleVal}
                                        onChange={(e) =>
                                          setSqlParamTestVals((prev) => ({
                                            ...prev,
                                            [idx]: e.target.value,
                                          }))
                                        }
                                      />
                                      <Badge
                                        variant={check.regexOk ? 'success' : 'destructive'}
                                        dot
                                        className="shrink-0"
                                      >
                                        {check.regexOk
                                          ? 'R16 通过'
                                          : check.regexErr
                                            ? '正则错误'
                                            : 'R16 拦截'}
                                      </Badge>
                                    </div>
                                  </div>
                                  <div className="md:col-span-1 flex justify-end">
                                    <Button
                                      size="icon-sm"
                                      variant="ghost"
                                      className="text-status-err"
                                      title="删除参数"
                                      onClick={() =>
                                        setDraft({
                                          ...draft,
                                          sql_view: {
                                            ...draft.sql_view,
                                            params: draft.sql_view.params.filter(
                                              (_, i) => i !== idx,
                                            ),
                                          },
                                        })
                                      }
                                    >
                                      <Trash2 className="h-3.5 w-3.5" />
                                    </Button>
                                  </div>
                                </div>
                                {check.regexErr && (
                                  <div className="flex items-center gap-1.5 text-[11px] text-status-err">
                                    <XCircle className="h-3.5 w-3.5 shrink-0" />
                                    <span>{check.regexErr}</span>
                                  </div>
                                )}
                              </div>
                            );
                          })
                        )}
                      </CardContent>
                    </Card>
                  </TabsContent>

                  {/* TAB 6: 切片缓存 (Rust GWC L1/L2) */}
                  <TabsContent value="tilecache" className="flex-1 overflow-auto p-5 space-y-4">
                    <Card>
                      <CardContent className="p-4 flex flex-wrap items-center justify-between gap-4">
                        <div className="flex-1 min-w-[260px]">
                          <Switch
                            checked={draft.tile_cache_enabled}
                            onCheckedChange={(v) => {
                              setDraft({ ...draft, tile_cache_enabled: v });
                              if (tileConfigDraft) {
                                setTileConfigDraft({ ...tileConfigDraft, enabled: v });
                                setTileConfigDirty(true);
                              }
                            }}
                            label="启用切片缓存 (Rust GWC L1 内存 + L2 磁盘)"
                            description="通过内置切片缓存直接加速 WMTS、XYZ、TMS、MVT 与瓦片化 WMS 请求。"
                          />
                        </div>
                        <div className="flex items-center gap-2 shrink-0">
                          {tileConfigDraft && (
                            <Badge variant="outline" className="font-mono tabular-nums">
                              磁盘占用: {formatBytes(tileConfigDraft.disk_usage_bytes)}
                            </Badge>
                          )}
                          <Button
                            size="xs"
                            variant="subtle"
                            rightIcon={<ExternalLink className="h-3 w-3" />}
                            onClick={() => navigate('/tile-cache')}
                          >
                            切图预热 / 清理
                          </Button>
                        </div>
                      </CardContent>
                    </Card>

                    {tileConfigDraft && (
                      <Card>
                        <CardHeader className="py-2.5">
                          <CardTitle className="flex items-center gap-1.5 text-xs">
                            <Grid2x2 className="h-3.5 w-3.5 text-accent" />
                            图层切片网格与缓存参数
                          </CardTitle>
                          {tileConfigDirty && (
                            <Badge variant="warning" dot>
                              待保存
                            </Badge>
                          )}
                        </CardHeader>
                        <CardContent className="space-y-4">
                          <div className="grid grid-cols-1 md:grid-cols-4 gap-3">
                            <div>
                              <FieldLabel>元切片 (Meta-Tiling X × Y)</FieldLabel>
                              <div className="flex items-center gap-1.5">
                                <Input
                                  inputSize="sm"
                                  type="number"
                                  min={1}
                                  max={16}
                                  className="font-mono tabular-nums"
                                  value={tileConfigDraft.meta_tiling_x}
                                  onChange={(e) => {
                                    setTileConfigDraft({
                                      ...tileConfigDraft,
                                      meta_tiling_x: Number(e.target.value),
                                    });
                                    setTileConfigDirty(true);
                                  }}
                                />
                                <span className="text-text-muted">×</span>
                                <Input
                                  inputSize="sm"
                                  type="number"
                                  min={1}
                                  max={16}
                                  className="font-mono tabular-nums"
                                  value={tileConfigDraft.meta_tiling_y}
                                  onChange={(e) => {
                                    setTileConfigDraft({
                                      ...tileConfigDraft,
                                      meta_tiling_y: Number(e.target.value),
                                    });
                                    setTileConfigDirty(true);
                                  }}
                                />
                              </div>
                            </div>
                            <div>
                              <FieldLabel>防裁切缓冲边 (Gutter px)</FieldLabel>
                              <Input
                                inputSize="sm"
                                type="number"
                                min={0}
                                max={128}
                                className="font-mono tabular-nums"
                                value={tileConfigDraft.gutter_px}
                                onChange={(e) => {
                                  setTileConfigDraft({
                                    ...tileConfigDraft,
                                    gutter_px: Number(e.target.value),
                                  });
                                  setTileConfigDirty(true);
                                }}
                              />
                            </div>
                            <div>
                              <FieldLabel>服务端缓存过期 (秒)</FieldLabel>
                              <Input
                                inputSize="sm"
                                type="number"
                                min={0}
                                className="font-mono tabular-nums"
                                value={tileConfigDraft.expire_cache_secs}
                                onChange={(e) => {
                                  setTileConfigDraft({
                                    ...tileConfigDraft,
                                    expire_cache_secs: Number(e.target.value),
                                  });
                                  setTileConfigDirty(true);
                                }}
                              />
                            </div>
                            <div>
                              <FieldLabel>客户端 HTTP 缓存 (秒)</FieldLabel>
                              <Input
                                inputSize="sm"
                                type="number"
                                min={0}
                                className="font-mono tabular-nums"
                                value={tileConfigDraft.expire_client_secs}
                                onChange={(e) => {
                                  setTileConfigDraft({
                                    ...tileConfigDraft,
                                    expire_client_secs: Number(e.target.value),
                                  });
                                  setTileConfigDirty(true);
                                }}
                              />
                            </div>
                          </div>

                          <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                            <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-3 space-y-1.5">
                              <div className="text-[11px] font-medium text-text-muted">
                                已绑定网格集 (GridSets)
                              </div>
                              <div className="flex flex-wrap gap-1.5">
                                {tileConfigDraft.gridsets.map((gs) => (
                                  <Badge key={gs} variant="default" className="font-mono">
                                    {gs}
                                  </Badge>
                                ))}
                              </div>
                            </div>
                            <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-3 space-y-1.5">
                              <div className="text-[11px] font-medium text-text-muted">
                                缓存输出格式 (Formats)
                              </div>
                              <div className="flex flex-wrap gap-1.5">
                                {tileConfigDraft.formats.map((fmt) => (
                                  <Badge key={fmt} variant="secondary" className="font-mono">
                                    {fmt}
                                  </Badge>
                                ))}
                              </div>
                            </div>
                          </div>

                          <div>
                            <FieldLabel hint="逗号分隔，例如 STYLES, CQL_FILTER, TIME">
                              参数过滤器 (Parameter Filters)
                            </FieldLabel>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={tileConfigDraft.parameter_filters.join(', ')}
                              onChange={(e) => {
                                setTileConfigDraft({
                                  ...tileConfigDraft,
                                  parameter_filters: e.target.value
                                    .split(',')
                                    .map((s) => s.trim())
                                    .filter(Boolean),
                                });
                                setTileConfigDirty(true);
                              }}
                            />
                          </div>
                        </CardContent>
                      </Card>
                    )}
                  </TabsContent>

                  {/* TAB 7: 权限摘要 (Effective ACL Simulator) */}
                  <TabsContent value="acl" className="flex-1 overflow-auto p-5 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="flex items-center gap-1.5 text-xs">
                          <ShieldCheck className="h-3.5 w-3.5 text-accent" />
                          图层有效权限 (Effective ACL) 实时推演 — {activeLayer.qualified_name}
                        </CardTitle>
                        <Button
                          size="xs"
                          variant="subtle"
                          rightIcon={<ExternalLink className="h-3 w-3" />}
                          onClick={() => navigate('/acl')}
                        >
                          打开空间 ACL 规则中心
                        </Button>
                      </CardHeader>
                      <CardContent className="space-y-4">
                        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-5 gap-3">
                          <div>
                            <FieldLabel>模拟用户名</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={aclTestUser}
                              onChange={(e) => setAclTestUser(e.target.value)}
                            />
                          </div>
                          <div>
                            <FieldLabel>所属角色（逗号分隔）</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={aclTestRoles}
                              onChange={(e) => setAclTestRoles(e.target.value)}
                            />
                          </div>
                          <div>
                            <FieldLabel>来源客户端 IP</FieldLabel>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={aclTestIp}
                              onChange={(e) => setAclTestIp(e.target.value)}
                            />
                          </div>
                          <div>
                            <FieldLabel>协议服务</FieldLabel>
                            <Select
                              size="sm"
                              value={aclTestService}
                              onValueChange={setAclTestService}
                              options={[
                                { value: 'WMS', label: 'WMS' },
                                { value: 'WFS', label: 'WFS' },
                                { value: 'WCS', label: 'WCS' },
                                { value: 'WMTS', label: 'WMTS' },
                                { value: 'OGCAPI', label: 'OGCAPI' },
                              ]}
                            />
                          </div>
                          <div>
                            <FieldLabel>操作 (Operation)</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={aclTestOp}
                              onChange={(e) => setAclTestOp(e.target.value)}
                            />
                          </div>
                        </div>

                        <div className="flex items-center gap-2">
                          <Button
                            size="sm"
                            variant="primary"
                            loading={aclTestMutation.isPending}
                            leftIcon={<Play className="h-3.5 w-3.5" />}
                            onClick={() => aclTestMutation.mutate()}
                          >
                            执行有效 ACL 模拟评估
                          </Button>
                          <span className="text-[11px] text-text-muted">
                            基于当前优先级规则链实时评估行级 CQL2、列裁剪与空间电子围栏 (WKT)。
                          </span>
                        </div>

                        {aclTestResult && (
                          <div className="rounded-xl border border-border-default bg-bg-panel/60 p-4 space-y-3 text-xs">
                            <div className="flex flex-wrap items-center gap-2">
                              <Badge
                                variant={
                                  aclTestResult.decision === 'ALLOW'
                                    ? 'success'
                                    : aclTestResult.decision === 'DENY'
                                      ? 'destructive'
                                      : 'warning'
                                }
                                dot
                              >
                                裁决结果: {aclTestResult.decision}
                              </Badge>
                              <Badge variant="outline">
                                目录隐藏模式: {aclTestResult.catalog_mode}
                              </Badge>
                              {aclTestResult.matched_rule_id && (
                                <Badge variant="secondary" className="font-mono">
                                  命中规则: {aclTestResult.matched_rule_id}
                                </Badge>
                              )}
                            </div>

                            <div className="text-text-secondary leading-relaxed">
                              {aclTestResult.reason}
                            </div>

                            {aclTestResult.effective_cql2_filter && (
                              <div className="space-y-1">
                                <span className="text-[11px] font-medium text-text-muted">
                                  生效行级过滤 (Effective CQL2 Filter):
                                </span>
                                <pre className="gs-code-surface rounded-lg border border-border-subtle p-2.5 font-mono text-[11px] text-text-primary overflow-x-auto">
                                  {aclTestResult.effective_cql2_filter}
                                </pre>
                              </div>
                            )}

                            {aclTestResult.effective_attributes &&
                              aclTestResult.effective_attributes.length > 0 && (
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <span className="text-[11px] font-medium text-text-muted mr-1">
                                    允许返回属性列:
                                  </span>
                                  {aclTestResult.effective_attributes.map((attr) => (
                                    <Badge key={attr} variant="outline" className="font-mono">
                                      {attr}
                                    </Badge>
                                  ))}
                                </div>
                              )}

                            {aclTestResult.effective_area_wkt && (
                              <div className="space-y-1">
                                <span className="text-[11px] font-medium text-text-muted">
                                  生效空间围栏 (Effective Spatial Fence WKT):
                                </span>
                                <pre className="gs-code-surface rounded-lg border border-border-subtle p-2.5 font-mono text-[11px] text-text-primary break-all whitespace-pre-wrap">
                                  {aclTestResult.effective_area_wkt}
                                </pre>
                              </div>
                            )}
                          </div>
                        )}
                      </CardContent>
                    </Card>
                  </TabsContent>

                  {/* TAB 8: 元数据 (i18n + Keywords + ISO 19115 Links + Attribution) */}
                  <TabsContent value="metadata" className="flex-1 overflow-auto p-5 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="flex items-center gap-1.5 text-xs">
                          <FileText className="h-3.5 w-3.5 text-accent" />
                          关键词与多语言 Capabilities (i18n)
                        </CardTitle>
                      </CardHeader>
                      <CardContent className="space-y-4">
                        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                          <div>
                            <FieldLabel>中文标题 (zh-CN)</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={draft.i18n_zh_title}
                              onChange={(e) =>
                                setDraft({ ...draft, i18n_zh_title: e.target.value })
                              }
                            />
                          </div>
                          <div>
                            <FieldLabel>英文标题 (en-US)</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={draft.i18n_en_title}
                              onChange={(e) =>
                                setDraft({ ...draft, i18n_en_title: e.target.value })
                              }
                            />
                          </div>
                        </div>

                        <div className="space-y-2">
                          <FieldLabel>检索关键词 (Keywords)</FieldLabel>
                          <div className="flex items-center gap-2">
                            <Input
                              inputSize="sm"
                              placeholder="输入关键词后按 Enter 添加..."
                              value={keywordInput}
                              onChange={(e) => setKeywordInput(e.target.value)}
                              onKeyDown={(e) => {
                                if (e.key === 'Enter' && keywordInput.trim()) {
                                  e.preventDefault();
                                  const kw = keywordInput.trim();
                                  if (!draft.keywords.includes(kw)) {
                                    setDraft({
                                      ...draft,
                                      keywords: [...draft.keywords, kw],
                                    });
                                  }
                                  setKeywordInput('');
                                }
                              }}
                            />
                            <Button
                              size="sm"
                              variant="secondary"
                              onClick={() => {
                                const kw = keywordInput.trim();
                                if (kw && !draft.keywords.includes(kw)) {
                                  setDraft({ ...draft, keywords: [...draft.keywords, kw] });
                                }
                                setKeywordInput('');
                              }}
                            >
                              添加
                            </Button>
                          </div>
                          <div className="flex flex-wrap gap-1.5">
                            {draft.keywords.length === 0 ? (
                              <span className="text-[11px] text-text-muted">暂无关键词标签</span>
                            ) : (
                              draft.keywords.map((kw) => (
                                <Badge key={kw} variant="secondary" className="gap-1">
                                  {kw}
                                  <button
                                    type="button"
                                    onClick={() =>
                                      setDraft({
                                        ...draft,
                                        keywords: draft.keywords.filter((k) => k !== kw),
                                      })
                                    }
                                    className="hover:text-status-err cursor-pointer ml-0.5"
                                  >
                                    ×
                                  </button>
                                </Badge>
                              ))
                            )}
                          </div>
                        </div>
                      </CardContent>
                    </Card>

                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">元数据链接 (ISO 19115 / TC211)</CardTitle>
                        <Button
                          size="xs"
                          variant="outline"
                          leftIcon={<Plus className="h-3 w-3" />}
                          onClick={() =>
                            setDraft({
                              ...draft,
                              metadata_links: [
                                ...draft.metadata_links,
                                {
                                  format: 'application/xml',
                                  metadata_type: 'ISO19115:2003',
                                  url: 'https://gis.internal.example/metadata/layer.xml',
                                },
                              ],
                            })
                          }
                        >
                          新增元数据链接
                        </Button>
                      </CardHeader>
                      <CardContent className="space-y-2.5">
                        {draft.metadata_links.length === 0 ? (
                          <div className="text-xs text-text-muted">
                            暂未配置 ISO 19115 / TC211 外部元数据文档链接。
                          </div>
                        ) : (
                          draft.metadata_links.map((ml, idx) => (
                            <div key={idx} className="grid grid-cols-12 gap-2 items-center">
                              <div className="col-span-3">
                                <Input
                                  inputSize="sm"
                                  value={ml.metadata_type}
                                  placeholder="ISO19115:2003"
                                  onChange={(e) => {
                                    const next = [...draft.metadata_links];
                                    next[idx] = { ...ml, metadata_type: e.target.value };
                                    setDraft({ ...draft, metadata_links: next });
                                  }}
                                />
                              </div>
                              <div className="col-span-3">
                                <Input
                                  inputSize="sm"
                                  value={ml.format}
                                  placeholder="application/xml"
                                  onChange={(e) => {
                                    const next = [...draft.metadata_links];
                                    next[idx] = { ...ml, format: e.target.value };
                                    setDraft({ ...draft, metadata_links: next });
                                  }}
                                />
                              </div>
                              <div className="col-span-5">
                                <Input
                                  inputSize="sm"
                                  className="font-mono"
                                  value={ml.url}
                                  onChange={(e) => {
                                    const next = [...draft.metadata_links];
                                    next[idx] = { ...ml, url: e.target.value };
                                    setDraft({ ...draft, metadata_links: next });
                                  }}
                                />
                              </div>
                              <div className="col-span-1 flex justify-end">
                                <Button
                                  size="icon-sm"
                                  variant="ghost"
                                  className="text-status-err"
                                  title="移除链接"
                                  onClick={() =>
                                    setDraft({
                                      ...draft,
                                      metadata_links: draft.metadata_links.filter(
                                        (_, i) => i !== idx,
                                      ),
                                    })
                                  }
                                >
                                  <Trash2 className="h-3.5 w-3.5" />
                                </Button>
                              </div>
                            </div>
                          ))
                        )}
                      </CardContent>
                    </Card>

                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">版权署名与徽标 (Attribution)</CardTitle>
                      </CardHeader>
                      <CardContent className="grid grid-cols-1 md:grid-cols-2 gap-3">
                        <div>
                          <FieldLabel>署名名称 (Attribution Title)</FieldLabel>
                          <Input
                            inputSize="sm"
                            value={draft.attribution_title}
                            onChange={(e) =>
                              setDraft({ ...draft, attribution_title: e.target.value })
                            }
                          />
                        </div>
                        <div>
                          <FieldLabel>署名链接 (Attribution URL)</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="https://gis.internal.example/attribution"
                            value={draft.attribution_href}
                            onChange={(e) =>
                              setDraft({ ...draft, attribution_href: e.target.value })
                            }
                          />
                        </div>
                        <div>
                          <FieldLabel>徽标路径 (本地静态资源)</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="/resources/icons/org-logo.svg"
                            value={draft.attribution_logo_url}
                            onChange={(e) =>
                              setDraft({ ...draft, attribution_logo_url: e.target.value })
                            }
                          />
                        </div>
                        <div className="grid grid-cols-2 gap-2.5">
                          <div>
                            <FieldLabel>徽标宽度 (px)</FieldLabel>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={draft.attribution_logo_width}
                              onChange={(e) =>
                                setDraft({
                                  ...draft,
                                  attribution_logo_width: Number(e.target.value),
                                })
                              }
                            />
                          </div>
                          <div>
                            <FieldLabel>徽标高度 (px)</FieldLabel>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={draft.attribution_logo_height}
                              onChange={(e) =>
                                setDraft({
                                  ...draft,
                                  attribution_logo_height: Number(e.target.value),
                                })
                              }
                            />
                          </div>
                        </div>
                      </CardContent>
                    </Card>
                  </TabsContent>
                </Tabs>
              </div>
            ) : (
              <div className="flex h-full flex-col items-center justify-center p-8 text-center gap-3 bg-bg-canvas">
                <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-bg-surface border border-border-subtle text-text-muted shadow-xs">
                  <Layers className="h-6 w-6" />
                </div>
                <div className="text-sm font-semibold text-text-primary">尚未选择图层</div>
                <p className="max-w-sm text-xs text-text-muted">
                  从左侧列表选择一个已发布图层进行全维配置，或前往数据源中心批量发布新的矢量/栅格数据集。
                </p>
                <Button
                  size="sm"
                  variant="primary"
                  leftIcon={<Plus className="h-3.5 w-3.5" />}
                  onClick={() => navigate('/stores')}
                >
                  前往数据源发布图层
                </Button>
              </div>
            )
          }
        />
      </div>
    </div>
  );
}
