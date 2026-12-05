import React, { Suspense, useCallback, useEffect, useMemo, useState } from 'react';
import { useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowRightLeft,
  CheckCircle2,
  Code2,
  Copy,
  FileWarning,
  History,
  Layers,
  Maximize2,
  Minus,
  Palette,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  Server,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  Wand2,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type CreateStyleRequest,
  type StyleConversionReport,
  type StyleDiagnostic,
  type StyleFormat,
  type StyleVersion,
} from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import { MapLibreCanvas } from '@/components/map';
import {
  Badge,
  Button,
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
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  cn,
} from '@/components/ui';
import {
  COLOR_RAMPS,
  DEFAULT_VISUAL_STYLE,
  buildFallbackConversionReport,
  buildThematicClasses,
  generateMapLibreStyleJson,
  generateSldXml,
  parseVisualHintsFromContent,
  type ClassificationMethod,
  type DashPreset,
  type MarkShape,
  type RasterColorMapType,
  type SymbolizerKind,
  type ThematicClassRule,
  type VisualStyleConfig,
} from './styleEngine';
import { formatRelativeTime, normalizeBoundingBoxTuple, useStudioTr } from './studioUtils';

const LazyMonacoCodeEditor = React.lazy(() =>
  import('@/components/editor/MonacoCodeEditor').then((m) => ({ default: m.MonacoCodeEditor })),
);

const SCALE_STOPS = [
  0, 1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 5_000_000,
  10_000_000, 50_000_000, 100_000_000,
] as const;

function scaleToStopIndex(val: number): number {
  let closest = 0;
  let minDiff = Infinity;
  SCALE_STOPS.forEach((s, idx) => {
    const diff = Math.abs(s - val);
    if (diff < minDiff) {
      minDiff = diff;
      closest = idx;
    }
  });
  return closest;
}

function quickLocalDiagnostics(content: string, format: StyleFormat): StyleDiagnostic[] {
  if (!content.trim()) {
    return [{ severity: 'warning', message: 'Style content is empty.', line: 1, column: 1 }];
  }
  if (format === 'MAPLIBRE_JSON') {
    try {
      const parsed = JSON.parse(content) as Record<string, unknown>;
      const issues: StyleDiagnostic[] = [];
      if (parsed.version !== 8) {
        issues.push({
          severity: 'warning',
          message: 'MapLibre Style JSON should declare "version": 8.',
          line: 1,
          column: 1,
          code: 'ML_VERSION',
        });
      }
      if (!Array.isArray(parsed.layers)) {
        issues.push({
          severity: 'error',
          message: 'Missing required "layers" array in MapLibre Style JSON.',
          line: 1,
          column: 1,
          code: 'ML_LAYERS_REQUIRED',
        });
      }
      return issues;
    } catch (err) {
      return [
        {
          severity: 'error',
          message: err instanceof Error ? err.message : 'Invalid JSON syntax',
          line: 1,
          column: 1,
          code: 'JSON_SYNTAX',
        },
      ];
    }
  }

  // XML well-formedness check via browser DOMParser
  if (typeof DOMParser !== 'undefined') {
    const parser = new DOMParser();
    const doc = parser.parseFromString(content, 'application/xml');
    const parseErr = doc.querySelector('parsererror');
    if (parseErr) {
      return [
        {
          severity: 'error',
          message: parseErr.textContent?.trim().slice(0, 220) || 'Malformed SLD XML',
          line: 1,
          column: 1,
          code: 'XML_SYNTAX',
        },
      ];
    }
  }
  return [];
}

export function StyleStudioPage() {
  const tr = useStudioTr();
  const navigate = useNavigate();
  const params = useParams();
  const [searchParams] = useSearchParams();
  const platform = usePlatform();
  const queryClient = useQueryClient();

  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 300 }),
    queryFn: () => apiClient.styles.list({ page_size: 300 }),
    retry: false,
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.layers.list({ page_size: 200 }),
    retry: false,
  });

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 100 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 100 }),
    retry: false,
  });

  const styleList = stylesQuery.data?.items ?? [];
  const layerList = layersQuery.data?.items ?? [];

  const routeStyleId = params['*']?.split('/')[0] || searchParams.get('style') || '';

  const [selectedStyleId, setSelectedStyleId] = useState<string>(routeStyleId);
  const [previewLayerName, setPreviewLayerName] = useState<string>(searchParams.get('layer') ?? '');
  const [leftTab, setLeftTab] = useState<'visual' | 'thematic' | 'code' | 'versions'>('visual');
  const [splitSize, setSplitSize] = useState(560);

  // Active style document state
  const [styleName, setStyleName] = useState('default_studio_style');
  const [styleFormat, setStyleFormat] = useState<StyleFormat>('SLD_11');
  const [codeContent, setCodeContent] = useState<string>(() =>
    generateSldXml(DEFAULT_VISUAL_STYLE, 'SLD_11', 'default_studio_style'),
  );
  const [dirty, setDirty] = useState(false);
  const [visualConfig, setVisualConfig] = useState<VisualStyleConfig>(DEFAULT_VISUAL_STYLE);

  // Validation & Conversion state
  const [diagnostics, setDiagnostics] = useState<StyleDiagnostic[]>([]);
  const [conversionReport, setConversionReport] = useState<StyleConversionReport | null>(null);
  const [convertTarget, setConvertTarget] = useState<StyleFormat>('MAPLIBRE_JSON');

  // Preview pane state (defaults strictly to Authoritative Server Rendered WMS per B5!)
  const [previewEngine, setPreviewEngine] = useState<'server-wms' | 'vector-approx'>('server-wms');
  const [previewBbox, setPreviewBbox] = useState<[number, number, number, number]>([72, 16, 136, 54]);
  const [previewNonce, setPreviewNonce] = useState(1);
  const [legendError, setLegendError] = useState(false);

  // Thematic Classification Wizard state
  const [thematicField, setThematicField] = useState('');
  const [thematicMethod, setThematicMethod] = useState<ClassificationMethod>('jenks');
  const [thematicClassesCount, setThematicClassesCount] = useState(5);
  const [selectedRampId, setSelectedRampId] = useState('viridis');
  const [reverseRamp, setReverseRamp] = useState(false);
  const [thematicRules, setThematicRules] = useState<ThematicClassRule[]>([]);

  // Version inspect & New style modal state
  const [inspectedVersion, setInspectedVersion] = useState<StyleVersion | null>(null);
  const [newDialogOpen, setNewDialogOpen] = useState(false);
  const [newStyleName, setNewStyleName] = useState('');
  const [newStyleFormat, setNewStyleFormat] = useState<StyleFormat>('SLD_11');
  const [newStyleWs, setNewStyleWs] = useState('__global__');

  // Resolve active style & preview layer defaults
  useEffect(() => {
    if (routeStyleId && routeStyleId !== selectedStyleId) {
      setSelectedStyleId(routeStyleId);
    } else if (!selectedStyleId && styleList[0]) {
      setSelectedStyleId(styleList[0].id);
    }
  }, [routeStyleId, selectedStyleId, styleList]);

  useEffect(() => {
    if (!previewLayerName && layerList[0]) {
      setPreviewLayerName(layerList[0].qualified_name || layerList[0].name);
    }
  }, [previewLayerName, layerList]);

  const activeStyle = useMemo(
    () => styleList.find((s) => s.id === selectedStyleId || s.name === selectedStyleId) ?? null,
    [styleList, selectedStyleId],
  );

  const activePreviewLayer = useMemo(
    () =>
      layerList.find((l) => l.qualified_name === previewLayerName || l.name === previewLayerName) ??
      layerList[0] ??
      null,
    [layerList, previewLayerName],
  );

  // Fit preview bbox when preview layer changes
  useEffect(() => {
    const bbox =
      normalizeBoundingBoxTuple(activePreviewLayer?.latlon_bbox) ??
      normalizeBoundingBoxTuple(activePreviewLayer?.native_bbox);
    if (bbox) setPreviewBbox(bbox);
  }, [activePreviewLayer]);

  // Load style document into editor when selection changes
  useEffect(() => {
    if (!activeStyle) return;
    setStyleName(activeStyle.name);
    setStyleFormat(activeStyle.source_format);
    setCodeContent(activeStyle.raw_content);
    setConvertTarget(activeStyle.source_format === 'MAPLIBRE_JSON' ? 'SLD_11' : 'MAPLIBRE_JSON');
    setDirty(false);
    setLegendError(false);
    setInspectedVersion(null);

    const hints = parseVisualHintsFromContent(activeStyle.raw_content, activeStyle.source_format);
    setVisualConfig((prev) => ({ ...prev, ...hints }));
    setDiagnostics(quickLocalDiagnostics(activeStyle.raw_content, activeStyle.source_format));
  }, [activeStyle]);

  // Queries for versions & preview layer stats/sample features (for Thematic Wizard)
  const versionsQuery = useQuery({
    queryKey: queryKeys.styleVersions(activeInstanceId, activeStyle?.id ?? ''),
    queryFn: () => apiClient.styles.versions(activeStyle!.id),
    enabled: Boolean(activeStyle?.id),
    retry: false,
  });

  const layerStatsQuery = useQuery({
    queryKey: queryKeys.layerStats(activeInstanceId, activePreviewLayer?.id ?? ''),
    queryFn: () => apiClient.layers.stats(activePreviewLayer!.id),
    enabled: Boolean(activePreviewLayer?.id) && activePreviewLayer?.kind === 'VECTOR',
    retry: false,
  });

  const sampleFeaturesQuery = useQuery({
    queryKey: [
      ...queryKeys.layerFeatures(
        activeInstanceId,
        activePreviewLayer?.qualified_name || activePreviewLayer?.name || '',
        '__thematic_sample__',
      ),
    ],
    queryFn: () =>
      apiClient.layers.queryFeatures(
        activePreviewLayer!.qualified_name || activePreviewLayer!.name,
        { limit: 250 },
      ),
    enabled:
      Boolean(activePreviewLayer) &&
      activePreviewLayer?.kind === 'VECTOR' &&
      leftTab === 'thematic',
    retry: false,
  });

  // Available fields on preview layer for Label & Thematic Wizard
  const availableFields = useMemo(() => {
    const fields = new Set<string>();
    for (const f of activePreviewLayer?.resource?.schema?.fields ?? []) {
      if (f.field_type !== 'geometry') fields.add(f.name);
    }
    for (const k of Object.keys(layerStatsQuery.data?.field_stats ?? {})) {
      fields.add(k);
    }
    for (const feat of (sampleFeaturesQuery.data?.features ?? []).slice(0, 20)) {
      for (const k of Object.keys(feat.properties ?? {})) fields.add(k);
    }
    return Array.from(fields);
  }, [activePreviewLayer, layerStatsQuery.data, sampleFeaturesQuery.data]);

  useEffect(() => {
    if (!thematicField && availableFields[0]) {
      setThematicField(availableFields[0]);
    }
  }, [thematicField, availableFields]);

  // Sample values for active thematic field
  const activeFieldValues = useMemo<unknown[]>(() => {
    if (!thematicField) return [];
    const fromFeatures = (sampleFeaturesQuery.data?.features ?? [])
      .map((f) => f.properties?.[thematicField])
      .filter((v) => v !== undefined && v !== null);
    if (fromFeatures.length > 0) return fromFeatures;

    const stat = layerStatsQuery.data?.field_stats?.[thematicField];
    if (stat?.sample_values && stat.sample_values.length > 0) {
      return stat.sample_values;
    }
    if (stat?.min !== undefined && stat?.max !== undefined) {
      const steps = 16;
      const out: number[] = [];
      for (let i = 0; i <= steps; i += 1) {
        out.push(stat.min + ((stat.max - stat.min) * i) / steps);
      }
      return out;
    }
    return [10, 25, 42, 68, 95, 130, 210, 340, 580, 920];
  }, [thematicField, sampleFeaturesQuery.data, layerStatsQuery.data]);

  // Recompute thematic classes whenever method/count/ramp/field changes
  useEffect(() => {
    const ramp = COLOR_RAMPS.find((r) => r.id === selectedRampId) ?? COLOR_RAMPS[0];
    const next = buildThematicClasses({
      method: thematicMethod,
      values: activeFieldValues,
      numClasses: thematicClassesCount,
      rampColors: ramp?.colors ?? ['#38bdf8', '#0284c7'],
      reverseRamp,
    });
    setThematicRules(next);
  }, [thematicMethod, activeFieldValues, thematicClassesCount, selectedRampId, reverseRamp]);

  // Mutations: Save, Create, Delete, Validate, Convert, Rollback
  const saveMutation = useMutation({
    mutationFn: async (contentToSave: string) => {
      if (activeStyle) {
        return apiClient.styles.update(
          activeStyle.id,
          {
            name: styleName,
            source_format: styleFormat,
            raw_content: contentToSave,
          },
          activeStyle.etag,
        );
      }
      return apiClient.styles.create({
        name: styleName,
        source_format: styleFormat,
        raw_content: contentToSave,
      });
    },
    onSuccess: (saved) => {
      setDirty(false);
      setSelectedStyleId(saved.id);
      setPreviewNonce((n) => n + 1);
      setLegendError(false);
      toast.success(tr('Style saved', '样式已保存'), `${saved.name} (v${saved.version})`);
      void queryClient.invalidateQueries({ queryKey: queryKeys.styles(activeInstanceId) });
      void queryClient.invalidateQueries({
        queryKey: queryKeys.styleVersions(activeInstanceId, saved.id),
      });
    },
  });

  const createStyleMutation = useMutation({
    mutationFn: (payload: CreateStyleRequest) => apiClient.styles.create(payload),
    onSuccess: (created) => {
      toast.success(tr('Style created', '样式已创建'), created.name);
      setNewDialogOpen(false);
      setNewStyleName('');
      setSelectedStyleId(created.id);
      navigate(`/styles/${encodeURIComponent(created.id)}`, { replace: true });
      void queryClient.invalidateQueries({ queryKey: queryKeys.styles(activeInstanceId) });
    },
  });

  const deleteStyleMutation = useMutation({
    mutationFn: (id: string) => apiClient.styles.delete(id),
    onSuccess: (_data, deletedId) => {
      toast.success(tr('Style deleted', '样式已删除'));
      const remaining = styleList.find((s) => s.id !== deletedId);
      setSelectedStyleId(remaining?.id ?? '');
      navigate(remaining ? `/styles/${encodeURIComponent(remaining.id)}` : '/styles', {
        replace: true,
      });
      void queryClient.invalidateQueries({ queryKey: queryKeys.styles(activeInstanceId) });
    },
  });

  const validateMutation = useMutation({
    mutationFn: async () => {
      const local = quickLocalDiagnostics(codeContent, styleFormat);
      try {
        const remote = await apiClient.styles.validate({
          source_format: styleFormat,
          raw_content: codeContent,
        });
        return { valid: remote.valid, diagnostics: remote.diagnostics };
      } catch {
        return {
          valid: !local.some((d) => d.severity === 'error'),
          diagnostics: local,
        };
      }
    },
    onSuccess: (res) => {
      setDiagnostics(res.diagnostics);
      if (res.valid) {
        toast.success(tr('Style validation passed', '样式校验通过'), `${res.diagnostics.length} notice(s)`);
      } else {
        toast.warning(
          tr('Style validation reported issues', '样式校验发现语法或语义问题'),
          `${res.diagnostics.length} diagnostic(s)`,
        );
      }
    },
  });

  const convertMutation = useMutation({
    mutationFn: async (target: StyleFormat) => {
      try {
        return await apiClient.styles.convert({
          source_format: styleFormat,
          target_format: target,
          raw_content: codeContent,
        });
      } catch {
        // Offline / unimplemented endpoint fallback with transparent lossy diagnostics
        return buildFallbackConversionReport(
          styleFormat,
          target,
          codeContent,
          visualConfig,
          styleName,
          previewLayerName || 'layer',
        );
      }
    },
    onSuccess: (report) => {
      setConversionReport(report);
      if (report.lossy) {
        toast.warning(
          tr('Lossy Style Conversion Completed', '样式转换完成（存在有损/近似元素）'),
          `${report.issues.length} item(s) listed in ConversionReport`,
        );
      } else {
        toast.success(
          tr('Style Converted Cleanly', '样式转换完成（无损）'),
          `${report.source_format} → ${report.target_format}`,
        );
      }
    },
  });

  const rollbackMutation = useMutation({
    mutationFn: ({ id, version }: { id: string; version: number }) =>
      apiClient.styles.rollback(id, version),
    onSuccess: (rolled) => {
      setCodeContent(rolled.raw_content);
      setStyleFormat(rolled.source_format);
      setDirty(false);
      setPreviewNonce((n) => n + 1);
      toast.success(tr('Rolled back style version', '已回滚样式版本'), `v${rolled.version}`);
      void queryClient.invalidateQueries({ queryKey: queryKeys.styles(activeInstanceId) });
      void queryClient.invalidateQueries({
        queryKey: queryKeys.styleVersions(activeInstanceId, rolled.id),
      });
    },
  });

  const applyVisualToCode = useCallback(
    (nextConfig: VisualStyleConfig, includeThematic = false) => {
      const layerSlug = activePreviewLayer?.name || previewLayerName || 'layer';
      const generated =
        styleFormat === 'MAPLIBRE_JSON'
          ? generateMapLibreStyleJson(
              nextConfig,
              layerSlug,
              styleName,
              includeThematic ? thematicField : undefined,
              includeThematic ? thematicRules : undefined,
            )
          : generateSldXml(
              nextConfig,
              styleFormat,
              styleName,
              includeThematic ? thematicField : undefined,
              includeThematic ? thematicRules : undefined,
            );
      setCodeContent(generated);
      setDirty(true);
      setDiagnostics(quickLocalDiagnostics(generated, styleFormat));
    },
    [activePreviewLayer, previewLayerName, styleFormat, styleName, thematicField, thematicRules],
  );

  const updateVisual = (patch: Partial<VisualStyleConfig>) => {
    setVisualConfig((prev) => ({ ...prev, ...patch }));
  };

  const applyRasterPreset = (preset: 'dem' | 'ndvi' | 'thermal' | 'gray') => {
    if (preset === 'dem') {
      updateVisual({
        rasterStops: [
          { id: 'd1', value: 0, color: '#1d4ed8', label: '0 m', opacity: 1 },
          { id: 'd2', value: 300, color: '#22c55e', label: '300 m', opacity: 1 },
          { id: 'd3', value: 900, color: '#eab308', label: '900 m', opacity: 1 },
          { id: 'd4', value: 2000, color: '#b45309', label: '2000 m', opacity: 1 },
          { id: 'd5', value: 4000, color: '#f8fafc', label: '4000 m', opacity: 1 },
        ],
      });
    } else if (preset === 'ndvi') {
      updateVisual({
        rasterStops: [
          { id: 'n1', value: -0.2, color: '#8c510a', label: 'Water/Bare', opacity: 1 },
          { id: 'n2', value: 0.1, color: '#dfc27d', label: 'Soil', opacity: 1 },
          { id: 'n3', value: 0.35, color: '#80cdc1', label: 'Sparse Veg', opacity: 1 },
          { id: 'n4', value: 0.65, color: '#22c55e', label: 'Dense Canopy', opacity: 1 },
          { id: 'n5', value: 0.9, color: '#14532d', label: 'Lush Forest', opacity: 1 },
        ],
      });
    } else if (preset === 'thermal') {
      updateVisual({
        rasterStops: [
          { id: 't1', value: 0, color: '#0d0887', label: 'Cold', opacity: 1 },
          { id: 't2', value: 25, color: '#9c179e', label: 'Cool', opacity: 1 },
          { id: 't3', value: 50, color: '#ed7953', label: 'Warm', opacity: 1 },
          { id: 't4', value: 100, color: '#f0f921', label: 'Hot', opacity: 1 },
        ],
      });
    } else {
      updateVisual({
        rasterStops: [
          { id: 'g1', value: 0, color: '#0f172a', label: 'Min', opacity: 1 },
          { id: 'g2', value: 128, color: '#64748b', label: 'Mid', opacity: 1 },
          { id: 'g3', value: 255, color: '#f8fafc', label: 'Max', opacity: 1 },
        ],
      });
    }
  };

  const zoomPreviewBbox = (factor: number) => {
    setPreviewBbox(([minX, minY, maxX, maxY]) => {
      const cx = (minX + maxX) / 2;
      const cy = (minY + maxY) / 2;
      const hw = Math.max(0.001, ((maxX - minX) / 2) * factor);
      const hh = Math.max(0.001, ((maxY - minY) / 2) * factor);
      return [
        Math.max(-180, cx - hw),
        Math.max(-85, cy - hh),
        Math.min(180, cx + hw),
        Math.min(85, cy + hh),
      ];
    });
  };

  // Authoritative Server WMS GetMap & GetLegendGraphic URLs (B5 / UIX-15 / UIX-16)
  const effectivePreviewLayer = activePreviewLayer?.qualified_name || previewLayerName;
  const effectiveStyleParam = activeStyle?.name || '';

  const serverWmsPreviewUrl = effectivePreviewLayer
    ? `${apiClient.ogc.wmsGetMapUrl({
        layers: effectivePreviewLayer,
        styles: effectiveStyleParam,
        crs: 'EPSG:4326',
        bbox: previewBbox.map((n) => n.toFixed(6)).join(','),
        width: 768,
        height: 480,
        format: 'image/png',
        transparent: true,
        version: '1.1.1',
        workspace: activePreviewLayer?.workspace_name,
      })}&_v=${previewNonce}`
    : null;

  const serverLegendUrl = effectivePreviewLayer
    ? `${apiClient.ogc.wmsLegendUrl(
        effectivePreviewLayer,
        effectiveStyleParam || undefined,
        activePreviewLayer?.workspace_name,
      )}&_v=${previewNonce}`
    : null;

  const errorCount = diagnostics.filter((d) => d.severity === 'error').length;
  const warnCount = diagnostics.filter((d) => d.severity === 'warning').length;

  const lostCount = conversionReport?.issues.filter((i) => i.severity === 'lost').length ?? 0;
  const approxCount = conversionReport?.issues.filter((i) => i.severity === 'approximated').length ?? 0;

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
      {/* Top Studio Style Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-3 py-2 shrink-0">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <div className="flex items-center gap-1.5">
            <Palette className="h-4 w-4 text-accent shrink-0" />
            <span className="text-xs font-semibold text-text-primary">
              {tr('Style Studio', '样式工作台')}
            </span>
          </div>

          <Select
            size="sm"
            className="w-48"
            value={activeStyle?.id ?? ''}
            placeholder={tr('Select style...', '选择样式...')}
            onValueChange={(id) => {
              setSelectedStyleId(id);
              navigate(`/styles/${encodeURIComponent(id)}`, { replace: true });
            }}
            options={styleList.map((s) => ({
              value: s.id,
              label: s.name,
              description: `${s.source_format} · v${s.version}`,
            }))}
          />

          <Badge variant="default" className="font-mono">
            {styleFormat}
          </Badge>

          {activeStyle && (
            <Badge variant="secondary" className="font-mono">
              v{activeStyle.version}
            </Badge>
          )}

          {dirty && (
            <Badge variant="warning" dot>
              {tr('Unsaved', '未保存')}
            </Badge>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            size="xs"
            variant="outline"
            leftIcon={<Plus className="h-3 w-3" />}
            onClick={() => setNewDialogOpen(true)}
          >
            {tr('New Style', '新建样式')}
          </Button>
          <Button
            size="xs"
            variant="secondary"
            loading={validateMutation.isPending}
            leftIcon={<CheckCircle2 className="h-3 w-3" />}
            onClick={() => validateMutation.mutate()}
          >
            {tr('Validate', '校验')}
          </Button>
          <Button
            size="xs"
            variant="primary"
            loading={saveMutation.isPending}
            leftIcon={<Save className="h-3 w-3" />}
            onClick={() => saveMutation.mutate(codeContent)}
          >
            {tr('Save', '保存')}
          </Button>
          {activeStyle && (
            <Button
              size="icon-sm"
              variant="ghost"
              title={tr('Delete style', '删除样式')}
              onClick={() => deleteStyleMutation.mutate(activeStyle.id)}
            >
              <Trash2 className="h-3.5 w-3.5 text-status-err" />
            </Button>
          )}
        </div>
      </div>

      {/* Main Horizontal SplitPane: Left (Visual/Thematic/Code/Versions) | Right (Authoritative Preview + Legend + ConversionReport) */}
      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          primary="first"
          size={splitSize}
          defaultSize={560}
          minSize={380}
          maxSize={900}
          onSizeChange={setSplitSize}
          first={
            <div className="flex h-full w-full flex-col bg-bg-panel overflow-hidden">
              <Tabs
                value={leftTab}
                onValueChange={(v) => setLeftTab(v as typeof leftTab)}
                className="flex h-full flex-col overflow-hidden"
              >
                <TabsList className="shrink-0">
                  <TabsTrigger value="visual">
                    <SlidersHorizontal className="h-3.5 w-3.5" />
                    <span>{tr('Visual', '可视化面板')}</span>
                  </TabsTrigger>
                  <TabsTrigger value="thematic">
                    <Wand2 className="h-3.5 w-3.5" />
                    <span>{tr('Thematic Wizard', '分级设色向导')}</span>
                  </TabsTrigger>
                  <TabsTrigger value="code">
                    <Code2 className="h-3.5 w-3.5" />
                    <span>{tr('Code (SLD/JSON)', '代码视图')}</span>
                    {errorCount > 0 && <Badge variant="destructive">{errorCount}</Badge>}
                  </TabsTrigger>
                  <TabsTrigger value="versions">
                    <History className="h-3.5 w-3.5" />
                    <span>{tr('Versions', '版本历史')}</span>
                    {(versionsQuery.data?.length ?? 0) > 0 && (
                      <Badge variant="secondary">{versionsQuery.data?.length}</Badge>
                    )}
                  </TabsTrigger>
                </TabsList>

                {/* TAB 1: Visual Controls */}
                <TabsContent value="visual" className="flex-1 overflow-auto p-3.5 space-y-4">
                  {/* Symbolizer Type & Sync Button */}
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border-subtle bg-bg-surface p-2.5">
                    <div className="flex items-center gap-1">
                      {(
                        [
                          { id: 'polygon', label: tr('Polygon', '面状') },
                          { id: 'line', label: tr('Line', '线状') },
                          { id: 'point', label: tr('Point / Mark', '点状符号') },
                          { id: 'raster', label: tr('Raster ColorMap', '栅格色带') },
                        ] as Array<{ id: SymbolizerKind; label: string }>
                      ).map((opt) => (
                        <Button
                          key={opt.id}
                          size="xs"
                          variant={visualConfig.symbolizerKind === opt.id ? 'primary' : 'ghost'}
                          onClick={() => updateVisual({ symbolizerKind: opt.id })}
                        >
                          {opt.label}
                        </Button>
                      ))}
                    </div>
                    <Button
                      size="xs"
                      variant="subtle"
                      leftIcon={<Sparkles className="h-3 w-3" />}
                      onClick={() => {
                        applyVisualToCode(visualConfig, false);
                        toast.info(
                          tr('Visual controls compiled to style code', '可视化参数已同步至样式代码'),
                        );
                      }}
                    >
                      {tr('Sync → Code', '同步至代码')}
                    </Button>
                  </div>

                  {/* Fill Section (Polygon) */}
                  {visualConfig.symbolizerKind === 'polygon' && (
                    <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-3">
                      <Switch
                        checked={visualConfig.fillEnabled}
                        onCheckedChange={(v) => updateVisual({ fillEnabled: v })}
                        label={tr('Polygon Fill', '面填充 (Fill)')}
                      />
                      {visualConfig.fillEnabled && (
                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-1">
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">
                              {tr('Fill Color', '填充颜色')}
                            </label>
                            <div className="flex items-center gap-2">
                              <input
                                type="color"
                                value={visualConfig.fillColor}
                                onChange={(e) => updateVisual({ fillColor: e.target.value })}
                                className="h-7 w-9 rounded border border-border-default bg-bg-input cursor-pointer"
                              />
                              <Input
                                inputSize="sm"
                                className="font-mono"
                                value={visualConfig.fillColor}
                                onChange={(e) => updateVisual({ fillColor: e.target.value })}
                              />
                            </div>
                          </div>
                          <Slider
                            label={tr('Fill Opacity', '填充不透明度')}
                            min={0}
                            max={100}
                            step={5}
                            value={[Math.round(visualConfig.fillOpacity * 100)]}
                            formatValue={(v) => `${v}%`}
                            onValueChange={([v]) =>
                              v !== undefined && updateVisual({ fillOpacity: v / 100 })
                            }
                          />
                        </div>
                      )}
                    </div>
                  )}

                  {/* Stroke Section (Polygon & Line) */}
                  {(visualConfig.symbolizerKind === 'polygon' ||
                    visualConfig.symbolizerKind === 'line') && (
                    <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-3">
                      <Switch
                        checked={visualConfig.strokeEnabled}
                        onCheckedChange={(v) => updateVisual({ strokeEnabled: v })}
                        label={tr('Stroke / Outline', '描边样式 (Stroke)')}
                      />
                      {visualConfig.strokeEnabled && (
                        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-1">
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">
                              {tr('Stroke Color', '描边颜色')}
                            </label>
                            <div className="flex items-center gap-2">
                              <input
                                type="color"
                                value={visualConfig.strokeColor}
                                onChange={(e) => updateVisual({ strokeColor: e.target.value })}
                                className="h-7 w-9 rounded border border-border-default bg-bg-input cursor-pointer"
                              />
                              <Input
                                inputSize="sm"
                                className="font-mono"
                                value={visualConfig.strokeColor}
                                onChange={(e) => updateVisual({ strokeColor: e.target.value })}
                              />
                            </div>
                          </div>

                          <Slider
                            label={tr('Stroke Width', '线宽')}
                            min={0.5}
                            max={16}
                            step={0.5}
                            value={[visualConfig.strokeWidth]}
                            formatValue={(v) => `${v} px`}
                            onValueChange={([v]) =>
                              v !== undefined && updateVisual({ strokeWidth: v })
                            }
                          />

                          <Slider
                            label={tr('Stroke Opacity', '描边不透明度')}
                            min={0}
                            max={100}
                            step={5}
                            value={[Math.round(visualConfig.strokeOpacity * 100)]}
                            formatValue={(v) => `${v}%`}
                            onValueChange={([v]) =>
                              v !== undefined && updateVisual({ strokeOpacity: v / 100 })
                            }
                          />

                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">
                              {tr('Dash Pattern', '虚线样式')}
                            </label>
                            <Select
                              size="sm"
                              value={visualConfig.strokeDash}
                              onValueChange={(v) => updateVisual({ strokeDash: v as DashPreset })}
                              options={[
                                { value: 'solid', label: tr('Solid', '实线') },
                                { value: 'dashed', label: tr('Dashed (8 4)', '虚线 (8 4)') },
                                { value: 'dotted', label: tr('Dotted (2 4)', '点线 (2 4)') },
                                { value: 'dashdot', label: tr('Dash-Dot (8 4 2 4)', '点划线') },
                              ]}
                            />
                          </div>
                        </div>
                      )}
                    </div>
                  )}

                  {/* Mark Section (Point) */}
                  {visualConfig.symbolizerKind === 'point' && (
                    <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-3">
                      <div className="text-xs font-semibold text-text-primary">
                        {tr('Point Mark Symbolizer', '点状符号 (Mark)')}
                      </div>
                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                        <div className="space-y-1">
                          <label className="text-[11px] text-text-muted">
                            {tr('Well-Known Shape', '标准符号形状')}
                          </label>
                          <Select
                            size="sm"
                            value={visualConfig.markShape}
                            onValueChange={(v) => updateVisual({ markShape: v as MarkShape })}
                            options={[
                              { value: 'circle', label: 'Circle' },
                              { value: 'square', label: 'Square' },
                              { value: 'triangle', label: 'Triangle' },
                              { value: 'star', label: 'Star' },
                              { value: 'cross', label: 'Cross' },
                            ]}
                          />
                        </div>

                        <Slider
                          label={tr('Mark Size', '符号尺寸')}
                          min={2}
                          max={48}
                          step={1}
                          value={[visualConfig.markSize]}
                          formatValue={(v) => `${v} px`}
                          onValueChange={([v]) => v !== undefined && updateVisual({ markSize: v })}
                        />

                        <div className="space-y-1">
                          <label className="text-[11px] text-text-muted">
                            {tr('Mark Fill', '符号填充色')}
                          </label>
                          <div className="flex items-center gap-2">
                            <input
                              type="color"
                              value={visualConfig.markFillColor}
                              onChange={(e) => updateVisual({ markFillColor: e.target.value })}
                              className="h-7 w-9 rounded border border-border-default bg-bg-input cursor-pointer"
                            />
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={visualConfig.markFillColor}
                              onChange={(e) => updateVisual({ markFillColor: e.target.value })}
                            />
                          </div>
                        </div>

                        <div className="space-y-1">
                          <label className="text-[11px] text-text-muted">
                            {tr('Mark Stroke', '符号轮廓色')}
                          </label>
                          <div className="flex items-center gap-2">
                            <input
                              type="color"
                              value={visualConfig.markStrokeColor}
                              onChange={(e) => updateVisual({ markStrokeColor: e.target.value })}
                              className="h-7 w-9 rounded border border-border-default bg-bg-input cursor-pointer"
                            />
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={visualConfig.markStrokeColor}
                              onChange={(e) => updateVisual({ markStrokeColor: e.target.value })}
                            />
                          </div>
                        </div>

                        <Slider
                          label={tr('Rotation', '旋转角度')}
                          min={0}
                          max={360}
                          step={5}
                          value={[visualConfig.markRotation]}
                          formatValue={(v) => `${v}°`}
                          onValueChange={([v]) =>
                            v !== undefined && updateVisual({ markRotation: v })
                          }
                        />

                        <Slider
                          label={tr('Stroke Width', '轮廓宽度')}
                          min={0}
                          max={8}
                          step={0.5}
                          value={[visualConfig.markStrokeWidth]}
                          formatValue={(v) => `${v} px`}
                          onValueChange={([v]) =>
                            v !== undefined && updateVisual({ markStrokeWidth: v })
                          }
                        />
                      </div>
                    </div>
                  )}

                  {/* Raster ColorMap Section */}
                  {visualConfig.symbolizerKind === 'raster' && (
                    <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-3">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="text-xs font-semibold text-text-primary">
                          {tr('Raster ColorMap', '栅格伪彩色映射 (ColorMap)')}
                        </span>
                        <div className="flex items-center gap-1">
                          <Button size="xs" variant="outline" onClick={() => applyRasterPreset('dem')}>
                            DEM
                          </Button>
                          <Button size="xs" variant="outline" onClick={() => applyRasterPreset('ndvi')}>
                            NDVI
                          </Button>
                          <Button size="xs" variant="outline" onClick={() => applyRasterPreset('thermal')}>
                            Thermal
                          </Button>
                          <Button size="xs" variant="outline" onClick={() => applyRasterPreset('gray')}>
                            Gray
                          </Button>
                        </div>
                      </div>

                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                        <div className="space-y-1">
                          <label className="text-[11px] text-text-muted">
                            {tr('Interpolation Mode', '插值模式')}
                          </label>
                          <Select
                            size="sm"
                            value={visualConfig.rasterType}
                            onValueChange={(v) =>
                              updateVisual({ rasterType: v as RasterColorMapType })
                            }
                            options={[
                              { value: 'ramp', label: tr('Continuous Ramp', '连续渐变 (ramp)') },
                              { value: 'intervals', label: tr('Discrete Intervals', '分段区间 (intervals)') },
                              { value: 'values', label: tr('Exact Values', '精确值 (values)') },
                            ]}
                          />
                        </div>
                        <Slider
                          label={tr('Raster Opacity', '栅格透明度')}
                          min={0}
                          max={100}
                          step={5}
                          value={[Math.round(visualConfig.rasterOpacity * 100)]}
                          formatValue={(v) => `${v}%`}
                          onValueChange={([v]) =>
                            v !== undefined && updateVisual({ rasterOpacity: v / 100 })
                          }
                        />
                      </div>

                      {/* Gradient bar preview */}
                      <div
                        className="h-3 w-full rounded border border-border-default"
                        style={{
                          background: `linear-gradient(90deg, ${visualConfig.rasterStops
                            .map((s) => s.color)
                            .join(', ')})`,
                        }}
                      />

                      <div className="space-y-1.5">
                        {visualConfig.rasterStops.map((stop, idx) => (
                          <div key={stop.id} className="flex items-center gap-1.5">
                            <input
                              type="color"
                              value={stop.color}
                              onChange={(e) => {
                                const next = [...visualConfig.rasterStops];
                                next[idx] = { ...stop, color: e.target.value };
                                updateVisual({ rasterStops: next });
                              }}
                              className="h-7 w-8 shrink-0 rounded border border-border-default bg-bg-input cursor-pointer"
                            />
                            <Input
                              inputSize="sm"
                              type="number"
                              className="w-24 font-mono"
                              value={String(stop.value)}
                              onChange={(e) => {
                                const next = [...visualConfig.rasterStops];
                                next[idx] = { ...stop, value: Number(e.target.value) };
                                updateVisual({ rasterStops: next });
                              }}
                            />
                            <Input
                              inputSize="sm"
                              className="flex-1"
                              value={stop.label}
                              onChange={(e) => {
                                const next = [...visualConfig.rasterStops];
                                next[idx] = { ...stop, label: e.target.value };
                                updateVisual({ rasterStops: next });
                              }}
                            />
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              disabled={visualConfig.rasterStops.length <= 2}
                              onClick={() =>
                                updateVisual({
                                  rasterStops: visualConfig.rasterStops.filter((_, i) => i !== idx),
                                })
                              }
                            >
                              <Trash2 className="h-3 w-3 text-text-muted" />
                            </Button>
                          </div>
                        ))}
                        <Button
                          size="xs"
                          variant="outline"
                          leftIcon={<Plus className="h-3 w-3" />}
                          onClick={() => {
                            const last = visualConfig.rasterStops[visualConfig.rasterStops.length - 1];
                            updateVisual({
                              rasterStops: [
                                ...visualConfig.rasterStops,
                                {
                                  id: `stop-${Date.now()}`,
                                  value: (last?.value ?? 0) + 100,
                                  color: '#38bdf8',
                                  label: `${(last?.value ?? 0) + 100}`,
                                  opacity: 1,
                                },
                              ],
                            });
                          }}
                        >
                          {tr('Add Color Stop', '添加色标节点')}
                        </Button>
                      </div>
                    </div>
                  )}

                  {/* Text Labels & Halo Section (Vector) */}
                  {visualConfig.symbolizerKind !== 'raster' && (
                    <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-3">
                      <Switch
                        checked={visualConfig.labelEnabled}
                        onCheckedChange={(v) => updateVisual({ labelEnabled: v })}
                        label={tr('Text Labels & Halo', '注记标注与光晕 (Text & Halo)')}
                      />
                      {visualConfig.labelEnabled && (
                        <div className="space-y-3 pt-1">
                          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                            <div className="space-y-1">
                              <label className="text-[11px] text-text-muted">
                                {tr('Label Attribute Field', '标注属性字段')}
                              </label>
                              <Input
                                inputSize="sm"
                                className="font-mono"
                                list="gs-style-label-fields"
                                value={visualConfig.labelField}
                                onChange={(e) => updateVisual({ labelField: e.target.value })}
                              />
                              <datalist id="gs-style-label-fields">
                                {availableFields.map((f) => (
                                  <option key={f} value={f} />
                                ))}
                              </datalist>
                            </div>

                            <div className="space-y-1">
                              <label className="text-[11px] text-text-muted">
                                {tr('Offline Font Family', '离线字体族')}
                              </label>
                              <Select
                                size="sm"
                                value={visualConfig.labelFontFamily}
                                onValueChange={(v) => updateVisual({ labelFontFamily: v })}
                                options={[
                                  { value: 'Noto Sans CJK SC', label: 'Noto Sans CJK SC' },
                                  { value: 'DejaVu Sans', label: 'DejaVu Sans' },
                                  { value: 'Liberation Sans', label: 'Liberation Sans' },
                                  { value: 'Microsoft YaHei', label: 'Microsoft YaHei' },
                                ]}
                              />
                            </div>

                            <Slider
                              label={tr('Font Size', '字号')}
                              min={8}
                              max={36}
                              step={1}
                              value={[visualConfig.labelFontSize]}
                              formatValue={(v) => `${v} px`}
                              onValueChange={([v]) =>
                                v !== undefined && updateVisual({ labelFontSize: v })
                              }
                            />

                            <div className="space-y-1">
                              <label className="text-[11px] text-text-muted">
                                {tr('Text Color', '文字颜色')}
                              </label>
                              <div className="flex items-center gap-2">
                                <input
                                  type="color"
                                  value={visualConfig.labelColor}
                                  onChange={(e) => updateVisual({ labelColor: e.target.value })}
                                  className="h-7 w-9 rounded border border-border-default bg-bg-input cursor-pointer"
                                />
                                <Input
                                  inputSize="sm"
                                  className="font-mono"
                                  value={visualConfig.labelColor}
                                  onChange={(e) => updateVisual({ labelColor: e.target.value })}
                                />
                              </div>
                            </div>
                          </div>

                          <div className="border-t border-border-subtle pt-2.5 space-y-2.5">
                            <Switch
                              checked={visualConfig.haloEnabled}
                              onCheckedChange={(v) => updateVisual({ haloEnabled: v })}
                              label={tr('Text Halo', '文字描边光晕 (Halo)')}
                            />
                            {visualConfig.haloEnabled && (
                              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                                <div className="space-y-1">
                                  <label className="text-[11px] text-text-muted">
                                    {tr('Halo Color', '光晕颜色')}
                                  </label>
                                  <div className="flex items-center gap-2">
                                    <input
                                      type="color"
                                      value={visualConfig.haloColor}
                                      onChange={(e) => updateVisual({ haloColor: e.target.value })}
                                      className="h-7 w-9 rounded border border-border-default bg-bg-input cursor-pointer"
                                    />
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      value={visualConfig.haloColor}
                                      onChange={(e) => updateVisual({ haloColor: e.target.value })}
                                    />
                                  </div>
                                </div>
                                <Slider
                                  label={tr('Halo Radius', '光晕半径')}
                                  min={0.5}
                                  max={6}
                                  step={0.5}
                                  value={[visualConfig.haloRadius]}
                                  formatValue={(v) => `${v} px`}
                                  onValueChange={([v]) =>
                                    v !== undefined && updateVisual({ haloRadius: v })
                                  }
                                />
                              </div>
                            )}
                          </div>
                        </div>
                      )}
                    </div>
                  )}

                  {/* Scale Denominator Sliders (OGC 0.28 mm Standard) */}
                  <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div>
                        <div className="text-xs font-semibold text-text-primary">
                          {tr('Scale Denominator Visibility', '比例尺分母可见范围')}
                        </div>
                        <div className="text-[11px] text-text-muted">
                          {tr('OGC 0.28 mm standard pixel denominator', '遵循 OGC 0.28 mm 标准像元比例尺定义')}
                        </div>
                      </div>
                      <div className="flex items-center gap-1">
                        <Button
                          size="xs"
                          variant="outline"
                          onClick={() =>
                            updateVisual({ minScaleDenominator: 0, maxScaleDenominator: 100_000_000 })
                          }
                        >
                          {tr('All', '全比例尺')}
                        </Button>
                        <Button
                          size="xs"
                          variant="outline"
                          onClick={() =>
                            updateVisual({ minScaleDenominator: 5_000, maxScaleDenominator: 500_000 })
                          }
                        >
                          {tr('City', '城市级')}
                        </Button>
                        <Button
                          size="xs"
                          variant="outline"
                          onClick={() =>
                            updateVisual({ minScaleDenominator: 0, maxScaleDenominator: 25_000 })
                          }
                        >
                          {tr('Street', '街道级')}
                        </Button>
                      </div>
                    </div>

                    <Slider
                      label={tr('Min / Max Scale Denominator', '最小 / 最大比例尺分母')}
                      min={0}
                      max={SCALE_STOPS.length - 1}
                      step={1}
                      value={[
                        scaleToStopIndex(visualConfig.minScaleDenominator),
                        scaleToStopIndex(visualConfig.maxScaleDenominator),
                      ]}
                      formatValue={(idx) => {
                        const val = SCALE_STOPS[idx] ?? 0;
                        return val === 0 ? '0' : `1:${val.toLocaleString()}`;
                      }}
                      onValueChange={([lo, hi]) => {
                        if (lo === undefined || hi === undefined) return;
                        const minVal = SCALE_STOPS[Math.min(lo, hi)] ?? 0;
                        const maxVal = SCALE_STOPS[Math.max(lo, hi)] ?? 100_000_000;
                        updateVisual({
                          minScaleDenominator: minVal,
                          maxScaleDenominator: maxVal,
                        });
                      }}
                    />

                    <div className="grid grid-cols-2 gap-2">
                      <div className="space-y-1">
                        <label className="text-[11px] text-text-muted">MinScaleDenominator</label>
                        <Input
                          inputSize="sm"
                          type="number"
                          className="font-mono"
                          value={String(visualConfig.minScaleDenominator)}
                          onChange={(e) =>
                            updateVisual({ minScaleDenominator: Math.max(0, Number(e.target.value)) })
                          }
                        />
                      </div>
                      <div className="space-y-1">
                        <label className="text-[11px] text-text-muted">MaxScaleDenominator</label>
                        <Input
                          inputSize="sm"
                          type="number"
                          className="font-mono"
                          value={String(visualConfig.maxScaleDenominator)}
                          onChange={(e) =>
                            updateVisual({ maxScaleDenominator: Math.max(0, Number(e.target.value)) })
                          }
                        />
                      </div>
                    </div>
                  </div>
                </TabsContent>

                {/* TAB 2: Thematic Classification Wizard (UIX-13) */}
                <TabsContent value="thematic" className="flex-1 overflow-auto p-3.5 space-y-4">
                  <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-3">
                    <div className="flex items-center justify-between gap-2">
                      <div>
                        <div className="text-xs font-semibold text-text-primary">
                          {tr('Thematic Classification Wizard', '专题分级设色向导')}
                        </div>
                        <p className="text-[11px] text-text-muted">
                          {tr(
                            'Compute data-driven color classes using Equal Interval, Quantile, Jenks Natural Breaks, or Unique Values.',
                            '基于图层统计与要素采样自动计算等间距、分位数、自然断点 (Jenks) 或唯一值专题设色规则。',
                          )}
                        </p>
                      </div>
                      <Badge variant="info" className="tabular-nums">
                        n={activeFieldValues.length}
                      </Badge>
                    </div>

                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      <div className="space-y-1">
                        <label className="text-[11px] text-text-muted">
                          {tr('Classification Field', '分级属性字段')}
                        </label>
                        <Input
                          inputSize="sm"
                          className="font-mono"
                          list="gs-style-thematic-fields"
                          placeholder="e.g. population, gdp, category"
                          value={thematicField}
                          onChange={(e) => setThematicField(e.target.value)}
                        />
                        <datalist id="gs-style-thematic-fields">
                          {availableFields.map((f) => (
                            <option key={f} value={f} />
                          ))}
                        </datalist>
                      </div>

                      <div className="space-y-1">
                        <label className="text-[11px] text-text-muted">
                          {tr('Classification Method', '分级算法')}
                        </label>
                        <Select
                          size="sm"
                          value={thematicMethod}
                          onValueChange={(v) => setThematicMethod(v as ClassificationMethod)}
                          options={[
                            { value: 'jenks', label: tr('Jenks Natural Breaks', '自然断点法 (Jenks)') },
                            { value: 'quantile', label: tr('Quantile (Equal Count)', '分位数法 (Quantile)') },
                            { value: 'equal_interval', label: tr('Equal Interval', '等间距法 (Equal Interval)') },
                            { value: 'unique', label: tr('Unique Values', '唯一值分类 (Unique Values)') },
                          ]}
                        />
                      </div>
                    </div>

                    <Slider
                      label={tr('Number of Classes', '分类级数')}
                      min={2}
                      max={12}
                      step={1}
                      value={[thematicClassesCount]}
                      formatValue={(v) => `${v} classes`}
                      onValueChange={([v]) => v !== undefined && setThematicClassesCount(v)}
                    />

                    {/* Color Ramp Picker */}
                    <div className="space-y-2">
                      <div className="flex items-center justify-between">
                        <span className="text-[11px] font-medium text-text-muted">
                          {tr('Offline Color Ramp', '内置离线色带')}
                        </span>
                        <Switch
                          checked={reverseRamp}
                          onCheckedChange={setReverseRamp}
                          label={tr('Reverse', '反转色带')}
                        />
                      </div>

                      <div className="grid grid-cols-2 gap-1.5">
                        {COLOR_RAMPS.map((ramp) => {
                          const colors = reverseRamp ? [...ramp.colors].reverse() : ramp.colors;
                          const selected = ramp.id === selectedRampId;
                          return (
                            <button
                              key={ramp.id}
                              type="button"
                              onClick={() => setSelectedRampId(ramp.id)}
                              className={cn(
                                'rounded border p-1.5 text-left transition-colors cursor-pointer',
                                selected
                                  ? 'border-accent bg-accent-soft/50'
                                  : 'border-border-subtle bg-bg-panel/60 hover:bg-bg-hover',
                              )}
                            >
                              <div className="flex items-center justify-between text-[10px] text-text-secondary mb-1">
                                <span className="font-medium truncate">{ramp.name}</span>
                                <span className="text-text-muted">{ramp.category}</span>
                              </div>
                              <div
                                className="h-2.5 w-full rounded-xs"
                                style={{
                                  background: `linear-gradient(90deg, ${colors.join(', ')})`,
                                }}
                              />
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  </div>

                  {/* Computed Class Breaks Preview & Editable Color/Label Rows */}
                  <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-2.5">
                    <div className="flex items-center justify-between">
                      <span className="text-xs font-semibold text-text-primary">
                        {tr('Generated Classes', '计算生成的分级规则')} ({thematicRules.length})
                      </span>
                      <Button
                        size="xs"
                        variant="primary"
                        leftIcon={<Wand2 className="h-3 w-3" />}
                        onClick={() => {
                          if (!thematicField.trim()) {
                            toast.warning(tr('Enter or select a field name first', '请先选择分级字段'));
                            return;
                          }
                          applyVisualToCode(visualConfig, true);
                          setLeftTab('code');
                          toast.success(
                            tr('Thematic style rules generated', '分级设色样式代码已生成'),
                            `${thematicRules.length} rules on "${thematicField}"`,
                          );
                        }}
                      >
                        {tr('Generate Style Rules', '生成样式规则')}
                      </Button>
                    </div>

                    <div className="space-y-1.5">
                      {thematicRules.map((cls, idx) => (
                        <div
                          key={cls.id}
                          className="flex items-center gap-2 rounded border border-border-subtle bg-bg-panel/50 px-2 py-1.5"
                        >
                          <input
                            type="color"
                            value={cls.color}
                            onChange={(e) => {
                              const next = [...thematicRules];
                              next[idx] = { ...cls, color: e.target.value };
                              setThematicRules(next);
                            }}
                            className="h-6 w-7 shrink-0 rounded border border-border-default bg-bg-input cursor-pointer"
                          />
                          <Input
                            inputSize="sm"
                            className="flex-1"
                            value={cls.label}
                            onChange={(e) => {
                              const next = [...thematicRules];
                              next[idx] = { ...cls, label: e.target.value };
                              setThematicRules(next);
                            }}
                          />
                          <span className="font-mono text-[10px] text-text-muted w-14 text-right tabular-nums shrink-0">
                            {cls.count !== undefined ? `n=${cls.count}` : ''}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>
                </TabsContent>

                {/* TAB 3: Monaco Code Editor + Format Convert + Diagnostics */}
                <TabsContent value="code" className="flex-1 flex flex-col overflow-hidden p-2.5 gap-2">
                  {/* Code Format & Conversion Toolbar */}
                  <div className="flex flex-wrap items-center justify-between gap-2 shrink-0 rounded-md border border-border-subtle bg-bg-surface px-2.5 py-1.5">
                    <div className="flex items-center gap-1.5">
                      <span className="text-[11px] text-text-muted">{tr('Format:', '格式:')}</span>
                      <Select
                        size="sm"
                        className="w-36"
                        value={styleFormat}
                        onValueChange={(v) => {
                          const nextFmt = v as StyleFormat;
                          setStyleFormat(nextFmt);
                          setConvertTarget(nextFmt === 'MAPLIBRE_JSON' ? 'SLD_11' : 'MAPLIBRE_JSON');
                          setDirty(true);
                        }}
                        options={[
                          { value: 'SLD_11', label: 'SLD 1.1 (SE)' },
                          { value: 'SLD_10', label: 'SLD 1.0' },
                          { value: 'MAPLIBRE_JSON', label: 'MapLibre JSON' },
                        ]}
                      />
                    </div>

                    <div className="flex items-center gap-1.5">
                      <span className="text-[11px] text-text-muted">{tr('Convert →', '转换为')}</span>
                      <Select
                        size="sm"
                        className="w-36"
                        value={convertTarget}
                        onValueChange={(v) => setConvertTarget(v as StyleFormat)}
                        options={[
                          { value: 'MAPLIBRE_JSON', label: 'MapLibre JSON' },
                          { value: 'SLD_11', label: 'SLD 1.1 (SE)' },
                          { value: 'SLD_10', label: 'SLD 1.0' },
                        ]}
                      />
                      <Button
                        size="xs"
                        variant="subtle"
                        loading={convertMutation.isPending}
                        leftIcon={<ArrowRightLeft className="h-3 w-3" />}
                        onClick={() => convertMutation.mutate(convertTarget)}
                      >
                        {tr('Convert', '执行转换')}
                      </Button>
                    </div>
                  </div>

                  {/* Monaco Editor */}
                  <div className="flex-1 min-h-0">
                    <Suspense
                      fallback={
                        <div className="flex h-full items-center justify-center text-xs text-text-muted">
                          {tr('Loading offline Monaco Editor...', '正在加载离线 Monaco 编辑器...')}
                        </div>
                      }
                    >
                      <LazyMonacoCodeEditor
                        value={codeContent}
                        language={styleFormat === 'MAPLIBRE_JSON' ? 'json' : 'xml'}
                        diagnostics={diagnostics}
                        height="100%"
                        onChange={(nextVal) => {
                          setCodeContent(nextVal);
                          setDirty(true);
                          setDiagnostics(quickLocalDiagnostics(nextVal, styleFormat));
                        }}
                        onSaveShortcut={(val) => saveMutation.mutate(val)}
                      />
                    </Suspense>
                  </div>

                  {/* Live Diagnostics Bar */}
                  <div className="shrink-0 max-h-28 overflow-auto rounded-md border border-border-subtle bg-bg-surface p-2 space-y-1">
                    <div className="flex items-center justify-between text-[11px]">
                      <span className="font-semibold text-text-secondary">
                        {tr('Diagnostics', '语法与编译诊断')}
                      </span>
                      <div className="flex items-center gap-1.5">
                        <Badge variant={errorCount > 0 ? 'destructive' : 'success'}>
                          {errorCount} err
                        </Badge>
                        <Badge variant={warnCount > 0 ? 'warning' : 'secondary'}>
                          {warnCount} warn
                        </Badge>
                      </div>
                    </div>
                    {diagnostics.length === 0 ? (
                      <div className="text-[11px] text-status-ok">
                        {tr('No syntax or StyleIR errors detected.', '未检测到语法或 StyleIR 编译错误。')}
                      </div>
                    ) : (
                      diagnostics.map((d, idx) => (
                        <div
                          key={idx}
                          className="flex items-start gap-2 text-[11px] font-mono leading-snug"
                        >
                          <Badge
                            variant={
                              d.severity === 'error'
                                ? 'destructive'
                                : d.severity === 'warning'
                                  ? 'warning'
                                  : 'info'
                            }
                            className="text-[9px] py-0"
                          >
                            L{d.line ?? 1}:{d.column ?? 1}
                          </Badge>
                          <span className="text-text-secondary break-all">{d.message}</span>
                        </div>
                      ))
                    )}
                  </div>
                </TabsContent>

                {/* TAB 4: Version History & One-Click Rollback */}
                <TabsContent value="versions" className="flex-1 overflow-auto p-3.5 space-y-3">
                  {!activeStyle ? (
                    <div className="py-10 text-center text-xs text-text-muted">
                      {tr(
                        'Save or select a style to view its version history and rollback points.',
                        '请先保存或选择一个已有样式以查看历史版本与回滚记录。',
                      )}
                    </div>
                  ) : (versionsQuery.data?.length ?? 0) === 0 ? (
                    <div className="py-10 text-center text-xs text-text-muted">
                      {tr(
                        'No historical snapshots recorded yet. Saving edits automatically creates a version entry.',
                        '暂无历史版本快照，每次保存样式都会自动生成可回滚版本。',
                      )}
                    </div>
                  ) : (
                    <div className="space-y-2">
                      {(versionsQuery.data ?? []).map((ver) => (
                        <div
                          key={ver.version}
                          className={cn(
                            'rounded-md border p-2.5 space-y-2 transition-colors',
                            inspectedVersion?.version === ver.version
                              ? 'border-accent bg-accent-soft/40'
                              : 'border-border-subtle bg-bg-surface',
                          )}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <div className="flex items-center gap-2 min-w-0">
                              <Badge variant="default" className="font-mono">
                                v{ver.version}
                              </Badge>
                              <Badge variant="secondary" className="text-[10px]">
                                {ver.source_format}
                              </Badge>
                              {ver.author && (
                                <span className="text-[11px] text-text-muted truncate">
                                  by {ver.author}
                                </span>
                              )}
                            </div>
                            <span className="text-[11px] text-text-muted tabular-nums shrink-0">
                              {formatRelativeTime(ver.created_at)}
                            </span>
                          </div>

                          {ver.comment && (
                            <p className="text-xs text-text-secondary">{ver.comment}</p>
                          )}

                          <div className="flex items-center justify-end gap-1.5">
                            <Button
                              size="xs"
                              variant="ghost"
                              onClick={() =>
                                setInspectedVersion((prev) =>
                                  prev?.version === ver.version ? null : ver,
                                )
                              }
                            >
                              {inspectedVersion?.version === ver.version
                                ? tr('Hide Source', '收起源码')
                                : tr('Inspect Source', '查看源码')}
                            </Button>
                            <Button
                              size="xs"
                              variant="secondary"
                              loading={rollbackMutation.isPending}
                              leftIcon={<RotateCcw className="h-3 w-3" />}
                              onClick={() =>
                                rollbackMutation.mutate({
                                  id: activeStyle.id,
                                  version: ver.version,
                                })
                              }
                            >
                              {tr('Rollback to v', '一键回滚至 v')}
                              {ver.version}
                            </Button>
                          </div>

                          {inspectedVersion?.version === ver.version && (
                            <pre className="max-h-56 overflow-auto rounded border border-border-subtle bg-bg-input p-2 font-mono text-[11px] text-text-secondary">
                              {ver.raw_content}
                            </pre>
                          )}
                        </div>
                      ))}
                    </div>
                  )}
                </TabsContent>
              </Tabs>
            </div>
          }
          second={
            /* RIGHT PANE: Authoritative Server Rendered Map + Legend Preview + Prominent ConversionReport */
            <div className="flex h-full w-full flex-col overflow-auto bg-bg-canvas p-3 gap-3">
              {/* Preview Header & Mode Selector (Default = Server WMS Authoritative per B5) */}
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border-subtle bg-bg-surface px-3 py-2 shrink-0">
                <div className="flex flex-wrap items-center gap-2 min-w-0">
                  <Select
                    size="sm"
                    className="w-48"
                    value={effectivePreviewLayer}
                    placeholder={tr('Preview layer...', '选择预览图层...')}
                    onValueChange={setPreviewLayerName}
                    options={layerList.map((l) => ({
                      value: l.qualified_name || l.name,
                      label: l.qualified_name || l.name,
                      description: l.kind,
                    }))}
                  />

                  <div className="flex items-center rounded border border-border-default bg-bg-panel p-0.5">
                    <Button
                      size="xs"
                      variant={previewEngine === 'server-wms' ? 'primary' : 'ghost'}
                      onClick={() => setPreviewEngine('server-wms')}
                    >
                      <Server className="h-3 w-3" />
                      <span>{tr('Server WMS (Authoritative)', '服务端渲染 (权威)')}</span>
                    </Button>
                    <Button
                      size="xs"
                      variant={previewEngine === 'vector-approx' ? 'primary' : 'ghost'}
                      onClick={() => setPreviewEngine('vector-approx')}
                    >
                      <Layers className="h-3 w-3" />
                      <span>{tr('Vector (Approx)', '矢量近似')}</span>
                    </Button>
                  </div>
                </div>

                <div className="flex items-center gap-1">
                  {previewEngine === 'server-wms' && (
                    <>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => zoomPreviewBbox(0.65)}
                        title={tr('Zoom In', '放大')}
                      >
                        <Plus className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => zoomPreviewBbox(1.5)}
                        title={tr('Zoom Out', '缩小')}
                      >
                        <Minus className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => {
                          const bbox =
                            normalizeBoundingBoxTuple(activePreviewLayer?.latlon_bbox) ?? [-180, -75, 180, 75];
                          setPreviewBbox(bbox);
                        }}
                        title={tr('Fit Layer Extent', '适配图层范围')}
                      >
                        <Maximize2 className="h-3.5 w-3.5" />
                      </Button>
                    </>
                  )}
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    onClick={() => {
                      setPreviewNonce((n) => n + 1);
                      setLegendError(false);
                    }}
                    title={tr('Refresh server render', '刷新服务端渲染')}
                  >
                    <RefreshCw className="h-3.5 w-3.5" />
                  </Button>
                </div>
              </div>

              {/* Authoritative Map Preview Viewport */}
              <div className="relative min-h-[290px] flex-1 rounded-lg border border-border-default bg-bg-panel overflow-hidden flex flex-col">
                <div className="flex items-center justify-between border-b border-border-subtle bg-bg-surface/90 px-3 py-1.5 text-[11px]">
                  <div className="flex items-center gap-2">
                    {previewEngine === 'server-wms' ? (
                      <Badge variant="success">
                        <Server className="h-3 w-3" />
                        <span>{tr('Authoritative Server WMS Output', '服务端权威 WMS 出图')}</span>
                      </Badge>
                    ) : (
                      <Badge variant="warning">
                        <AlertTriangle className="h-3 w-3" />
                        <span>
                          {tr(
                            'Approximate Client Preview — Server WMS is Authoritative',
                            '客户端近似预览 — 最终出图以服务端 WMS 为准',
                          )}
                        </span>
                      </Badge>
                    )}
                    {dirty && (
                      <span className="text-status-warn">
                        {tr('Save style to refresh server render', '保存后刷新服务端出图')}
                      </span>
                    )}
                  </div>
                  <span className="font-mono text-[10px] text-text-muted tabular-nums">
                    {previewBbox.map((v) => v.toFixed(2)).join(', ')}
                  </span>
                </div>

                <div className="relative flex-1 flex items-center justify-center overflow-hidden bg-[radial-gradient(#334155_1px,transparent_1px)] [background-size:16px_16px]">
                  {previewEngine === 'server-wms' ? (
                    serverWmsPreviewUrl ? (
                      <img
                        src={serverWmsPreviewUrl}
                        alt={effectivePreviewLayer}
                        className="max-h-full max-w-full object-contain shadow-md"
                      />
                    ) : (
                      <div className="p-6 text-center text-xs text-text-muted max-w-sm">
                        {tr(
                          'Select a published layer above to render an authoritative server-side WMS GetMap preview.',
                          '请在上方选择一个已发布图层以实时预览服务端 WMS 权威渲染结果。',
                        )}
                      </div>
                    )
                  ) : (
                    <MapLibreCanvas
                      activeLayerName={effectivePreviewLayer || undefined}
                      activeStyleName={effectiveStyleParam || undefined}
                    />
                  )}
                </div>
              </div>

              {/* Legend Preview + Prominent ConversionReport Split Row */}
              <div className="grid grid-cols-1 xl:grid-cols-12 gap-3 shrink-0">
                {/* Server GetLegendGraphic + Draft Swatch Legend */}
                <div className="xl:col-span-5 rounded-lg border border-border-subtle bg-bg-surface p-3 space-y-2">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-semibold text-text-primary">
                      {tr('Legend Preview (GetLegendGraphic)', '图例预览 (GetLegendGraphic)')}
                    </span>
                    <Badge variant="outline" className="text-[10px]">
                      WMS 1.3.0
                    </Badge>
                  </div>

                  {serverLegendUrl && !legendError ? (
                    <div className="rounded border border-border-subtle bg-bg-panel/80 p-2 flex items-center justify-center min-h-[72px]">
                      <img
                        src={serverLegendUrl}
                        alt="Server Legend"
                        onError={() => setLegendError(true)}
                        className="max-h-36 object-contain"
                      />
                    </div>
                  ) : (
                    <div className="rounded border border-border-subtle bg-bg-panel/60 p-2.5 space-y-1.5">
                      <div className="text-[10px] text-text-muted uppercase">
                        {tr('Local Draft Swatches', '草稿图例色块预览')}
                      </div>
                      {thematicRules.length > 0 && leftTab === 'thematic' ? (
                        thematicRules.slice(0, 6).map((r) => (
                          <div key={r.id} className="flex items-center gap-2 text-xs">
                            <span
                              className="h-3 w-4 rounded-xs border border-border-strong shrink-0"
                              style={{ backgroundColor: r.color }}
                            />
                            <span className="text-text-secondary truncate">{r.label}</span>
                          </div>
                        ))
                      ) : visualConfig.symbolizerKind === 'raster' ? (
                        visualConfig.rasterStops.map((s) => (
                          <div key={s.id} className="flex items-center gap-2 text-xs">
                            <span
                              className="h-3 w-4 rounded-xs border border-border-strong shrink-0"
                              style={{ backgroundColor: s.color }}
                            />
                            <span className="text-text-secondary truncate">
                              {s.label} ({s.value})
                            </span>
                          </div>
                        ))
                      ) : (
                        <div className="flex items-center gap-2 text-xs">
                          <span
                            className="h-4 w-5 rounded-xs shrink-0"
                            style={{
                              backgroundColor:
                                visualConfig.symbolizerKind === 'point'
                                  ? visualConfig.markFillColor
                                  : visualConfig.fillColor,
                              border: `2px solid ${
                                visualConfig.symbolizerKind === 'point'
                                  ? visualConfig.markStrokeColor
                                  : visualConfig.strokeColor
                              }`,
                            }}
                          />
                          <span className="text-text-primary font-medium truncate">
                            {styleName}
                          </span>
                        </div>
                      )}
                    </div>
                  )}
                </div>

                {/* Prominent ConversionReport Panel (Review B5 / UIX-14) */}
                <div className="xl:col-span-7 rounded-lg border border-border-default bg-bg-surface p-3 space-y-2">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5">
                      <FileWarning
                        className={cn(
                          'h-4 w-4 shrink-0',
                          conversionReport?.lossy ? 'text-status-warn' : 'text-accent',
                        )}
                      />
                      <span className="text-xs font-semibold text-text-primary">
                        {tr('ConversionReport (SLD ↔ MapLibre)', '样式互转差异报告 (ConversionReport)')}
                      </span>
                    </div>

                    {conversionReport && (
                      <div className="flex items-center gap-1.5">
                        <Badge variant={conversionReport.lossy ? 'warning' : 'success'}>
                          {conversionReport.lossy
                            ? tr('Lossy / Approximated', '存在有损/近似元素')
                            : tr('Exact Conversion', '精确无损转换')}
                        </Badge>
                        <Button
                          size="xs"
                          variant="subtle"
                          onClick={() => {
                            setStyleFormat(conversionReport.target_format);
                            setCodeContent(conversionReport.output_content);
                            setDirty(true);
                            setLeftTab('code');
                            toast.success(
                              tr('Applied converted style to editor', '已将转换结果载入代码编辑器'),
                            );
                          }}
                        >
                          {tr('Use Output', '采用输出')}
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          title={tr('Copy ConversionReport JSON', '复制转换报告 JSON')}
                          onClick={() => {
                            void platform.copyToClipboard(JSON.stringify(conversionReport, null, 2));
                            toast.success(tr('Copied ConversionReport', '已复制转换报告'));
                          }}
                        >
                          <Copy className="h-3 w-3" />
                        </Button>
                      </div>
                    )}
                  </div>

                  {!conversionReport ? (
                    <div className="rounded border border-dashed border-border-default bg-bg-panel/50 p-3 text-xs text-text-muted flex items-center justify-between gap-3">
                      <span>
                        {tr(
                          'Run an SLD ↔ MapLibre conversion to audit every lost, approximated, or mapped cartographic element.',
                          '点击转换 SLD ↔ MapLibre 后，此处将逐项列出所有丢弃、近似或降级映射的样式元素。',
                        )}
                      </span>
                      <Button
                        size="xs"
                        variant="outline"
                        loading={convertMutation.isPending}
                        leftIcon={<ArrowRightLeft className="h-3 w-3" />}
                        onClick={() => convertMutation.mutate(convertTarget)}
                      >
                        {tr('Convert Now', '立即分析转换')}
                      </Button>
                    </div>
                  ) : (
                    <div className="space-y-2">
                      <div className="flex flex-wrap items-center gap-2 text-[11px]">
                        <Badge variant="secondary" className="font-mono">
                          {conversionReport.source_format}
                        </Badge>
                        <span className="text-text-muted">→</span>
                        <Badge variant="default" className="font-mono">
                          {conversionReport.target_format}
                        </Badge>
                        <span className="text-status-err font-mono">{lostCount} lost</span>
                        <span className="text-status-warn font-mono">{approxCount} approximated</span>
                      </div>

                      <div className="max-h-40 overflow-auto space-y-1.5 pr-0.5">
                        {conversionReport.issues.length === 0 ? (
                          <div className="rounded border border-status-ok/30 bg-status-ok/10 px-2.5 py-2 text-xs text-status-ok">
                            {tr(
                              'All style rules and symbolizers converted with 100% fidelity.',
                              '全部规则与符号化器均实现 100% 等价无损转换。',
                            )}
                          </div>
                        ) : (
                          conversionReport.issues.map((issue, idx) => (
                            <div
                              key={idx}
                              className="flex items-start gap-2 rounded border border-border-subtle bg-bg-panel/60 p-2 text-xs"
                            >
                              <Badge
                                variant={
                                  issue.severity === 'lost'
                                    ? 'destructive'
                                    : issue.severity === 'approximated'
                                      ? 'warning'
                                      : 'info'
                                }
                                className="text-[10px] py-0 uppercase shrink-0"
                              >
                                {issue.severity}
                              </Badge>
                              <div className="min-w-0 flex-1">
                                <div className="font-mono text-[11px] font-semibold text-text-primary">
                                  {issue.element}
                                </div>
                                <div className="text-text-secondary text-[11px] leading-snug">
                                  {issue.message}
                                </div>
                                {issue.suggestion && (
                                  <div className="text-[10px] text-accent mt-0.5">
                                    {tr('Tip: ', '建议: ')}
                                    {issue.suggestion}
                                  </div>
                                )}
                              </div>
                            </div>
                          ))
                        )}
                      </div>
                    </div>
                  )}
                </div>
              </div>
            </div>
          }
        />
      </div>

      {/* Create New Style Modal */}
      <Dialog open={newDialogOpen} onOpenChange={setNewDialogOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>{tr('Create New Style', '新建地图样式')}</DialogTitle>
            <DialogDescription>
              {tr(
                'Author a clean-room SLD 1.0/1.1 or MapLibre Style JSON document.',
                '创建 SLD 1.0/1.1 或 MapLibre Style JSON 样式文档。',
              )}
            </DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              const trimmed = newStyleName.trim();
              if (!trimmed) {
                toast.warning(tr('Style name required', '请输入样式名称'));
                return;
              }
              const starter =
                newStyleFormat === 'MAPLIBRE_JSON'
                  ? generateMapLibreStyleJson(DEFAULT_VISUAL_STYLE, previewLayerName || 'layer', trimmed)
                  : generateSldXml(DEFAULT_VISUAL_STYLE, newStyleFormat, trimmed);
              createStyleMutation.mutate({
                name: trimmed,
                workspace_id: newStyleWs === '__global__' ? null : newStyleWs,
                source_format: newStyleFormat,
                raw_content: starter,
              });
            }}
          >
            <DialogBody className="space-y-3">
              <div className="space-y-1">
                <label className="text-xs font-medium text-text-secondary">
                  {tr('Style Name', '样式名称')} *
                </label>
                <Input
                  autoFocus
                  placeholder="e.g. provinces_choropleth, roads_dark"
                  value={newStyleName}
                  onChange={(e) => setNewStyleName(e.target.value)}
                />
              </div>
              <div className="space-y-1">
                <label className="text-xs font-medium text-text-secondary">
                  {tr('Format', '样式格式')}
                </label>
                <Select
                  value={newStyleFormat}
                  onValueChange={(v) => setNewStyleFormat(v as StyleFormat)}
                  options={[
                    { value: 'SLD_11', label: 'SLD 1.1 (Symbology Encoding)' },
                    { value: 'SLD_10', label: 'SLD 1.0 (Classic OGC)' },
                    { value: 'MAPLIBRE_JSON', label: 'MapLibre Style JSON v8' },
                  ]}
                />
              </div>
              <div className="space-y-1">
                <label className="text-xs font-medium text-text-secondary">
                  {tr('Workspace Scope', '所属工作区')}
                </label>
                <Select
                  value={newStyleWs}
                  onValueChange={setNewStyleWs}
                  options={[
                    { value: '__global__', label: tr('Global (All Workspaces)', '全局样式') },
                    ...(workspacesQuery.data?.items ?? []).map((ws) => ({
                      value: ws.id,
                      label: ws.name,
                    })),
                  ]}
                />
              </div>
            </DialogBody>
            <DialogFooter>
              <Button variant="ghost" onClick={() => setNewDialogOpen(false)}>
                {tr('Cancel', '取消')}
              </Button>
              <Button type="submit" variant="primary" loading={createStyleMutation.isPending}>
                {tr('Create Style', '创建样式')}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
