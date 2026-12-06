import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { GeoJSONSource, Map as MapLibreMap } from 'maplibre-gl';
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  Columns3,
  Copy,
  Crosshair,
  Eraser,
  Eye,
  EyeOff,
  FileCode2,
  Filter,
  FlaskConical,
  GripVertical,
  MapPin,
  Move,
  Pentagon,
  Play,
  Plus,
  Save,
  Scissors,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
  Undo2,
  Upload,
  X,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type AclAccessMode,
  type AclRule,
  type AclTestResult,
  type CatalogMode,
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
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  Select,
  SplitPane,
  Switch,
  Textarea,
  cn,
  type BadgeVariant,
} from '@/components/ui';
import { MonacoCodeEditor } from '@/components/editor';
import { MapLibreCanvas, createOfflineBaseStyle } from '@/components/map';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { useStudioTr } from '@/pages/studio/studioUtils';
import {
  AdminPageHeader,
  CopyInlineButton,
  FieldLabel,
  RefreshButton,
  parsePolygonGeoJsonToRing,
  parsePolygonWktToRing,
  ringToPolygonGeoJson,
  ringToPolygonWkt,
  type LngLatCoord,
} from './shared';

const FENCE_SOURCE_ID = 'gs-acl-fence-source';
const FENCE_FILL_LAYER_ID = 'gs-acl-fence-fill';
const FENCE_LINE_LAYER_ID = 'gs-acl-fence-line';
const FENCE_VERTEX_SOURCE_ID = 'gs-acl-fence-vertices-source';
const FENCE_VERTEX_LAYER_ID = 'gs-acl-fence-vertices';
const FENCE_VERTEX_ACTIVE_LAYER_ID = 'gs-acl-fence-vertices-active';

const PRESET_FENCES: Array<{ labelEn: string; labelZh: string; ring: LngLatCoord[] }> = [
  {
    labelEn: 'Beijing Metro',
    labelZh: '北京都市圈',
    ring: [
      [115.7, 39.5],
      [117.1, 39.5],
      [117.1, 40.6],
      [115.7, 40.6],
    ],
  },
  {
    labelEn: 'Yangtze River Delta',
    labelZh: '长三角区域',
    ring: [
      [118.4, 29.8],
      [122.2, 29.8],
      [122.2, 32.6],
      [118.4, 32.6],
    ],
  },
  {
    labelEn: 'Pearl River Delta',
    labelZh: '珠三角区域',
    ring: [
      [112.5, 21.8],
      [115.0, 21.8],
      [115.0, 23.8],
      [112.5, 23.8],
    ],
  },
  {
    labelEn: 'China Extent',
    labelZh: '全国范围',
    ring: [
      [73.5, 18.0],
      [135.1, 18.0],
      [135.1, 53.6],
      [73.5, 53.6],
    ],
  },
];

const CQL2_SNIPPETS: Array<{ labelEn: string; labelZh: string; expr: string }> = [
  { labelEn: 'Public Classification', labelZh: '公开密级', expr: "classification = 'PUBLIC'" },
  { labelEn: 'Allowed Regions', labelZh: '限定行政区', expr: "region_code IN ('BJ', 'SH', 'GD')" },
  {
    labelEn: 'Population & Status',
    labelZh: '人口与状态',
    expr: 'population >= 100000 AND status IS NOT NULL',
  },
  {
    labelEn: 'Time Window',
    labelZh: '时间窗口',
    expr: "T_AFTER(updated_at, TIMESTAMP('2025-01-01T00:00:00Z'))",
  },
];

const COMMON_SCHEMA_TEMPLATE = [
  'id',
  'geom',
  'name',
  'region_code',
  'classification',
  'status',
  'owner_phone',
  'internal_notes',
];

type RuleDraft = Omit<AclRule, 'id'> & { id?: string };
type FenceToolMode = 'pan' | 'draw' | 'edit';
type SpatialFenceMode = 'CLIP' | 'INTERSECT';
type ColumnFilterMode = 'whitelist' | 'blacklist';
type CqlEditorTab = 'read' | 'write';

function createBlankRule(nextPriority: number): RuleDraft {
  return {
    priority: nextPriority,
    enabled: true,
    description: '',
    role_match: 'ROLE_USER',
    user_match: null,
    ip_cidr: null,
    service_match: null,
    operation_match: null,
    workspace_match: null,
    layer_match: null,
    access_mode: 'LIMIT',
    catalog_mode: 'HIDE',
    cql2_filter: null,
    write_cql2_filter: null,
    allowed_attributes: null,
    allowed_area_wkt: null,
    allowed_area_crs: 'EPSG:4326',
  };
}

function accessBadgeVariant(mode: AclAccessMode): BadgeVariant {
  if (mode === 'ALLOW') return 'success';
  if (mode === 'DENY') return 'destructive';
  return 'warning';
}

function catalogModeBadgeVariant(mode: CatalogMode): BadgeVariant {
  if (mode === 'HIDE') return 'sync';
  if (mode === 'MIXED') return 'warning';
  return 'info';
}

function formatRuleRank(index: number): string {
  return `#${String(index + 1).padStart(2, '0')}`;
}

function getFenceMapPalette(theme: 'dark' | 'light') {
  if (theme === 'dark') {
    return {
      fill: '#38BDF8',
      line: '#38BDF8',
      vertex: '#38BDF8',
      vertexSelected: '#FBBF24',
      vertexStroke: '#080C12',
    };
  }
  return {
    fill: '#0284C7',
    line: '#0284C7',
    vertex: '#0284C7',
    vertexSelected: '#D97706',
    vertexStroke: '#FFFFFF',
  };
}

export function AclStudioPage() {
  const tr = useStudioTr();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const theme = useWorkbenchStore((s) => s.theme);

  // Rule chain & editing state
  const [draft, setDraft] = useState<RuleDraft | null>(null);
  const [dragIdx, setDragIdx] = useState<number | null>(null);
  const [ruleModeFilter, setRuleModeFilter] = useState<'ALL' | AclAccessMode>('ALL');
  const [matchersExpanded, setMatchersExpanded] = useState(false);

  // CQL2 & Attribute column visibility state
  const [cqlTab, setCqlTab] = useState<CqlEditorTab>('read');
  const [columnFilterMode, setColumnFilterMode] = useState<ColumnFilterMode>('whitelist');
  const [customAttrInput, setCustomAttrInput] = useState('');
  const [customTrackedColumns, setCustomTrackedColumns] = useState<string[]>([]);

  // Interactive MapLibre Polygon Fence Drawer state
  const [fenceTool, setFenceTool] = useState<FenceToolMode>('pan');
  const [spatialMode, setSpatialMode] = useState<SpatialFenceMode>('CLIP');
  const [fenceVertices, setFenceVertices] = useState<LngLatCoord[]>([]);
  const [selectedVertexIdx, setSelectedVertexIdx] = useState<number | null>(null);
  const [fenceDialogOpen, setFenceDialogOpen] = useState(false);
  const [fenceFormatTab, setFenceFormatTab] = useState<'wkt' | 'geojson'>('wkt');
  const [fenceWktDraft, setFenceWktDraft] = useState('');
  const [fenceGeoJsonDraft, setFenceGeoJsonDraft] = useState('');

  const fenceMapRef = useRef<MapLibreMap | null>(null);
  const testerSectionRef = useRef<HTMLDivElement | null>(null);
  const fenceToolRef = useRef<FenceToolMode>(fenceTool);
  fenceToolRef.current = fenceTool;
  const fenceVerticesRef = useRef<LngLatCoord[]>(fenceVertices);
  fenceVerticesRef.current = fenceVertices;
  const selectedVertexIdxRef = useRef<number | null>(selectedVertexIdx);
  selectedVertexIdxRef.current = selectedVertexIdx;
  const draggingVertexIdxRef = useRef<number | null>(null);
  const themeRef = useRef<'dark' | 'light'>(theme);
  themeRef.current = theme;
  const spatialModeRef = useRef<SpatialFenceMode>(spatialMode);
  spatialModeRef.current = spatialMode;

  // Live ACL Rule Tester state
  const [testUser, setTestUser] = useState('field_analyst');
  const [testRoles, setTestRoles] = useState('ROLE_USER');
  const [testIp, setTestIp] = useState('10.10.0.42');
  const [testService, setTestService] = useState('WFS');
  const [testOp, setTestOp] = useState('GetFeature');
  const [testWs, setTestWs] = useState('');
  const [testLayer, setTestLayer] = useState('');
  const [testResult, setTestResult] = useState<AclTestResult | null>(null);
  const [testLatencyMs, setTestLatencyMs] = useState<number | null>(null);

  const rulesQuery = useQuery({
    queryKey: queryKeys.aclRules(activeInstanceId),
    queryFn: () => apiClient.security.listAclRules(),
    retry: false,
  });

  const rolesQuery = useQuery({
    queryKey: queryKeys.roles(activeInstanceId),
    queryFn: () => apiClient.security.listRoles(),
    retry: false,
  });

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
    retry: false,
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.layers.list({ page_size: 1000 }),
    retry: false,
  });

  const sortedRules = useMemo(
    () => [...(rulesQuery.data ?? [])].sort((a, b) => a.priority - b.priority),
    [rulesQuery.data],
  );
  const roles = rolesQuery.data ?? [];
  const workspaces = workspacesQuery.data?.items ?? [];
  const layers = layersQuery.data?.items ?? [];

  const visibleRules = useMemo(() => {
    if (ruleModeFilter === 'ALL') return sortedRules;
    return sortedRules.filter((r) => r.access_mode === ruleModeFilter);
  }, [sortedRules, ruleModeFilter]);

  const activeRuleIndex = useMemo(() => {
    if (!draft?.id) return -1;
    return sortedRules.findIndex((r) => r.id === draft.id);
  }, [draft?.id, sortedRules]);

  const activeCatalogMode: CatalogMode =
    draft?.catalog_mode ?? sortedRules[0]?.catalog_mode ?? 'HIDE';

  // Lookup schema fields for the layer matched by the current rule
  const matchedLayerObj = useMemo(() => {
    if (!draft?.layer_match) return null;
    return (
      layers.find(
        (l) =>
          l.name === draft.layer_match ||
          l.qualified_name === draft.layer_match ||
          (draft.workspace_match &&
            l.workspace_name === draft.workspace_match &&
            l.name === draft.layer_match),
      ) ?? null
    );
  }, [draft?.layer_match, draft?.workspace_match, layers]);

  const matchedLayerDetailQuery = useQuery({
    queryKey: queryKeys.layer(activeInstanceId, matchedLayerObj?.id ?? ''),
    queryFn: () => apiClient.layers.get(matchedLayerObj!.id),
    enabled: Boolean(matchedLayerObj?.id),
    retry: false,
  });

  const discoveredFields = useMemo(
    () =>
      matchedLayerDetailQuery.data?.resource?.schema?.fields.map((f) => f.name) ??
      matchedLayerObj?.resource?.schema?.fields.map((f) => f.name) ??
      [],
    [matchedLayerDetailQuery.data, matchedLayerObj],
  );

  // Combined unique columns visible in the clickable visibility capsule grid
  const allKnownColumns = useMemo(() => {
    const ordered: string[] = [];
    const seen = new Set<string>();
    const append = (items: string[] | null | undefined) => {
      if (!items) return;
      for (const col of items) {
        if (col && !seen.has(col)) {
          seen.add(col);
          ordered.push(col);
        }
      }
    };
    append(discoveredFields);
    append(draft?.allowed_attributes);
    append(customTrackedColumns);
    return ordered;
  }, [discoveredFields, draft?.allowed_attributes, customTrackedColumns]);

  // Lookup schema fields for tested layer in ACL Rule Tester
  const testedLayerObj = useMemo(() => {
    const target = testLayer.trim();
    if (!target) return null;
    return (
      layers.find(
        (l) =>
          l.name === target ||
          l.qualified_name === target ||
          (testWs.trim() && l.workspace_name === testWs.trim() && l.name === target),
      ) ?? null
    );
  }, [testLayer, testWs, layers]);

  const testedLayerFields = useMemo(
    () => testedLayerObj?.resource?.schema?.fields.map((f) => f.name) ?? [],
    [testedLayerObj],
  );

  const selectRule = useCallback((rule: AclRule) => {
    setDraft({
      ...rule,
      allowed_attributes: rule.allowed_attributes ? [...rule.allowed_attributes] : null,
    });
    const parsedRing = rule.allowed_area_wkt ? parsePolygonWktToRing(rule.allowed_area_wkt) ?? [] : [];
    setFenceVertices(parsedRing);
    setFenceWktDraft(rule.allowed_area_wkt ?? '');
    setFenceGeoJsonDraft(parsedRing.length >= 3 ? ringToPolygonGeoJson(parsedRing) : '');
    setFenceTool('pan');
    setSelectedVertexIdx(null);
  }, []);

  // Select first rule initially when loaded
  useEffect(() => {
    const firstRule = sortedRules[0];
    if (!draft && firstRule) {
      selectRule(firstRule);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sortedRules.length]);

  const syncVerticesToDraft = useCallback((nextVertices: LngLatCoord[]) => {
    setFenceVertices(nextVertices);
    const wkt = nextVertices.length >= 3 ? ringToPolygonWkt(nextVertices) : null;
    const geojson = nextVertices.length >= 3 ? ringToPolygonGeoJson(nextVertices) : '';
    setFenceWktDraft(wkt ?? '');
    setFenceGeoJsonDraft(geojson);
    setDraft((prev) => (prev ? { ...prev, allowed_area_wkt: wkt } : prev));
  }, []);

  // Push GeoJSON fence data & theme-adaptive styles into MapLibre layers
  const syncMapOverlay = useCallback(
    (
      map: MapLibreMap | null,
      vertices: LngLatCoord[],
      activeTheme: 'dark' | 'light',
      activeSpatialMode: SpatialFenceMode,
      activeVertexIdx: number | null,
    ) => {
      if (!map || !map.isStyleLoaded()) return;

      const palette = getFenceMapPalette(activeTheme);
      const firstVertex = vertices[0];
      const polyFeatures =
        vertices.length >= 3 && firstVertex
          ? [
              {
                type: 'Feature' as const,
                properties: {},
                geometry: {
                  type: 'Polygon' as const,
                  coordinates: [[...vertices, firstVertex]],
                },
              },
            ]
          : vertices.length === 2
            ? [
                {
                  type: 'Feature' as const,
                  properties: {},
                  geometry: {
                    type: 'LineString' as const,
                    coordinates: vertices,
                  },
                },
              ]
            : [];

      const polyCollection = {
        type: 'FeatureCollection' as const,
        features: polyFeatures,
      };

      const vertexCollection = {
        type: 'FeatureCollection' as const,
        features: vertices.map((coord, idx) => ({
          type: 'Feature' as const,
          properties: {
            vertexIdx: idx,
            label: idx + 1,
            selected: idx === activeVertexIdx ? 1 : 0,
          },
          geometry: {
            type: 'Point' as const,
            coordinates: coord,
          },
        })),
      };

      const fillOpacity = activeSpatialMode === 'CLIP' ? 0.24 : 0.14;
      const lineDash: number[] | undefined = activeSpatialMode === 'INTERSECT' ? [4, 2] : undefined;

      const existingPoly = map.getSource(FENCE_SOURCE_ID) as GeoJSONSource | undefined;
      if (existingPoly) {
        existingPoly.setData(polyCollection);
        if (map.getLayer(FENCE_FILL_LAYER_ID)) {
          map.setPaintProperty(FENCE_FILL_LAYER_ID, 'fill-color', palette.fill);
          map.setPaintProperty(FENCE_FILL_LAYER_ID, 'fill-opacity', fillOpacity);
        }
        if (map.getLayer(FENCE_LINE_LAYER_ID)) {
          map.setPaintProperty(FENCE_LINE_LAYER_ID, 'line-color', palette.line);
          map.setPaintProperty(FENCE_LINE_LAYER_ID, 'line-dasharray', lineDash);
        }
      } else {
        map.addSource(FENCE_SOURCE_ID, { type: 'geojson', data: polyCollection });
        map.addLayer({
          id: FENCE_FILL_LAYER_ID,
          type: 'fill',
          source: FENCE_SOURCE_ID,
          paint: {
            'fill-color': palette.fill,
            'fill-opacity': fillOpacity,
          },
        });
        map.addLayer({
          id: FENCE_LINE_LAYER_ID,
          type: 'line',
          source: FENCE_SOURCE_ID,
          paint: {
            'line-color': palette.line,
            'line-width': 2.5,
            ...(lineDash ? { 'line-dasharray': lineDash } : {}),
          },
        });
      }

      const existingVerts = map.getSource(FENCE_VERTEX_SOURCE_ID) as GeoJSONSource | undefined;
      if (existingVerts) {
        existingVerts.setData(vertexCollection);
        if (map.getLayer(FENCE_VERTEX_LAYER_ID)) {
          map.setPaintProperty(FENCE_VERTEX_LAYER_ID, 'circle-color', palette.vertex);
          map.setPaintProperty(FENCE_VERTEX_LAYER_ID, 'circle-stroke-color', palette.vertexStroke);
        }
        if (map.getLayer(FENCE_VERTEX_ACTIVE_LAYER_ID)) {
          map.setPaintProperty(FENCE_VERTEX_ACTIVE_LAYER_ID, 'circle-color', palette.vertexSelected);
          map.setPaintProperty(
            FENCE_VERTEX_ACTIVE_LAYER_ID,
            'circle-stroke-color',
            palette.vertexStroke,
          );
        }
      } else {
        map.addSource(FENCE_VERTEX_SOURCE_ID, { type: 'geojson', data: vertexCollection });
        map.addLayer({
          id: FENCE_VERTEX_LAYER_ID,
          type: 'circle',
          source: FENCE_VERTEX_SOURCE_ID,
          paint: {
            'circle-radius': 5.5,
            'circle-color': palette.vertex,
            'circle-stroke-color': palette.vertexStroke,
            'circle-stroke-width': 2,
          },
        });
        map.addLayer({
          id: FENCE_VERTEX_ACTIVE_LAYER_ID,
          type: 'circle',
          source: FENCE_VERTEX_SOURCE_ID,
          filter: ['==', ['get', 'selected'], 1],
          paint: {
            'circle-radius': 7.5,
            'circle-color': palette.vertexSelected,
            'circle-stroke-color': palette.vertexStroke,
            'circle-stroke-width': 2.5,
          },
        });
      }
    },
    [],
  );

  useEffect(() => {
    syncMapOverlay(fenceMapRef.current, fenceVertices, theme, spatialMode, selectedVertexIdx);
  }, [fenceVertices, theme, spatialMode, selectedVertexIdx, syncMapOverlay]);

  useEffect(() => {
    const map = fenceMapRef.current;
    if (!map) return;
    map.getCanvas().style.cursor =
      fenceTool === 'draw' ? 'crosshair' : fenceTool === 'edit' ? 'pointer' : '';
  }, [fenceTool]);

  const offlineMapStyle = useMemo(() => {
    const style = createOfflineBaseStyle(theme, {
      wmsLayer: matchedLayerObj?.qualified_name,
    });
    const wmsSrc = style.sources['gs-active-wms'];
    if (wmsSrc && wmsSrc.type === 'raster' && Array.isArray(wmsSrc.tiles)) {
      wmsSrc.tiles = wmsSrc.tiles.map((u) =>
        u.replace(/%7Bbbox-epsg-3857%7D/gi, '{bbox-epsg-3857}'),
      );
    }
    return style;
  }, [theme, matchedLayerObj?.qualified_name]);

  const invalidateRules = () => {
    void queryClient.invalidateQueries({ queryKey: queryKeys.aclRules(activeInstanceId) });
    void queryClient.invalidateQueries({ queryKey: queryKeys.systemStatus(activeInstanceId) });
  };

  const saveRuleMutation = useMutation({
    mutationFn: (current: RuleDraft) => {
      const { id, ...body } = current;
      if (id) {
        return apiClient.security.updateAclRule(id, body);
      }
      return apiClient.security.createAclRule(body);
    },
    onSuccess: (saved) => {
      toast.success(
        tr('ACL rule saved', '空间权限规则已保存'),
        tr(
          `Priority P${saved.priority} (${saved.access_mode})`,
          `优先级 P${saved.priority} (${saved.access_mode})`,
        ),
      );
      invalidateRules();
      selectRule(saved);
    },
  });

  const deleteRuleMutation = useMutation({
    mutationFn: (id: string) => apiClient.security.deleteAclRule(id),
    onSuccess: () => {
      toast.success(tr('ACL rule deleted', '空间权限规则已删除'));
      invalidateRules();
      setDraft(null);
      setFenceVertices([]);
      setSelectedVertexIdx(null);
    },
  });

  const reorderMutation = useMutation({
    mutationFn: (orderedIds: string[]) => apiClient.security.reorderAclRules(orderedIds),
    onSuccess: () => {
      toast.success(tr('Rule priority order updated', '规则优先级顺序已更新'));
      invalidateRules();
    },
  });

  const testAclMutation = useMutation({
    mutationFn: async () => {
      const started = performance.now();
      const res = await apiClient.security.testAcl({
        username: testUser.trim() || undefined,
        roles: testRoles
          .split(',')
          .map((r) => r.trim())
          .filter(Boolean),
        client_ip: testIp.trim() || undefined,
        service: testService,
        operation: testOp.trim() || '*',
        workspace: testWs.trim() || undefined,
        layer: testLayer.trim() || undefined,
      });
      const elapsedMs = Math.max(0.1, Number((performance.now() - started).toFixed(1)));
      return { res, elapsedMs };
    },
    onSuccess: ({ res, elapsedMs }) => {
      setTestResult(res);
      setTestLatencyMs(elapsedMs);
    },
  });

  const handleReorder = (fromIdx: number, toIdx: number) => {
    if (fromIdx === toIdx || toIdx < 0 || toIdx >= sortedRules.length) return;
    const next = [...sortedRules];
    const [moved] = next.splice(fromIdx, 1);
    if (!moved) return;
    next.splice(toIdx, 0, moved);
    reorderMutation.mutate(next.map((r) => r.id));
  };

  const fitMapToVertices = useCallback((vertices: LngLatCoord[]) => {
    const map = fenceMapRef.current;
    if (!map || vertices.length === 0) return;
    const xs = vertices.map((v) => v[0]);
    const ys = vertices.map((v) => v[1]);
    map.fitBounds(
      [
        [Math.min(...xs), Math.min(...ys)],
        [Math.max(...xs), Math.max(...ys)],
      ],
      { padding: 54, maxZoom: 12, duration: 350 },
    );
  }, []);

  const handleCreateRule = () => {
    const nextPriority =
      sortedRules.length > 0 ? Math.max(...sortedRules.map((r) => r.priority)) + 10 : 10;
    setDraft(createBlankRule(nextPriority));
    setFenceVertices([]);
    setFenceWktDraft('');
    setFenceGeoJsonDraft('');
    setFenceTool('pan');
    setSelectedVertexIdx(null);
    setMatchersExpanded(true);
  };

  const handleSyncTesterFromDraft = () => {
    if (!draft) return;
    if (draft.user_match) setTestUser(draft.user_match);
    if (draft.role_match) setTestRoles(draft.role_match);
    if (draft.service_match) setTestService(draft.service_match);
    if (draft.operation_match) setTestOp(draft.operation_match);
    setTestWs(draft.workspace_match ?? '');
    setTestLayer(draft.layer_match ?? '');
    toast.success(tr('Synced current rule to simulator', '已同步当前规则参数至判定模拟器'));
  };

  const isColumnAllowed = (col: string): boolean => {
    if (!draft || draft.allowed_attributes === null || draft.allowed_attributes === undefined) {
      return true;
    }
    return draft.allowed_attributes.includes(col);
  };

  const handleToggleColumn = (col: string) => {
    if (!draft) return;
    const currentAllowed = draft.allowed_attributes;
    if (currentAllowed === null || currentAllowed === undefined) {
      // Currently all allowed -> clicking a column blocks/masks it by keeping all other known columns
      const remaining = allKnownColumns.filter((c) => c !== col);
      if (remaining.length === 0) {
        toast.info(
          tr(
            'Keep at least one visible column or add another attribute for the allowlist',
            '至少需要保留一个可见列或添加其他属性列以区分白名单',
          ),
        );
        return;
      }
      setDraft({ ...draft, allowed_attributes: remaining });
      return;
    }

    if (currentAllowed.includes(col)) {
      const next = currentAllowed.filter((c) => c !== col);
      setDraft({ ...draft, allowed_attributes: next.length > 0 ? next : null });
    } else {
      const next = [...currentAllowed, col];
      // If every known column is now allowed in blacklist mode, normalize to null (all allowed)
      if (
        columnFilterMode === 'blacklist' &&
        allKnownColumns.length > 0 &&
        allKnownColumns.every((c) => next.includes(c))
      ) {
        setDraft({ ...draft, allowed_attributes: null });
      } else {
        setDraft({ ...draft, allowed_attributes: next });
      }
    }
  };

  const handleAddCustomColumn = () => {
    const col = customAttrInput.trim();
    if (!col || !draft) return;

    setCustomTrackedColumns((prev) => (prev.includes(col) ? prev : [...prev, col]));

    if (columnFilterMode === 'whitelist') {
      const cur = draft.allowed_attributes ?? [];
      if (!cur.includes(col)) {
        setDraft({ ...draft, allowed_attributes: [...cur, col] });
      }
    } else {
      // Blacklist / masking mode: exclude this column from allowed_attributes
      const basePool =
        draft.allowed_attributes ??
        allKnownColumns.filter((c) => c !== col);
      const nextAllowed = basePool.filter((c) => c !== col);
      if (nextAllowed.length > 0) {
        setDraft({ ...draft, allowed_attributes: nextAllowed });
      } else {
        // Seed safe baseline geometry/id column if user masked the first custom field directly
        const fallbackSafe = ['id', 'geom'].filter((c) => c !== col);
        setCustomTrackedColumns((prev) => {
          const merged = [...prev];
          for (const item of [...fallbackSafe, col]) {
            if (!merged.includes(item)) merged.push(item);
          }
          return merged;
        });
        setDraft({ ...draft, allowed_attributes: fallbackSafe });
      }
    }
    setCustomAttrInput('');
  };

  const handleOpenFenceImport = () => {
    setFenceWktDraft(draft?.allowed_area_wkt ?? '');
    setFenceGeoJsonDraft(
      fenceVertices.length >= 3 ? ringToPolygonGeoJson(fenceVertices) : fenceGeoJsonDraft,
    );
    setFenceDialogOpen(true);
  };

  const handleApplyFenceText = () => {
    if (fenceFormatTab === 'wkt') {
      const parsed = parsePolygonWktToRing(fenceWktDraft);
      if (!parsed) {
        toast.error(
          tr('Invalid WKT format', 'WKT 格式无效'),
          tr(
            'Use POLYGON ((x1 y1, x2 y2, x3 y3, x1 y1)) format',
            '请使用 POLYGON ((x1 y1, x2 y2, x3 y3, x1 y1)) 格式',
          ),
        );
        return;
      }
      syncVerticesToDraft(parsed);
      setSelectedVertexIdx(null);
      if (parsed.length >= 3) fitMapToVertices(parsed);
      setFenceDialogOpen(false);
      toast.success(
        tr('WKT spatial fence rendered on map', '已将 WKT 空间围栏渲染至地图'),
        tr(`${parsed.length} vertices`, `共 ${parsed.length} 个顶点`),
      );
    } else {
      const parsed = parsePolygonGeoJsonToRing(fenceGeoJsonDraft);
      if (!parsed) {
        toast.error(
          tr('Invalid GeoJSON format', 'GeoJSON 格式无效'),
          tr(
            'Provide a Polygon or a Feature containing a Polygon geometry',
            '请提供 Polygon 或包含 Polygon 几何的 Feature',
          ),
        );
        return;
      }
      syncVerticesToDraft(parsed);
      setSelectedVertexIdx(null);
      if (parsed.length >= 3) fitMapToVertices(parsed);
      setFenceDialogOpen(false);
      toast.success(
        tr('GeoJSON fence synced to WKT and map', 'GeoJSON 围栏已双向同步至 WKT 与地图'),
        tr(`${parsed.length} vertices`, `共 ${parsed.length} 个顶点`),
      );
    }
  };

  const handleDeleteSelectedVertex = () => {
    if (selectedVertexIdx === null) return;
    const next = fenceVertices.filter((_, idx) => idx !== selectedVertexIdx);
    syncVerticesToDraft(next);
    setSelectedVertexIdx(null);
  };

  const activeAdvancedMatcherCount = useMemo(() => {
    if (!draft) return 0;
    let count = 0;
    if (draft.user_match) count += 1;
    if (draft.ip_cidr) count += 1;
    if (draft.service_match) count += 1;
    if (draft.operation_match) count += 1;
    if (draft.workspace_match) count += 1;
    if (draft.description) count += 1;
    return count;
  }, [draft]);

  const allowedColCount = useMemo(() => {
    if (!draft) return 0;
    if (!draft.allowed_attributes) return allKnownColumns.length;
    return allKnownColumns.filter((c) => draft.allowed_attributes?.includes(c)).length;
  }, [draft, allKnownColumns]);

  const blockedColCount = Math.max(0, allKnownColumns.length - allowedColCount);

  const selectedVertex =
    selectedVertexIdx !== null ? fenceVertices[selectedVertexIdx] : undefined;

  const matchedTestRuleIdx = useMemo(() => {
    if (!testResult?.matched_rule_id) return -1;
    return sortedRules.findIndex((r) => r.id === testResult.matched_rule_id);
  }, [testResult?.matched_rule_id, sortedRules]);

  const matchedTestRule =
    matchedTestRuleIdx >= 0 ? sortedRules[matchedTestRuleIdx] : undefined;

  const testResultToneClass = useMemo(() => {
    if (!testResult) return '';
    if (testResult.decision === 'ALLOW') {
      return 'bg-status-ok-soft border-status-ok/40';
    }
    if (testResult.decision === 'DENY') {
      return 'bg-status-err-soft border-status-err/40';
    }
    return 'bg-status-warn-soft border-status-warn/40';
  }, [testResult]);

  const testFeatureFilterSummary = useMemo(() => {
    if (!testResult) return '—';
    if (testResult.decision === 'DENY') {
      return tr('0 features (request denied)', '0 要素（请求被拒绝）');
    }
    const hasCql = Boolean(testResult.effective_cql2_filter);
    const hasArea = Boolean(testResult.effective_area_wkt);
    if (hasCql && hasArea) {
      return tr(
        `CQL2 row filter + ${spatialMode} spatial fence active`,
        `CQL2 行过滤 + ${spatialMode} 空间围栏生效`,
      );
    }
    if (hasCql) return tr('CQL2 row filter injected', 'CQL2 行级过滤已注入');
    if (hasArea) {
      return tr(`${spatialMode} spatial fence active`, `${spatialMode} 空间围栏裁剪生效`);
    }
    return tr('All features allowed (no clipping)', '全量要素放行（无裁切）');
  }, [testResult, spatialMode, tr]);

  const testColumnMaskSummary = useMemo(() => {
    if (!testResult) return '—';
    if (testResult.decision === 'DENY') {
      return tr('All attribute columns masked', '全部属性列屏蔽');
    }
    const attrs = testResult.effective_attributes;
    if (!attrs || attrs.length === 0) {
      return tr('All columns visible (0 masked)', '全部属性列可见（0 列屏蔽）');
    }
    if (testedLayerFields.length > 0) {
      const masked = Math.max(0, testedLayerFields.length - attrs.length);
      return tr(
        `${attrs.length} allowed · ${masked} masked`,
        `放行 ${attrs.length} 列 · 屏蔽 ${masked} 列`,
      );
    }
    return tr(
      `${attrs.length} allowed (others masked)`,
      `仅放行 ${attrs.length} 列（其余列已屏蔽）`,
    );
  }, [testResult, testedLayerFields, tr]);

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      {/* TOP HEADER (Figma Screen 11) */}
      <AdminPageHeader
        title={tr('GeoFence Spatial ACL Studio', 'GeoFence 空间围栏与行列级权限台')}
        subtitle={tr(
          'Priority rule chain · MapLibre spatial fences · CQL2 row filters · Attribute masking & live simulator',
          '优先级规则链 · MapLibre 空间围栏裁剪 · CQL2 行级过滤 · 属性列脱敏与实时权限判定模拟',
        )}
        icon={<ShieldCheck className="h-5 w-5" />}
        badge={
          <div className="flex items-center gap-2 flex-wrap">
            <Badge variant="secondary" className="font-mono tabular-nums">
              {tr(
                `${sortedRules.length} ${sortedRules.length === 1 ? 'rule' : 'rules'}`,
                `${sortedRules.length} 条规则`,
              )}
            </Badge>
            <Badge
              variant={catalogModeBadgeVariant(activeCatalogMode)}
              dot
              className="font-mono"
              title={tr(
                'Catalog Visibility Mode (HIDE / MIXED / CHALLENGE)',
                '目录可见模式 (HIDE / MIXED / CHALLENGE)',
              )}
            >
              {tr(`Catalog: ${activeCatalogMode}`, `目录模式: ${activeCatalogMode}`)}
            </Badge>
          </div>
        }
        actions={
          <>
            <RefreshButton
              loading={rulesQuery.isFetching}
              onClick={invalidateRules}
              label={tr('Refresh', '刷新')}
            />
            <Button
              size="sm"
              variant="outline"
              leftIcon={<FlaskConical className="h-4 w-4" />}
              onClick={() =>
                testerSectionRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' })
              }
            >
              {tr('ACL Simulator', '权限判定模拟器')}
            </Button>
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-4 w-4" />}
              onClick={handleCreateRule}
            >
              {tr('New ACL Rule', '新建空间权限规则')}
            </Button>
          </>
        }
      />

      {/* MAIN 3-ZONE WORKBENCH */}
      <div className="flex-1 min-h-0 overflow-hidden">
        <SplitPane
          direction="horizontal"
          defaultSize={332}
          minSize={284}
          maxSize={460}
          first={
            /* ZONE 1: LEFT PRIORITY RULE CHAIN */
            <aside className="flex h-full flex-col border-r border-border-subtle bg-bg-panel">
              <div className="shrink-0 border-b border-border-subtle px-4 py-3.5 space-y-3 bg-bg-surface/60">
                <div className="flex items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="text-sm font-semibold text-text-primary">
                      {tr('Priority Rule Chain', '优先级规则链')}
                    </div>
                    <div className="text-xs text-text-muted truncate mt-0.5">
                      {tr(
                        'Top-down first match · Drag or use arrows to reorder',
                        '自顶向下首次命中 · 支持拖拽或箭头排序',
                      )}
                    </div>
                  </div>
                  <Badge variant="outline" className="font-mono shrink-0">
                    TOP = #01
                  </Badge>
                </div>

                {/* Quick Access-Mode Filter Pills */}
                <div className="grid grid-cols-4 gap-1">
                  {(['ALL', 'ALLOW', 'LIMIT', 'DENY'] as const).map((mode) => {
                    const active = ruleModeFilter === mode;
                    const count =
                      mode === 'ALL'
                        ? sortedRules.length
                        : sortedRules.filter((r) => r.access_mode === mode).length;
                    return (
                      <button
                        key={mode}
                        type="button"
                        onClick={() => setRuleModeFilter(mode)}
                        className={cn(
                          'rounded-lg px-1 py-1.5 text-xs font-medium transition-colors cursor-pointer tabular-nums truncate',
                          active
                            ? 'bg-accent-soft text-accent border border-accent/40'
                            : 'bg-bg-surface text-text-muted border border-border-subtle hover:bg-bg-hover hover:text-text-primary',
                        )}
                      >
                        {mode === 'ALL' ? tr('All', '全部') : mode}({count})
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="flex-1 overflow-auto p-3.5 space-y-3">
                {/* Unsaved Draft Indicator Card */}
                {draft && !draft.id && (
                  <div className="rounded-xl border border-dashed border-accent bg-accent-soft p-3.5 text-sm space-y-2 shadow-xs">
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5 flex-wrap">
                        <Badge variant="default" className="font-mono tabular-nums">
                          NEW
                        </Badge>
                        <Badge variant={accessBadgeVariant(draft.access_mode)}>
                          {draft.access_mode}
                        </Badge>
                        <Badge
                          variant={catalogModeBadgeVariant(draft.catalog_mode)}
                          className="font-mono"
                        >
                          {draft.catalog_mode}
                        </Badge>
                      </div>
                      <span className="font-mono text-xs font-medium text-accent">
                        {tr('Unsaved draft', '未保存草稿')}
                      </span>
                    </div>
                    <div className="font-mono text-xs text-text-primary truncate">
                      {draft.role_match || draft.user_match || '*'} →{' '}
                      {draft.service_match || '*'}:{draft.operation_match || '*'} @{' '}
                      {draft.workspace_match || '*'}:{draft.layer_match || '*'}
                    </div>
                  </div>
                )}

                {visibleRules.length === 0 ? (
                  <div className="rounded-xl border border-dashed border-border-default bg-bg-surface/60 px-5 py-10 text-center space-y-3">
                    <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                      <ShieldCheck className="h-6 w-6" />
                    </div>
                    <div className="text-sm font-semibold text-text-primary">
                      {sortedRules.length === 0
                        ? tr('No ACL rules configured', '尚未配置空间权限规则')
                        : tr('No rules match current filter', '当前筛选下无匹配规则')}
                    </div>
                    <p className="text-xs text-text-muted leading-relaxed">
                      {tr(
                        'Create a rule to enable spatial fence clipping, CQL2 row filters, or attribute column masking for specific roles.',
                        '新建规则即可为指定角色启用空间围栏裁剪、CQL2 行级过滤或敏感属性列脱敏。',
                      )}
                    </p>
                    {sortedRules.length === 0 && (
                      <div className="pt-1">
                        <Button
                          size="sm"
                          variant="primary"
                          leftIcon={<Plus className="h-4 w-4" />}
                          onClick={handleCreateRule}
                        >
                          {tr('Create First Rule', '创建第一条规则')}
                        </Button>
                      </div>
                    )}
                  </div>
                ) : (
                  visibleRules.map((rule) => {
                    const realIdx = sortedRules.findIndex((r) => r.id === rule.id);
                    const selected = draft?.id === rule.id;
                    const matchedByTest = testResult?.matched_rule_id === rule.id;
                    const canReorder = ruleModeFilter === 'ALL';

                    return (
                      <div
                        key={rule.id}
                        draggable={canReorder}
                        onDragStart={() => canReorder && setDragIdx(realIdx)}
                        onDragOver={(e) => {
                          if (canReorder) e.preventDefault();
                        }}
                        onDrop={() => {
                          if (canReorder && dragIdx !== null) handleReorder(dragIdx, realIdx);
                          setDragIdx(null);
                        }}
                        onClick={() => selectRule(rule)}
                        className={cn(
                          'group rounded-xl border p-3.5 text-sm transition-all cursor-pointer space-y-2.5',
                          selected
                            ? 'bg-accent-soft border-accent shadow-xs'
                            : matchedByTest
                              ? 'bg-status-ok-soft border-status-ok/60'
                              : 'border-border-subtle bg-bg-surface hover:bg-bg-hover/70 hover:border-border-default',
                          !rule.enabled && 'opacity-60',
                        )}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex items-center gap-1.5 min-w-0 flex-wrap">
                            <GripVertical
                              className={cn(
                                'h-4 w-4 text-text-muted shrink-0',
                                canReorder ? 'cursor-grab' : 'opacity-30',
                              )}
                            />
                            <span
                              className={cn(
                                'inline-flex items-center rounded-md border px-2 py-0.5 font-mono text-xs font-semibold tabular-nums',
                                selected
                                  ? 'border-accent/40 bg-bg-surface/80 text-accent'
                                  : 'border-border-default bg-bg-panel text-text-primary',
                              )}
                              title={tr(`Rule Priority P${rule.priority}`, `规则优先级 P${rule.priority}`)}
                            >
                              {formatRuleRank(realIdx)}
                            </span>
                            <Badge variant={accessBadgeVariant(rule.access_mode)}>
                              {rule.access_mode}
                            </Badge>
                            <Badge
                              variant={catalogModeBadgeVariant(rule.catalog_mode)}
                              className="font-mono"
                            >
                              {rule.catalog_mode}
                            </Badge>
                            {matchedByTest && (
                              <Badge variant="success" dot>
                                {tr('Matched', '命中')}
                              </Badge>
                            )}
                          </div>

                          <div
                            className="flex items-center gap-0.5 shrink-0"
                            onClick={(e) => e.stopPropagation()}
                          >
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              disabled={!canReorder || realIdx <= 0 || reorderMutation.isPending}
                              onClick={() => handleReorder(realIdx, realIdx - 1)}
                              title={tr('Move up (higher priority)', '上移（提高优先级）')}
                            >
                              <ArrowUp className="h-3.5 w-3.5" />
                            </Button>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              disabled={
                                !canReorder ||
                                realIdx >= sortedRules.length - 1 ||
                                reorderMutation.isPending
                              }
                              onClick={() => handleReorder(realIdx, realIdx + 1)}
                              title={tr('Move down (lower priority)', '下移（降低优先级）')}
                            >
                              <ArrowDown className="h-3.5 w-3.5" />
                            </Button>
                          </div>
                        </div>

                        {/* Principal -> Service:Op @ Workspace:Layer */}
                        <div className="rounded-lg bg-bg-panel/80 border border-border-subtle/80 px-2.5 py-1.5 font-mono text-xs text-text-primary truncate">
                          <span className="text-accent font-medium">
                            {rule.role_match || rule.user_match || '*'}
                          </span>
                          <span className="text-text-muted mx-1">→</span>
                          <span>
                            {rule.service_match || '*'}:{rule.operation_match || '*'}
                          </span>
                          <span className="text-text-muted mx-1">@</span>
                          <span className="text-text-secondary">
                            {rule.workspace_match || '*'}:{rule.layer_match || '*'}
                          </span>
                        </div>

                        {rule.description && (
                          <div className="text-xs text-text-muted truncate">
                            {rule.description}
                          </div>
                        )}

                        <div className="flex flex-wrap items-center justify-between gap-1.5">
                          <div className="flex flex-wrap items-center gap-1.5">
                            {!rule.enabled && (
                              <Badge variant="secondary">{tr('Disabled', '已停用')}</Badge>
                            )}
                            {rule.allowed_area_wkt && (
                              <Badge variant="default">
                                <Pentagon className="h-3 w-3" />
                                {tr('Spatial Fence', '空间围栏')}
                              </Badge>
                            )}
                            {rule.cql2_filter && (
                              <Badge variant="info">{tr('CQL2 Row Filter', 'CQL2 行过滤')}</Badge>
                            )}
                            {rule.write_cql2_filter && (
                              <Badge variant="warning">
                                {tr('WFS-T Write Guard', 'WFS-T 写保护')}
                              </Badge>
                            )}
                            {rule.allowed_attributes && rule.allowed_attributes.length > 0 && (
                              <Badge variant="success" className="tabular-nums">
                                {tr(
                                  `${rule.allowed_attributes.length} cols allowlist`,
                                  `${rule.allowed_attributes.length} 列白名单`,
                                )}
                              </Badge>
                            )}
                            {rule.ip_cidr && (
                              <Badge variant="outline" className="font-mono">
                                {rule.ip_cidr}
                              </Badge>
                            )}
                          </div>
                          <span className="font-mono text-xs text-text-subtle tabular-nums">
                            P{rule.priority}
                          </span>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            </aside>
          }
          second={
            /* RIGHT WORKSPACE: RULE BAR + TOP 2-COLUMN (FENCE / CQL2+COLUMNS) + BOTTOM RULE TESTER */
            <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
              {/* Sticky Rule Command Bar */}
              <div className="shrink-0 flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle bg-bg-surface px-5 py-3">
                <div className="flex items-center gap-2.5 flex-wrap min-w-0">
                  {draft ? (
                    <>
                      <span className="inline-flex items-center rounded-md border border-accent/35 bg-accent-soft px-2.5 py-0.5 font-mono text-xs font-semibold text-accent tabular-nums">
                        {draft.id && activeRuleIndex >= 0
                          ? formatRuleRank(activeRuleIndex)
                          : 'NEW'}
                      </span>
                      <span className="text-sm font-semibold text-text-primary truncate">
                        {draft.id
                          ? tr(
                              `Edit Rule (Priority P${draft.priority})`,
                              `规则编辑 (Priority P${draft.priority})`,
                            )
                          : tr(
                              `New ACL Rule (Priority P${draft.priority})`,
                              `新建空间权限规则 (Priority P${draft.priority})`,
                            )}
                      </span>
                      <Badge variant={accessBadgeVariant(draft.access_mode)}>
                        {draft.access_mode}
                      </Badge>
                      <Badge
                        variant={catalogModeBadgeVariant(draft.catalog_mode)}
                        className="font-mono"
                      >
                        {draft.catalog_mode}
                      </Badge>
                      <div className="pl-2 border-l border-border-subtle flex items-center">
                        <Switch
                          checked={draft.enabled}
                          onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                          label={draft.enabled ? tr('Enabled', '已启用') : tr('Disabled', '已停用')}
                        />
                      </div>
                    </>
                  ) : (
                    <span className="text-sm font-medium text-text-muted">
                      {tr(
                        'Select an ACL rule on the left, or click "New ACL Rule" to start configuring.',
                        '请从左侧选择一条空间权限规则，或点击「新建空间权限规则」开始配置',
                      )}
                    </span>
                  )}
                </div>

                {draft && (
                  <div className="flex items-center gap-2 flex-wrap">
                    <Button
                      size="sm"
                      variant={matchersExpanded ? 'subtle' : 'outline'}
                      leftIcon={<SlidersHorizontal className="h-3.5 w-3.5" />}
                      rightIcon={
                        matchersExpanded ? (
                          <ChevronUp className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronDown className="h-3.5 w-3.5" />
                        )
                      }
                      onClick={() => setMatchersExpanded((v) => !v)}
                    >
                      {tr('More Matchers', '更多匹配条件')}
                      {activeAdvancedMatcherCount > 0 ? ` (${activeAdvancedMatcherCount})` : ''}
                    </Button>

                    {draft.id && (
                      <>
                        <Button
                          size="sm"
                          variant="outline"
                          leftIcon={<Copy className="h-3.5 w-3.5" />}
                          onClick={() =>
                            setDraft({
                              ...draft,
                              id: undefined,
                              priority: draft.priority + 5,
                              description: `${draft.description ?? ''} (copy)`.trim(),
                            })
                          }
                        >
                          {tr('Duplicate', '复制')}
                        </Button>
                        <Button
                          size="sm"
                          variant="destructive"
                          loading={deleteRuleMutation.isPending}
                          leftIcon={<Trash2 className="h-3.5 w-3.5" />}
                          onClick={() => draft.id && deleteRuleMutation.mutate(draft.id)}
                        >
                          {tr('Delete', '删除')}
                        </Button>
                      </>
                    )}

                    <Button
                      size="sm"
                      variant="primary"
                      loading={saveRuleMutation.isPending}
                      leftIcon={<Save className="h-4 w-4" />}
                      onClick={() => saveRuleMutation.mutate(draft)}
                    >
                      {tr('Save Rule', '保存规则')}
                    </Button>
                  </div>
                )}
              </div>

              {/* Scrollable Main 3-Zone Studio Body */}
              <div className="@container flex-1 min-h-0 overflow-auto p-5 space-y-5">
                {/* Compact Rule Target & Matcher Configuration Strip */}
                {draft && (
                  <Card className="overflow-hidden">
                    <CardContent className="p-4 space-y-4">
                      <div className="grid grid-cols-2 md:grid-cols-3 @6xl:grid-cols-6 gap-3.5 items-end">
                        <div className="min-w-0">
                          <FieldLabel>{tr('Priority', '优先级 Priority')}</FieldLabel>
                          <Input
                            type="number"
                            className="font-mono tabular-nums"
                            value={draft.priority}
                            onChange={(e) =>
                              setDraft({ ...draft, priority: Number(e.target.value) })
                            }
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Access Policy', '访问策略')}</FieldLabel>
                          <Select
                            value={draft.access_mode}
                            onValueChange={(v) =>
                              setDraft({ ...draft, access_mode: v as AclAccessMode })
                            }
                            options={[
                              { value: 'ALLOW', label: tr('ALLOW · Full access', 'ALLOW · 完全放行') },
                              { value: 'LIMIT', label: tr('LIMIT · Restricted', 'LIMIT · 受限裁剪') },
                              { value: 'DENY', label: tr('DENY · Reject access', 'DENY · 拒绝访问') },
                            ]}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Catalog Mode', '目录可见模式')}</FieldLabel>
                          <Select
                            value={draft.catalog_mode}
                            onValueChange={(v) =>
                              setDraft({ ...draft, catalog_mode: v as CatalogMode })
                            }
                            options={[
                              { value: 'HIDE', label: tr('HIDE · Invisible', 'HIDE · 隐身隐藏') },
                              {
                                value: 'MIXED',
                                label: tr('MIXED · Mixed challenge', 'MIXED · 混合质询'),
                              },
                              {
                                value: 'CHALLENGE',
                                label: tr('CHALLENGE · Auth prompt', 'CHALLENGE · 提示认证'),
                              },
                            ]}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Role Match', '角色匹配 Role')}</FieldLabel>
                          <Input
                            className="font-mono"
                            list="acl-role-suggestions"
                            placeholder={tr('* (any role)', '* (任意角色)')}
                            value={draft.role_match ?? ''}
                            onChange={(e) =>
                              setDraft({ ...draft, role_match: e.target.value || null })
                            }
                          />
                          <datalist id="acl-role-suggestions">
                            {roles.map((r) => (
                              <option key={r.id} value={r.name} />
                            ))}
                            <option value="ROLE_ANONYMOUS" />
                            <option value="ROLE_AUTHENTICATED" />
                          </datalist>
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Workspace', '工作区 Workspace')}</FieldLabel>
                          <Select
                            value={draft.workspace_match || '__any__'}
                            onValueChange={(v) =>
                              setDraft({
                                ...draft,
                                workspace_match: v === '__any__' ? null : v,
                              })
                            }
                            options={[
                              { value: '__any__', label: tr('* (all workspaces)', '* (全部工作区)') },
                              ...workspaces.map((w) => ({ value: w.name, label: w.name })),
                            ]}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Target Layer', '目标图层 Layer')}</FieldLabel>
                          <Input
                            className="font-mono"
                            list="acl-layer-suggestions"
                            placeholder="* (layer / ws:layer)"
                            value={draft.layer_match ?? ''}
                            onChange={(e) =>
                              setDraft({ ...draft, layer_match: e.target.value || null })
                            }
                          />
                          <datalist id="acl-layer-suggestions">
                            {layers.map((l) => (
                              <option key={l.id} value={l.name} />
                            ))}
                          </datalist>
                        </div>
                      </div>

                      {matchersExpanded && (
                        <div className="pt-3.5 border-t border-border-subtle grid grid-cols-1 @md:grid-cols-2 md:grid-cols-3 @6xl:grid-cols-6 gap-3.5 items-end">
                          <div className="min-w-0">
                            <FieldLabel>{tr('User Match', '用户匹配 User')}</FieldLabel>
                            <Input
                              className="font-mono"
                              placeholder={tr('* (exact username)', '* (精确用户名)')}
                              value={draft.user_match ?? ''}
                              onChange={(e) =>
                                setDraft({ ...draft, user_match: e.target.value || null })
                              }
                            />
                          </div>
                          <div className="min-w-0">
                            <FieldLabel>{tr('Client IP / CIDR', '客户端 IP / CIDR')}</FieldLabel>
                            <Input
                              className="font-mono"
                              placeholder="10.0.0.0/8"
                              value={draft.ip_cidr ?? ''}
                              onChange={(e) =>
                                setDraft({ ...draft, ip_cidr: e.target.value || null })
                              }
                            />
                          </div>
                          <div className="min-w-0">
                            <FieldLabel>{tr('OGC Service', 'OGC 服务协议')}</FieldLabel>
                            <Select
                              value={draft.service_match || '__any__'}
                              onValueChange={(v) =>
                                setDraft({
                                  ...draft,
                                  service_match: v === '__any__' ? null : v,
                                })
                              }
                              options={[
                                { value: '__any__', label: tr('* (all services)', '* (全部协议)') },
                                { value: 'WMS', label: 'WMS' },
                                { value: 'WFS', label: 'WFS' },
                                { value: 'WCS', label: 'WCS' },
                                { value: 'WMTS', label: 'WMTS' },
                                { value: 'OGCAPI', label: 'OGCAPI' },
                              ]}
                            />
                          </div>
                          <div className="min-w-0">
                            <FieldLabel>{tr('Operation', '操作 Operation')}</FieldLabel>
                            <Input
                              className="font-mono"
                              placeholder="GetMap / GetFeature"
                              value={draft.operation_match ?? ''}
                              onChange={(e) =>
                                setDraft({ ...draft, operation_match: e.target.value || null })
                              }
                            />
                          </div>
                          <div className="min-w-0 @md:col-span-2">
                            <FieldLabel>{tr('Description', '规则说明 Description')}</FieldLabel>
                            <Input
                              placeholder={tr(
                                'Describe the purpose of this ACL rule...',
                                '说明该空间权限规则的业务用途...',
                              )}
                              value={draft.description ?? ''}
                              onChange={(e) =>
                                setDraft({ ...draft, description: e.target.value })
                              }
                            />
                          </div>
                        </div>
                      )}
                    </CardContent>
                  </Card>
                )}

                {/* ZONE 2: TOP DUAL-COLUMN (LEFT: SPATIAL FENCE DRAWER | RIGHT: CQL2 + COLUMNS) */}
                {draft ? (
                  <div className="grid grid-cols-1 @3xl:grid-cols-12 gap-5 items-stretch">
                    {/* TOP-LEFT CARD: Interactive MapLibre Spatial Fence Card */}
                    <Card className="@3xl:col-span-7 flex flex-col overflow-hidden gs-card-elevated">
                      <CardHeader className="flex-wrap gap-3">
                        <div className="flex items-center gap-2.5 min-w-0 flex-wrap">
                          <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
                            <Pentagon className="h-4 w-4" />
                          </div>
                          <CardTitle className="truncate">
                            {tr('Spatial Fence (AllowedArea)', '空间围栏绘制 (AllowedArea)')}
                          </CardTitle>
                          {draft.allowed_area_wkt ? (
                            <Badge variant="default" dot className="font-mono">
                              {tr(
                                `Active · ${fenceVertices.length} vertices`,
                                `已启用 · ${fenceVertices.length} 顶点`,
                              )}
                            </Badge>
                          ) : (
                            <Badge variant="secondary">{tr('Unrestricted Area', '不限空间范围')}</Badge>
                          )}
                        </div>

                        <div className="flex items-center gap-2.5 flex-wrap">
                          {/* CLIP / INTERSECT Segmented Toggle */}
                          <div
                            className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-panel p-0.5"
                            role="group"
                            aria-label={tr('Spatial fence clip mode', '空间围栏裁剪模式')}
                          >
                            <button
                              type="button"
                              onClick={() => setSpatialMode('CLIP')}
                              className={cn(
                                'inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                                spatialMode === 'CLIP'
                                  ? 'bg-accent-soft text-accent border border-accent/30 shadow-xs'
                                  : 'text-text-muted hover:text-text-primary border border-transparent',
                              )}
                            >
                              <Scissors className="h-3.5 w-3.5" />
                              CLIP
                            </button>
                            <button
                              type="button"
                              onClick={() => setSpatialMode('INTERSECT')}
                              className={cn(
                                'inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                                spatialMode === 'INTERSECT'
                                  ? 'bg-accent-soft text-accent border border-accent/30 shadow-xs'
                                  : 'text-text-muted hover:text-text-primary border border-transparent',
                              )}
                            >
                              <Crosshair className="h-3.5 w-3.5" />
                              INTERSECT
                            </button>
                          </div>

                          {/* CRS Selector */}
                          <div className="w-32">
                            <Select
                              size="sm"
                              aria-label={tr('Spatial fence CRS', '空间围栏坐标系')}
                              value={draft.allowed_area_crs ?? 'EPSG:4326'}
                              onValueChange={(v) => setDraft({ ...draft, allowed_area_crs: v })}
                              options={[
                                { value: 'EPSG:4326', label: 'EPSG:4326' },
                                { value: 'EPSG:4490', label: 'EPSG:4490' },
                                { value: 'EPSG:3857', label: 'EPSG:3857' },
                              ]}
                            />
                          </div>
                        </div>
                      </CardHeader>

                      {/* MapLibre Interactive Canvas with Floating Glass HUDs */}
                      <div className="relative flex-1 min-h-[430px] gs-map-backdrop overflow-hidden">
                        <MapLibreCanvas
                          styleSpec={offlineMapStyle}
                          initialCenter={[116.4, 39.9]}
                          initialZoom={4}
                          onMapReady={(map) => {
                            fenceMapRef.current = map;
                            syncMapOverlay(
                              map,
                              fenceVerticesRef.current,
                              themeRef.current,
                              spatialModeRef.current,
                              selectedVertexIdxRef.current,
                            );

                            map.on('style.load', () => {
                              syncMapOverlay(
                                map,
                                fenceVerticesRef.current,
                                themeRef.current,
                                spatialModeRef.current,
                                selectedVertexIdxRef.current,
                              );
                            });

                            // Vertex dragging in Edit Vertices mode
                            map.on('mousedown', (e) => {
                              if (
                                fenceToolRef.current !== 'edit' ||
                                !map.getLayer(FENCE_VERTEX_LAYER_ID)
                              ) {
                                return;
                              }
                              const hits = map.queryRenderedFeatures(e.point, {
                                layers: [FENCE_VERTEX_LAYER_ID],
                              });
                              const hit = hits[0];
                              const rawIdx = hit?.properties?.vertexIdx;
                              const vIdx = typeof rawIdx === 'number' ? rawIdx : Number(rawIdx);
                              if (hit && Number.isInteger(vIdx) && vIdx >= 0) {
                                e.preventDefault();
                                draggingVertexIdxRef.current = vIdx;
                                setSelectedVertexIdx(vIdx);
                                map.dragPan.disable();
                                map.getCanvas().style.cursor = 'grabbing';
                              }
                            });

                            map.on('mousemove', (e) => {
                              const dragV = draggingVertexIdxRef.current;
                              if (dragV !== null) {
                                const pt: LngLatCoord = [
                                  Number(e.lngLat.lng.toFixed(6)),
                                  Number(e.lngLat.lat.toFixed(6)),
                                ];
                                const next = fenceVerticesRef.current.map((coord, idx) =>
                                  idx === dragV ? pt : coord,
                                );
                                syncVerticesToDraft(next);
                                return;
                              }
                              if (
                                fenceToolRef.current === 'edit' &&
                                map.getLayer(FENCE_VERTEX_LAYER_ID)
                              ) {
                                const hits = map.queryRenderedFeatures(e.point, {
                                  layers: [FENCE_VERTEX_LAYER_ID],
                                });
                                map.getCanvas().style.cursor =
                                  hits.length > 0 ? 'grab' : 'pointer';
                              }
                            });

                            map.on('mouseup', () => {
                              if (draggingVertexIdxRef.current !== null) {
                                draggingVertexIdxRef.current = null;
                                map.dragPan.enable();
                                map.getCanvas().style.cursor =
                                  fenceToolRef.current === 'edit' ? 'grab' : '';
                              }
                            });

                            if (fenceVerticesRef.current.length >= 3) {
                              fitMapToVertices(fenceVerticesRef.current);
                            }
                          }}
                          onMapClick={({ lngLat, point }) => {
                            const pt: LngLatCoord = [
                              Number(lngLat.lng.toFixed(6)),
                              Number(lngLat.lat.toFixed(6)),
                            ];
                            if (fenceToolRef.current === 'draw') {
                              syncVerticesToDraft([...fenceVerticesRef.current, pt]);
                              return;
                            }
                            if (fenceToolRef.current === 'edit') {
                              const map = fenceMapRef.current;
                              if (map && map.getLayer(FENCE_VERTEX_LAYER_ID)) {
                                const queryPt: [number, number] = [point.x, point.y];
                                const hits = map.queryRenderedFeatures(queryPt, {
                                  layers: [FENCE_VERTEX_LAYER_ID],
                                });
                                const hit = hits[0];
                                const rawIdx = hit?.properties?.vertexIdx;
                                const vIdx = typeof rawIdx === 'number' ? rawIdx : Number(rawIdx);
                                if (hit && Number.isInteger(vIdx) && vIdx >= 0) {
                                  setSelectedVertexIdx(vIdx);
                                  return;
                                }
                              }
                              const activeIdx = selectedVertexIdxRef.current;
                              if (activeIdx !== null) {
                                const next = fenceVerticesRef.current.map((coord, idx) =>
                                  idx === activeIdx ? pt : coord,
                                );
                                syncVerticesToDraft(next);
                              }
                            }
                          }}
                          overlayControls={
                            /* Floating Top .gs-glass-hud Drawing Tool Capsule Bar + Contextual Mode Pill */
                            <div className="flex flex-wrap items-center gap-1.5 max-w-full">
                              <div className="gs-glass-hud flex flex-wrap items-center gap-1 rounded-2xl px-1.5 py-1 shadow-md max-w-full">
                                <Button
                                  size="xs"
                                  variant={fenceTool === 'draw' ? 'primary' : 'ghost'}
                                  className="rounded-full"
                                  leftIcon={<Pentagon className="h-3 w-3" />}
                                  onClick={() => {
                                    setSelectedVertexIdx(null);
                                    setFenceTool((prev) => (prev === 'draw' ? 'pan' : 'draw'));
                                  }}
                                >
                                  {fenceTool === 'draw'
                                    ? tr('Drawing · Click to place', '绘制中 · 点击落点')
                                    : tr('Draw Polygon', '绘制多边形')}
                                </Button>

                                <Button
                                  size="xs"
                                  variant={fenceTool === 'edit' ? 'primary' : 'ghost'}
                                  className="rounded-full"
                                  disabled={fenceVertices.length === 0}
                                  leftIcon={<Move className="h-3 w-3" />}
                                  onClick={() =>
                                    setFenceTool((prev) => (prev === 'edit' ? 'pan' : 'edit'))
                                  }
                                >
                                  {tr('Edit Vertices', '编辑顶点')}
                                </Button>

                                <Button
                                  size="xs"
                                  variant="ghost"
                                  className="rounded-full"
                                  disabled={fenceVertices.length === 0}
                                  leftIcon={<Undo2 className="h-3 w-3" />}
                                  onClick={() => {
                                    setSelectedVertexIdx(null);
                                    syncVerticesToDraft(fenceVertices.slice(0, -1));
                                  }}
                                  title={tr('Undo last vertex', '撤销上一个顶点')}
                                >
                                  {tr('Undo', '撤销')}
                                </Button>

                                <Button
                                  size="xs"
                                  variant="ghost"
                                  className="rounded-full"
                                  disabled={fenceVertices.length < 3}
                                  leftIcon={<MapPin className="h-3 w-3" />}
                                  onClick={() => {
                                    setFenceTool('pan');
                                    fitMapToVertices(fenceVertices);
                                  }}
                                  title={tr('Fit to fence bounds', '缩放至围栏范围')}
                                >
                                  {tr('Fit', '居中')}
                                </Button>

                                <div className="h-3.5 w-px bg-border-default mx-0.5" />

                                <Button
                                  size="xs"
                                  variant="ghost"
                                  className="rounded-full text-status-err hover:text-status-err"
                                  disabled={fenceVertices.length === 0 && !draft.allowed_area_wkt}
                                  leftIcon={<Eraser className="h-3 w-3" />}
                                  onClick={() => {
                                    setFenceTool('pan');
                                    setSelectedVertexIdx(null);
                                    syncVerticesToDraft([]);
                                  }}
                                >
                                  {tr('Clear', '清空')}
                                </Button>

                                <Button
                                  size="xs"
                                  variant="subtle"
                                  className="rounded-full"
                                  leftIcon={<Upload className="h-3 w-3" />}
                                  onClick={handleOpenFenceImport}
                                >
                                  {tr('Import WKT/GeoJSON', '导入 WKT/GeoJSON')}
                                </Button>
                              </div>

                              {(fenceTool === 'draw' || (fenceTool === 'edit' && selectedVertex)) && (
                                <div className="gs-glass-hud flex items-center gap-2 rounded-full px-3.5 py-1.5 text-xs shadow-md">
                                  {fenceTool === 'draw' ? (
                                    <>
                                      <span className="h-2 w-2 rounded-full bg-accent animate-pulse" />
                                      <span className="font-medium text-text-primary">
                                        {tr(
                                          `Click map to place vertex #${fenceVertices.length + 1}`,
                                          `点击地图放置第 #${fenceVertices.length + 1} 个顶点`,
                                        )}
                                      </span>
                                    </>
                                  ) : (
                                    selectedVertex &&
                                    selectedVertexIdx !== null && (
                                      <>
                                        <span className="h-2 w-2 rounded-full bg-status-warn" />
                                        <span className="font-mono text-text-primary tabular-nums">
                                          {tr(
                                            `Vertex #${selectedVertexIdx + 1}`,
                                            `顶点 #${selectedVertexIdx + 1}`,
                                          )}{' '}
                                          ({selectedVertex[0]}, {selectedVertex[1]})
                                        </span>
                                        <button
                                          type="button"
                                          onClick={handleDeleteSelectedVertex}
                                          className="ml-1 inline-flex items-center gap-1 rounded-full bg-status-err-soft px-2 py-0.5 text-xs font-medium text-status-err hover:opacity-85 cursor-pointer"
                                        >
                                          <X className="h-3 w-3" />
                                          {tr('Delete Vertex', '删除顶点')}
                                        </button>
                                      </>
                                    )
                                  )}
                                </div>
                              )}
                            </div>
                          }
                        />

                        {/* Floating Bottom Monospace WKT Preview Capsule */}
                        <div className="pointer-events-auto absolute bottom-3 right-3 left-3 sm:left-[136px] z-20 flex justify-end">
                          <div className="gs-glass-hud flex w-full max-w-full items-center gap-2.5 rounded-full px-3.5 py-1.5 shadow-md">
                            <Badge variant="default" className="font-mono shrink-0">
                              {spatialMode}
                            </Badge>
                            <span className="font-mono text-xs text-text-muted shrink-0">
                              {draft.allowed_area_crs ?? 'EPSG:4326'}
                            </span>
                            <code
                              className="flex-1 min-w-0 truncate font-mono text-xs text-text-primary"
                              title={
                                draft.allowed_area_wkt ??
                                tr('No spatial fence WKT defined', '未定义空间围栏 WKT')
                              }
                            >
                              {draft.allowed_area_wkt ??
                                tr(
                                  'No spatial fence — click "Draw Polygon" or pick a preset below',
                                  '未设置空间围栏 — 点击「绘制多边形」或在下方选择快捷预设',
                                )}
                            </code>
                            <div className="flex items-center gap-1 shrink-0">
                              {draft.allowed_area_wkt && (
                                <CopyInlineButton
                                  value={draft.allowed_area_wkt}
                                  size="icon-sm"
                                  label="WKT"
                                />
                              )}
                              <Button
                                size="xs"
                                variant="ghost"
                                className="rounded-full"
                                leftIcon={<FileCode2 className="h-3.5 w-3.5" />}
                                onClick={handleOpenFenceImport}
                              >
                                WKT / GeoJSON
                              </Button>
                            </div>
                          </div>
                        </div>
                      </div>

                      {/* Quick Region Presets Footer Strip */}
                      <div className="shrink-0 flex flex-wrap items-center justify-between gap-2.5 border-t border-border-subtle bg-bg-panel/80 px-4 py-3">
                        <span className="text-xs font-medium text-text-muted">
                          {tr('Quick Presets:', '快捷示范围栏：')}
                        </span>
                        <div className="flex flex-wrap items-center gap-2">
                          {PRESET_FENCES.map((preset) => (
                            <Button
                              key={preset.labelEn}
                              size="xs"
                              variant="outline"
                              className="rounded-full"
                              onClick={() => {
                                setFenceTool('pan');
                                setSelectedVertexIdx(null);
                                syncVerticesToDraft(preset.ring);
                                fitMapToVertices(preset.ring);
                              }}
                            >
                              {tr(preset.labelEn, preset.labelZh)}
                            </Button>
                          ))}
                        </div>
                      </div>
                    </Card>

                    {/* TOP-RIGHT STACK: CQL2 Row Filter Card + Attribute Columns Visibility Grid */}
                    <div className="@3xl:col-span-5 flex flex-col gap-5 min-w-0">
                      {/* CQL2 Row-Level Filter Card */}
                      <Card className="flex flex-col gs-card-elevated">
                        <CardHeader className="flex-wrap gap-2.5">
                          <div className="flex items-center gap-2.5 min-w-0">
                            <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-status-info-soft text-status-info">
                              <Filter className="h-4 w-4" />
                            </div>
                            <CardTitle>{tr('CQL2 Row-Level Filter', 'CQL2 行级过滤表达式')}</CardTitle>
                          </div>

                          <div className="flex items-center gap-1.5 shrink-0">
                            <div className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                              <button
                                type="button"
                                onClick={() => setCqlTab('read')}
                                className={cn(
                                  'whitespace-nowrap rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                                  cqlTab === 'read'
                                    ? 'bg-bg-surface text-text-primary shadow-xs'
                                    : 'text-text-muted hover:text-text-primary',
                                )}
                              >
                                {tr('Read Filter', '读过滤')}
                                {draft.cql2_filter ? ' •' : ''}
                              </button>
                              <button
                                type="button"
                                onClick={() => setCqlTab('write')}
                                className={cn(
                                  'whitespace-nowrap rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                                  cqlTab === 'write'
                                    ? 'bg-bg-surface text-text-primary shadow-xs'
                                    : 'text-text-muted hover:text-text-primary',
                                )}
                              >
                                {tr('WFS-T Write Guard', 'WFS-T 写护栏')}
                                {draft.write_cql2_filter ? ' •' : ''}
                              </button>
                            </div>
                          </div>
                        </CardHeader>

                        <CardContent className="p-4 space-y-3">
                          <div className="gs-code-surface rounded-lg overflow-hidden border border-border-subtle">
                            {cqlTab === 'read' ? (
                              <MonacoCodeEditor
                                language="cql2"
                                height={128}
                                value={draft.cql2_filter ?? ''}
                                onChange={(val) =>
                                  setDraft({ ...draft, cql2_filter: val || null })
                                }
                                className="border-0 rounded-none"
                              />
                            ) : (
                              <MonacoCodeEditor
                                language="cql2"
                                height={128}
                                value={draft.write_cql2_filter ?? ''}
                                onChange={(val) =>
                                  setDraft({ ...draft, write_cql2_filter: val || null })
                                }
                                className="border-0 rounded-none"
                              />
                            )}
                          </div>

                          {/* Quick CQL2 Snippet Chips */}
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <div className="flex flex-wrap items-center gap-1.5">
                              {CQL2_SNIPPETS.map((snippet) => (
                                <button
                                  key={snippet.labelEn}
                                  type="button"
                                  onClick={() =>
                                    cqlTab === 'read'
                                      ? setDraft({ ...draft, cql2_filter: snippet.expr })
                                      : setDraft({ ...draft, write_cql2_filter: snippet.expr })
                                  }
                                  className="rounded-full border border-border-subtle bg-bg-panel px-2.5 py-1 text-xs font-medium text-text-secondary hover:border-accent/40 hover:bg-accent-soft hover:text-accent transition-colors cursor-pointer"
                                  title={snippet.expr}
                                >
                                  + {tr(snippet.labelEn, snippet.labelZh)}
                                </button>
                              ))}
                            </div>
                            {(cqlTab === 'read' ? draft.cql2_filter : draft.write_cql2_filter) && (
                              <Button
                                size="xs"
                                variant="ghost"
                                className="text-text-muted"
                                onClick={() =>
                                  cqlTab === 'read'
                                    ? setDraft({ ...draft, cql2_filter: null })
                                    : setDraft({ ...draft, write_cql2_filter: null })
                                }
                              >
                                {tr('Clear', '清空')}
                              </Button>
                            )}
                          </div>

                          <p className="text-xs text-text-muted leading-relaxed">
                            {cqlTab === 'read'
                              ? tr(
                                  'Automatically pushed down to WMS, WFS, WCS, WMTS, MVT, GetFeatureInfo, and OGC API queries.',
                                  '自动下推至 WMS、WFS、WCS、WMTS、MVT、GetFeatureInfo 与 OGC API 查询管线。',
                                )
                              : tr(
                                  'Only features matching this CQL2 predicate can execute WFS-T Insert / Update / Delete writes.',
                                  '仅允许满足该 CQL2 条件的要素执行 WFS-T Insert / Update / Delete 写入操作。',
                                )}
                          </p>
                        </CardContent>
                      </Card>

                      {/* Attribute Columns Visibility & Masking Capsule Grid Card */}
                      <Card className="flex-1 flex flex-col gs-card-elevated">
                        <CardHeader className="flex-wrap gap-2.5">
                          <div className="flex items-center gap-2.5 min-w-0">
                            <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-status-ok-soft text-status-ok">
                              <Columns3 className="h-4 w-4" />
                            </div>
                            <CardTitle>
                              {tr('Attribute Visibility & Masking', '属性列可见性与脱敏控制')}
                            </CardTitle>
                          </div>

                          {/* Whitelist vs Blacklist/Masking Mode Toggle */}
                          <div className="inline-flex shrink-0 items-center rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                            <button
                              type="button"
                              onClick={() => setColumnFilterMode('whitelist')}
                              className={cn(
                                'whitespace-nowrap inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                                columnFilterMode === 'whitelist'
                                  ? 'bg-status-ok-soft text-status-ok border border-status-ok/30'
                                  : 'text-text-muted hover:text-text-primary border border-transparent',
                              )}
                            >
                              <Eye className="h-3.5 w-3.5 shrink-0" />
                              {tr('Allowlist', '白名单')}
                            </button>
                            <button
                              type="button"
                              onClick={() => setColumnFilterMode('blacklist')}
                              className={cn(
                                'whitespace-nowrap inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                                columnFilterMode === 'blacklist'
                                  ? 'bg-status-err-soft text-status-err border border-status-err/30'
                                  : 'text-text-muted hover:text-text-primary border border-transparent',
                              )}
                            >
                              <EyeOff className="h-3.5 w-3.5 shrink-0" />
                              {tr('Mask Blocklist', '脱敏黑名单')}
                            </button>
                          </div>
                        </CardHeader>

                        <CardContent className="p-4 flex-1 flex flex-col gap-3.5">
                          {/* Column Status Summary & Reset */}
                          <div className="flex items-center justify-between gap-2 flex-wrap">
                            <div className="flex items-center gap-2 flex-wrap">
                              {draft.allowed_attributes && draft.allowed_attributes.length > 0 ? (
                                <>
                                  <Badge variant="success" className="tabular-nums">
                                    <Check className="h-3.5 w-3.5" />
                                    {tr(`${allowedColCount} Allowed`, `允许 ${allowedColCount} 列`)}
                                  </Badge>
                                  <Badge variant="destructive" className="tabular-nums">
                                    <X className="h-3.5 w-3.5" />
                                    {tr(`${blockedColCount} Masked`, `屏蔽 ${blockedColCount} 列`)}
                                  </Badge>
                                </>
                              ) : (
                                <Badge variant="success" dot>
                                  {tr(
                                    'All columns visible (none masked)',
                                    '全部属性列可见（无脱敏屏蔽）',
                                  )}
                                </Badge>
                              )}
                            </div>

                            {draft.allowed_attributes && draft.allowed_attributes.length > 0 && (
                              <Button
                                size="xs"
                                variant="ghost"
                                onClick={() => setDraft({ ...draft, allowed_attributes: null })}
                              >
                                {tr('Show All Columns', '恢复全列可见')}
                              </Button>
                            )}
                          </div>

                          {/* Add Custom Column Input */}
                          <div className="flex items-center gap-2">
                            <div className="flex-1 min-w-0">
                              <Input
                                className="font-mono"
                                placeholder={
                                  columnFilterMode === 'whitelist'
                                    ? tr(
                                        'Enter allowed column (e.g. geom, name)',
                                        '输入允许列名 (如 geom, name)',
                                      )
                                    : tr(
                                        'Enter masked column (e.g. owner_phone)',
                                        '输入屏蔽列名 (如 owner_phone)',
                                      )
                                }
                                value={customAttrInput}
                                onChange={(e) => setCustomAttrInput(e.target.value)}
                                onKeyDown={(e) => {
                                  if (e.key === 'Enter' && customAttrInput.trim()) {
                                    e.preventDefault();
                                    handleAddCustomColumn();
                                  }
                                }}
                              />
                            </div>
                            <Button
                              size="md"
                              className="shrink-0"
                              variant={columnFilterMode === 'whitelist' ? 'secondary' : 'outline'}
                              onClick={handleAddCustomColumn}
                              disabled={!customAttrInput.trim()}
                            >
                              {columnFilterMode === 'whitelist'
                                ? tr('Add Allowed', '添加允许列')
                                : tr('Mask Column', '屏蔽该列')}
                            </Button>
                          </div>

                          {/* Schema Source Indicator */}
                          {matchedLayerObj && discoveredFields.length > 0 && (
                            <div className="text-xs text-text-muted">
                              {tr('Schema from ', '已从图层 ')}
                              <code className="font-mono text-text-primary">
                                {matchedLayerObj.qualified_name}
                              </code>{' '}
                              {tr(
                                `— ${discoveredFields.length} fields detected (click pills to allow/mask):`,
                                `自动探测 ${discoveredFields.length} 个字段（点击胶囊切换可见/屏蔽）：`,
                              )}
                            </div>
                          )}

                          {/* Clickable Column Visibility Capsule Grid */}
                          {allKnownColumns.length > 0 ? (
                            <div className="flex flex-wrap gap-2 rounded-xl border border-border-subtle bg-bg-panel/70 p-3">
                              {allKnownColumns.map((col) => {
                                const allowed = isColumnAllowed(col);
                                return (
                                  <button
                                    key={col}
                                    type="button"
                                    onClick={() => handleToggleColumn(col)}
                                    title={
                                      allowed
                                        ? tr(
                                            `Currently allowing ${col}; click to mask`,
                                            `当前允许返回 ${col}，点击切换为屏蔽/脱敏`,
                                          )
                                        : tr(
                                            `Currently masking ${col}; click to allow`,
                                            `当前屏蔽脱敏 ${col}，点击恢复允许`,
                                          )
                                    }
                                    className="cursor-pointer rounded-full focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60 transition-transform active:scale-[0.97]"
                                  >
                                    <Badge
                                      variant={allowed ? 'success' : 'destructive'}
                                      className="font-mono px-3 py-1 text-xs"
                                    >
                                      {allowed ? (
                                        <Check className="h-3.5 w-3.5 shrink-0" />
                                      ) : (
                                        <X className="h-3.5 w-3.5 shrink-0" />
                                      )}
                                      <span>{col}</span>
                                    </Badge>
                                  </button>
                                );
                              })}
                            </div>
                          ) : (
                            <div className="flex-1 flex flex-col items-center justify-center rounded-xl border border-dashed border-border-default bg-bg-panel/40 p-6 text-center gap-3">
                              <div className="text-xs text-text-muted leading-relaxed max-w-xs">
                                {tr(
                                  'Specify a target layer to auto-load its schema fields, or add columns manually / load a sample template.',
                                  '指定目标图层后将自动加载属性字段，也可手动添加或载入常用字段模板进行列级管控。',
                                )}
                              </div>
                              <Button
                                size="sm"
                                variant="outline"
                                onClick={() => setCustomTrackedColumns(COMMON_SCHEMA_TEMPLATE)}
                              >
                                {tr('Load Sample Schema Template', '载入常用空间字段模板')}
                              </Button>
                            </div>
                          )}
                        </CardContent>
                      </Card>
                    </div>
                  </div>
                ) : (
                  <Card className="p-12 text-center space-y-4 gs-card-elevated">
                    <div className="mx-auto flex h-16 w-16 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                      <ShieldCheck className="h-8 w-8" />
                    </div>
                    <div className="text-lg font-semibold text-text-primary">
                      {tr('Configure GeoFence Spatial ACL Rules', '开始配置 GeoFence 空间权限规则')}
                    </div>
                    <p className="text-sm text-text-muted max-w-lg mx-auto leading-relaxed">
                      {tr(
                        'Select any rule in the left chain to edit its spatial fence, CQL2 row filter, and attribute allowlist, or create a new rule below.',
                        '在左侧规则链中点击任意规则即可编辑其空间围栏裁剪范围、CQL2 行级过滤与属性列脱敏白名单，或点击下方按钮立即新建一条规则。',
                      )}
                    </p>
                    <div className="pt-2">
                      <Button
                        size="lg"
                        variant="primary"
                        leftIcon={<Plus className="h-4 w-4" />}
                        onClick={handleCreateRule}
                      >
                        {tr('New ACL Rule', '新建空间权限规则')}
                      </Button>
                    </div>
                  </Card>
                )}

                {/* ZONE 3: BOTTOM FULL-WIDTH LIVE ACL RULE TESTER */}
                <div ref={testerSectionRef}>
                  <Card className="gs-card-elevated border-border-default overflow-hidden">
                    <CardHeader className="flex-wrap gap-3 bg-bg-panel/50">
                      <div className="flex items-center gap-2.5 min-w-0 flex-wrap">
                        <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
                          <FlaskConical className="h-4 w-4" />
                        </div>
                        <CardTitle>
                          {tr('Live ACL Rule Simulator', '实时权限判定模拟器 (ACL Rule Tester)')}
                        </CardTitle>
                        <Badge variant="outline" className="font-mono">
                          POST /api/v1/security/acl/test
                        </Badge>
                      </div>

                      <div className="flex items-center gap-2.5">
                        {draft && (
                          <Button
                            size="sm"
                            variant="outline"
                            onClick={handleSyncTesterFromDraft}
                          >
                            {tr('Sync Active Rule', '同步当前规则参数')}
                          </Button>
                        )}
                        <Button
                          size="sm"
                          variant="primary"
                          loading={testAclMutation.isPending}
                          leftIcon={<Play className="h-4 w-4" />}
                          onClick={() => testAclMutation.mutate()}
                        >
                          {tr('Run Simulation', '执行权限判定')}
                        </Button>
                      </div>
                    </CardHeader>

                    <CardContent className="p-5 space-y-4">
                      {/* Compact Single-Row Aligned Input Parameters */}
                      <div className="grid grid-cols-2 @xl:grid-cols-4 @4xl:grid-cols-7 gap-3.5 items-end">
                        <div className="min-w-0">
                          <FieldLabel>{tr('Username', '用户 Username')}</FieldLabel>
                          <Input
                            className="font-mono"
                            value={testUser}
                            onChange={(e) => setTestUser(e.target.value)}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Roles', '角色 Roles')}</FieldLabel>
                          <Input
                            className="font-mono"
                            placeholder="ROLE_USER,..."
                            value={testRoles}
                            onChange={(e) => setTestRoles(e.target.value)}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Client IP', '客户端 IP')}</FieldLabel>
                          <Input
                            className="font-mono"
                            value={testIp}
                            onChange={(e) => setTestIp(e.target.value)}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Service', '协议 Service')}</FieldLabel>
                          <Select
                            value={testService}
                            onValueChange={setTestService}
                            options={[
                              { value: 'WMS', label: 'WMS' },
                              { value: 'WFS', label: 'WFS' },
                              { value: 'WCS', label: 'WCS' },
                              { value: 'WMTS', label: 'WMTS' },
                              { value: 'OGCAPI', label: 'OGCAPI' },
                            ]}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Operation', '操作 Operation')}</FieldLabel>
                          <Input
                            className="font-mono"
                            value={testOp}
                            onChange={(e) => setTestOp(e.target.value)}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Workspace', '工作区 Workspace')}</FieldLabel>
                          <Input
                            className="font-mono"
                            placeholder={tr('(optional)', '(可选)')}
                            value={testWs}
                            onChange={(e) => setTestWs(e.target.value)}
                          />
                        </div>
                        <div className="min-w-0">
                          <FieldLabel>{tr('Target Layer', '目标图层 Layer')}</FieldLabel>
                          <Input
                            className="font-mono"
                            list="acl-layer-suggestions"
                            placeholder="e.g. cities"
                            value={testLayer}
                            onChange={(e) => setTestLayer(e.target.value)}
                          />
                        </div>
                      </div>

                      {/* Semantic Highlight Result Strip */}
                      {testResult ? (
                        <div
                          className={cn(
                            'rounded-xl border p-4 space-y-4 transition-colors',
                            testResultToneClass,
                          )}
                        >
                          {/* Top Summary Highlight Bar */}
                          <div className="flex flex-wrap items-center justify-between gap-3">
                            <div className="flex flex-wrap items-center gap-2.5">
                              <Badge
                                variant={accessBadgeVariant(testResult.decision)}
                                dot
                                className="font-mono text-xs px-3 py-1"
                              >
                                DECISION: {testResult.decision}
                              </Badge>
                              <Badge
                                variant={catalogModeBadgeVariant(testResult.catalog_mode)}
                                className="font-mono"
                              >
                                Catalog: {testResult.catalog_mode}
                              </Badge>
                              <span className="text-sm font-medium text-text-primary">
                                {testResult.reason}
                              </span>
                            </div>

                            <div className="flex items-center gap-2 shrink-0">
                              {testLatencyMs !== null && (
                                <Badge
                                  variant="outline"
                                  className="font-mono tabular-nums bg-bg-surface/80"
                                >
                                  <Clock className="h-3.5 w-3.5 text-accent" />
                                  {testLatencyMs} ms
                                </Badge>
                              )}
                              {testResult.matched_rule_id && matchedTestRule && (
                                <Button
                                  size="sm"
                                  variant="secondary"
                                  onClick={() => selectRule(matchedTestRule)}
                                >
                                  {tr(
                                    `Jump to Rule (${formatRuleRank(matchedTestRuleIdx)})`,
                                    `定位命中规则 (${formatRuleRank(matchedTestRuleIdx)})`,
                                  )}
                                </Button>
                              )}
                            </div>
                          </div>

                          {/* Structured 4-Column Decision Breakdown */}
                          <div className="grid grid-cols-1 @md:grid-cols-2 @4xl:grid-cols-4 gap-3.5 text-sm">
                            <div className="rounded-xl border border-border-subtle bg-bg-surface/85 px-4 py-3">
                              <div className="text-xs font-medium text-text-muted">
                                {tr('Matched Rule', '命中规则')}
                              </div>
                              <div className="mt-1 font-mono font-semibold text-text-primary truncate">
                                {matchedTestRule
                                  ? `${formatRuleRank(matchedTestRuleIdx)} · P${matchedTestRule.priority} (${matchedTestRule.id.slice(0, 8)}…)`
                                  : testResult.matched_rule_id
                                    ? `${testResult.matched_rule_id.slice(0, 12)}…`
                                    : tr('Default Fallback Policy', '默认兜底策略')}
                              </div>
                            </div>

                            <div className="rounded-xl border border-border-subtle bg-bg-surface/85 px-4 py-3">
                              <div className="text-xs font-medium text-text-muted">
                                {tr('Feature & Spatial Filter', '要素与空间过滤')}
                              </div>
                              <div className="mt-1 font-medium text-text-primary truncate">
                                {testFeatureFilterSummary}
                              </div>
                            </div>

                            <div className="rounded-xl border border-border-subtle bg-bg-surface/85 px-4 py-3">
                              <div className="text-xs font-medium text-text-muted">
                                {tr('Column Masking', '列屏蔽情况')}
                              </div>
                              <div className="mt-1 font-medium text-text-primary truncate">
                                {testColumnMaskSummary}
                              </div>
                            </div>

                            <div className="rounded-xl border border-border-subtle bg-bg-surface/85 px-4 py-3">
                              <div className="text-xs font-medium text-text-muted">
                                {tr('Evaluation Latency', '判定耗时')}
                              </div>
                              <div className="mt-1 font-mono font-semibold text-text-primary tabular-nums">
                                {testLatencyMs !== null ? `${testLatencyMs} ms` : '—'}
                              </div>
                            </div>
                          </div>

                          {/* Detailed Injected Artifacts (CQL2 / Attributes / Spatial WKT) */}
                          {(testResult.effective_cql2_filter ||
                            (testResult.effective_attributes &&
                              testResult.effective_attributes.length > 0) ||
                            testResult.effective_area_wkt) && (
                            <div className="grid grid-cols-1 @3xl:grid-cols-3 gap-3.5 text-sm">
                              {testResult.effective_cql2_filter && (
                                <div className="rounded-xl border border-border-subtle bg-bg-surface/90 p-3.5 space-y-2">
                                  <div className="text-xs font-medium text-text-muted">
                                    {tr('Injected CQL2 Filter', '注入的 CQL2 过滤条件')}
                                  </div>
                                  <pre className="gs-code-surface rounded-lg p-2.5 font-mono text-xs text-accent whitespace-pre-wrap break-all">
                                    {testResult.effective_cql2_filter}
                                  </pre>
                                </div>
                              )}

                              {testResult.effective_attributes &&
                                testResult.effective_attributes.length > 0 && (
                                  <div className="rounded-xl border border-border-subtle bg-bg-surface/90 p-3.5 space-y-2">
                                    <div className="text-xs font-medium text-text-muted">
                                      {tr(
                                        'Effective Column Visibility (✓ Allowed / ✕ Masked)',
                                        '生效列可见性（✓ 放行 / ✕ 屏蔽）',
                                      )}
                                    </div>
                                    <div className="flex flex-wrap gap-1.5">
                                      {testResult.effective_attributes.map((attr) => (
                                        <Badge
                                          key={attr}
                                          variant="success"
                                          className="font-mono"
                                        >
                                          <Check className="h-3 w-3" />
                                          {attr}
                                        </Badge>
                                      ))}
                                      {testedLayerFields
                                        .filter(
                                          (f) =>
                                            !testResult.effective_attributes?.includes(f),
                                        )
                                        .map((blocked) => (
                                          <Badge
                                            key={blocked}
                                            variant="destructive"
                                            className="font-mono"
                                          >
                                            <X className="h-3 w-3" />
                                            {blocked}
                                          </Badge>
                                        ))}
                                    </div>
                                  </div>
                                )}

                              {testResult.effective_area_wkt && (
                                <div className="rounded-xl border border-border-subtle bg-bg-surface/90 p-3.5 space-y-2">
                                  <div className="text-xs font-medium text-text-muted">
                                    {tr('Effective Spatial Fence (WKT)', '生效空间围栏几何 (WKT)')}
                                  </div>
                                  <pre className="gs-code-surface rounded-lg p-2.5 font-mono text-xs text-text-primary whitespace-pre-wrap break-all max-h-28 overflow-auto">
                                    {testResult.effective_area_wkt}
                                  </pre>
                                </div>
                              )}
                            </div>
                          )}
                        </div>
                      ) : (
                        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-dashed border-border-default bg-bg-panel/60 px-4 py-3.5 text-sm text-text-muted">
                          <span>
                            {tr(
                              'Fill in the simulated request context above and click "Run Simulation" to test matched rules, row/spatial filter injection, column masking, and latency.',
                              '填写上方模拟请求上下文，点击「执行权限判定」即可实时演练命中规则、行级/空间过滤注入、属性列屏蔽与评估耗时。',
                            )}
                          </span>
                          <Badge variant="outline" className="font-mono">
                            {tr('Idle', '待执行')}
                          </Badge>
                        </div>
                      )}
                    </CardContent>
                  </Card>
                </div>
              </div>
            </div>
          }
        />
      </div>

      {/* Bidirectional WKT <-> GeoJSON Fence Import & Editor Dialog */}
      <Dialog open={fenceDialogOpen} onOpenChange={setFenceDialogOpen}>
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <FileCode2 className="h-4 w-4 text-accent" />
              {tr(
                'Import / Edit Spatial Fence (WKT ↔ GeoJSON Sync)',
                '导入 / 编辑空间围栏几何 (WKT ↔ GeoJSON 双向同步)',
              )}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'Paste a standard WKT Polygon or GeoJSON Polygon/Feature to sync polygon vertices and rule AllowedArea.',
                '粘贴标准 WKT Polygon 或 GeoJSON Polygon/Feature，确认后将同步更新地图多边形顶点与规则 AllowedArea。',
              )}
            </DialogDescription>
          </DialogHeader>

          <DialogBody className="space-y-4">
            <div className="flex items-center justify-between gap-2 flex-wrap">
              <div className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                <button
                  type="button"
                  onClick={() => setFenceFormatTab('wkt')}
                  className={cn(
                    'rounded-md px-3 py-1.5 text-xs font-medium transition-colors cursor-pointer',
                    fenceFormatTab === 'wkt'
                      ? 'bg-bg-surface text-text-primary shadow-xs'
                      : 'text-text-muted hover:text-text-primary',
                  )}
                >
                  AllowedArea WKT
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setFenceFormatTab('geojson');
                    if (!fenceGeoJsonDraft && fenceVertices.length >= 3) {
                      setFenceGeoJsonDraft(ringToPolygonGeoJson(fenceVertices));
                    }
                  }}
                  className={cn(
                    'rounded-md px-3 py-1.5 text-xs font-medium transition-colors cursor-pointer',
                    fenceFormatTab === 'geojson'
                      ? 'bg-bg-surface text-text-primary shadow-xs'
                      : 'text-text-muted hover:text-text-primary',
                  )}
                >
                  GeoJSON Polygon
                </button>
              </div>

              <div className="flex items-center gap-2">
                {fenceWktDraft && (
                  <CopyInlineButton value={fenceWktDraft} label={tr('Copy WKT', '复制 WKT')} />
                )}
                {fenceGeoJsonDraft && (
                  <CopyInlineButton
                    value={fenceGeoJsonDraft}
                    label={tr('Copy GeoJSON', '复制 GeoJSON')}
                  />
                )}
              </div>
            </div>

            {fenceFormatTab === 'wkt' ? (
              <Textarea
                className="font-mono text-xs min-h-[148px] gs-code-surface"
                placeholder="POLYGON ((115.7 39.5, 117.1 39.5, 117.1 40.6, 115.7 40.6, 115.7 39.5))"
                value={fenceWktDraft}
                onChange={(e) => setFenceWktDraft(e.target.value)}
              />
            ) : (
              <Textarea
                className="font-mono text-xs min-h-[148px] gs-code-surface"
                placeholder='{"type":"Polygon","coordinates":[[[115.7,39.5],[117.1,39.5],[117.1,40.6],[115.7,40.6],[115.7,39.5]]]}'
                value={fenceGeoJsonDraft}
                onChange={(e) => setFenceGeoJsonDraft(e.target.value)}
              />
            )}

            <div className="flex flex-wrap items-center gap-2 pt-1">
              <span className="text-xs text-text-muted">
                {tr('Fill Preset:', '快速填充预设：')}
              </span>
              {PRESET_FENCES.map((preset) => (
                <Button
                  key={preset.labelEn}
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    const wkt = ringToPolygonWkt(preset.ring);
                    const gj = ringToPolygonGeoJson(preset.ring);
                    setFenceWktDraft(wkt);
                    setFenceGeoJsonDraft(gj);
                  }}
                >
                  {tr(preset.labelEn, preset.labelZh)}
                </Button>
              ))}
            </div>
          </DialogBody>

          <DialogFooter>
            <Button variant="ghost" size="md" onClick={() => setFenceDialogOpen(false)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button variant="primary" size="md" onClick={handleApplyFenceText}>
              {tr('Apply & Sync to Map', '应用到地图并同步')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
