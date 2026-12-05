import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { GeoJSONSource, Map as MapLibreMap } from 'maplibre-gl';
import {
  ArrowDown,
  ArrowUp,
  Check,
  Columns3,
  Copy,
  Eraser,
  Filter,
  FlaskConical,
  GripVertical,
  MapPin,
  Pentagon,
  Play,
  Plus,
  Save,
  ShieldCheck,
  Trash2,
  Undo2,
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
} from '@/components/ui';
import { MonacoCodeEditor } from '@/components/editor';
import { MapLibreCanvas, createOfflineBaseStyle } from '@/components/map';
import { useWorkbenchStore } from '@/store/workbenchStore';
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

const PRESET_FENCES: Array<{ label: string; ring: LngLatCoord[] }> = [
  {
    label: 'Beijing Metro',
    ring: [
      [115.7, 39.5],
      [117.1, 39.5],
      [117.1, 40.6],
      [115.7, 40.6],
    ],
  },
  {
    label: 'Yangtze Delta',
    ring: [
      [118.4, 29.8],
      [122.2, 29.8],
      [122.2, 32.6],
      [118.4, 32.6],
    ],
  },
  {
    label: 'Pearl River Delta',
    ring: [
      [112.5, 21.8],
      [115.0, 21.8],
      [115.0, 23.8],
      [112.5, 23.8],
    ],
  },
  {
    label: 'China Extent',
    ring: [
      [73.5, 18.0],
      [135.1, 18.0],
      [135.1, 53.6],
      [73.5, 53.6],
    ],
  },
];

const CQL2_SNIPPETS = [
  "classification = 'PUBLIC'",
  "region_code IN ('BJ', 'SH', 'GD')",
  'population >= 100000 AND status IS NOT NULL',
  "T_AFTER(updated_at, TIMESTAMP('2025-01-01T00:00:00Z'))",
];

type RuleDraft = Omit<AclRule, 'id'> & { id?: string };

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

function accessBadgeVariant(mode: AclAccessMode) {
  return mode === 'ALLOW' ? 'success' : mode === 'DENY' ? 'destructive' : 'warning';
}

export function AclStudioPage() {
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const theme = useWorkbenchStore((s) => s.theme);

  const [rightTab, setRightTab] = useState('matchers');
  const [draft, setDraft] = useState<RuleDraft | null>(null);
  const [dragIdx, setDragIdx] = useState<number | null>(null);
  const [customAttrInput, setCustomAttrInput] = useState('');

  // Interactive Polygon Fence Drawer state
  const [drawingMode, setDrawingMode] = useState(false);
  const [fenceVertices, setFenceVertices] = useState<LngLatCoord[]>([]);
  const [fenceFormatTab, setFenceFormatTab] = useState<'wkt' | 'geojson'>('wkt');
  const [fenceGeoJsonDraft, setFenceGeoJsonDraft] = useState('');
  const fenceMapRef = useRef<MapLibreMap | null>(null);
  const drawingModeRef = useRef(drawingMode);
  drawingModeRef.current = drawingMode;
  const fenceVerticesRef = useRef(fenceVertices);
  fenceVerticesRef.current = fenceVertices;

  // Live ACL Rule Tester state
  const [testUser, setTestUser] = useState('field_analyst');
  const [testRoles, setTestRoles] = useState('ROLE_USER');
  const [testIp, setTestIp] = useState('10.10.0.42');
  const [testService, setTestService] = useState('WFS');
  const [testOp, setTestOp] = useState('GetFeature');
  const [testWs, setTestWs] = useState('');
  const [testLayer, setTestLayer] = useState('');
  const [testResult, setTestResult] = useState<AclTestResult | null>(null);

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

  // Select first rule initially when loaded
  useEffect(() => {
    if (!draft && sortedRules[0]) {
      selectRule(sortedRules[0]);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sortedRules.length]);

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

  const selectRule = (rule: AclRule) => {
    setDraft({
      ...rule,
      allowed_attributes: rule.allowed_attributes ? [...rule.allowed_attributes] : null,
    });
    const parsedRing = rule.allowed_area_wkt ? parsePolygonWktToRing(rule.allowed_area_wkt) ?? [] : [];
    setFenceVertices(parsedRing);
    setFenceGeoJsonDraft(parsedRing.length >= 3 ? ringToPolygonGeoJson(parsedRing) : '');
    setDrawingMode(false);
  };

  const syncVerticesToDraft = useCallback((nextVertices: LngLatCoord[]) => {
    setFenceVertices(nextVertices);
    const wkt = nextVertices.length >= 3 ? ringToPolygonWkt(nextVertices) : null;
    const geojson = nextVertices.length >= 3 ? ringToPolygonGeoJson(nextVertices) : '';
    setFenceGeoJsonDraft(geojson);
    setDraft((prev) => (prev ? { ...prev, allowed_area_wkt: wkt } : prev));
  }, []);

  // Push GeoJSON fence data into MapLibre layers whenever vertices or map change
  const syncMapOverlay = useCallback((map: MapLibreMap | null, vertices: LngLatCoord[]) => {
    if (!map || !map.isStyleLoaded()) return;

    const polyFeatures =
      vertices.length >= 3
        ? [
            {
              type: 'Feature' as const,
              properties: {},
              geometry: {
                type: 'Polygon' as const,
                coordinates: [[...vertices, vertices[0]!]],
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
        properties: { index: idx + 1 },
        geometry: {
          type: 'Point' as const,
          coordinates: coord,
        },
      })),
    };

    const existingPoly = map.getSource(FENCE_SOURCE_ID) as GeoJSONSource | undefined;
    if (existingPoly) {
      existingPoly.setData(polyCollection);
    } else {
      map.addSource(FENCE_SOURCE_ID, { type: 'geojson', data: polyCollection });
      map.addLayer({
        id: FENCE_FILL_LAYER_ID,
        type: 'fill',
        source: FENCE_SOURCE_ID,
        paint: {
          'fill-color': '#38bdf8',
          'fill-opacity': 0.24,
        },
      });
      map.addLayer({
        id: FENCE_LINE_LAYER_ID,
        type: 'line',
        source: FENCE_SOURCE_ID,
        paint: {
          'line-color': '#38bdf8',
          'line-width': 2.5,
        },
      });
    }

    const existingVerts = map.getSource(FENCE_VERTEX_SOURCE_ID) as GeoJSONSource | undefined;
    if (existingVerts) {
      existingVerts.setData(vertexCollection);
    } else {
      map.addSource(FENCE_VERTEX_SOURCE_ID, { type: 'geojson', data: vertexCollection });
      map.addLayer({
        id: FENCE_VERTEX_LAYER_ID,
        type: 'circle',
        source: FENCE_VERTEX_SOURCE_ID,
        paint: {
          'circle-radius': 5,
          'circle-color': '#f59e0b',
          'circle-stroke-color': '#0d1117',
          'circle-stroke-width': 1.5,
        },
      });
    }
  }, []);

  useEffect(() => {
    syncMapOverlay(fenceMapRef.current, fenceVertices);
  }, [fenceVertices, syncMapOverlay]);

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
      toast.success('ACL rule saved', `Priority #${saved.priority} (${saved.access_mode})`);
      invalidateRules();
      selectRule(saved);
    },
  });

  const deleteRuleMutation = useMutation({
    mutationFn: (id: string) => apiClient.security.deleteAclRule(id),
    onSuccess: () => {
      toast.success('ACL rule deleted');
      invalidateRules();
      setDraft(null);
    },
  });

  const reorderMutation = useMutation({
    mutationFn: (orderedIds: string[]) => apiClient.security.reorderAclRules(orderedIds),
    onSuccess: () => {
      toast.success('ACL rule priority order updated');
      invalidateRules();
    },
  });

  const testAclMutation = useMutation({
    mutationFn: () =>
      apiClient.security.testAcl({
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
      }),
    onSuccess: (res) => setTestResult(res),
  });

  const handleReorder = (fromIdx: number, toIdx: number) => {
    if (fromIdx === toIdx || toIdx < 0 || toIdx >= sortedRules.length) return;
    const next = [...sortedRules];
    const [moved] = next.splice(fromIdx, 1);
    if (!moved) return;
    next.splice(toIdx, 0, moved);
    reorderMutation.mutate(next.map((r) => r.id));
  };

  const fitMapToVertices = (vertices: LngLatCoord[]) => {
    const map = fenceMapRef.current;
    if (!map || vertices.length === 0) return;
    const xs = vertices.map((v) => v[0]);
    const ys = vertices.map((v) => v[1]);
    map.fitBounds(
      [
        [Math.min(...xs), Math.min(...ys)],
        [Math.max(...xs), Math.max(...ys)],
      ],
      { padding: 48, maxZoom: 12, duration: 350 },
    );
  };

  const handleCreateRule = () => {
    const nextPriority =
      sortedRules.length > 0 ? Math.max(...sortedRules.map((r) => r.priority)) + 10 : 10;
    setDraft(createBlankRule(nextPriority));
    setFenceVertices([]);
    setFenceGeoJsonDraft('');
    setRightTab('matchers');
  };

  const toggleAllowedAttribute = (attr: string) => {
    if (!draft) return;
    const cur = draft.allowed_attributes ?? [];
    const next = cur.includes(attr) ? cur.filter((a) => a !== attr) : [...cur, attr];
    setDraft({ ...draft, allowed_attributes: next.length > 0 ? next : null });
  };

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Spatial ACL Studio (GeoFence-Grade)"
        subtitle="Priority-ordered access control with CQL2 row filters, attribute whitelists, interactive MapLibre polygon fences, and live decision simulation."
        icon={<ShieldCheck className="h-4 w-4" />}
        badge={<Badge variant="secondary">{sortedRules.length} rules</Badge>}
        actions={
          <>
            <RefreshButton loading={rulesQuery.isFetching} onClick={invalidateRules} />
            <Button
              size="sm"
              variant="outline"
              leftIcon={<FlaskConical className="h-3.5 w-3.5" />}
              onClick={() => setRightTab('tester')}
            >
              Rule Tester
            </Button>
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={handleCreateRule}
            >
              New ACL Rule
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          defaultSize={380}
          minSize={280}
          maxSize={560}
          first={
            <div className="flex h-full flex-col border-r border-border-subtle bg-bg-panel/40">
              <div className="flex items-center justify-between border-b border-border-subtle px-3 py-2 text-[11px] text-text-muted">
                <span>First-match priority order (drag or use arrows)</span>
                <Badge variant="outline">Top = Highest</Badge>
              </div>

              <div className="flex-1 overflow-auto p-2 space-y-1.5">
                {sortedRules.length === 0 ? (
                  <div className="p-8 text-center text-xs text-text-muted">
                    No ACL rules defined yet. Create a rule to control access, row filtering, or spatial clipping.
                  </div>
                ) : (
                  sortedRules.map((rule, idx) => {
                    const selected = draft?.id === rule.id;
                    const matchedByTest = testResult?.matched_rule_id === rule.id;
                    return (
                      <div
                        key={rule.id}
                        draggable
                        onDragStart={() => setDragIdx(idx)}
                        onDragOver={(e) => e.preventDefault()}
                        onDrop={() => {
                          if (dragIdx !== null) handleReorder(dragIdx, idx);
                          setDragIdx(null);
                        }}
                        onClick={() => selectRule(rule)}
                        className={cn(
                          'rounded-md border p-2.5 text-xs transition-colors cursor-pointer space-y-1.5',
                          selected
                            ? 'border-accent bg-accent-soft/45'
                            : matchedByTest
                              ? 'border-status-ok bg-status-ok/10'
                              : 'border-border-subtle bg-bg-surface hover:bg-bg-hover/60',
                          !rule.enabled && 'opacity-60',
                        )}
                      >
                        <div className="flex items-center justify-between gap-1.5">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <GripVertical className="h-3.5 w-3.5 text-text-muted cursor-grab shrink-0" />
                            <Badge variant="outline" className="font-mono text-[10px]">
                              #{rule.priority}
                            </Badge>
                            <Badge variant={accessBadgeVariant(rule.access_mode)}>
                              {rule.access_mode}
                            </Badge>
                            <Badge variant="secondary" className="text-[10px]">
                              {rule.catalog_mode}
                            </Badge>
                            {matchedByTest && (
                              <Badge variant="success" dot className="text-[10px]">
                                MATCHED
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
                              disabled={idx === 0 || reorderMutation.isPending}
                              onClick={() => handleReorder(idx, idx - 1)}
                              title="Move higher priority"
                            >
                              <ArrowUp className="h-3 w-3" />
                            </Button>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              disabled={idx === sortedRules.length - 1 || reorderMutation.isPending}
                              onClick={() => handleReorder(idx, idx + 1)}
                              title="Move lower priority"
                            >
                              <ArrowDown className="h-3 w-3" />
                            </Button>
                          </div>
                        </div>

                        <div className="font-mono text-[11px] text-text-primary truncate">
                          {rule.role_match || rule.user_match || '*'} →{' '}
                          {rule.service_match || '*'}:{rule.operation_match || '*'} on{' '}
                          {rule.workspace_match || '*'}:{rule.layer_match || '*'}
                        </div>

                        {rule.description && (
                          <div className="text-[11px] text-text-muted truncate">{rule.description}</div>
                        )}

                        <div className="flex flex-wrap items-center gap-1">
                          {rule.ip_cidr && (
                            <Badge variant="outline" className="font-mono text-[9px] py-0">
                              IP {rule.ip_cidr}
                            </Badge>
                          )}
                          {rule.cql2_filter && (
                            <Badge variant="info" className="text-[9px] py-0">
                              CQL2
                            </Badge>
                          )}
                          {rule.allowed_attributes && rule.allowed_attributes.length > 0 && (
                            <Badge variant="info" className="text-[9px] py-0">
                              {rule.allowed_attributes.length} cols
                            </Badge>
                          )}
                          {rule.allowed_area_wkt && (
                            <Badge variant="default" className="text-[9px] py-0">
                              Polygon Fence
                            </Badge>
                          )}
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            </div>
          }
          second={
            <div className="flex h-full flex-col overflow-hidden">
              {/* Editor Toolbar */}
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-semibold text-text-primary">
                    {draft
                      ? draft.id
                        ? `Editing Rule #${draft.priority}`
                        : `New Rule (Priority #${draft.priority})`
                      : 'ACL Rule Tester'}
                  </span>
                  {draft && (
                    <Badge variant={accessBadgeVariant(draft.access_mode)}>{draft.access_mode}</Badge>
                  )}
                </div>
                {draft && (
                  <div className="flex items-center gap-1.5">
                    {draft.id && (
                      <>
                        <Button
                          size="xs"
                          variant="outline"
                          leftIcon={<Copy className="h-3 w-3" />}
                          onClick={() =>
                            setDraft({
                              ...draft,
                              id: undefined,
                              priority: draft.priority + 5,
                              description: `${draft.description ?? ''} (copy)`.trim(),
                            })
                          }
                        >
                          Duplicate
                        </Button>
                        <Button
                          size="xs"
                          variant="destructive"
                          loading={deleteRuleMutation.isPending}
                          leftIcon={<Trash2 className="h-3 w-3" />}
                          onClick={() => draft.id && deleteRuleMutation.mutate(draft.id)}
                        >
                          Delete
                        </Button>
                      </>
                    )}
                    <Button
                      size="sm"
                      variant="primary"
                      loading={saveRuleMutation.isPending}
                      leftIcon={<Save className="h-3.5 w-3.5" />}
                      onClick={() => saveRuleMutation.mutate(draft)}
                    >
                      Save Rule
                    </Button>
                  </div>
                )}
              </div>

              <Tabs
                value={rightTab}
                onValueChange={setRightTab}
                className="flex flex-1 flex-col overflow-hidden"
              >
                <TabsList className="shrink-0">
                  <TabsTrigger value="matchers" disabled={!draft}>
                    <ShieldCheck className="h-3.5 w-3.5" />
                    Matchers &amp; Access
                  </TabsTrigger>
                  <TabsTrigger value="filters" disabled={!draft}>
                    <Filter className="h-3.5 w-3.5" />
                    CQL2 &amp; Columns
                  </TabsTrigger>
                  <TabsTrigger value="fence" disabled={!draft}>
                    <Pentagon className="h-3.5 w-3.5" />
                    Spatial Fence (AllowedArea)
                    {draft?.allowed_area_wkt && <Badge variant="default" className="text-[9px] py-0">ON</Badge>}
                  </TabsTrigger>
                  <TabsTrigger value="tester">
                    <FlaskConical className="h-3.5 w-3.5" />
                    Live ACL Tester
                  </TabsTrigger>
                </TabsList>

                {/* TAB 1: Matchers & Access */}
                {draft && (
                  <TabsContent value="matchers" className="flex-1 overflow-auto p-4 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Decision &amp; Priority</CardTitle>
                        <Switch
                          checked={draft.enabled}
                          onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                          label="Rule Enabled"
                        />
                      </CardHeader>
                      <CardContent className="space-y-3">
                        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                          <div>
                            <FieldLabel>Priority (lower = evaluated first)</FieldLabel>
                            <Input
                              type="number"
                              value={draft.priority}
                              onChange={(e) => setDraft({ ...draft, priority: Number(e.target.value) })}
                            />
                          </div>
                          <div>
                            <FieldLabel>Access Mode</FieldLabel>
                            <Select
                              value={draft.access_mode}
                              onValueChange={(v) =>
                                setDraft({ ...draft, access_mode: v as AclAccessMode })
                              }
                              options={[
                                { value: 'ALLOW', label: 'ALLOW (Full Access)' },
                                { value: 'LIMIT', label: 'LIMIT (Row / Column / Spatial Clip)' },
                                { value: 'DENY', label: 'DENY (Reject Access)' },
                              ]}
                            />
                          </div>
                          <div>
                            <FieldLabel>Catalog Visibility Mode</FieldLabel>
                            <Select
                              value={draft.catalog_mode}
                              onValueChange={(v) =>
                                setDraft({ ...draft, catalog_mode: v as CatalogMode })
                              }
                              options={[
                                { value: 'HIDE', label: 'HIDE (Omit from Capabilities)' },
                                { value: 'MIXED', label: 'MIXED (Hide in Caps, Challenge Direct)' },
                                { value: 'CHALLENGE', label: 'CHALLENGE (Advertise, Prompt Auth)' },
                              ]}
                            />
                          </div>
                        </div>
                        <div>
                          <FieldLabel>Description</FieldLabel>
                          <Input
                            placeholder="Explain business purpose of this ACL rule..."
                            value={draft.description ?? ''}
                            onChange={(e) => setDraft({ ...draft, description: e.target.value })}
                          />
                        </div>
                      </CardContent>
                    </Card>

                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Principal, Network &amp; Target Matchers</CardTitle>
                        <span className="text-[11px] text-text-muted">Leave blank to match any (*)</span>
                      </CardHeader>
                      <CardContent className="grid grid-cols-1 md:grid-cols-3 gap-3">
                        <div>
                          <FieldLabel>Role Matcher</FieldLabel>
                          <Input
                            className="font-mono"
                            list="acl-role-suggestions"
                            placeholder="* (or ROLE_USER)"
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
                        <div>
                          <FieldLabel>User Matcher</FieldLabel>
                          <Input
                            className="font-mono"
                            placeholder="* (or exact username)"
                            value={draft.user_match ?? ''}
                            onChange={(e) =>
                              setDraft({ ...draft, user_match: e.target.value || null })
                            }
                          />
                        </div>
                        <div>
                          <FieldLabel>Client IP / CIDR</FieldLabel>
                          <Input
                            className="font-mono"
                            placeholder="e.g. 10.0.0.0/8 or 192.168.1.0/24"
                            value={draft.ip_cidr ?? ''}
                            onChange={(e) =>
                              setDraft({ ...draft, ip_cidr: e.target.value || null })
                            }
                          />
                        </div>
                        <div>
                          <FieldLabel>OGC Service</FieldLabel>
                          <Select
                            value={draft.service_match ?? '__any__'}
                            onValueChange={(v) =>
                              setDraft({ ...draft, service_match: v === '__any__' ? null : v })
                            }
                            options={[
                              { value: '__any__', label: '* (All Services)' },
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
                            className="font-mono"
                            placeholder="e.g. GetMap, GetFeature, Transaction"
                            value={draft.operation_match ?? ''}
                            onChange={(e) =>
                              setDraft({ ...draft, operation_match: e.target.value || null })
                            }
                          />
                        </div>
                        <div>
                          <FieldLabel>Workspace</FieldLabel>
                          <Select
                            value={draft.workspace_match ?? '__any__'}
                            onValueChange={(v) =>
                              setDraft({ ...draft, workspace_match: v === '__any__' ? null : v })
                            }
                            options={[
                              { value: '__any__', label: '* (All Workspaces)' },
                              ...workspaces.map((w) => ({ value: w.name, label: w.name })),
                            ]}
                          />
                        </div>
                        <div className="md:col-span-3">
                          <FieldLabel>Layer Matcher</FieldLabel>
                          <Input
                            className="font-mono"
                            list="acl-layer-suggestions"
                            placeholder="* (or layer name / ws:layer)"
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
                      </CardContent>
                    </Card>
                  </TabsContent>
                )}

                {/* TAB 2: CQL2 Row Filters (Monaco) & Allowed Attributes Chips */}
                {draft && (
                  <TabsContent value="filters" className="flex-1 overflow-auto p-4 space-y-4">
                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Row-Level CQL2 Read Filter (ACL-07)</CardTitle>
                        <div className="flex flex-wrap items-center gap-1">
                          {CQL2_SNIPPETS.map((sn, i) => (
                            <Button
                              key={i}
                              size="xs"
                              variant="ghost"
                              onClick={() => setDraft({ ...draft, cql2_filter: sn })}
                            >
                              Snippet {i + 1}
                            </Button>
                          ))}
                        </div>
                      </CardHeader>
                      <CardContent className="space-y-2">
                        <MonacoCodeEditor
                          language="cql2"
                          height={130}
                          value={draft.cql2_filter ?? ''}
                          onChange={(val) => setDraft({ ...draft, cql2_filter: val || null })}
                        />
                        <p className="text-[11px] text-text-muted">
                          Automatically injected across WMS, WFS, WCS, WMTS, MVT, GetFeatureInfo, and OGC API queries.
                        </p>
                      </CardContent>
                    </Card>

                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="text-xs">Row-Level CQL2 Write Filter (WFS-T Guard)</CardTitle>
                      </CardHeader>
                      <CardContent>
                        <MonacoCodeEditor
                          language="cql2"
                          height={100}
                          value={draft.write_cql2_filter ?? ''}
                          onChange={(val) =>
                            setDraft({ ...draft, write_cql2_filter: val || null })
                          }
                        />
                      </CardContent>
                    </Card>

                    <Card>
                      <CardHeader className="py-2.5">
                        <CardTitle className="flex items-center gap-1.5 text-xs">
                          <Columns3 className="h-3.5 w-3.5 text-accent" />
                          Allowed Attributes Whitelist (ACL-08)
                        </CardTitle>
                        <Badge variant="outline">
                          {draft.allowed_attributes && draft.allowed_attributes.length > 0
                            ? `${draft.allowed_attributes.length} restricted column(s)`
                            : 'All columns allowed'}
                        </Badge>
                      </CardHeader>
                      <CardContent className="space-y-3">
                        <div className="flex items-center gap-2">
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="Add attribute column name (e.g. geom, name, status)..."
                            value={customAttrInput}
                            onChange={(e) => setCustomAttrInput(e.target.value)}
                            onKeyDown={(e) => {
                              if (e.key === 'Enter' && customAttrInput.trim()) {
                                e.preventDefault();
                                toggleAllowedAttribute(customAttrInput.trim());
                                setCustomAttrInput('');
                              }
                            }}
                          />
                          <Button
                            size="sm"
                            variant="secondary"
                            onClick={() => {
                              if (customAttrInput.trim()) {
                                toggleAllowedAttribute(customAttrInput.trim());
                                setCustomAttrInput('');
                              }
                            }}
                          >
                            Add Column
                          </Button>
                          {draft.allowed_attributes && draft.allowed_attributes.length > 0 && (
                            <Button
                              size="sm"
                              variant="ghost"
                              onClick={() => setDraft({ ...draft, allowed_attributes: null })}
                            >
                              Allow All
                            </Button>
                          )}
                        </div>

                        {discoveredFields.length > 0 && (
                          <div className="space-y-1.5">
                            <div className="text-[11px] text-text-muted">
                              Detected columns from matched layer{' '}
                              <code className="font-mono text-text-secondary">
                                {matchedLayerObj?.qualified_name}
                              </code>
                              :
                            </div>
                            <div className="flex flex-wrap gap-1.5">
                              {discoveredFields.map((col) => {
                                const selected = (draft.allowed_attributes ?? []).includes(col);
                                return (
                                  <button
                                    key={col}
                                    type="button"
                                    onClick={() => toggleAllowedAttribute(col)}
                                    className={cn(
                                      'inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 font-mono text-[11px] cursor-pointer transition-colors',
                                      selected
                                        ? 'border-accent bg-accent-soft text-accent font-semibold'
                                        : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                                    )}
                                  >
                                    {selected && <Check className="h-2.5 w-2.5" />}
                                    {col}
                                  </button>
                                );
                              })}
                            </div>
                          </div>
                        )}

                        {draft.allowed_attributes && draft.allowed_attributes.length > 0 && (
                          <div className="flex flex-wrap gap-1.5 rounded border border-border-subtle bg-bg-panel/40 p-2.5">
                            {draft.allowed_attributes.map((attr) => (
                              <Badge key={attr} variant="default" className="font-mono gap-1">
                                {attr}
                                <button
                                  type="button"
                                  onClick={() => toggleAllowedAttribute(attr)}
                                  className="hover:text-status-err cursor-pointer"
                                >
                                  ×
                                </button>
                              </Badge>
                            ))}
                          </div>
                        )}
                      </CardContent>
                    </Card>
                  </TabsContent>
                )}

                {/* TAB 3: Interactive MapLibre Polygon Fence Drawer (AllowedArea WKT/GeoJSON) */}
                {draft && (
                  <TabsContent value="fence" className="flex-1 flex flex-col overflow-hidden p-3 gap-3">
                    {/* Fence Toolbar */}
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border-subtle bg-bg-surface px-3 py-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Button
                          size="xs"
                          variant={drawingMode ? 'primary' : 'secondary'}
                          leftIcon={<Pentagon className="h-3.5 w-3.5" />}
                          onClick={() => setDrawingMode((v) => !v)}
                        >
                          {drawingMode ? 'Drawing Active (Click Map)' : 'Draw Polygon Fence'}
                        </Button>
                        <Button
                          size="xs"
                          variant="outline"
                          disabled={fenceVertices.length === 0}
                          leftIcon={<Undo2 className="h-3 w-3" />}
                          onClick={() => syncVerticesToDraft(fenceVertices.slice(0, -1))}
                        >
                          Undo Vertex
                        </Button>
                        <Button
                          size="xs"
                          variant="outline"
                          disabled={fenceVertices.length < 3}
                          leftIcon={<MapPin className="h-3 w-3" />}
                          onClick={() => {
                            setDrawingMode(false);
                            fitMapToVertices(fenceVertices);
                          }}
                        >
                          Fit Fence ({fenceVertices.length} pts)
                        </Button>
                        <Button
                          size="xs"
                          variant="ghost"
                          className="text-status-err"
                          disabled={fenceVertices.length === 0 && !draft.allowed_area_wkt}
                          leftIcon={<Eraser className="h-3 w-3" />}
                          onClick={() => {
                            setDrawingMode(false);
                            syncVerticesToDraft([]);
                          }}
                        >
                          Clear
                        </Button>
                      </div>

                      <div className="flex items-center gap-2">
                        <div className="w-32">
                          <Select
                            size="sm"
                            value={draft.allowed_area_crs ?? 'EPSG:4326'}
                            onValueChange={(v) => setDraft({ ...draft, allowed_area_crs: v })}
                            options={[
                              { value: 'EPSG:4326', label: 'EPSG:4326' },
                              { value: 'EPSG:4490', label: 'EPSG:4490' },
                              { value: 'EPSG:3857', label: 'EPSG:3857' },
                            ]}
                          />
                        </div>
                        <div className="hidden xl:flex items-center gap-1">
                          {PRESET_FENCES.map((p) => (
                            <Button
                              key={p.label}
                              size="xs"
                              variant="ghost"
                              onClick={() => {
                                syncVerticesToDraft(p.ring);
                                fitMapToVertices(p.ring);
                              }}
                            >
                              {p.label}
                            </Button>
                          ))}
                        </div>
                      </div>
                    </div>

                    {/* Interactive Offline MapLibre Polygon Canvas */}
                    <div className="relative flex-1 min-h-[240px] rounded-md border border-border-default overflow-hidden">
                      <MapLibreCanvas
                        styleSpec={offlineMapStyle}
                        initialCenter={[116.4, 39.9]}
                        initialZoom={4}
                        onMapReady={(map) => {
                          fenceMapRef.current = map;
                          syncMapOverlay(map, fenceVerticesRef.current);
                          map.on('style.load', () => {
                            syncMapOverlay(map, fenceVerticesRef.current);
                          });
                          if (fenceVerticesRef.current.length >= 3) {
                            fitMapToVertices(fenceVerticesRef.current);
                          }
                        }}
                        onMapClick={({ lngLat }) => {
                          if (!drawingModeRef.current) return;
                          const pt: LngLatCoord = [
                            Number(lngLat.lng.toFixed(6)),
                            Number(lngLat.lat.toFixed(6)),
                          ];
                          syncVerticesToDraft([...fenceVerticesRef.current, pt]);
                        }}
                        overlayControls={
                          drawingMode ? (
                            <Badge variant="default" dot>
                              Click canvas to place vertex #{fenceVertices.length + 1}
                            </Badge>
                          ) : undefined
                        }
                      />
                    </div>

                    {/* Bi-directional WKT / GeoJSON Panel */}
                    <div className="shrink-0 rounded-md border border-border-subtle bg-bg-surface p-3 space-y-2">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-1">
                          <Button
                            size="xs"
                            variant={fenceFormatTab === 'wkt' ? 'primary' : 'ghost'}
                            onClick={() => setFenceFormatTab('wkt')}
                          >
                            AllowedArea WKT
                          </Button>
                          <Button
                            size="xs"
                            variant={fenceFormatTab === 'geojson' ? 'primary' : 'ghost'}
                            onClick={() => {
                              setFenceFormatTab('geojson');
                              if (!fenceGeoJsonDraft && fenceVertices.length >= 3) {
                                setFenceGeoJsonDraft(ringToPolygonGeoJson(fenceVertices));
                              }
                            }}
                          >
                            GeoJSON Polygon
                          </Button>
                        </div>
                        <div className="flex items-center gap-1.5">
                          <Button
                            size="xs"
                            variant="secondary"
                            onClick={() => {
                              if (fenceFormatTab === 'wkt') {
                                const parsed = parsePolygonWktToRing(draft.allowed_area_wkt ?? '');
                                if (!parsed) {
                                  toast.error('Invalid WKT', 'Expected POLYGON ((x1 y1, x2 y2, x3 y3, x1 y1))');
                                  return;
                                }
                                syncVerticesToDraft(parsed);
                                fitMapToVertices(parsed);
                                toast.success('WKT fence rendered on map', `${parsed.length} vertices`);
                              } else {
                                const parsed = parsePolygonGeoJsonToRing(fenceGeoJsonDraft);
                                if (!parsed) {
                                  toast.error('Invalid GeoJSON', 'Expected Polygon or Feature with Polygon geometry');
                                  return;
                                }
                                syncVerticesToDraft(parsed);
                                fitMapToVertices(parsed);
                                toast.success('GeoJSON fence synced to WKT & map', `${parsed.length} vertices`);
                              }
                            }}
                          >
                            Apply to Map
                          </Button>
                          {draft.allowed_area_wkt && (
                            <CopyInlineButton value={draft.allowed_area_wkt} label="Copy WKT" />
                          )}
                        </div>
                      </div>

                      {fenceFormatTab === 'wkt' ? (
                        <Textarea
                          className="font-mono text-[11px] min-h-[68px]"
                          placeholder="POLYGON ((115.7 39.5, 117.1 39.5, 117.1 40.6, 115.7 40.6, 115.7 39.5))"
                          value={draft.allowed_area_wkt ?? ''}
                          onChange={(e) =>
                            setDraft({ ...draft, allowed_area_wkt: e.target.value || null })
                          }
                        />
                      ) : (
                        <Textarea
                          className="font-mono text-[11px] min-h-[68px]"
                          placeholder='{"type":"Polygon","coordinates":[[[115.7,39.5],[117.1,39.5],[117.1,40.6],[115.7,40.6],[115.7,39.5]]]}'
                          value={fenceGeoJsonDraft}
                          onChange={(e) => setFenceGeoJsonDraft(e.target.value)}
                        />
                      )}
                    </div>
                  </TabsContent>
                )}

                {/* TAB 4: Live ACL Rule Tester */}
                <TabsContent value="tester" className="flex-1 overflow-auto p-4 space-y-4">
                  <Card>
                    <CardHeader className="py-2.5">
                      <CardTitle className="flex items-center gap-1.5 text-xs">
                        <FlaskConical className="h-3.5 w-3.5 text-accent" />
                        Live Spatial ACL Decision Simulator (/api/v1/security/acl/test)
                      </CardTitle>
                    </CardHeader>
                    <CardContent className="space-y-3">
                      <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                        <div>
                          <FieldLabel>Username</FieldLabel>
                          <Input
                            inputSize="sm"
                            value={testUser}
                            onChange={(e) => setTestUser(e.target.value)}
                          />
                        </div>
                        <div>
                          <FieldLabel>Roles (comma-separated)</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={testRoles}
                            onChange={(e) => setTestRoles(e.target.value)}
                          />
                        </div>
                        <div>
                          <FieldLabel>Client IP</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={testIp}
                            onChange={(e) => setTestIp(e.target.value)}
                          />
                        </div>
                        <div>
                          <FieldLabel>Service</FieldLabel>
                          <Select
                            size="sm"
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
                        <div>
                          <FieldLabel>Operation</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={testOp}
                            onChange={(e) => setTestOp(e.target.value)}
                          />
                        </div>
                        <div>
                          <FieldLabel>Workspace</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="(optional)"
                            value={testWs}
                            onChange={(e) => setTestWs(e.target.value)}
                          />
                        </div>
                        <div className="md:col-span-3">
                          <FieldLabel>Target Layer</FieldLabel>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="e.g. cities"
                            value={testLayer}
                            onChange={(e) => setTestLayer(e.target.value)}
                          />
                        </div>
                      </div>

                      <Button
                        variant="primary"
                        loading={testAclMutation.isPending}
                        leftIcon={<Play className="h-3.5 w-3.5" />}
                        onClick={() => testAclMutation.mutate()}
                      >
                        Run ACL Evaluation
                      </Button>
                    </CardContent>
                  </Card>

                  {testResult && (
                    <Card
                      className={cn(
                        'border-2',
                        testResult.decision === 'ALLOW'
                          ? 'border-status-ok/50'
                          : testResult.decision === 'DENY'
                            ? 'border-status-err/50'
                            : 'border-status-warn/50',
                      )}
                    >
                      <CardHeader className="py-2.5">
                        <div className="flex items-center gap-2">
                          <Badge variant={accessBadgeVariant(testResult.decision)} className="text-xs px-2">
                            DECISION: {testResult.decision}
                          </Badge>
                          <Badge variant="outline">Catalog Mode: {testResult.catalog_mode}</Badge>
                        </div>
                        {testResult.matched_rule_id && (
                          <Button
                            size="xs"
                            variant="subtle"
                            onClick={() => {
                              const hit = sortedRules.find((r) => r.id === testResult.matched_rule_id);
                              if (hit) {
                                selectRule(hit);
                                setRightTab('matchers');
                              }
                            }}
                          >
                            Jump to Matched Rule ({testResult.matched_rule_id.slice(0, 8)}…)
                          </Button>
                        )}
                      </CardHeader>
                      <CardContent className="space-y-3 text-xs">
                        <div>
                          <div className="text-[11px] font-medium uppercase text-text-muted">
                            Matched Rule Explanation
                          </div>
                          <div className="mt-1 text-text-primary">{testResult.reason}</div>
                        </div>

                        {testResult.effective_cql2_filter && (
                          <div>
                            <div className="text-[11px] font-medium uppercase text-text-muted">
                              Injected CQL2 Filter
                            </div>
                            <pre className="mt-1 rounded bg-bg-input p-2 font-mono text-[11px] text-accent">
                              {testResult.effective_cql2_filter}
                            </pre>
                          </div>
                        )}

                        {testResult.effective_attributes && testResult.effective_attributes.length > 0 && (
                          <div>
                            <div className="text-[11px] font-medium uppercase text-text-muted mb-1">
                              Visible Columns Whitelist
                            </div>
                            <div className="flex flex-wrap gap-1">
                              {testResult.effective_attributes.map((a) => (
                                <Badge key={a} variant="secondary" className="font-mono">
                                  {a}
                                </Badge>
                              ))}
                            </div>
                          </div>
                        )}

                        {testResult.effective_area_wkt && (
                          <div>
                            <div className="text-[11px] font-medium uppercase text-text-muted">
                              Spatial Clip / Mask Geometry (WKT)
                            </div>
                            <pre className="mt-1 rounded bg-bg-input p-2 font-mono text-[11px] break-all whitespace-pre-wrap">
                              {testResult.effective_area_wkt}
                            </pre>
                          </div>
                        )}
                      </CardContent>
                    </Card>
                  )}
                </TabsContent>
              </Tabs>
            </div>
          }
        />
      </div>
    </div>
  );
}
