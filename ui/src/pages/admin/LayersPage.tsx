import { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Calculator,
  Clock,
  Code2,
  Compass,
  ExternalLink,
  FileText,
  Grid2x2,
  Layers,
  Map as MapIcon,
  Palette,
  Play,
  Plus,
  Save,
  Search,
  ShieldCheck,
  Table2,
  Trash2,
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
} from '@/components/ui';
import { MonacoCodeEditor } from '@/components/editor';
import {
  AdminPageHeader,
  CopyInlineButton,
  FieldLabel,
  RefreshButton,
  StatusPill,
} from './shared';

const COMMON_CRS = [
  'EPSG:4326',
  'EPSG:3857',
  'EPSG:4490',
  'EPSG:4525',
  'EPSG:4547',
  'EPSG:2154',
];

const EMPTY_BBOX: BoundingBox = { min_x: -180, min_y: -90, max_x: 180, max_y: 90 };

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

export function LayersPage() {
  const { '*': routeRest } = useParams();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const selectedEntity = useWorkbenchStore((s) => s.selectedEntity);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);

  const [search, setSearch] = useState('');
  const [workspaceFilter, setWorkspaceFilter] = useState('ALL');
  const [selectedLayerId, setSelectedLayerId] = useState<string | null>(null);
  const [activeTab, setActiveTab] = useState('general');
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
      toast.success('Layer saved', updated.qualified_name);
      invalidate();
    },
  });

  const computeBoundsMutation = useMutation({
    mutationFn: (id: string) => apiClient.layers.computeBounds(id),
    onSuccess: (updated) => {
      toast.success('Bounding boxes recomputed', `${updated.qualified_name} (${updated.declared_srs})`);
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
      toast.success('Layer removed from catalog');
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
      if (!q) return true;
      return (
        l.name.toLowerCase().includes(q) ||
        l.qualified_name.toLowerCase().includes(q) ||
        (l.title ?? '').toLowerCase().includes(q) ||
        l.declared_srs.toLowerCase().includes(q)
      );
    });
  }, [layers, search, workspaceFilter]);

  const defaultStyleName = useMemo(() => {
    if (!draft?.default_style_id) return activeLayer?.default_style_name;
    return styles.find((s) => s.id === draft.default_style_id)?.name ?? activeLayer?.default_style_name;
  }, [draft?.default_style_id, styles, activeLayer?.default_style_name]);

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Layers Configuration"
        subtitle="Configure CRS & bounding boxes, feature schema & SQL View regex params, time/elevation dimensions, styles, tile caching, metadata, and effective ACL."
        icon={<Layers className="h-4 w-4" />}
        badge={<Badge variant="secondary">{layers.length} layers</Badge>}
        actions={
          <>
            <RefreshButton loading={layersQuery.isFetching} onClick={invalidate} />
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={() => navigate('/stores')}
            >
              Publish From Store
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          defaultSize={300}
          minSize={220}
          maxSize={460}
          first={
            <div className="flex h-full flex-col border-r border-border-subtle bg-bg-panel/40">
              <div className="p-2.5 space-y-2 border-b border-border-subtle">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="Search layers, SRS..."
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
                    { value: 'ALL', label: 'All Workspaces' },
                    ...workspaces.map((w) => ({ value: w.id, label: w.name })),
                  ]}
                />
              </div>

              <div className="flex-1 overflow-auto p-1.5 space-y-1">
                {filteredLayers.length === 0 ? (
                  <div className="p-6 text-center text-xs text-text-muted">No matching layers.</div>
                ) : (
                  filteredLayers.map((layer) => {
                    const active = layer.id === selectedLayerId;
                    return (
                      <button
                        key={layer.id}
                        type="button"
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
                          'w-full rounded-md border px-2.5 py-2 text-left transition-colors cursor-pointer',
                          active
                            ? 'border-accent bg-accent-soft/50'
                            : 'border-transparent hover:bg-bg-hover',
                        )}
                      >
                        <div className="flex items-center justify-between gap-1">
                          <span className="font-mono text-xs font-semibold text-text-primary truncate">
                            {layer.qualified_name}
                          </span>
                          <Badge variant={layer.enabled ? 'secondary' : 'destructive'} className="text-[9px] py-0">
                            {layer.enabled ? layer.kind : 'OFF'}
                          </Badge>
                        </div>
                        <div className="mt-1 flex items-center justify-between text-[11px] text-text-muted">
                          <span className="truncate">{layer.title || layer.store_name || layer.name}</span>
                          <span className="font-mono text-[10px] shrink-0 ml-1">{layer.declared_srs}</span>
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
              <div className="flex h-full flex-col overflow-hidden">
                {/* Editor Top Bar */}
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2.5">
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="font-mono text-xs font-semibold text-text-primary truncate">
                      {activeLayer.qualified_name}
                    </span>
                    <Badge variant="outline">{activeLayer.kind}</Badge>
                    <StatusPill enabled={draft.enabled} />
                    <CopyInlineButton value={activeLayer.qualified_name} size="icon-sm" />
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="sm"
                      variant="outline"
                      leftIcon={<MapIcon className="h-3.5 w-3.5" />}
                      onClick={() => navigate(`/map?layer=${encodeURIComponent(activeLayer.qualified_name)}`)}
                    >
                      Preview Map
                    </Button>
                    <Button
                      size="sm"
                      variant="destructive"
                      loading={deleteMutation.isPending}
                      leftIcon={<Trash2 className="h-3.5 w-3.5" />}
                      onClick={() => deleteMutation.mutate(activeLayer.id)}
                    >
                      Delete
                    </Button>
                    <Button
                      size="sm"
                      variant="primary"
                      loading={saveMutation.isPending}
                      leftIcon={<Save className="h-3.5 w-3.5" />}
                      onClick={() => saveMutation.mutate()}
                    >
                      Save Layer
                    </Button>
                  </div>
                </div>

                {/* 8-Tab Layer Editor */}
                <Tabs
                  value={activeTab}
                  onValueChange={setActiveTab}
                  className="flex flex-1 flex-col overflow-hidden"
                >
                  <TabsList className="overflow-x-auto shrink-0">
                    <TabsTrigger value="general">
                      <Layers className="h-3.5 w-3.5" />
                      General
                    </TabsTrigger>
                    <TabsTrigger value="crs">
                      <Compass className="h-3.5 w-3.5" />
                      CRS &amp; BBox
                    </TabsTrigger>
                    <TabsTrigger value="attributes">
                      <Table2 className="h-3.5 w-3.5" />
                      Attributes &amp; SQL View
                    </TabsTrigger>
                    <TabsTrigger value="dimensions">
                      <Clock className="h-3.5 w-3.5" />
                      Dimensions
                      {draft.dimensions.length > 0 && (
                        <Badge variant="secondary" className="text-[9px] py-0">
                          {draft.dimensions.length}
                        </Badge>
                      )}
                    </TabsTrigger>
                    <TabsTrigger value="styles">
                      <Palette className="h-3.5 w-3.5" />
                      Styles
                    </TabsTrigger>
                    <TabsTrigger value="tilecache">
                      <Grid2x2 className="h-3.5 w-3.5" />
                      TileCache
                    </TabsTrigger>
                    <TabsTrigger value="metadata">
                      <FileText className="h-3.5 w-3.5" />
                      Metadata &amp; i18n
                    </TabsTrigger>
                    <TabsTrigger value="acl">
                      <ShieldCheck className="h-3.5 w-3.5" />
                      Effective ACL
                    </TabsTrigger>
                  </TabsList>

                  {/* TAB 1: General */}
                  <TabsContent value="general" className="flex-1 overflow-auto p-4 space-y-4">
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                      <div>
                        <FieldLabel required>Published Name</FieldLabel>
                        <Input
                          value={draft.name}
                          onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                        />
                      </div>
                      <div>
                        <FieldLabel>Display Title</FieldLabel>
                        <Input
                          value={draft.title}
                          onChange={(e) => setDraft({ ...draft, title: e.target.value })}
                        />
                      </div>
                    </div>

                    <div>
                      <FieldLabel>Abstract</FieldLabel>
                      <Textarea
                        value={draft.abstract_text}
                        onChange={(e) => setDraft({ ...draft, abstract_text: e.target.value })}
                        placeholder="Layer summary published in OGC Capabilities..."
                      />
                    </div>

                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 rounded-md border border-border-subtle bg-bg-panel/50 p-3.5">
                      <Switch
                        checked={draft.enabled}
                        onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                        label="Enabled"
                        description="Serve this layer over OGC / REST APIs."
                      />
                      <Switch
                        checked={draft.advertised}
                        onCheckedChange={(v) => setDraft({ ...draft, advertised: v })}
                        label="Advertised"
                        description="Include in GetCapabilities & OGC API Collections."
                      />
                      <Switch
                        checked={draft.queryable}
                        onCheckedChange={(v) => setDraft({ ...draft, queryable: v })}
                        label="Queryable"
                        description="Allow WMS GetFeatureInfo / feature queries."
                      />
                      <Switch
                        checked={draft.opaque}
                        onCheckedChange={(v) => setDraft({ ...draft, opaque: v })}
                        label="Opaque"
                        description="Hint to clients that imagery/base layer has no transparency."
                      />
                    </div>

                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">OGC Service Endpoints (Copy)</CardTitle>
                      </CardHeader>
                      <CardContent className="p-3 space-y-2 text-xs">
                        {[
                          { label: 'WMS', url: apiClient.ogc.wmsBaseUrl(activeLayer.workspace_name) },
                          { label: 'WFS', url: apiClient.ogc.wfsBaseUrl(activeLayer.workspace_name) },
                          { label: 'WMTS', url: apiClient.ogc.wmtsBaseUrl(activeLayer.workspace_name) },
                          { label: 'XYZ PNG', url: apiClient.ogc.xyzTileUrl(activeLayer.qualified_name, 'png') },
                          { label: 'MVT PBF', url: apiClient.ogc.mvtTileUrl(activeLayer.qualified_name) },
                          {
                            label: 'OGC API Features',
                            url: `${apiClient.ogc.ogcApiFeaturesUrl(activeLayer.workspace_name)}/collections/${encodeURIComponent(activeLayer.qualified_name)}/items`,
                          },
                        ].map((ep) => (
                          <div
                            key={ep.label}
                            className="flex items-center gap-2 rounded border border-border-subtle bg-bg-input px-2.5 py-1.5"
                          >
                            <Badge variant="outline" className="w-28 justify-center shrink-0">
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
                  </TabsContent>

                  {/* TAB 2: CRS & Auto-Compute BBox */}
                  <TabsContent value="crs" className="flex-1 overflow-auto p-4 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Coordinate Reference System &amp; Projection Policy</CardTitle>
                      </CardHeader>
                      <CardContent className="space-y-3">
                        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                          <div>
                            <FieldLabel>Native SRS</FieldLabel>
                            <Input
                              readOnly
                              className="font-mono bg-bg-panel"
                              value={activeLayer.native_srs ?? 'UNKNOWN'}
                            />
                          </div>
                          <div>
                            <FieldLabel required>Declared SRS</FieldLabel>
                            <Input
                              className="font-mono"
                              value={draft.declared_srs}
                              onChange={(e) => setDraft({ ...draft, declared_srs: e.target.value })}
                            />
                          </div>
                          <div>
                            <FieldLabel>Projection Handling</FieldLabel>
                            <Select
                              value={draft.projection_policy}
                              onValueChange={(v) =>
                                setDraft({ ...draft, projection_policy: v as ProjectionPolicy })
                              }
                              options={[
                                { value: 'FORCE_DECLARED', label: 'Force Declared CRS' },
                                { value: 'REPROJECT_TO_DECLARED', label: 'Reproject Native → Declared' },
                                { value: 'KEEP_NATIVE', label: 'Keep Native CRS' },
                              ]}
                            />
                          </div>
                        </div>

                        <div className="flex flex-wrap items-center gap-1.5">
                          <span className="text-[11px] text-text-muted mr-1">Quick presets:</span>
                          {COMMON_CRS.map((code) => (
                            <Button
                              key={code}
                              size="xs"
                              variant={draft.declared_srs === code ? 'primary' : 'outline'}
                              onClick={() => setDraft({ ...draft, declared_srs: code })}
                            >
                              {code}
                            </Button>
                          ))}
                        </div>

                        {/* Live EPSG / CGCS2000 Search */}
                        <div className="rounded-md border border-border-subtle bg-bg-panel/50 p-3 space-y-2">
                          <div className="flex items-center gap-2">
                            <Input
                              inputSize="sm"
                              leftIcon={<Search className="h-3.5 w-3.5" />}
                              placeholder="Search embedded EPSG registry (e.g. CGCS2000, 4490, UTM 50N)..."
                              value={crsQuery}
                              onChange={(e) => setCrsQuery(e.target.value)}
                              onKeyDown={(e) => e.key === 'Enter' && void runCrsSearch()}
                            />
                            <Button
                              size="sm"
                              variant="secondary"
                              loading={crsSearching}
                              onClick={() => void runCrsSearch()}
                            >
                              Lookup CRS
                            </Button>
                          </div>
                          {crsResults.length > 0 && (
                            <div className="max-h-36 overflow-auto divide-y divide-border-subtle rounded border border-border-subtle bg-bg-surface">
                              {crsResults.map((c) => (
                                <button
                                  key={c.code}
                                  type="button"
                                  onClick={() => {
                                    setDraft({ ...draft, declared_srs: c.code });
                                    toast.info('Declared CRS selected', `${c.code} — ${c.name}`);
                                  }}
                                  className="flex w-full items-center justify-between px-2.5 py-1.5 text-left text-xs hover:bg-bg-hover cursor-pointer"
                                >
                                  <span className="font-mono font-semibold text-accent">{c.code}</span>
                                  <span className="truncate flex-1 mx-2 text-text-secondary">{c.name}</span>
                                  <Badge variant="outline" className="text-[10px]">
                                    {c.axis_order} · {c.unit}
                                  </Badge>
                                </button>
                              ))}
                            </div>
                          )}
                        </div>
                      </CardContent>
                    </Card>

                    {/* Bounding Boxes */}
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Native &amp; Lat/Lon Bounding Boxes</CardTitle>
                        <Button
                          size="xs"
                          variant="primary"
                          loading={computeBoundsMutation.isPending}
                          leftIcon={<Calculator className="h-3 w-3" />}
                          onClick={() => computeBoundsMutation.mutate(activeLayer.id)}
                        >
                          Auto-Compute BBox From Data
                        </Button>
                      </CardHeader>
                      <CardContent className="space-y-4">
                        <div>
                          <div className="text-xs font-medium text-text-secondary mb-2">
                            Native Bounding Box ({draft.declared_srs})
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
                                      native_bbox: { ...draft.native_bbox, [k]: Number(e.target.value) },
                                    })
                                  }
                                />
                              </div>
                            ))}
                          </div>
                        </div>

                        <div>
                          <div className="text-xs font-medium text-text-secondary mb-2">
                            Geographic Lat/Lon Bounding Box (EPSG:4326)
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
                                      latlon_bbox: { ...draft.latlon_bbox, [k]: Number(e.target.value) },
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

                  {/* TAB 3: Attributes & SQL View Regex Params */}
                  <TabsContent value="attributes" className="flex-1 overflow-auto p-4 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Feature Type Attributes &amp; Overrides</CardTitle>
                        <Badge variant="secondary">{draft.fields.length} field(s)</Badge>
                      </CardHeader>
                      <CardContent className="p-0">
                        <table className="w-full text-left text-xs border-collapse">
                          <thead className="bg-bg-panel border-b border-border-subtle text-[11px] uppercase text-text-muted">
                            <tr>
                              <th className="px-3 py-2">Native Column</th>
                              <th className="px-3 py-2">Public Alias</th>
                              <th className="px-3 py-2">Type</th>
                              <th className="px-3 py-2">Nullable / PK</th>
                              <th className="px-3 py-2 text-center">Hide</th>
                            </tr>
                          </thead>
                          <tbody className="divide-y divide-border-subtle">
                            {draft.fields.length === 0 ? (
                              <tr>
                                <td colSpan={5} className="p-6 text-center text-text-muted">
                                  No attribute schema attached (raster/tile layer or schema not loaded).
                                </td>
                              </tr>
                            ) : (
                              draft.fields.map((f, idx) => (
                                <tr key={f.name} className="hover:bg-bg-hover/40">
                                  <td className="px-3 py-1.5 font-mono font-medium text-text-primary">
                                    {f.name}
                                  </td>
                                  <td className="px-3 py-1.5 w-48">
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
                                  <td className="px-3 py-1.5">
                                    <Badge variant={f.field_type === 'geometry' ? 'default' : 'outline'}>
                                      {f.field_type}
                                      {f.geometry_type ? ` (${f.geometry_type})` : ''}
                                      {f.srid ? ` · ${f.srid}` : ''}
                                    </Badge>
                                  </td>
                                  <td className="px-3 py-1.5 space-x-1">
                                    {f.is_primary_key && <Badge variant="success">PK</Badge>}
                                    <Badge variant="secondary">{f.nullable ? 'NULL' : 'NOT NULL'}</Badge>
                                  </td>
                                  <td className="px-3 py-1.5 text-center">
                                    <input
                                      type="checkbox"
                                      checked={Boolean(f.hidden)}
                                      onChange={(e) => {
                                        const next = [...draft.fields];
                                        next[idx] = { ...f, hidden: e.target.checked };
                                        setDraft({ ...draft, fields: next });
                                      }}
                                      className="accent-accent cursor-pointer"
                                    />
                                  </td>
                                </tr>
                              ))
                            )}
                          </tbody>
                        </table>
                      </CardContent>
                    </Card>

                    {/* SQL View & Regex Parameter Guard (CAT-30 / SEC-10) */}
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="flex items-center gap-1.5 text-xs">
                          <Code2 className="h-3.5 w-3.5 text-accent" />
                          Parameterized SQL View &amp; Regex Validation Guard (SEC-10)
                        </CardTitle>
                        <Button
                          size="xs"
                          variant="outline"
                          leftIcon={<Plus className="h-3 w-3" />}
                          onClick={() =>
                            setDraft({
                              ...draft,
                              sql_view: {
                                ...draft.sql_view,
                                params: [
                                  ...draft.sql_view.params,
                                  { name: 'min_pop', default_value: '100000', validation_regex: '^[0-9]+$' },
                                ],
                              },
                            })
                          }
                        >
                          Add View Param
                        </Button>
                      </CardHeader>
                      <CardContent className="space-y-3">
                        <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
                          <div>
                            <FieldLabel>Geometry Column</FieldLabel>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={draft.sql_view.geometry_column ?? ''}
                              onChange={(e) =>
                                setDraft({
                                  ...draft,
                                  sql_view: { ...draft.sql_view, geometry_column: e.target.value },
                                })
                              }
                            />
                          </div>
                          <div>
                            <FieldLabel>Geometry Type</FieldLabel>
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
                              className="font-mono"
                              value={draft.sql_view.srid ?? 4326}
                              onChange={(e) =>
                                setDraft({
                                  ...draft,
                                  sql_view: { ...draft.sql_view, srid: Number(e.target.value) },
                                })
                              }
                            />
                          </div>
                        </div>

                        <div>
                          <FieldLabel hint="Use %param_name% placeholders; values are validated by regex and bound safely.">
                            SQL Query
                          </FieldLabel>
                          <MonacoCodeEditor
                            language="sql"
                            height={150}
                            value={draft.sql_view.sql}
                            onChange={(sql) =>
                              setDraft({ ...draft, sql_view: { ...draft.sql_view, sql } })
                            }
                          />
                        </div>

                        {draft.sql_view.params.length > 0 && (
                          <div className="space-y-2">
                            <div className="text-xs font-medium text-text-secondary">
                              View Parameters &amp; Regex Validation Tester
                            </div>
                            {draft.sql_view.params.map((p, idx) => {
                              const sampleVal = sqlParamTestVals[idx] ?? p.default_value;
                              let regexOk = true;
                              let regexErr = '';
                              try {
                                regexOk = new RegExp(p.validation_regex).test(sampleVal);
                              } catch (err) {
                                regexOk = false;
                                regexErr = err instanceof Error ? err.message : 'Invalid regex';
                              }
                              return (
                                <div
                                  key={idx}
                                  className="grid grid-cols-1 md:grid-cols-12 gap-2 items-center rounded border border-border-subtle bg-bg-panel/40 p-2"
                                >
                                  <div className="md:col-span-2">
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      placeholder="name"
                                      value={p.name}
                                      onChange={(e) => {
                                        const params = [...draft.sql_view.params];
                                        params[idx] = { ...p, name: e.target.value };
                                        setDraft({ ...draft, sql_view: { ...draft.sql_view, params } });
                                      }}
                                    />
                                  </div>
                                  <div className="md:col-span-2">
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      placeholder="default"
                                      value={p.default_value}
                                      onChange={(e) => {
                                        const params = [...draft.sql_view.params];
                                        params[idx] = { ...p, default_value: e.target.value };
                                        setDraft({ ...draft, sql_view: { ...draft.sql_view, params } });
                                      }}
                                    />
                                  </div>
                                  <div className="md:col-span-4">
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      placeholder="validation_regex e.g. ^[0-9]+$"
                                      value={p.validation_regex}
                                      onChange={(e) => {
                                        const params = [...draft.sql_view.params];
                                        params[idx] = { ...p, validation_regex: e.target.value };
                                        setDraft({ ...draft, sql_view: { ...draft.sql_view, params } });
                                      }}
                                    />
                                  </div>
                                  <div className="md:col-span-3 flex items-center gap-1.5">
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      placeholder="Test value"
                                      value={sampleVal}
                                      onChange={(e) =>
                                        setSqlParamTestVals((prev) => ({ ...prev, [idx]: e.target.value }))
                                      }
                                    />
                                    <Badge variant={regexOk ? 'success' : 'destructive'}>
                                      {regexOk ? 'Match' : regexErr ? 'Bad Regex' : 'Reject'}
                                    </Badge>
                                  </div>
                                  <div className="md:col-span-1 flex justify-end">
                                    <Button
                                      size="icon-sm"
                                      variant="ghost"
                                      className="text-status-err"
                                      onClick={() =>
                                        setDraft({
                                          ...draft,
                                          sql_view: {
                                            ...draft.sql_view,
                                            params: draft.sql_view.params.filter((_, i) => i !== idx),
                                          },
                                        })
                                      }
                                    >
                                      <Trash2 className="h-3.5 w-3.5" />
                                    </Button>
                                  </div>
                                </div>
                              );
                            })}
                          </div>
                        )}
                      </CardContent>
                    </Card>
                  </TabsContent>

                  {/* TAB 4: Time / Elevation Dimensions */}
                  <TabsContent value="dimensions" className="flex-1 overflow-auto p-4 space-y-3">
                    <div className="flex items-center justify-between">
                      <p className="text-xs text-text-muted">
                        Configure WMS/WCS/OGC API Time, Elevation, and custom multidimensional slices.
                      </p>
                      <div className="flex items-center gap-1.5">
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
                          Add Time Dimension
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
                          Add Elevation Dimension
                        </Button>
                      </div>
                    </div>

                    {draft.dimensions.length === 0 ? (
                      <Card className="p-8 text-center text-xs text-text-muted">
                        No dimensions configured on this layer.
                      </Card>
                    ) : (
                      draft.dimensions.map((dim, idx) => (
                        <Card key={`${dim.name}-${idx}`}>
                          <CardHeader className="py-2">
                            <div className="flex items-center gap-2">
                              <Badge variant="default">{dim.name.toUpperCase()}</Badge>
                              <Switch
                                checked={dim.enabled}
                                onCheckedChange={(v) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = { ...dim, enabled: v };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                                label="Enabled"
                              />
                            </div>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              className="text-status-err"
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
                              <FieldLabel>Dimension Name</FieldLabel>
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
                              <FieldLabel>Start Attribute</FieldLabel>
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
                              <FieldLabel>End Attribute (Optional Range)</FieldLabel>
                              <Input
                                inputSize="sm"
                                className="font-mono"
                                value={dim.end_attribute ?? ''}
                                onChange={(e) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = { ...dim, end_attribute: e.target.value || undefined };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                              />
                            </div>
                            <div>
                              <FieldLabel>Presentation</FieldLabel>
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
                                  { value: 'LIST', label: 'LIST (explicit values)' },
                                  { value: 'CONTINUOUS_INTERVAL', label: 'CONTINUOUS_INTERVAL' },
                                  { value: 'DISCRETE_INTERVAL', label: 'DISCRETE_INTERVAL' },
                                ]}
                              />
                            </div>
                            <div>
                              <FieldLabel>Default Value Strategy</FieldLabel>
                              <Select
                                size="sm"
                                value={dim.default_value_strategy}
                                onValueChange={(v) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = {
                                    ...dim,
                                    default_value_strategy: v as DimensionConfig['default_value_strategy'],
                                  };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                                options={[
                                  { value: 'MINIMUM', label: 'MINIMUM' },
                                  { value: 'MAXIMUM', label: 'MAXIMUM (Latest)' },
                                  { value: 'NEAREST', label: 'NEAREST to reference' },
                                  { value: 'FIXED', label: 'FIXED value' },
                                ]}
                              />
                            </div>
                            <div>
                              <FieldLabel>Resolution / Fixed Default</FieldLabel>
                              <Input
                                inputSize="sm"
                                className="font-mono"
                                placeholder={dim.default_value_strategy === 'FIXED' ? '2026-01-01T00:00:00Z' : 'P1D'}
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
                            <div className="md:col-span-3">
                              <Switch
                                checked={Boolean(dim.nearest_match_enabled)}
                                onCheckedChange={(v) => {
                                  const next = [...draft.dimensions];
                                  next[idx] = { ...dim, nearest_match_enabled: v };
                                  setDraft({ ...draft, dimensions: next });
                                }}
                                label="Enable Nearest Match"
                                description="Snap out-of-band client requests to the nearest available dimension slice."
                              />
                            </div>
                          </CardContent>
                        </Card>
                      ))
                    )}
                  </TabsContent>

                  {/* TAB 5: Styles & Legend Preview */}
                  <TabsContent value="styles" className="flex-1 overflow-auto p-4 space-y-4">
                    <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
                      <Card>
                        <CardHeader className="py-2.5">
                          <CardTitle className="text-xs">Style Bindings</CardTitle>
                          <Button
                            size="xs"
                            variant="ghost"
                            rightIcon={<ExternalLink className="h-3 w-3" />}
                            onClick={() => navigate('/styles')}
                          >
                            Open Style Studio
                          </Button>
                        </CardHeader>
                        <CardContent className="space-y-4">
                          <div>
                            <FieldLabel>Default Style</FieldLabel>
                            <Select
                              value={draft.default_style_id || '__none__'}
                              onValueChange={(v) =>
                                setDraft({ ...draft, default_style_id: v === '__none__' ? '' : v })
                              }
                              options={[
                                { value: '__none__', label: 'Server auto-generated default' },
                                ...styles.map((s) => ({
                                  value: s.id,
                                  label: s.name,
                                  description: `${s.source_format} · ${s.workspace_name ?? 'Global'}`,
                                })),
                              ]}
                            />
                          </div>

                          <div>
                            <FieldLabel hint="Click chips to toggle alternate WMS styles">
                              Alternate Styles ({draft.alternate_style_ids.length})
                            </FieldLabel>
                            <div className="flex flex-wrap gap-1.5 rounded-md border border-border-subtle bg-bg-panel/40 p-2.5">
                              {styles.length === 0 ? (
                                <span className="text-xs text-text-muted">No styles available.</span>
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
                                        'rounded-full border px-2.5 py-0.5 text-xs transition-colors cursor-pointer',
                                        checked
                                          ? 'border-accent bg-accent-soft text-accent font-medium'
                                          : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                                      )}
                                    >
                                      {st.name}
                                    </button>
                                  );
                                })
                              )}
                            </div>
                          </div>
                        </CardContent>
                      </Card>

                      <Card>
                        <CardHeader className="py-2.5">
                          <CardTitle className="text-xs">Authoritative Server Legend Preview</CardTitle>
                          <Badge variant="outline">GetLegendGraphic</Badge>
                        </CardHeader>
                        <CardContent className="flex flex-col items-center justify-center min-h-[180px] gap-2 bg-bg-panel/40">
                          <img
                            src={apiClient.ogc.wmsLegendUrl(
                              activeLayer.qualified_name,
                              defaultStyleName,
                              activeLayer.workspace_name,
                            )}
                            alt={`Legend for ${activeLayer.qualified_name}`}
                            className="max-h-48 rounded border border-border-subtle bg-white p-2 object-contain"
                          />
                          <span className="font-mono text-[10px] text-text-muted">
                            style: {defaultStyleName ?? '(default)'}
                          </span>
                        </CardContent>
                      </Card>
                    </div>
                  </TabsContent>

                  {/* TAB 6: TileCache */}
                  <TabsContent value="tilecache" className="flex-1 overflow-auto p-4 space-y-4">
                    <div className="rounded-md border border-border-subtle bg-bg-panel/50 p-3.5">
                      <Switch
                        checked={draft.tile_cache_enabled}
                        onCheckedChange={(v) => {
                          setDraft({ ...draft, tile_cache_enabled: v });
                          if (tileConfigDraft) {
                            setTileConfigDraft({ ...tileConfigDraft, enabled: v });
                            setTileConfigDirty(true);
                          }
                        }}
                        label="Enable Tile Caching (Rust GWC L1/L2)"
                        description="Serve WMTS, XYZ, TMS, MVT, and tiled WMS requests from memory & disk cache."
                      />
                    </div>

                    {tileConfigDraft && (
                      <Card>
                        <CardHeader className="py-2.5">
                          <CardTitle className="text-xs">Layer Tile Cache Parameters</CardTitle>
                          <div className="flex items-center gap-2">
                            <Badge variant="outline" className="tabular-nums">
                              Disk: {formatBytes(tileConfigDraft.disk_usage_bytes)}
                            </Badge>
                            <Button
                              size="xs"
                              variant="subtle"
                              onClick={() => navigate('/tile-cache')}
                            >
                              Seed / Truncate
                            </Button>
                          </div>
                        </CardHeader>
                        <CardContent className="grid grid-cols-1 md:grid-cols-3 gap-3">
                          <div>
                            <FieldLabel>Meta-Tiling X × Y</FieldLabel>
                            <div className="flex items-center gap-1.5">
                              <Input
                                inputSize="sm"
                                type="number"
                                min={1}
                                max={16}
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
                            <FieldLabel>Gutter (px)</FieldLabel>
                            <Input
                              inputSize="sm"
                              type="number"
                              min={0}
                              max={128}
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
                            <FieldLabel>Client HTTP Cache (secs)</FieldLabel>
                            <Input
                              inputSize="sm"
                              type="number"
                              min={0}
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
                          <div className="md:col-span-3">
                            <FieldLabel>Parameter Filters (comma-separated)</FieldLabel>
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

                  {/* TAB 7: Metadata & i18n */}
                  <TabsContent value="metadata" className="flex-1 overflow-auto p-4 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Keywords &amp; Multi-Language Capabilities (i18n)</CardTitle>
                      </CardHeader>
                      <CardContent className="space-y-3">
                        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                          <div>
                            <FieldLabel>Localized Title (zh-CN)</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={draft.i18n_zh_title}
                              onChange={(e) => setDraft({ ...draft, i18n_zh_title: e.target.value })}
                            />
                          </div>
                          <div>
                            <FieldLabel>Localized Title (en-US)</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={draft.i18n_en_title}
                              onChange={(e) => setDraft({ ...draft, i18n_en_title: e.target.value })}
                            />
                          </div>
                        </div>

                        <div>
                          <FieldLabel>Keywords</FieldLabel>
                          <div className="flex items-center gap-2 mb-2">
                            <Input
                              inputSize="sm"
                              placeholder="Add keyword and press Enter..."
                              value={keywordInput}
                              onChange={(e) => setKeywordInput(e.target.value)}
                              onKeyDown={(e) => {
                                if (e.key === 'Enter' && keywordInput.trim()) {
                                  e.preventDefault();
                                  if (!draft.keywords.includes(keywordInput.trim())) {
                                    setDraft({
                                      ...draft,
                                      keywords: [...draft.keywords, keywordInput.trim()],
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
                              Add
                            </Button>
                          </div>
                          <div className="flex flex-wrap gap-1.5">
                            {draft.keywords.map((kw) => (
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
                            ))}
                          </div>
                        </div>
                      </CardContent>
                    </Card>

                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Metadata Links (ISO 19115 / TC211)</CardTitle>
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
                          Add Link
                        </Button>
                      </CardHeader>
                      <CardContent className="space-y-2">
                        {draft.metadata_links.length === 0 ? (
                          <div className="text-xs text-text-muted">No metadata links configured.</div>
                        ) : (
                          draft.metadata_links.map((ml, idx) => (
                            <div key={idx} className="grid grid-cols-12 gap-2 items-center">
                              <Input
                                inputSize="sm"
                                className="col-span-3"
                                value={ml.metadata_type}
                                placeholder="ISO19115:2003"
                                onChange={(e) => {
                                  const next = [...draft.metadata_links];
                                  next[idx] = { ...ml, metadata_type: e.target.value };
                                  setDraft({ ...draft, metadata_links: next });
                                }}
                              />
                              <Input
                                inputSize="sm"
                                className="col-span-3"
                                value={ml.format}
                                placeholder="application/xml"
                                onChange={(e) => {
                                  const next = [...draft.metadata_links];
                                  next[idx] = { ...ml, format: e.target.value };
                                  setDraft({ ...draft, metadata_links: next });
                                }}
                              />
                              <Input
                                inputSize="sm"
                                className="col-span-5 font-mono"
                                value={ml.url}
                                onChange={(e) => {
                                  const next = [...draft.metadata_links];
                                  next[idx] = { ...ml, url: e.target.value };
                                  setDraft({ ...draft, metadata_links: next });
                                }}
                              />
                              <Button
                                size="icon-sm"
                                variant="ghost"
                                className="col-span-1 text-status-err"
                                onClick={() =>
                                  setDraft({
                                    ...draft,
                                    metadata_links: draft.metadata_links.filter((_, i) => i !== idx),
                                  })
                                }
                              >
                                <Trash2 className="h-3.5 w-3.5" />
                              </Button>
                            </div>
                          ))
                        )}
                      </CardContent>
                    </Card>

                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Attribution &amp; Copyright</CardTitle>
                      </CardHeader>
                      <CardContent className="grid grid-cols-1 md:grid-cols-2 gap-3">
                        <div>
                          <FieldLabel>Attribution Title</FieldLabel>
                          <Input
                            inputSize="sm"
                            value={draft.attribution_title}
                            onChange={(e) => setDraft({ ...draft, attribution_title: e.target.value })}
                          />
                        </div>
                        <div>
                          <FieldLabel>Attribution URL</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="https://gis.internal.example/attribution"
                            value={draft.attribution_href}
                            onChange={(e) => setDraft({ ...draft, attribution_href: e.target.value })}
                          />
                        </div>
                        <div>
                          <FieldLabel>Logo URL (local asset path)</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="/resources/icons/org-logo.svg"
                            value={draft.attribution_logo_url}
                            onChange={(e) => setDraft({ ...draft, attribution_logo_url: e.target.value })}
                          />
                        </div>
                        <div className="grid grid-cols-2 gap-2">
                          <div>
                            <FieldLabel>Logo Width</FieldLabel>
                            <Input
                              inputSize="sm"
                              type="number"
                              value={draft.attribution_logo_width}
                              onChange={(e) =>
                                setDraft({ ...draft, attribution_logo_width: Number(e.target.value) })
                              }
                            />
                          </div>
                          <div>
                            <FieldLabel>Logo Height</FieldLabel>
                            <Input
                              inputSize="sm"
                              type="number"
                              value={draft.attribution_logo_height}
                              onChange={(e) =>
                                setDraft({ ...draft, attribution_logo_height: Number(e.target.value) })
                              }
                            />
                          </div>
                        </div>
                      </CardContent>
                    </Card>
                  </TabsContent>

                  {/* TAB 8: Effective ACL Preview */}
                  <TabsContent value="acl" className="flex-1 overflow-auto p-4 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">
                          Simulate Effective ACL on {activeLayer.qualified_name}
                        </CardTitle>
                        <Button
                          size="xs"
                          variant="outline"
                          onClick={() => navigate('/acl')}
                        >
                          Open Full ACL Studio
                        </Button>
                      </CardHeader>
                      <CardContent className="space-y-3">
                        <div className="grid grid-cols-1 sm:grid-cols-5 gap-2.5">
                          <div>
                            <FieldLabel>Username</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={aclTestUser}
                              onChange={(e) => setAclTestUser(e.target.value)}
                            />
                          </div>
                          <div>
                            <FieldLabel>Roles (comma-sep)</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={aclTestRoles}
                              onChange={(e) => setAclTestRoles(e.target.value)}
                            />
                          </div>
                          <div>
                            <FieldLabel>Client IP</FieldLabel>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={aclTestIp}
                              onChange={(e) => setAclTestIp(e.target.value)}
                            />
                          </div>
                          <div>
                            <FieldLabel>Service</FieldLabel>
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
                            <FieldLabel>Operation</FieldLabel>
                            <Input
                              inputSize="sm"
                              value={aclTestOp}
                              onChange={(e) => setAclTestOp(e.target.value)}
                            />
                          </div>
                        </div>

                        <Button
                          size="sm"
                          variant="primary"
                          loading={aclTestMutation.isPending}
                          leftIcon={<Play className="h-3.5 w-3.5" />}
                          onClick={() => aclTestMutation.mutate()}
                        >
                          Evaluate Effective ACL
                        </Button>

                        {aclTestResult && (
                          <div className="rounded-md border border-border-default bg-bg-panel p-3.5 space-y-2 text-xs">
                            <div className="flex flex-wrap items-center gap-2">
                              <Badge
                                variant={
                                  aclTestResult.decision === 'ALLOW'
                                    ? 'success'
                                    : aclTestResult.decision === 'DENY'
                                      ? 'destructive'
                                      : 'warning'
                                }
                              >
                                Decision: {aclTestResult.decision}
                              </Badge>
                              <Badge variant="outline">Catalog Mode: {aclTestResult.catalog_mode}</Badge>
                              {aclTestResult.matched_rule_id && (
                                <Badge variant="secondary" className="font-mono">
                                  Rule: {aclTestResult.matched_rule_id}
                                </Badge>
                              )}
                            </div>
                            <div className="text-text-secondary">{aclTestResult.reason}</div>
                            {aclTestResult.effective_cql2_filter && (
                              <div>
                                <span className="text-[11px] text-text-muted">Effective CQL2 Row Filter:</span>
                                <pre className="mt-1 rounded bg-bg-input p-2 font-mono text-[11px]">
                                  {aclTestResult.effective_cql2_filter}
                                </pre>
                              </div>
                            )}
                            {aclTestResult.effective_attributes && aclTestResult.effective_attributes.length > 0 && (
                              <div className="flex flex-wrap items-center gap-1">
                                <span className="text-[11px] text-text-muted mr-1">Allowed Attributes:</span>
                                {aclTestResult.effective_attributes.map((attr) => (
                                  <Badge key={attr} variant="outline" className="font-mono">
                                    {attr}
                                  </Badge>
                                ))}
                              </div>
                            )}
                            {aclTestResult.effective_area_wkt && (
                              <div>
                                <span className="text-[11px] text-text-muted">Effective Spatial Fence (WKT):</span>
                                <pre className="mt-1 rounded bg-bg-input p-2 font-mono text-[11px] break-all whitespace-pre-wrap">
                                  {aclTestResult.effective_area_wkt}
                                </pre>
                              </div>
                            )}
                          </div>
                        )}
                      </CardContent>
                    </Card>
                  </TabsContent>
                </Tabs>
              </div>
            ) : (
              <div className="flex h-full flex-col items-center justify-center p-6 text-center gap-2">
                <Layers className="h-8 w-8 text-text-muted/60" />
                <div className="text-xs font-semibold text-text-primary">No Layer Selected</div>
                <p className="max-w-sm text-xs text-text-muted">
                  Pick a layer from the left list or publish new datasets from a Data Store.
                </p>
              </div>
            )
          }
        />
      </div>
    </div>
  );
}
