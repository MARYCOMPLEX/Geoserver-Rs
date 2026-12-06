import React, { Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowRightLeft,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Code2,
  Copy,
  FileWarning,
  History,
  Layers,
  Link2,
  Maximize2,
  Minimize2,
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
  Upload,
  Wand2,
  X,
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
import { useWorkbenchStore } from '@/store/workbenchStore';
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
  Switch,
  cn,
} from '@/components/ui';
import {
  COLOR_RAMPS,
  DEFAULT_VISUAL_STYLE,
  buildFallbackConversionReport,
  buildThematicClasses,
  formatScaleDenominator,
  formatThematicRuleExpression,
  generateMapLibreStyleJson,
  generateSldXml,
  parseVisualHintsFromContent,
  type ClassificationMethod,
  type DashPreset,
  type FillPatternPreset,
  type MarkShape,
  type RasterColorMapType,
  type SymbolizerKind,
  type ThematicClassRule,
  type VisualStyleConfig,
} from './styleEngine';
import {
  formatRelativeTime,
  normalizeBoundingBoxTuple,
  toAbsoluteUrl,
  useStudioTr,
} from './studioUtils';

const LazyMonacoCodeEditor = React.lazy(() =>
  import('@/components/editor/MonacoCodeEditor').then((m) => ({ default: m.MonacoCodeEditor })),
);

const SCALE_STOPS = [
  0, 1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 5_000_000,
  10_000_000, 50_000_000, 100_000_000,
] as const;

type ProtocolUrlTab = 'getmap' | 'legend' | 'wms' | 'rest';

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

function ColorSwatchPicker({
  value,
  onChange,
  title,
  size = 'md',
}: {
  value: string;
  onChange: (hex: string) => void;
  title?: string;
  size?: 'sm' | 'md';
}) {
  return (
    <label
      title={title ?? value}
      className={cn(
        'relative shrink-0 overflow-hidden rounded-lg border border-border-default shadow-2xs cursor-pointer transition-transform hover:scale-[1.03] focus-within:ring-2 focus-within:ring-accent/50',
        size === 'sm' ? 'h-6 w-6' : 'h-7 w-8',
      )}
      style={{ backgroundColor: value }}
    >
      <input
        type="color"
        value={/^#[0-9a-fA-F]{6}$/.test(value) ? value : '#38bdf8'}
        onChange={(e) => onChange(e.target.value)}
        className="absolute inset-0 h-full w-full cursor-pointer opacity-0"
      />
    </label>
  );
}

function PatternThumb({ pattern }: { pattern: FillPatternPreset }) {
  return (
    <svg
      viewBox="0 0 20 20"
      className="h-3.5 w-3.5 shrink-0 text-current"
      fill="none"
      aria-hidden="true"
    >
      {pattern === 'none' && (
        <rect x="3" y="3" width="14" height="14" rx="2.5" fill="currentColor" fillOpacity="0.35" stroke="currentColor" strokeWidth="1.5" />
      )}
      {pattern === 'hatch-45' && (
        <>
          <rect x="2.5" y="2.5" width="15" height="15" rx="2" stroke="currentColor" strokeWidth="1.2" strokeOpacity="0.5" />
          <path d="M4 16L16 4M3 10L10 3M10 17L17 10" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
        </>
      )}
      {pattern === 'crosshatch' && (
        <>
          <rect x="2.5" y="2.5" width="15" height="15" rx="2" stroke="currentColor" strokeWidth="1.2" strokeOpacity="0.5" />
          <path d="M4 16L16 4M4 4L16 16" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
        </>
      )}
      {pattern === 'dots' && (
        <>
          <rect x="2.5" y="2.5" width="15" height="15" rx="2" stroke="currentColor" strokeWidth="1.2" strokeOpacity="0.5" />
          <circle cx="7" cy="7" r="1.4" fill="currentColor" />
          <circle cx="13" cy="7" r="1.4" fill="currentColor" />
          <circle cx="7" cy="13" r="1.4" fill="currentColor" />
          <circle cx="13" cy="13" r="1.4" fill="currentColor" />
        </>
      )}
      {pattern === 'grid' && (
        <>
          <rect x="2.5" y="2.5" width="15" height="15" rx="2" stroke="currentColor" strokeWidth="1.2" strokeOpacity="0.5" />
          <path d="M7.5 3V17M12.5 3V17M3 7.5H17M3 12.5H17" stroke="currentColor" strokeWidth="1.2" />
        </>
      )}
    </svg>
  );
}

export function StyleStudioPage() {
  const tr = useStudioTr();
  const navigate = useNavigate();
  const params = useParams();
  const [searchParams] = useSearchParams();
  const platform = usePlatform();
  const queryClient = useQueryClient();

  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const globalTheme = useWorkbenchStore((s) => s.theme);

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

  // Layout state for 3-column Figma Screen 03 workbench
  const [leftMode, setLeftMode] = useState<'editor' | 'versions'>('editor');
  const [thematicExpanded, setThematicExpanded] = useState(true);
  const [symbolExpanded, setSymbolExpanded] = useState(true);
  const [expandedPane, setExpandedPane] = useState<'code' | 'preview' | null>(null);

  // Active style document state
  const [styleName, setStyleName] = useState('default_studio_style');
  const [styleFormat, setStyleFormat] = useState<StyleFormat>('SLD_11');
  const [lastSldVersion, setLastSldVersion] = useState<'SLD_11' | 'SLD_10'>('SLD_11');
  const [codeContent, setCodeContent] = useState<string>(() =>
    generateSldXml(DEFAULT_VISUAL_STYLE, 'SLD_11', 'default_studio_style'),
  );
  const [dirty, setDirty] = useState(false);
  const [visualDirty, setVisualDirty] = useState(false);
  const [visualConfig, setVisualConfig] = useState<VisualStyleConfig>(DEFAULT_VISUAL_STYLE);

  // Validation & Conversion state
  const [diagnostics, setDiagnostics] = useState<StyleDiagnostic[]>([]);
  const [conversionReport, setConversionReport] = useState<StyleConversionReport | null>(null);
  const [convertTarget, setConvertTarget] = useState<StyleFormat>('MAPLIBRE_JSON');

  // Preview pane state (defaults strictly to Authoritative Server Rendered WMS per B5)
  const [previewEngine, setPreviewEngine] = useState<'server-wms' | 'vector-approx'>('server-wms');
  const [previewBbox, setPreviewBbox] = useState<[number, number, number, number]>([72, 16, 136, 54]);
  const [previewNonce, setPreviewNonce] = useState(1);
  const [wmsImgError, setWmsImgError] = useState(false);
  const [wmsLoading, setWmsLoading] = useState(false);
  const [wmsLatencyMs, setWmsLatencyMs] = useState<number | null>(null);
  const wmsStartRef = useRef<number>(0);

  // Legend & Protocol URL bar state
  const [legendError, setLegendError] = useState(false);
  const [legendViewMode, setLegendViewMode] = useState<'server' | 'draft'>('server');
  const [protocolTab, setProtocolTab] = useState<ProtocolUrlTab>('getmap');
  const [copiedUrlKey, setCopiedUrlKey] = useState<string | null>(null);

  // Thematic Classification Wizard state
  const [thematicField, setThematicField] = useState('');
  const [thematicMethod, setThematicMethod] = useState<ClassificationMethod>('jenks');
  const [thematicClassesCount, setThematicClassesCount] = useState(5);
  const [selectedRampId, setSelectedRampId] = useState('viridis');
  const [reverseRamp, setReverseRamp] = useState(false);
  const [thematicRules, setThematicRules] = useState<ThematicClassRule[]>([]);
  const [showAllRamps, setShowAllRamps] = useState(false);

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
    if (activeStyle.source_format === 'SLD_10' || activeStyle.source_format === 'SLD_11') {
      setLastSldVersion(activeStyle.source_format);
    }
    setCodeContent(activeStyle.raw_content);
    setConvertTarget(activeStyle.source_format === 'MAPLIBRE_JSON' ? 'SLD_11' : 'MAPLIBRE_JSON');
    setDirty(false);
    setVisualDirty(false);
    setLegendError(false);
    setWmsImgError(false);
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
      leftMode === 'editor' &&
      thematicExpanded,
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
      setVisualDirty(false);
      setSelectedStyleId(saved.id);
      setPreviewNonce((n) => n + 1);
      setLegendError(false);
      setWmsImgError(false);
      toast.success(
        tr('Style saved & compiled to StyleIR', '样式已保存并编译至 StyleIR'),
        `${saved.name} (v${saved.version})`,
      );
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
        toast.success(
          tr('Style validation passed', '样式校验通过'),
          `${res.diagnostics.length} notice(s)`,
        );
      } else {
        toast.warning(
          tr('Style validation reported issues', '样式校验发现语法或语义问题'),
          `${res.diagnostics.length} diagnostic(s)`,
        );
      }
    },
  });

  const convertMutation = useMutation({
    mutationFn: async ({
      target,
      applyOnSuccess,
    }: {
      target: StyleFormat;
      applyOnSuccess?: boolean;
    }) => {
      let report: StyleConversionReport;
      try {
        report = await apiClient.styles.convert({
          source_format: styleFormat,
          target_format: target,
          raw_content: codeContent,
        });
      } catch {
        // Offline / unimplemented endpoint fallback with transparent lossy diagnostics
        report = buildFallbackConversionReport(
          styleFormat,
          target,
          codeContent,
          visualConfig,
          styleName,
          activePreviewLayer?.name || previewLayerName || 'layer',
        );
      }
      return { report, applyOnSuccess: Boolean(applyOnSuccess) };
    },
    onSuccess: ({ report, applyOnSuccess }) => {
      setConversionReport(report);
      if (applyOnSuccess) {
        setStyleFormat(report.target_format);
        if (report.target_format === 'SLD_10' || report.target_format === 'SLD_11') {
          setLastSldVersion(report.target_format);
        }
        setConvertTarget(report.target_format === 'MAPLIBRE_JSON' ? lastSldVersion : 'MAPLIBRE_JSON');
        setCodeContent(report.output_content);
        setDirty(true);
        setVisualDirty(false);
        setDiagnostics(quickLocalDiagnostics(report.output_content, report.target_format));
      }
      if (report.lossy) {
        toast.warning(
          tr('Lossy StyleIR Conversion Detected', 'StyleIR 样式转换完成（存在有损/近似元素）'),
          `${report.issues.length} item(s) listed in StyleIR Report (B5)`,
        );
      } else {
        toast.success(
          tr('Style Converted Cleanly', '样式转换完成（100% 无损）'),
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
      if (rolled.source_format === 'SLD_10' || rolled.source_format === 'SLD_11') {
        setLastSldVersion(rolled.source_format);
      }
      setDirty(false);
      setVisualDirty(false);
      setPreviewNonce((n) => n + 1);
      toast.success(tr('Rolled back style version', '已回滚样式版本'), `v${rolled.version}`);
      void queryClient.invalidateQueries({ queryKey: queryKeys.styles(activeInstanceId) });
      void queryClient.invalidateQueries({
        queryKey: queryKeys.styleVersions(activeInstanceId, rolled.id),
      });
    },
  });

  const compileVisualToString = useCallback(
    (nextConfig: VisualStyleConfig, includeThematic = false): string => {
      const layerSlug = activePreviewLayer?.name || previewLayerName || 'layer';
      return styleFormat === 'MAPLIBRE_JSON'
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
    },
    [activePreviewLayer, previewLayerName, styleFormat, styleName, thematicField, thematicRules],
  );

  const applyVisualToCode = useCallback(
    (nextConfig: VisualStyleConfig, includeThematic = false) => {
      const generated = compileVisualToString(nextConfig, includeThematic);
      setCodeContent(generated);
      setDirty(true);
      setVisualDirty(false);
      setDiagnostics(quickLocalDiagnostics(generated, styleFormat));
      return generated;
    },
    [compileVisualToString, styleFormat],
  );

  const updateVisual = (patch: Partial<VisualStyleConfig>) => {
    setVisualConfig((prev) => ({ ...prev, ...patch }));
    setVisualDirty(true);
  };

  const handleSaveAndCompile = () => {
    if (visualDirty) {
      const compiled = applyVisualToCode(visualConfig, false);
      saveMutation.mutate(compiled);
      return;
    }
    saveMutation.mutate(codeContent);
  };

  const handleFormatTabClick = (family: 'SLD' | 'MAPLIBRE_JSON') => {
    const isCurrentlySld = styleFormat === 'SLD_11' || styleFormat === 'SLD_10';
    if (family === 'SLD' && isCurrentlySld) return;
    if (family === 'MAPLIBRE_JSON' && styleFormat === 'MAPLIBRE_JSON') return;

    const target: StyleFormat = family === 'SLD' ? lastSldVersion : 'MAPLIBRE_JSON';
    convertMutation.mutate({ target, applyOnSuccess: true });
  };

  const handleSldVersionToggle = (ver: 'SLD_11' | 'SLD_10') => {
    setLastSldVersion(ver);
    if (styleFormat === ver) return;
    if (styleFormat === 'SLD_10' || styleFormat === 'SLD_11') {
      convertMutation.mutate({ target: ver, applyOnSuccess: true });
    } else {
      setConvertTarget(ver);
    }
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

  // Track real tiny-skia WMS request start timestamp whenever preview URL updates
  useEffect(() => {
    if (previewEngine === 'server-wms' && serverWmsPreviewUrl) {
      wmsStartRef.current = typeof performance !== 'undefined' ? performance.now() : Date.now();
      setWmsLoading(true);
      setWmsImgError(false);
    }
  }, [previewEngine, serverWmsPreviewUrl]);

  const protocolUrls = useMemo(() => {
    const wmsBase = apiClient.ogc.wmsBaseUrl(activePreviewLayer?.workspace_name);
    const styleRest = activeStyle
      ? apiClient.buildUrl(`/api/v1/styles/${encodeURIComponent(activeStyle.id)}`)
      : apiClient.buildUrl('/api/v1/styles');
    return {
      getmap: toAbsoluteUrl(serverWmsPreviewUrl ?? wmsBase),
      legend: toAbsoluteUrl(serverLegendUrl ?? wmsBase),
      wms: toAbsoluteUrl(wmsBase),
      rest: toAbsoluteUrl(styleRest),
    };
  }, [activePreviewLayer, activeStyle, serverLegendUrl, serverWmsPreviewUrl]);

  const activeProtocolUrl = protocolUrls[protocolTab];

  const handleCopyText = async (key: string, label: string, text: string) => {
    await platform.copyToClipboard(text);
    setCopiedUrlKey(key);
    toast.success(tr('Copied to clipboard', '已复制到剪贴板'), label);
    window.setTimeout(() => {
      setCopiedUrlKey((prev) => (prev === key ? null : prev));
    }, 1600);
  };

  const errorCount = diagnostics.filter((d) => d.severity === 'error').length;
  const warnCount = diagnostics.filter((d) => d.severity === 'warning').length;
  const lostCount = conversionReport?.issues.filter((i) => i.severity === 'lost').length ?? 0;
  const approxCount =
    conversionReport?.issues.filter((i) => i.severity === 'approximated').length ?? 0;

  const isSldMode = styleFormat === 'SLD_11' || styleFormat === 'SLD_10';
  const visibleRamps = showAllRamps ? COLOR_RAMPS : COLOR_RAMPS.slice(0, 6);
  const versionsCount = versionsQuery.data?.length ?? 0;
  const effectivePattern = visualConfig.fillPattern ?? 'none';

  const handleCreateSampleStyle = () => {
    const sampleName = 'studio_sample_style';
    const starter = generateSldXml(DEFAULT_VISUAL_STYLE, 'SLD_11', sampleName);
    createStyleMutation.mutate({
      name: sampleName,
      workspace_id: null,
      source_format: 'SLD_11',
      raw_content: starter,
    });
  };

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
      {/* Top Studio 2.0 Workbench Header */}
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle bg-bg-surface px-5 py-3 shrink-0">
        <div className="flex flex-wrap items-center gap-2.5 min-w-0">
          <div className="flex items-center gap-2.5">
            <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-accent-soft text-accent border border-accent/25 shrink-0">
              <Palette className="h-4.5 w-4.5" />
            </div>
            <div className="leading-tight">
              <div className="flex items-center gap-2">
                <span className="text-base font-semibold tracking-tight text-text-primary">
                  {tr('Style Studio', '样式配图工作台')}
                </span>
                <Badge variant="sync" className="text-xs">
                  StyleIR
                </Badge>
              </div>
              <div className="text-xs text-text-secondary hidden sm:block mt-0.5">
                {tr(
                  'Dual-Core Cartography · SLD 1.0/1.1 ↔ MapLibre v8',
                  '双核配图工作台 · SLD 1.0/1.1 ↔ MapLibre v8 互转',
                )}
              </div>
            </div>
          </div>

          <div className="h-6 w-px bg-border-subtle hidden sm:block" />

          <Select
            size="sm"
            className="w-52"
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

          {(dirty || visualDirty) && (
            <Badge variant="warning" dot>
              {visualDirty && !dirty
                ? tr('Visual Pending', '参数待编译')
                : tr('Unsaved', '未保存')}
            </Badge>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant={leftMode === 'versions' ? 'subtle' : 'outline'}
            leftIcon={<History className="h-3.5 w-3.5" />}
            onClick={() => setLeftMode((m) => (m === 'versions' ? 'editor' : 'versions'))}
          >
            <span>{tr('Versions', '版本历史')}</span>
            {versionsCount > 0 && (
              <span className="ml-0.5 rounded-full bg-bg-hover px-1.5 text-xs font-mono text-text-secondary">
                {versionsCount}
              </span>
            )}
          </Button>
          <Button
            size="sm"
            variant="outline"
            leftIcon={<Plus className="h-3.5 w-3.5" />}
            onClick={() => setNewDialogOpen(true)}
          >
            {tr('New Style', '新建样式')}
          </Button>
          <Button
            size="sm"
            variant="secondary"
            loading={validateMutation.isPending}
            leftIcon={<CheckCircle2 className="h-3.5 w-3.5" />}
            onClick={() => validateMutation.mutate()}
          >
            {tr('Validate', '校验')}
          </Button>
          <Button
            size="sm"
            variant="primary"
            loading={saveMutation.isPending}
            leftIcon={<Save className="h-3.5 w-3.5" />}
            onClick={handleSaveAndCompile}
          >
            {tr('Save', '保存发布')}
          </Button>
          {activeStyle && (
            <Button
              size="icon-sm"
              variant="ghost"
              title={tr('Delete style', '删除样式')}
              onClick={() => deleteStyleMutation.mutate(activeStyle.id)}
            >
              <Trash2 className="h-4 w-4 text-status-err" />
            </Button>
          )}
        </div>
      </header>

      {/* Friendly Empty-State Onboarding Strip when Style Library has 0 styles */}
      {styleList.length === 0 && !stylesQuery.isLoading && (
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-accent/25 bg-accent-soft/45 px-5 py-3 shrink-0">
          <div className="flex items-center gap-3 min-w-0">
            <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-accent-soft text-accent border border-accent/25 shrink-0">
              <Sparkles className="h-4 w-4" />
            </div>
            <div className="min-w-0">
              <div className="text-sm font-semibold text-text-primary">
                {tr('No Saved Styles in Catalog Yet', '当前样式库还没有已保存的样式')}
              </div>
              <p className="text-xs text-text-secondary mt-0.5">
                {tr(
                  'Create a ready-to-use sample SLD style with one click, author a custom style, or import spatial data to preview live.',
                  '您可以一键创建示例样式快速体验配图，或先导入空间数据以开启实时服务端出图预览。',
                )}
              </p>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2 shrink-0">
            <Button
              size="sm"
              variant="primary"
              loading={createStyleMutation.isPending}
              leftIcon={<Sparkles className="h-3.5 w-3.5" />}
              onClick={handleCreateSampleStyle}
            >
              {tr('Create Sample Style', '一键创建示例样式')}
            </Button>
            <Button
              size="sm"
              variant="secondary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={() => setNewDialogOpen(true)}
            >
              {tr('Custom Style', '新建样式')}
            </Button>
            {layerList.length === 0 && (
              <Button
                size="sm"
                variant="outline"
                leftIcon={<Upload className="h-3.5 w-3.5" />}
                onClick={() => navigate('/import')}
              >
                {tr('Import Data', '导入空间数据')}
              </Button>
            )}
          </div>
        </div>
      )}

      {/* Main 3-Column Cartography Workbench */}
      <div className="@container flex-1 min-h-0 overflow-hidden">
        <div
          className={cn(
            'grid h-full min-h-0 grid-cols-1 overflow-y-auto @[780px]:overflow-hidden',
            expandedPane === null &&
              '@[780px]:grid-cols-[minmax(280px,340px)_minmax(290px,1.15fr)_minmax(280px,1fr)] @[1120px]:grid-cols-[minmax(325px,375px)_minmax(340px,1.18fr)_minmax(325px,1.05fr)]',
          )}
        >
          {/* ================================================================ */}
          {/* COLUMN 1 (LEFT): Thematic Wizard + Symbol/Texture/Label + CTA   */}
          {/* ================================================================ */}
          <section
            className={cn(
              'flex flex-col border-b @[780px]:h-full @[780px]:min-h-0 @[780px]:border-b-0 @[780px]:border-r @[780px]:overflow-hidden border-border-subtle bg-bg-panel/80',
              expandedPane !== null && 'hidden',
            )}
          >
            {/* Left Column Mode Switcher (Editor vs Version History) */}
            <div className="flex items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface/80 px-4 py-2.5 shrink-0">
              <div className="inline-flex w-full rounded-lg bg-bg-panel p-1 border border-border-subtle">
                <button
                  type="button"
                  onClick={() => setLeftMode('editor')}
                  className={cn(
                    'flex-1 inline-flex items-center justify-center gap-1.5 rounded-md px-3 py-1.5 text-[13px] font-medium transition-all cursor-pointer',
                    leftMode === 'editor'
                      ? 'bg-bg-surface text-text-primary shadow-xs'
                      : 'text-text-muted hover:text-text-primary',
                  )}
                >
                  <SlidersHorizontal className="h-3.5 w-3.5 text-accent" />
                  <span>{tr('Visual & Thematic', '配图与分级')}</span>
                </button>
                <button
                  type="button"
                  onClick={() => setLeftMode('versions')}
                  className={cn(
                    'flex-1 inline-flex items-center justify-center gap-1.5 rounded-md px-3 py-1.5 text-[13px] font-medium transition-all cursor-pointer',
                    leftMode === 'versions'
                      ? 'bg-bg-surface text-text-primary shadow-xs'
                      : 'text-text-muted hover:text-text-primary',
                  )}
                >
                  <History className="h-3.5 w-3.5 text-status-sync" />
                  <span>{tr('Versions', '版本回滚')}</span>
                  {versionsCount > 0 && (
                    <Badge variant="secondary" className="text-xs px-1.5 py-0">
                      {versionsCount}
                    </Badge>
                  )}
                </button>
              </div>
            </div>

            {leftMode === 'editor' ? (
              <>
                <div className="flex-1 min-h-0 overflow-y-auto p-4 space-y-4">
                  {/* CARD 1: Thematic Classification Wizard (专题分级设色向导) */}
                  <div className="rounded-xl border border-border-subtle bg-bg-surface shadow-xs overflow-hidden">
                    <button
                      type="button"
                      onClick={() => setThematicExpanded((v) => !v)}
                      className="flex w-full items-center justify-between gap-2 px-4 py-3 text-left hover:bg-bg-hover/50 transition-colors cursor-pointer"
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-accent-soft text-accent shrink-0">
                          <Wand2 className="h-4 w-4" />
                        </span>
                        <div className="min-w-0">
                          <div className="text-sm font-semibold text-text-primary truncate">
                            {tr('Thematic Classification Wizard', '专题分级设色向导')}
                          </div>
                          <div className="text-xs text-text-muted truncate">
                            {tr(
                              'Jenks / Equal / Quantile / Unique',
                              '自然断点 / 等距 / 分位数 / 唯一值',
                            )}
                          </div>
                        </div>
                      </div>
                      <div className="flex items-center gap-1.5 shrink-0">
                        <Badge variant="info" className="font-mono tabular-nums text-xs">
                          n={activeFieldValues.length}
                        </Badge>
                        {thematicExpanded ? (
                          <ChevronDown className="h-4 w-4 text-text-muted" />
                        ) : (
                          <ChevronRight className="h-4 w-4 text-text-muted" />
                        )}
                      </div>
                    </button>

                    {thematicExpanded && (
                      <div className="border-t border-border-subtle p-4 space-y-4">
                        <div className="grid grid-cols-2 gap-3">
                          <div className="space-y-1.5">
                            <label className="text-xs font-medium text-text-secondary">
                              {tr('Field', '分级字段')}
                            </label>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              list="gs-style-thematic-fields"
                              placeholder="population"
                              value={thematicField}
                              onChange={(e) => setThematicField(e.target.value)}
                            />
                            <datalist id="gs-style-thematic-fields">
                              {availableFields.map((f) => (
                                <option key={f} value={f} />
                              ))}
                            </datalist>
                          </div>

                          <div className="space-y-1.5">
                            <label className="text-xs font-medium text-text-secondary">
                              {tr('Method', '分级算法')}
                            </label>
                            <Select
                              size="sm"
                              value={thematicMethod}
                              onValueChange={(v) => setThematicMethod(v as ClassificationMethod)}
                              options={[
                                { value: 'jenks', label: tr('Jenks Breaks', '自然断点 (Jenks)') },
                                { value: 'quantile', label: tr('Quantile', '分位数 (Quantile)') },
                                {
                                  value: 'equal_interval',
                                  label: tr('Equal Interval', '等间距 (Equal)'),
                                },
                                { value: 'unique', label: tr('Unique Values', '唯一值分类') },
                              ]}
                            />
                          </div>
                        </div>

                        <Slider
                          label={tr('Classes', '色阶分段数')}
                          min={2}
                          max={12}
                          step={1}
                          value={[thematicClassesCount]}
                          formatValue={(v) => `${v} ${tr('classes', '级')}`}
                          onValueChange={([v]) => v !== undefined && setThematicClassesCount(v)}
                        />

                        {/* Offline Cartographic Color Ramps */}
                        <div className="space-y-2">
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-xs font-medium text-text-secondary">
                              {tr('Offline Color Ramp', '内置色带')}
                            </span>
                            <div className="flex items-center gap-2">
                              <Switch
                                checked={reverseRamp}
                                onCheckedChange={setReverseRamp}
                                label={tr('Reverse', '反转')}
                              />
                            </div>
                          </div>
                          <div className="grid grid-cols-2 gap-2">
                            {visibleRamps.map((ramp) => {
                              const colors = reverseRamp
                                ? [...ramp.colors].reverse()
                                : ramp.colors;
                              const selected = ramp.id === selectedRampId;
                              return (
                                <button
                                  key={ramp.id}
                                  type="button"
                                  onClick={() => setSelectedRampId(ramp.id)}
                                  className={cn(
                                    'rounded-lg border p-2 text-left transition-all cursor-pointer',
                                    selected
                                      ? 'border-accent bg-accent-soft/60 shadow-2xs'
                                      : 'border-border-subtle bg-bg-panel/70 hover:bg-bg-hover',
                                  )}
                                >
                                  <div className="flex items-center justify-between text-xs text-text-secondary mb-1.5">
                                    <span className="font-medium truncate">{ramp.name}</span>
                                  </div>
                                  <div
                                    className="h-2.5 w-full rounded-full"
                                    style={{
                                      background: `linear-gradient(90deg, ${colors.join(', ')})`,
                                    }}
                                  />
                                </button>
                              );
                            })}
                          </div>
                          {COLOR_RAMPS.length > 6 && (
                            <button
                              type="button"
                              onClick={() => setShowAllRamps((v) => !v)}
                              className="w-full text-center text-xs font-medium text-accent hover:text-accent-hover cursor-pointer pt-1"
                            >
                              {showAllRamps
                                ? tr('Show fewer ramps', '收起部分色带')
                                : tr(
                                    `Show all ${COLOR_RAMPS.length} offline ramps`,
                                    `展开全部 ${COLOR_RAMPS.length} 套离线色带`,
                                  )}
                            </button>
                          )}
                        </div>

                        {/* Color Class Breakdown Cards (圆角色块 + 等宽范围表达式) */}
                        <div className="space-y-2 pt-2 border-t border-border-subtle">
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-xs font-semibold text-text-secondary">
                              {tr('Color Stops & Rules', '色阶分段规则')} ({thematicRules.length})
                            </span>
                            <Button
                              size="xs"
                              variant="subtle"
                              leftIcon={<Sparkles className="h-3.5 w-3.5" />}
                              onClick={() => {
                                if (!thematicField.trim()) {
                                  toast.warning(
                                    tr('Enter or select a field name first', '请先选择分级字段'),
                                  );
                                  return;
                                }
                                applyVisualToCode(visualConfig, true);
                                toast.success(
                                  tr('Thematic style rules compiled', '分级设色规则已编译至代码'),
                                  `${thematicRules.length} rules on "${thematicField}"`,
                                );
                              }}
                            >
                              {tr('Apply Rules', '生成代码规则')}
                            </Button>
                          </div>

                          <div className="space-y-2">
                            {thematicRules.map((cls, idx) => {
                              const expr = formatThematicRuleExpression(
                                thematicField,
                                cls,
                                idx === thematicRules.length - 1,
                              );
                              return (
                                <div
                                  key={cls.id}
                                  className="rounded-lg border border-border-subtle bg-bg-panel/75 hover:border-border-default p-2.5 space-y-2 transition-colors"
                                >
                                  <div className="flex items-center gap-2">
                                    <ColorSwatchPicker
                                      size="sm"
                                      value={cls.color}
                                      title={cls.color}
                                      onChange={(hex) => {
                                        const next = [...thematicRules];
                                        next[idx] = { ...cls, color: hex };
                                        setThematicRules(next);
                                      }}
                                    />
                                    <Input
                                      inputSize="sm"
                                      className="h-7 text-xs"
                                      value={cls.label}
                                      onChange={(e) => {
                                        const next = [...thematicRules];
                                        next[idx] = { ...cls, label: e.target.value };
                                        setThematicRules(next);
                                      }}
                                    />
                                    {cls.count !== undefined && (
                                      <span className="rounded-full bg-bg-surface border border-border-subtle px-2 py-0.5 font-mono text-xs text-text-muted tabular-nums shrink-0">
                                        {cls.count}
                                      </span>
                                    )}
                                  </div>
                                  <div className="flex items-center justify-between gap-2">
                                    <code className="block flex-1 truncate rounded-md border border-border-subtle bg-bg-surface px-2 py-1 font-mono text-xs text-text-secondary">
                                      {expr}
                                    </code>
                                    <span className="font-mono text-xs text-text-muted shrink-0 uppercase">
                                      {cls.color}
                                    </span>
                                  </div>
                                </div>
                              );
                            })}
                          </div>
                        </div>
                      </div>
                    )}
                  </div>

                  {/* CARD 2: Symbol, Texture & Label Controls (符号、纹理与注记控制) */}
                  <div className="rounded-xl border border-border-subtle bg-bg-surface shadow-xs overflow-hidden">
                    <div className="flex items-center justify-between gap-2 px-4 py-3">
                      <button
                        type="button"
                        onClick={() => setSymbolExpanded((v) => !v)}
                        className="flex items-center gap-2.5 min-w-0 flex-1 text-left cursor-pointer"
                      >
                        <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-status-sync-soft text-status-sync shrink-0">
                          <SlidersHorizontal className="h-4 w-4" />
                        </span>
                        <div className="min-w-0">
                          <div className="text-sm font-semibold text-text-primary truncate">
                            {tr('Symbol, Texture & Labels', '符号、纹理与注记控制')}
                          </div>
                          <div className="text-xs text-text-muted truncate">
                            {tr(
                              'Fill · GraphicFill · Stroke · Halo · Scale',
                              '填充 · 阴影纹理 · 描边 · 注记光晕 · 比例尺',
                            )}
                          </div>
                        </div>
                      </button>
                      <div className="flex items-center gap-1.5 shrink-0">
                        <Button
                          size="xs"
                          variant="subtle"
                          leftIcon={<Sparkles className="h-3.5 w-3.5" />}
                          onClick={() => {
                            applyVisualToCode(visualConfig, false);
                            toast.info(
                              tr(
                                'Visual controls compiled to style code',
                                '符号与注记参数已同步至代码编辑器',
                              ),
                            );
                          }}
                        >
                          {tr('Sync', '同步')}
                        </Button>
                        <button
                          type="button"
                          onClick={() => setSymbolExpanded((v) => !v)}
                          className="p-1 text-text-muted hover:text-text-primary cursor-pointer"
                          aria-label={tr('Toggle section', '展开或收起')}
                        >
                          {symbolExpanded ? (
                            <ChevronDown className="h-4 w-4" />
                          ) : (
                            <ChevronRight className="h-4 w-4" />
                          )}
                        </button>
                      </div>
                    </div>

                    {symbolExpanded && (
                      <div className="border-t border-border-subtle p-4 space-y-4">
                        {/* Symbolizer Kind Segmented Control */}
                        <div className="grid grid-cols-4 gap-1 rounded-lg bg-bg-panel p-1 border border-border-subtle">
                          {(
                            [
                              { id: 'polygon', label: tr('Polygon', '面状') },
                              { id: 'line', label: tr('Line', '线状') },
                              { id: 'point', label: tr('Point', '点状') },
                              { id: 'raster', label: tr('Raster', '栅格') },
                            ] as Array<{ id: SymbolizerKind; label: string }>
                          ).map((opt) => (
                            <button
                              key={opt.id}
                              type="button"
                              onClick={() => updateVisual({ symbolizerKind: opt.id })}
                              className={cn(
                                'rounded-md py-1.5 text-xs font-medium transition-all cursor-pointer',
                                visualConfig.symbolizerKind === opt.id
                                  ? 'bg-bg-surface text-accent shadow-xs'
                                  : 'text-text-muted hover:text-text-primary',
                              )}
                            >
                              {opt.label}
                            </button>
                          ))}
                        </div>

                        {/* Polygon Fill & GraphicFill Texture */}
                        {visualConfig.symbolizerKind === 'polygon' && (
                          <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5 space-y-3">
                            <Switch
                              checked={visualConfig.fillEnabled}
                              onCheckedChange={(v) => updateVisual({ fillEnabled: v })}
                              label={tr('Polygon Fill & Texture', '面填充与阴影纹理')}
                            />
                            {visualConfig.fillEnabled && (
                              <div className="space-y-3 pt-1">
                                <div className="grid grid-cols-1 gap-3">
                                  <div className="flex items-center gap-2">
                                    <ColorSwatchPicker
                                      value={visualConfig.fillColor}
                                      onChange={(hex) => updateVisual({ fillColor: hex })}
                                      title={tr('Fill Color', '填充颜色')}
                                    />
                                    <Input
                                      inputSize="sm"
                                      className="font-mono"
                                      value={visualConfig.fillColor}
                                      onChange={(e) => updateVisual({ fillColor: e.target.value })}
                                    />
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

                                {/* Texture / GraphicFill Pattern Selector */}
                                <div className="space-y-2 pt-2 border-t border-border-subtle/70">
                                  <div className="flex items-center justify-between">
                                    <span className="text-xs font-medium text-text-secondary">
                                      {tr('Texture Pattern (GraphicFill)', '叠加纹理 (GraphicFill)')}
                                    </span>
                                    {effectivePattern !== 'none' && (
                                      <Badge variant="warning" className="text-xs">
                                        SLD Only
                                      </Badge>
                                    )}
                                  </div>
                                  <div className="grid grid-cols-5 gap-1.5">
                                    {(
                                      [
                                        { id: 'none', label: tr('Solid', '纯色') },
                                        { id: 'hatch-45', label: tr('Hatch', '斜线') },
                                        { id: 'crosshatch', label: tr('Cross', '交叉') },
                                        { id: 'dots', label: tr('Dots', '点阵') },
                                        { id: 'grid', label: tr('Grid', '网格') },
                                      ] as Array<{ id: FillPatternPreset; label: string }>
                                    ).map((pat) => (
                                      <button
                                        key={pat.id}
                                        type="button"
                                        onClick={() => updateVisual({ fillPattern: pat.id })}
                                        className={cn(
                                          'flex flex-col items-center justify-center gap-1 rounded-lg border py-2 px-1 text-xs transition-all cursor-pointer',
                                          effectivePattern === pat.id
                                            ? 'border-accent bg-accent-soft text-accent font-medium'
                                            : 'border-border-subtle bg-bg-surface text-text-muted hover:text-text-primary hover:bg-bg-hover',
                                        )}
                                      >
                                        <PatternThumb pattern={pat.id} />
                                        <span className="truncate">{pat.label}</span>
                                      </button>
                                    ))}
                                  </div>

                                  {effectivePattern !== 'none' && (
                                    <div className="grid grid-cols-2 gap-2.5 pt-1">
                                      <div className="flex items-center gap-1.5">
                                        <ColorSwatchPicker
                                          size="sm"
                                          value={
                                            visualConfig.fillPatternColor ||
                                            visualConfig.strokeColor
                                          }
                                          onChange={(hex) =>
                                            updateVisual({ fillPatternColor: hex })
                                          }
                                        />
                                        <Input
                                          inputSize="sm"
                                          className="font-mono"
                                          value={
                                            visualConfig.fillPatternColor ||
                                            visualConfig.strokeColor
                                          }
                                          onChange={(e) =>
                                            updateVisual({ fillPatternColor: e.target.value })
                                          }
                                        />
                                      </div>
                                      <Slider
                                        label={tr('Tile Size', '纹理间距')}
                                        min={4}
                                        max={24}
                                        step={2}
                                        value={[visualConfig.fillPatternSize ?? 8]}
                                        formatValue={(v) => `${v}px`}
                                        onValueChange={([v]) =>
                                          v !== undefined && updateVisual({ fillPatternSize: v })
                                        }
                                      />
                                    </div>
                                  )}
                                </div>
                              </div>
                            )}
                          </div>
                        )}

                        {/* Stroke Section (Polygon & Line) */}
                        {(visualConfig.symbolizerKind === 'polygon' ||
                          visualConfig.symbolizerKind === 'line') && (
                          <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5 space-y-3">
                            <Switch
                              checked={visualConfig.strokeEnabled}
                              onCheckedChange={(v) => updateVisual({ strokeEnabled: v })}
                              label={tr('Stroke / Outline', '描边与线型 (Stroke)')}
                            />
                            {visualConfig.strokeEnabled && (
                              <div className="space-y-3 pt-1">
                                <div className="flex items-center gap-2">
                                  <ColorSwatchPicker
                                    value={visualConfig.strokeColor}
                                    onChange={(hex) => updateVisual({ strokeColor: hex })}
                                    title={tr('Stroke Color', '描边颜色')}
                                  />
                                  <Input
                                    inputSize="sm"
                                    className="font-mono"
                                    value={visualConfig.strokeColor}
                                    onChange={(e) => updateVisual({ strokeColor: e.target.value })}
                                  />
                                </div>
                                <div className="grid grid-cols-2 gap-3">
                                  <Slider
                                    label={tr('Width', '线宽')}
                                    min={0.5}
                                    max={16}
                                    step={0.5}
                                    value={[visualConfig.strokeWidth]}
                                    formatValue={(v) => `${v}px`}
                                    onValueChange={([v]) =>
                                      v !== undefined && updateVisual({ strokeWidth: v })
                                    }
                                  />
                                  <Slider
                                    label={tr('Opacity', '不透明度')}
                                    min={0}
                                    max={100}
                                    step={5}
                                    value={[Math.round(visualConfig.strokeOpacity * 100)]}
                                    formatValue={(v) => `${v}%`}
                                    onValueChange={([v]) =>
                                      v !== undefined && updateVisual({ strokeOpacity: v / 100 })
                                    }
                                  />
                                </div>
                                <div className="grid grid-cols-2 gap-2.5">
                                  <div className="space-y-1.5">
                                    <label className="text-xs text-text-secondary">
                                      {tr('Dash', '虚线样式')}
                                    </label>
                                    <Select
                                      size="sm"
                                      value={visualConfig.strokeDash}
                                      onValueChange={(v) =>
                                        updateVisual({ strokeDash: v as DashPreset })
                                      }
                                      options={[
                                        { value: 'solid', label: tr('Solid', '实线') },
                                        { value: 'dashed', label: tr('Dashed', '虚线 (8 4)') },
                                        { value: 'dotted', label: tr('Dotted', '点线 (2 4)') },
                                        { value: 'dashdot', label: tr('Dash-Dot', '点划线') },
                                      ]}
                                    />
                                  </div>
                                  <div className="space-y-1.5">
                                    <label className="text-xs text-text-secondary">
                                      {tr('Line Cap', '端点样式')}
                                    </label>
                                    <Select
                                      size="sm"
                                      value={visualConfig.strokeLineCap}
                                      onValueChange={(v) =>
                                        updateVisual({
                                          strokeLineCap: v as VisualStyleConfig['strokeLineCap'],
                                        })
                                      }
                                      options={[
                                        { value: 'round', label: tr('Round', '圆角 (round)') },
                                        { value: 'butt', label: tr('Butt', '平头 (butt)') },
                                        { value: 'square', label: tr('Square', '方头 (square)') },
                                      ]}
                                    />
                                  </div>
                                </div>
                              </div>
                            )}
                          </div>
                        )}

                        {/* Point Mark Section */}
                        {visualConfig.symbolizerKind === 'point' && (
                          <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5 space-y-3">
                            <div className="text-[13px] font-semibold text-text-primary">
                              {tr('Point Mark Symbolizer', '点状符号 (Mark)')}
                            </div>
                            <div className="grid grid-cols-2 gap-2.5">
                              <div className="space-y-1.5">
                                <label className="text-xs text-text-secondary">
                                  {tr('Shape', '符号形状')}
                                </label>
                                <Select
                                  size="sm"
                                  value={visualConfig.markShape}
                                  onValueChange={(v) =>
                                    updateVisual({ markShape: v as MarkShape })
                                  }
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
                                label={tr('Size', '尺寸')}
                                min={2}
                                max={48}
                                step={1}
                                value={[visualConfig.markSize]}
                                formatValue={(v) => `${v}px`}
                                onValueChange={([v]) =>
                                  v !== undefined && updateVisual({ markSize: v })
                                }
                              />
                              <div className="space-y-1.5">
                                <label className="text-xs text-text-secondary">
                                  {tr('Fill', '填充色')}
                                </label>
                                <div className="flex items-center gap-1.5">
                                  <ColorSwatchPicker
                                    size="sm"
                                    value={visualConfig.markFillColor}
                                    onChange={(hex) => updateVisual({ markFillColor: hex })}
                                  />
                                  <Input
                                    inputSize="sm"
                                    className="font-mono"
                                    value={visualConfig.markFillColor}
                                    onChange={(e) =>
                                      updateVisual({ markFillColor: e.target.value })
                                    }
                                  />
                                </div>
                              </div>
                              <div className="space-y-1.5">
                                <label className="text-xs text-text-secondary">
                                  {tr('Stroke', '轮廓色')}
                                </label>
                                <div className="flex items-center gap-1.5">
                                  <ColorSwatchPicker
                                    size="sm"
                                    value={visualConfig.markStrokeColor}
                                    onChange={(hex) => updateVisual({ markStrokeColor: hex })}
                                  />
                                  <Input
                                    inputSize="sm"
                                    className="font-mono"
                                    value={visualConfig.markStrokeColor}
                                    onChange={(e) =>
                                      updateVisual({ markStrokeColor: e.target.value })
                                    }
                                  />
                                </div>
                              </div>
                              <Slider
                                label={tr('Rotation', '旋转角')}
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
                                label={tr('Outline', '轮廓宽')}
                                min={0}
                                max={8}
                                step={0.5}
                                value={[visualConfig.markStrokeWidth]}
                                formatValue={(v) => `${v}px`}
                                onValueChange={([v]) =>
                                  v !== undefined && updateVisual({ markStrokeWidth: v })
                                }
                              />
                            </div>
                          </div>
                        )}

                        {/* Raster ColorMap Section */}
                        {visualConfig.symbolizerKind === 'raster' && (
                          <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5 space-y-3">
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <span className="text-[13px] font-semibold text-text-primary">
                                {tr('Raster ColorMap', '栅格伪彩色带')}
                              </span>
                              <div className="flex items-center gap-1">
                                {(['dem', 'ndvi', 'thermal', 'gray'] as const).map((preset) => (
                                  <Button
                                    key={preset}
                                    size="xs"
                                    variant="outline"
                                    onClick={() => applyRasterPreset(preset)}
                                  >
                                    {preset.toUpperCase()}
                                  </Button>
                                ))}
                              </div>
                            </div>

                            <div className="grid grid-cols-2 gap-2.5">
                              <div className="space-y-1.5">
                                <label className="text-xs text-text-secondary">
                                  {tr('Mode', '插值模式')}
                                </label>
                                <Select
                                  size="sm"
                                  value={visualConfig.rasterType}
                                  onValueChange={(v) =>
                                    updateVisual({ rasterType: v as RasterColorMapType })
                                  }
                                  options={[
                                    { value: 'ramp', label: tr('Ramp', '连续渐变') },
                                    { value: 'intervals', label: tr('Intervals', '分段区间') },
                                    { value: 'values', label: tr('Values', '精确值') },
                                  ]}
                                />
                              </div>
                              <Slider
                                label={tr('Opacity', '透明度')}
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

                            <div
                              className="h-3 w-full rounded-full border border-border-default"
                              style={{
                                background: `linear-gradient(90deg, ${visualConfig.rasterStops
                                  .map((s) => s.color)
                                  .join(', ')})`,
                              }}
                            />

                            <div className="space-y-2">
                              {visualConfig.rasterStops.map((stop, idx) => (
                                <div key={stop.id} className="flex items-center gap-2">
                                  <ColorSwatchPicker
                                    size="sm"
                                    value={stop.color}
                                    onChange={(hex) => {
                                      const next = [...visualConfig.rasterStops];
                                      next[idx] = { ...stop, color: hex };
                                      updateVisual({ rasterStops: next });
                                    }}
                                  />
                                  <Input
                                    inputSize="sm"
                                    type="number"
                                    className="w-20 font-mono"
                                    value={String(stop.value)}
                                    onChange={(e) => {
                                      const parsed = Number(e.target.value);
                                      const next = [...visualConfig.rasterStops];
                                      next[idx] = {
                                        ...stop,
                                        value: Number.isFinite(parsed) ? parsed : 0,
                                      };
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
                                        rasterStops: visualConfig.rasterStops.filter(
                                          (_, i) => i !== idx,
                                        ),
                                      })
                                    }
                                  >
                                    <Trash2 className="h-3.5 w-3.5 text-text-muted" />
                                  </Button>
                                </div>
                              ))}
                              <Button
                                size="xs"
                                variant="outline"
                                leftIcon={<Plus className="h-3.5 w-3.5" />}
                                onClick={() => {
                                  const last =
                                    visualConfig.rasterStops[visualConfig.rasterStops.length - 1];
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
                          <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5 space-y-3">
                            <Switch
                              checked={visualConfig.labelEnabled}
                              onCheckedChange={(v) => updateVisual({ labelEnabled: v })}
                              label={tr('Text Labels & Halo', '注记标注与光晕 (Halo)')}
                            />
                            {visualConfig.labelEnabled && (
                              <div className="space-y-3 pt-1">
                                <div className="grid grid-cols-2 gap-2.5">
                                  <div className="space-y-1.5">
                                    <label className="text-xs text-text-secondary">
                                      {tr('Field', '标注字段')}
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

                                  <div className="space-y-1.5">
                                    <label className="text-xs text-text-secondary">
                                      {tr('Font', '离线字体')}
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
                                </div>

                                <div className="grid grid-cols-2 gap-2.5">
                                  <Slider
                                    label={tr('Font Size', '字号')}
                                    min={8}
                                    max={36}
                                    step={1}
                                    value={[visualConfig.labelFontSize]}
                                    formatValue={(v) => `${v}px`}
                                    onValueChange={([v]) =>
                                      v !== undefined && updateVisual({ labelFontSize: v })
                                    }
                                  />
                                  <div className="space-y-1.5">
                                    <label className="text-xs text-text-secondary">
                                      {tr('Text Color', '文字色')}
                                    </label>
                                    <div className="flex items-center gap-1.5">
                                      <ColorSwatchPicker
                                        size="sm"
                                        value={visualConfig.labelColor}
                                        onChange={(hex) => updateVisual({ labelColor: hex })}
                                      />
                                      <Input
                                        inputSize="sm"
                                        className="font-mono"
                                        value={visualConfig.labelColor}
                                        onChange={(e) =>
                                          updateVisual({ labelColor: e.target.value })
                                        }
                                      />
                                    </div>
                                  </div>
                                </div>

                                <div className="border-t border-border-subtle/70 pt-2.5 space-y-2.5">
                                  <Switch
                                    checked={visualConfig.haloEnabled}
                                    onCheckedChange={(v) => updateVisual({ haloEnabled: v })}
                                    label={tr('Text Halo', '描边光晕 (Halo)')}
                                  />
                                  {visualConfig.haloEnabled && (
                                    <div className="grid grid-cols-2 gap-2.5">
                                      <div className="flex items-center gap-1.5">
                                        <ColorSwatchPicker
                                          size="sm"
                                          value={visualConfig.haloColor}
                                          onChange={(hex) => updateVisual({ haloColor: hex })}
                                        />
                                        <Input
                                          inputSize="sm"
                                          className="font-mono"
                                          value={visualConfig.haloColor}
                                          onChange={(e) =>
                                            updateVisual({ haloColor: e.target.value })
                                          }
                                        />
                                      </div>
                                      <Slider
                                        label={tr('Radius', '半径')}
                                        min={0.5}
                                        max={6}
                                        step={0.5}
                                        value={[visualConfig.haloRadius]}
                                        formatValue={(v) => `${v}px`}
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

                        {/* OGC 0.28 mm Scale Denominator Visibility */}
                        <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3.5 space-y-3">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <span className="text-[13px] font-semibold text-text-primary">
                              {tr('Scale Visibility', '比例尺可见范围')}
                            </span>
                            <div className="flex items-center gap-1">
                              <Button
                                size="xs"
                                variant="outline"
                                onClick={() =>
                                  updateVisual({
                                    minScaleDenominator: 0,
                                    maxScaleDenominator: 100_000_000,
                                  })
                                }
                              >
                                {tr('All', '全比例尺')}
                              </Button>
                              <Button
                                size="xs"
                                variant="outline"
                                onClick={() =>
                                  updateVisual({
                                    minScaleDenominator: 5_000,
                                    maxScaleDenominator: 500_000,
                                  })
                                }
                              >
                                {tr('City', '城市')}
                              </Button>
                              <Button
                                size="xs"
                                variant="outline"
                                onClick={() =>
                                  updateVisual({
                                    minScaleDenominator: 0,
                                    maxScaleDenominator: 25_000,
                                  })
                                }
                              >
                                {tr('Street', '街道')}
                              </Button>
                            </div>
                          </div>

                          <Slider
                            label={tr('OGC 0.28 mm Scale', 'OGC 比例尺分母')}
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

                          <div className="grid grid-cols-2 gap-2.5">
                            <div className="space-y-1">
                              <label className="text-xs font-mono text-text-secondary">
                                MinScale
                              </label>
                              <Input
                                inputSize="sm"
                                type="number"
                                className="font-mono"
                                value={String(visualConfig.minScaleDenominator)}
                                onChange={(e) =>
                                  updateVisual({
                                    minScaleDenominator: Math.max(0, Number(e.target.value) || 0),
                                  })
                                }
                              />
                            </div>
                            <div className="space-y-1">
                              <label className="text-xs font-mono text-text-secondary">
                                MaxScale
                              </label>
                              <Input
                                inputSize="sm"
                                type="number"
                                className="font-mono"
                                value={String(visualConfig.maxScaleDenominator)}
                                onChange={(e) =>
                                  updateVisual({
                                    maxScaleDenominator: Math.max(0, Number(e.target.value) || 0),
                                  })
                                }
                              />
                            </div>
                          </div>
                        </div>
                      </div>
                    )}
                  </div>
                </div>

                {/* Sticky Bottom Primary CTA: 保存并编译至 StyleIR */}
                <div className="shrink-0 border-t border-border-subtle bg-bg-surface p-4 space-y-2">
                  <Button
                    size="md"
                    variant="primary"
                    className="w-full gs-glow-accent font-semibold"
                    loading={saveMutation.isPending}
                    leftIcon={<Save className="h-4 w-4" />}
                    onClick={handleSaveAndCompile}
                  >
                    {tr('Save & Compile to StyleIR', '保存并编译至 StyleIR')}
                  </Button>
                  <div className="flex items-center justify-between text-xs text-text-muted px-0.5">
                    <span className="font-mono truncate">
                      {styleName} · {styleFormat}
                    </span>
                    <span className="tabular-nums shrink-0">
                      {errorCount > 0
                        ? tr(`${errorCount} error(s)`, `${errorCount} 处错误`)
                        : tr('StyleIR Ready', 'StyleIR 就绪')}
                    </span>
                  </div>
                </div>
              </>
            ) : (
              /* Version History & One-Click Rollback inside Left Column */
              <div className="flex-1 min-h-0 overflow-y-auto p-4 space-y-3">
                {!activeStyle ? (
                  <div className="rounded-xl border border-dashed border-border-default bg-bg-surface p-6 text-center space-y-3">
                    <p className="text-sm text-text-secondary leading-relaxed">
                      {tr(
                        'Save or select a style to view its version history and rollback points.',
                        '请先保存或选择一个已有样式以查看历史版本与回滚记录。',
                      )}
                    </p>
                    <Button
                      size="sm"
                      variant="primary"
                      leftIcon={<Sparkles className="h-3.5 w-3.5" />}
                      onClick={handleCreateSampleStyle}
                    >
                      {tr('Create Sample Style', '一键创建示例样式')}
                    </Button>
                  </div>
                ) : versionsCount === 0 ? (
                  <div className="rounded-xl border border-dashed border-border-default bg-bg-surface p-6 text-center text-sm text-text-secondary">
                    {tr(
                      'No historical snapshots recorded yet. Saving edits automatically creates a version entry.',
                      '暂无历史版本快照，每次保存样式都会自动生成可回滚版本。',
                    )}
                  </div>
                ) : (
                  (versionsQuery.data ?? []).map((ver) => (
                    <div
                      key={ver.version}
                      className={cn(
                        'rounded-xl border p-4 space-y-2.5 transition-colors',
                        inspectedVersion?.version === ver.version
                          ? 'border-accent bg-accent-soft/45'
                          : 'border-border-subtle bg-bg-surface hover:border-border-default',
                      )}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2 min-w-0">
                          <Badge variant="default" className="font-mono">
                            v{ver.version}
                          </Badge>
                          <Badge variant="secondary" className="text-xs font-mono">
                            {ver.source_format}
                          </Badge>
                        </div>
                        <span className="text-xs text-text-muted tabular-nums shrink-0">
                          {formatRelativeTime(ver.created_at)}
                        </span>
                      </div>

                      {ver.author && (
                        <div className="text-xs text-text-muted truncate">
                          {tr('Author:', '作者:')} {ver.author}
                        </div>
                      )}

                      {ver.comment && (
                        <p className="text-[13px] text-text-secondary leading-relaxed">{ver.comment}</p>
                      )}

                      <div className="flex items-center justify-end gap-2 pt-1">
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
                            : tr('Inspect', '查看源码')}
                        </Button>
                        <Button
                          size="xs"
                          variant="secondary"
                          loading={rollbackMutation.isPending}
                          leftIcon={<RotateCcw className="h-3.5 w-3.5" />}
                          onClick={() =>
                            rollbackMutation.mutate({
                              id: activeStyle.id,
                              version: ver.version,
                            })
                          }
                        >
                          {tr('Rollback v', '回滚至 v')}
                          {ver.version}
                        </Button>
                      </div>

                      {inspectedVersion?.version === ver.version && (
                        <pre className="max-h-56 overflow-auto rounded-lg gs-code-surface p-3 text-xs leading-relaxed">
                          {ver.raw_content}
                        </pre>
                      )}
                    </div>
                  ))
                )}
              </div>
            )}
          </section>

          {/* ================================================================ */}
          {/* COLUMN 2 (CENTER): Segmented Code Tabs + Monaco + B5 Loss Card  */}
          {/* ================================================================ */}
          <section
            className={cn(
              'flex min-h-[460px] flex-col border-b @[780px]:h-full @[780px]:min-h-0 @[780px]:border-b-0 @[780px]:border-r border-border-subtle bg-bg-canvas overflow-hidden',
              expandedPane === 'code' && 'h-full min-h-0 border-b-0 border-r-0',
              expandedPane === 'preview' && 'hidden',
            )}
          >
            {/* Center Top Segmented Tab Bar + SLD ↔ MapLibre Conversion Shortcut */}
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2.5 shrink-0">
              <div className="flex flex-wrap items-center gap-2 min-w-0">
                <div className="inline-flex items-center rounded-lg bg-bg-panel p-1 border border-border-subtle">
                  <button
                    type="button"
                    onClick={() => handleFormatTabClick('SLD')}
                    className={cn(
                      'inline-flex items-center gap-1.5 rounded-md px-3 py-1 text-[13px] font-medium transition-all cursor-pointer',
                      isSldMode
                        ? 'bg-bg-surface text-text-primary shadow-xs'
                        : 'text-text-muted hover:text-text-primary',
                    )}
                  >
                    <Code2 className="h-3.5 w-3.5 text-accent" />
                    <span>SLD XML</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => handleFormatTabClick('MAPLIBRE_JSON')}
                    className={cn(
                      'inline-flex items-center gap-1.5 rounded-md px-3 py-1 text-[13px] font-medium transition-all cursor-pointer',
                      !isSldMode
                        ? 'bg-bg-surface text-text-primary shadow-xs'
                        : 'text-text-muted hover:text-text-primary',
                    )}
                  >
                    <Layers className="h-3.5 w-3.5 text-status-sync" />
                    <span>MapLibre v8 JSON</span>
                  </button>
                </div>

                {/* Inline SLD 1.1 / 1.0 Version Pill */}
                {isSldMode && (
                  <div className="inline-flex items-center rounded-md border border-border-subtle bg-bg-panel p-0.5 text-xs font-mono">
                    {(['SLD_11', 'SLD_10'] as const).map((ver) => (
                      <button
                        key={ver}
                        type="button"
                        onClick={() => handleSldVersionToggle(ver)}
                        className={cn(
                          'rounded px-2 py-0.5 transition-colors cursor-pointer',
                          styleFormat === ver
                            ? 'bg-accent-soft text-accent font-semibold'
                            : 'text-text-muted hover:text-text-primary',
                        )}
                      >
                        {ver === 'SLD_11' ? '1.1' : '1.0'}
                      </button>
                    ))}
                  </div>
                )}
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <Button
                  size="sm"
                  variant="subtle"
                  loading={convertMutation.isPending}
                  leftIcon={<ArrowRightLeft className="h-3.5 w-3.5" />}
                  onClick={() => {
                    const target: StyleFormat = isSldMode ? 'MAPLIBRE_JSON' : lastSldVersion;
                    setConvertTarget(target);
                    convertMutation.mutate({ target, applyOnSuccess: false });
                  }}
                >
                  {tr('SLD ↔ MapLibre', 'SLD ↔ MapLibre 互转')}
                </Button>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  title={
                    expandedPane === 'code'
                      ? tr('Restore 3-Column Layout', '恢复三栏布局')
                      : tr('Expand Code Editor', '最大化代码编辑器')
                  }
                  onClick={() => setExpandedPane((p) => (p === 'code' ? null : 'code'))}
                >
                  {expandedPane === 'code' ? (
                    <Minimize2 className="h-4 w-4" />
                  ) : (
                    <Maximize2 className="h-4 w-4" />
                  )}
                </Button>
              </div>
            </div>

            {/* Editor Sub-status Strip */}
            <div className="flex items-center justify-between gap-2 border-b border-border-subtle bg-bg-panel/60 px-4 py-1.5 text-xs shrink-0">
              <div className="flex items-center gap-2 min-w-0">
                <span className="font-mono text-text-secondary truncate">
                  {styleFormat === 'MAPLIBRE_JSON' ? 'JSON · MapLibre v8' : `XML · ${styleFormat}`}
                </span>
                <span className="text-text-subtle">·</span>
                <span className="font-mono text-xs text-text-muted">
                  {globalTheme === 'dark' ? 'geoserver-dark' : 'geoserver-light'}
                </span>
              </div>
              <div className="flex items-center gap-2 shrink-0">
                <Badge variant={errorCount > 0 ? 'destructive' : 'success'} className="text-xs">
                  {errorCount} err
                </Badge>
                <Badge variant={warnCount > 0 ? 'warning' : 'secondary'} className="text-xs">
                  {warnCount} warn
                </Badge>
                <button
                  type="button"
                  onClick={() =>
                    void handleCopyText('code', tr('Style source code', '样式源码'), codeContent)
                  }
                  title={tr('Copy style source', '复制样式源码')}
                  className="rounded p-1 text-text-muted hover:bg-bg-hover hover:text-text-primary transition-colors cursor-pointer"
                >
                  {copiedUrlKey === 'code' ? (
                    <Check className="h-3.5 w-3.5 text-status-ok" />
                  ) : (
                    <Copy className="h-3.5 w-3.5" />
                  )}
                </button>
              </div>
            </div>

            {/* Full-Height Monaco Editor (auto-syncs geoserver-dark / geoserver-light) */}
            <div className="flex-1 min-h-[240px] relative overflow-hidden bg-bg-surface">
              <Suspense
                fallback={
                  <div className="flex h-full items-center justify-center text-sm text-text-muted">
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
                    setVisualDirty(false);
                    setDiagnostics(quickLocalDiagnostics(nextVal, styleFormat));
                  }}
                  onSaveShortcut={(val) => saveMutation.mutate(val)}
                />
              </Suspense>
            </div>

            {/* Compact Live Diagnostics Strip */}
            {diagnostics.length > 0 && (
              <div className="shrink-0 max-h-28 overflow-y-auto border-t border-border-subtle bg-bg-surface px-4 py-2 space-y-1.5">
                {diagnostics.map((d, idx) => (
                  <div
                    key={idx}
                    className="flex items-start gap-2 text-xs font-mono leading-snug"
                  >
                    <Badge
                      variant={
                        d.severity === 'error'
                          ? 'destructive'
                          : d.severity === 'warning'
                            ? 'warning'
                            : 'info'
                      }
                      className="text-xs shrink-0"
                    >
                      L{d.line ?? 1}:{d.column ?? 1}
                    </Badge>
                    <span className="text-text-secondary break-all">{d.message}</span>
                  </div>
                ))}
              </div>
            )}

            {/* Bottom StyleIR Conversion Loss Report (B5) */}
            <div className="shrink-0 border-t border-border-subtle bg-bg-panel/80 p-3.5">
              {conversionReport ? (
                conversionReport.lossy ? (
                  /* Prominent Amber StyleIR Conversion Loss Card (B5) */
                  <div className="rounded-xl border border-status-warn/45 bg-status-warn-soft p-4 space-y-2.5 shadow-xs">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-2 min-w-0">
                        <FileWarning className="h-4 w-4 text-status-warn shrink-0" />
                        <span className="text-sm font-semibold text-text-primary truncate">
                          {tr(
                            'StyleIR Conversion Loss Report (B5)',
                            'StyleIR 转换损失报告（B5）',
                          )}
                        </span>
                      </div>
                      <div className="flex items-center gap-1.5 shrink-0">
                        <Badge variant="destructive" className="font-mono text-xs">
                          {lostCount} lost
                        </Badge>
                        <Badge variant="warning" className="font-mono text-xs">
                          {approxCount} approx
                        </Badge>
                        <Button
                          size="xs"
                          variant="warning"
                          onClick={() => {
                            setStyleFormat(conversionReport.target_format);
                            if (
                              conversionReport.target_format === 'SLD_10' ||
                              conversionReport.target_format === 'SLD_11'
                            ) {
                              setLastSldVersion(conversionReport.target_format);
                            }
                            setCodeContent(conversionReport.output_content);
                            setDirty(true);
                            setVisualDirty(false);
                            setDiagnostics(
                              quickLocalDiagnostics(
                                conversionReport.output_content,
                                conversionReport.target_format,
                              ),
                            );
                            toast.success(
                              tr('Applied converted output', '已将转换输出载入编辑器'),
                            );
                          }}
                        >
                          {tr('Use Output', '采用输出')}
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          title={tr('Copy report JSON', '复制转换损失报告 JSON')}
                          onClick={() =>
                            void handleCopyText(
                              'b5-report',
                              'ConversionReport JSON',
                              JSON.stringify(conversionReport, null, 2),
                            )
                          }
                        >
                          <Copy className="h-3.5 w-3.5" />
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          title={tr('Dismiss', '关闭提示')}
                          onClick={() => setConversionReport(null)}
                        >
                          <X className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center gap-2 text-xs font-mono text-text-secondary">
                      <Badge variant="secondary" className="font-mono text-xs">
                        {conversionReport.source_format}
                      </Badge>
                      <span>→</span>
                      <Badge variant="default" className="font-mono text-xs">
                        {conversionReport.target_format}
                      </Badge>
                      <span className="text-text-muted ml-1">
                        {tr(
                          'Server WMS remains authoritative for lossless rendering.',
                          '服务端 tiny-skia WMS 渲染始终保持无损权威输出。',
                        )}
                      </span>
                    </div>

                    <div className="max-h-36 overflow-y-auto space-y-2 pr-0.5">
                      {conversionReport.issues.map((issue, idx) => (
                        <div
                          key={idx}
                          className="flex items-start gap-2.5 rounded-lg border border-status-warn/25 bg-bg-surface/90 p-2.5 text-xs"
                        >
                          <Badge
                            variant={
                              issue.severity === 'lost'
                                ? 'destructive'
                                : issue.severity === 'approximated'
                                  ? 'warning'
                                  : 'info'
                            }
                            className="text-xs uppercase shrink-0"
                          >
                            {issue.severity}
                          </Badge>
                          <div className="min-w-0 flex-1 space-y-0.5">
                            <div className="font-mono text-xs font-semibold text-text-primary">
                              {issue.element}
                            </div>
                            <div className="text-xs text-text-secondary leading-relaxed">
                              {issue.message}
                            </div>
                            {issue.suggestion && (
                              <div className="text-xs text-accent">
                                {tr('Tip: ', '建议: ')}
                                {issue.suggestion}
                              </div>
                            )}
                          </div>
                        </div>
                      ))}
                    </div>
                  </div>
                ) : (
                  /* Lossless Exact Conversion Confirmation Card */
                  <div className="rounded-xl border border-status-ok/35 bg-status-ok-soft px-4 py-3 flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <CheckCircle2 className="h-4.5 w-4.5 text-status-ok shrink-0" />
                      <div className="min-w-0">
                        <div className="text-sm font-semibold text-text-primary">
                          {tr('Exact Lossless StyleIR Conversion', 'StyleIR 100% 等价无损转换')}
                        </div>
                        <div className="text-xs font-mono text-text-secondary">
                          {conversionReport.source_format} → {conversionReport.target_format}
                        </div>
                      </div>
                    </div>
                    <div className="flex items-center gap-2 shrink-0">
                      <Button
                        size="xs"
                        variant="subtle"
                        onClick={() => {
                          setStyleFormat(conversionReport.target_format);
                          if (
                            conversionReport.target_format === 'SLD_10' ||
                            conversionReport.target_format === 'SLD_11'
                          ) {
                            setLastSldVersion(conversionReport.target_format);
                          }
                          setCodeContent(conversionReport.output_content);
                          setDirty(true);
                          setVisualDirty(false);
                          toast.success(
                            tr('Applied converted output', '已将转换输出载入编辑器'),
                          );
                        }}
                      >
                        {tr('Use Output', '采用输出')}
                      </Button>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => setConversionReport(null)}
                      >
                        <X className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </div>
                )
              ) : (
                /* Idle B5 StyleIR Audit Strip */
                <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border border-dashed border-border-default bg-bg-surface/80 px-3.5 py-2.5">
                  <div className="flex items-center gap-2 text-xs text-text-secondary min-w-0">
                    <FileWarning className="h-4 w-4 text-status-warn shrink-0" />
                    <span className="truncate">
                      {tr(
                        'Audit SLD ↔ MapLibre StyleIR conversion fidelity (B5).',
                        '执行 SLD ↔ MapLibre 互转以生成 StyleIR 损失审计报告（B5）。',
                      )}
                    </span>
                  </div>
                  <div className="flex items-center gap-2 shrink-0">
                    <Select
                      size="sm"
                      className="w-40"
                      value={convertTarget}
                      onValueChange={(v) => setConvertTarget(v as StyleFormat)}
                      options={[
                        { value: 'MAPLIBRE_JSON', label: 'MapLibre JSON' },
                        { value: 'SLD_11', label: 'SLD 1.1 (SE)' },
                        { value: 'SLD_10', label: 'SLD 1.0' },
                      ]}
                    />
                    <Button
                      size="sm"
                      variant="outline"
                      loading={convertMutation.isPending}
                      leftIcon={<ArrowRightLeft className="h-3.5 w-3.5" />}
                      onClick={() =>
                        convertMutation.mutate({ target: convertTarget, applyOnSuccess: false })
                      }
                    >
                      {tr('Audit', '分析互转')}
                    </Button>
                  </div>
                </div>
              )}
            </div>
          </section>

          {/* ================================================================ */}
          {/* COLUMN 3 (RIGHT): Authoritative WMS + Legend + Aux + URL Bar    */}
          {/* ================================================================ */}
          <section
            className={cn(
              '@container flex flex-col bg-bg-canvas p-4 gap-4 @[780px]:h-full @[780px]:min-h-0 @[780px]:overflow-y-auto',
              expandedPane === 'preview' && 'h-full min-h-0 overflow-y-auto',
              expandedPane === 'code' && 'hidden',
            )}
          >
            {/* TOP CARD: Authoritative Server Real-Time Render Preview */}
            <div className="rounded-xl border border-border-subtle bg-bg-surface shadow-xs overflow-hidden flex flex-col shrink-0">
              <div className="flex items-center justify-between gap-2 border-b border-border-subtle px-4 py-3">
                <div className="flex items-center gap-2 min-w-0 flex-1">
                  <span className="text-sm font-semibold text-text-primary truncate">
                    {tr('Authoritative Server Preview', '权威服务端实时渲染预览')}
                  </span>
                  {previewEngine === 'server-wms' ? (
                    <Badge variant="success" dot className="font-mono tabular-nums text-xs shrink-0">
                      tiny-skia WMS
                      {wmsLoading
                        ? ' · ...'
                        : wmsLatencyMs !== null
                          ? ` · ${wmsLatencyMs} ms`
                          : ' · live'}
                    </Badge>
                  ) : (
                    <Badge variant="warning" dot className="text-xs shrink-0">
                      {tr('Vector Approx', '矢量近似预览')}
                    </Badge>
                  )}
                </div>

                <div className="flex items-center gap-1 shrink-0">
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    title={
                      expandedPane === 'preview'
                        ? tr('Restore 3-Column Layout', '恢复三栏布局')
                        : tr('Expand Preview', '放大预览面板')
                    }
                    onClick={() => setExpandedPane((p) => (p === 'preview' ? null : 'preview'))}
                  >
                    {expandedPane === 'preview' ? (
                      <Minimize2 className="h-4 w-4" />
                    ) : (
                      <Maximize2 className="h-4 w-4" />
                    )}
                  </Button>
                </div>
              </div>

              {/* Layer & Engine Mode Sub-bar */}
              <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-border-subtle bg-bg-panel/60 px-4 py-2">
                <Select
                  size="sm"
                  className="w-44 flex-1 min-w-[140px]"
                  value={effectivePreviewLayer}
                  placeholder={tr('Preview layer...', '选择预览图层...')}
                  onValueChange={setPreviewLayerName}
                  options={layerList.map((l) => ({
                    value: l.qualified_name || l.name,
                    label: l.qualified_name || l.name,
                    description: l.kind,
                  }))}
                />

                <div className="inline-flex items-center rounded-lg bg-bg-surface p-0.5 border border-border-subtle shrink-0">
                  <button
                    type="button"
                    onClick={() => setPreviewEngine('server-wms')}
                    className={cn(
                      'inline-flex items-center gap-1 rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                      previewEngine === 'server-wms'
                        ? 'bg-accent text-text-inverse shadow-2xs'
                        : 'text-text-muted hover:text-text-primary',
                    )}
                  >
                    <Server className="h-3.5 w-3.5" />
                    <span>{tr('WMS', '权威 WMS')}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setPreviewEngine('vector-approx')}
                    className={cn(
                      'inline-flex items-center gap-1 rounded-md px-2.5 py-1 text-xs font-medium transition-colors cursor-pointer',
                      previewEngine === 'vector-approx'
                        ? 'bg-accent text-text-inverse shadow-2xs'
                        : 'text-text-muted hover:text-text-primary',
                    )}
                  >
                    <Layers className="h-3.5 w-3.5" />
                    <span>{tr('Vector', '矢量')}</span>
                  </button>
                </div>
              </div>

              {/* Map Viewport (.gs-map-backdrop) */}
              <div
                className={cn(
                  'relative w-full gs-map-backdrop flex items-center justify-center overflow-hidden',
                  expandedPane === 'preview' ? 'h-[440px]' : 'h-[280px] @[420px]:h-[310px]',
                )}
              >
                {/* Floating Top-Left HUD Status */}
                <div className="pointer-events-none absolute top-3 left-3 z-10 flex flex-wrap items-center gap-1.5">
                  {previewEngine === 'vector-approx' && (
                    <div className="gs-glass-hud rounded-full px-3 py-1 text-xs font-medium text-status-warn flex items-center gap-1.5">
                      <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                      <span>
                        {tr('Client approx — Server WMS is authoritative', '客户端近似 — 以服务端 WMS 为准')}
                      </span>
                    </div>
                  )}
                  {(dirty || visualDirty) && (
                    <div className="gs-glass-hud rounded-full px-3 py-1 text-xs font-medium text-status-warn">
                      {tr('Save to refresh server render', '保存后刷新权威出图')}
                    </div>
                  )}
                </div>

                {/* Floating Top-Right Glass HUD Map Controls */}
                <div className="absolute top-3 right-3 z-10 gs-glass-hud rounded-lg p-1 flex items-center gap-0.5">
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
                            normalizeBoundingBoxTuple(activePreviewLayer?.latlon_bbox) ?? [
                              -180, -75, 180, 75,
                            ];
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
                      setWmsImgError(false);
                    }}
                    title={tr('Refresh server render', '刷新服务端渲染')}
                  >
                    <RefreshCw className={cn('h-3.5 w-3.5', wmsLoading && 'animate-spin')} />
                  </Button>
                </div>

                {/* Render Output */}
                {previewEngine === 'server-wms' ? (
                  serverWmsPreviewUrl && !wmsImgError ? (
                    <img
                      src={serverWmsPreviewUrl}
                      alt={effectivePreviewLayer}
                      onLoad={() => {
                        setWmsLoading(false);
                        const now =
                          typeof performance !== 'undefined' ? performance.now() : Date.now();
                        setWmsLatencyMs(Math.max(1, Math.round(now - wmsStartRef.current)));
                      }}
                      onError={() => {
                        setWmsLoading(false);
                        setWmsImgError(true);
                      }}
                      className="max-h-full max-w-full object-contain drop-shadow-sm"
                    />
                  ) : (
                    <div className="gs-glass-hud rounded-2xl px-6 py-5 text-center max-w-sm space-y-3">
                      <div className="text-sm font-semibold text-text-primary">
                        {wmsImgError
                          ? tr('WMS Preview Unavailable', 'WMS 预览暂不可达')
                          : tr('No Layers to Preview Yet', '还没有可供预览的图层')}
                      </div>
                      <p className="text-xs text-text-secondary leading-relaxed">
                        {wmsImgError
                          ? tr(
                              'Ensure the layer & style are published on the active server, then retry.',
                              '请确认图层与样式已发布至当前实例，或点击重试刷新。',
                            )
                          : tr(
                              'Import local spatial data first, then select a layer above to preview real-time server WMS rendering.',
                              '请先导入空间数据并发布图层，即可在此实时预览服务端 tiny-skia WMS 权威出图。',
                            )}
                      </p>
                      <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
                        {wmsImgError ? (
                          <Button
                            size="sm"
                            variant="subtle"
                            leftIcon={<RefreshCw className="h-3.5 w-3.5" />}
                            onClick={() => {
                              setWmsImgError(false);
                              setPreviewNonce((n) => n + 1);
                            }}
                          >
                            {tr('Retry WMS', '重试出图')}
                          </Button>
                        ) : (
                          <Button
                            size="sm"
                            variant="primary"
                            leftIcon={<Upload className="h-3.5 w-3.5" />}
                            onClick={() => navigate('/import')}
                          >
                            {tr('Import Spatial Data', '导入空间数据')}
                          </Button>
                        )}
                      </div>
                    </div>
                  )
                ) : (
                  <MapLibreCanvas
                    activeLayerName={effectivePreviewLayer || undefined}
                    activeStyleName={effectiveStyleParam || undefined}
                  />
                )}

                {/* Floating Bottom-Right BBOX Glass Pill */}
                <div className="pointer-events-none absolute bottom-2.5 right-2.5 z-10 gs-glass-hud rounded-md px-2.5 py-1 font-mono text-xs text-text-secondary tabular-nums">
                  BBOX: {previewBbox.map((v) => v.toFixed(2)).join(', ')}
                </div>
              </div>
            </div>

            {/* MIDDLE SIDE-BY-SIDE CARDS: Real GetLegendGraphic Card + Aux Render Params Card */}
            <div className="grid grid-cols-1 @[520px]:grid-cols-2 gap-4 shrink-0">
              {/* Real GetLegendGraphic Legend Card (with soft light backing for dark mode readability!) */}
              <div className="rounded-xl border border-border-subtle bg-bg-surface p-4 shadow-xs flex flex-col gap-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-sm font-semibold text-text-primary truncate">
                    {tr('GetLegendGraphic', '真实图例预览')}
                  </span>
                  <div className="flex items-center gap-1.5 shrink-0">
                    <Badge variant="outline" className="font-mono text-xs">
                      WMS 1.3.0
                    </Badge>
                    <button
                      type="button"
                      onClick={() =>
                        setLegendViewMode((m) => (m === 'server' ? 'draft' : 'server'))
                      }
                      className="rounded px-2 py-0.5 text-xs font-medium text-accent hover:bg-accent-soft transition-colors cursor-pointer"
                      title={tr('Toggle server legend / draft swatches', '切换服务端图例 / 草稿色标')}
                    >
                      {legendViewMode === 'server' ? tr('Draft', '草稿') : tr('WMS', '真实')}
                    </button>
                  </div>
                </div>

                {legendViewMode === 'server' && serverLegendUrl && !legendError ? (
                  /* CRITICAL: Light inner surface ensures transparent black-text legend PNGs remain crystal clear in Dark Mode */
                  <div className="bg-white/95 dark:bg-slate-50 rounded-lg p-3 border border-border-subtle flex items-center justify-center min-h-[104px] flex-1">
                    <img
                      src={serverLegendUrl}
                      alt="Server GetLegendGraphic Legend"
                      onError={() => setLegendError(true)}
                      className="max-h-36 max-w-full object-contain"
                    />
                  </div>
                ) : (
                  <div className="rounded-lg border border-border-subtle bg-bg-panel/70 p-3 space-y-2 flex-1">
                    <div className="flex items-center justify-between">
                      <span className="text-xs font-medium text-text-muted">
                        {tr('Draft Swatches', '草稿色标')}
                      </span>
                      {legendError && (
                        <button
                          type="button"
                          onClick={() => {
                            setLegendError(false);
                            setLegendViewMode('server');
                            setPreviewNonce((n) => n + 1);
                          }}
                          className="text-xs text-accent hover:underline cursor-pointer"
                        >
                          {tr('Retry WMS', '重试图例')}
                        </button>
                      )}
                    </div>
                    {thematicRules.length > 0 && visualConfig.symbolizerKind !== 'raster' ? (
                      <div className="space-y-1.5">
                        {thematicRules.slice(0, 5).map((r) => (
                          <div key={r.id} className="flex items-center gap-2 text-xs">
                            <span
                              className="h-3.5 w-4.5 rounded-sm border border-border-strong shrink-0"
                              style={{ backgroundColor: r.color }}
                            />
                            <span className="text-text-secondary truncate">{r.label}</span>
                          </div>
                        ))}
                      </div>
                    ) : visualConfig.symbolizerKind === 'raster' ? (
                      <div className="space-y-1.5">
                        {visualConfig.rasterStops.slice(0, 5).map((s) => (
                          <div key={s.id} className="flex items-center gap-2 text-xs">
                            <span
                              className="h-3.5 w-4.5 rounded-sm border border-border-strong shrink-0"
                              style={{ backgroundColor: s.color }}
                            />
                            <span className="text-text-secondary truncate">
                              {s.label} ({s.value})
                            </span>
                          </div>
                        ))}
                      </div>
                    ) : (
                      <div className="flex items-center gap-2 text-xs pt-1">
                        <span
                          className="h-4 w-5 rounded-sm shrink-0"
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
                        <span className="text-text-primary font-medium truncate">{styleName}</span>
                      </div>
                    )}
                  </div>
                )}
              </div>

              {/* Auxiliary Preview & StyleIR Parameter Card */}
              <div className="rounded-xl border border-border-subtle bg-bg-surface p-4 shadow-xs flex flex-col gap-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-sm font-semibold text-text-primary truncate">
                    {tr('Render Parameters', '渲染与 StyleIR 参数')}
                  </span>
                  <Badge variant="sync" className="text-xs font-mono shrink-0">
                    IR v1
                  </Badge>
                </div>

                <div className="space-y-2 text-xs flex-1">
                  <div className="flex items-center justify-between gap-3 rounded-lg bg-bg-panel/70 px-3 py-1.5">
                    <span className="text-text-muted shrink-0 whitespace-nowrap">
                      {tr('Engine', '引擎')}
                    </span>
                    <span className="font-mono text-text-primary truncate text-right">
                      {previewEngine === 'server-wms' ? 'tiny-skia (AA)' : 'MapLibre GL'}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-3 rounded-lg bg-bg-panel/70 px-3 py-1.5">
                    <span className="text-text-muted shrink-0 whitespace-nowrap">
                      {tr('Symbolizer', '符号')}
                    </span>
                    <span className="font-mono text-text-primary truncate text-right">
                      {visualConfig.symbolizerKind}
                      {effectivePattern !== 'none' ? ` + ${effectivePattern}` : ''}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-3 rounded-lg bg-bg-panel/70 px-3 py-1.5">
                    <span className="text-text-muted shrink-0 whitespace-nowrap">
                      {tr('Thematic', '分级')}
                    </span>
                    <span className="font-mono text-text-primary truncate tabular-nums text-right">
                      {thematicMethod} · {thematicRules.length}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-3 rounded-lg bg-bg-panel/70 px-3 py-1.5">
                    <span className="text-text-muted shrink-0 whitespace-nowrap">
                      {tr('Scale', '比例尺')}
                    </span>
                    <span className="font-mono text-xs text-text-secondary truncate tabular-nums text-right">
                      {formatScaleDenominator(visualConfig.minScaleDenominator).replace(
                        ' (Unbounded)',
                        '',
                      )}{' '}
                      – {formatScaleDenominator(visualConfig.maxScaleDenominator)}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-3 rounded-lg bg-bg-panel/70 px-3 py-1.5">
                    <span className="text-text-muted shrink-0 whitespace-nowrap">
                      {tr('Output', '输出')}
                    </span>
                    <span className="font-mono text-xs text-text-secondary tabular-nums text-right">
                      EPSG:4326 · 768×480
                    </span>
                  </div>
                </div>
              </div>
            </div>

            {/* BOTTOM BAR: Protocol URL One-Click Copy Strip */}
            <div className="rounded-xl border border-border-subtle bg-bg-surface p-3.5 shadow-xs space-y-2.5 shrink-0">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-xs font-semibold text-text-secondary">
                  <Link2 className="h-3.5 w-3.5 text-accent shrink-0" />
                  <span>{tr('Protocol URLs', 'OGC 协议端点')}</span>
                </div>
                <div className="inline-flex items-center rounded-lg bg-bg-panel p-0.5 border border-border-subtle">
                  {(
                    [
                      { id: 'getmap', label: 'GetMap' },
                      { id: 'legend', label: 'Legend' },
                      { id: 'wms', label: 'WMS' },
                      { id: 'rest', label: 'REST' },
                    ] as Array<{ id: ProtocolUrlTab; label: string }>
                  ).map((t) => (
                    <button
                      key={t.id}
                      type="button"
                      onClick={() => setProtocolTab(t.id)}
                      className={cn(
                        'rounded-md px-2 py-1 text-xs font-mono transition-colors cursor-pointer',
                        protocolTab === t.id
                          ? 'bg-bg-surface text-accent font-semibold shadow-2xs'
                          : 'text-text-muted hover:text-text-primary',
                      )}
                    >
                      {t.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="flex items-center gap-2 rounded-lg border border-border-subtle bg-bg-input px-3 py-2">
                <code className="flex-1 min-w-0 truncate font-mono text-xs text-text-secondary select-all">
                  {activeProtocolUrl}
                </code>
                <Button
                  size="sm"
                  variant="subtle"
                  leftIcon={
                    copiedUrlKey === protocolTab ? (
                      <Check className="h-3.5 w-3.5 text-status-ok" />
                    ) : (
                      <Copy className="h-3.5 w-3.5" />
                    )
                  }
                  onClick={() =>
                    void handleCopyText(
                      protocolTab,
                      `${protocolTab.toUpperCase()} URL`,
                      activeProtocolUrl,
                    )
                  }
                >
                  {copiedUrlKey === protocolTab ? tr('Copied', '已复制') : tr('Copy', '一键复制')}
                </Button>
              </div>
            </div>
          </section>
        </div>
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
                  ? generateMapLibreStyleJson(
                      DEFAULT_VISUAL_STYLE,
                      previewLayerName || 'layer',
                      trimmed,
                    )
                  : generateSldXml(DEFAULT_VISUAL_STYLE, newStyleFormat, trimmed);
              createStyleMutation.mutate({
                name: trimmed,
                workspace_id: newStyleWs === '__global__' ? null : newStyleWs,
                source_format: newStyleFormat,
                raw_content: starter,
              });
            }}
          >
            <DialogBody className="space-y-4">
              <div className="space-y-1.5">
                <label className="text-[13px] font-medium text-text-secondary">
                  {tr('Style Name', '样式名称')} *
                </label>
                <Input
                  autoFocus
                  placeholder="e.g. provinces_choropleth, roads_dark"
                  value={newStyleName}
                  onChange={(e) => setNewStyleName(e.target.value)}
                />
              </div>
              <div className="space-y-1.5">
                <label className="text-[13px] font-medium text-text-secondary">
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
              <div className="space-y-1.5">
                <label className="text-[13px] font-medium text-text-secondary">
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
