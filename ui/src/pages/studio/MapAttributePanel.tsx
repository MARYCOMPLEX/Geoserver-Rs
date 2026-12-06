import { useEffect, useMemo, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Crosshair,
  Download,
  Edit3,
  Filter,
  MapPin,
  Plus,
  RefreshCw,
  Save,
  Table2,
  Trash2,
  X,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type FeatureCollectionResponse,
  type Layer,
  type Store,
} from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  DataTable,
  Input,
  Textarea,
  cn,
  type ColumnDef,
} from '@/components/ui';
import {
  buildWfsTransactionDeleteXml,
  buildWfsTransactionInsertXml,
  buildWfsTransactionUpdateXml,
  computeGeometryBbox,
  exportFeaturesToCsv,
  exportFeaturesToGeoJson,
  useStudioTr,
} from './studioUtils';

export type MapFeature = FeatureCollectionResponse['features'][number];

const TRANSACTIONAL_KINDS = new Set(['POSTGIS', 'GPKG', 'GEOJSON', 'MEMORY', 'SHP', 'SHP_DIR']);

export interface MapAttributePanelProps {
  layer: Layer | null;
  store?: Store | null;
  selectedFeatureId?: string | null;
  pickedCoordinate?: { lng: number; lat: number } | null;
  pickingGeometry?: boolean;
  externalEditRequest?: { feature: MapFeature; nonce: number } | null;
  onTogglePickGeometry?: (enabled: boolean) => void;
  onSelectFeature?: (feature: MapFeature | null) => void;
  onZoomToFeature?: (feature: MapFeature) => void;
  onMutated?: () => void;
  onCollapse?: () => void;
}

export function MapAttributePanel({
  layer,
  store,
  selectedFeatureId,
  pickedCoordinate,
  pickingGeometry = false,
  externalEditRequest,
  onTogglePickGeometry,
  onSelectFeature,
  onZoomToFeature,
  onMutated,
  onCollapse,
}: MapAttributePanelProps) {
  const tr = useStudioTr();
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [cqlDraft, setCqlDraft] = useState('');
  const [appliedCql, setAppliedCql] = useState('');
  const [sortBy, setSortBy] = useState('');
  const [limit, setLimit] = useState(500);
  const [exportingShp, setExportingShp] = useState(false);

  // Inline attribute & geometry edit state
  const [editMode, setEditMode] = useState<'none' | 'edit' | 'create'>('none');
  const [editingFeature, setEditingFeature] = useState<MapFeature | null>(null);
  const [draftProps, setDraftProps] = useState<Record<string, string>>({});
  const [draftGeomText, setDraftGeomText] = useState('');
  const [geomError, setGeomError] = useState<string | null>(null);

  const qualifiedName = layer?.qualified_name || layer?.name || '';
  const isVector = !layer || layer.kind === 'VECTOR';
  const isTransactional = !store || TRANSACTIONAL_KINDS.has(store.kind);

  const prevQualifiedNameRef = useRef(qualifiedName);
  const lastHandledEditNonceRef = useRef<number | null>(null);

  const featuresQuery = useQuery({
    queryKey: [
      ...queryKeys.layerFeatures(activeInstanceId, qualifiedName, appliedCql),
      sortBy,
      limit,
    ],
    queryFn: () =>
      apiClient.layers.queryFeatures(qualifiedName, {
        limit,
        filter: appliedCql || undefined,
        sortby: sortBy || undefined,
      }),
    enabled: Boolean(qualifiedName) && isVector,
    retry: false,
  });

  // Update geometry text when user clicks map in coordinate-pick mode
  useEffect(() => {
    if (!pickedCoordinate || editMode === 'none') return;
    const nextGeom = {
      type: 'Point',
      coordinates: [
        Number(pickedCoordinate.lng.toFixed(6)),
        Number(pickedCoordinate.lat.toFixed(6)),
      ],
    };
    setDraftGeomText(JSON.stringify(nextGeom, null, 2));
    setGeomError(null);
    onTogglePickGeometry?.(false);
  }, [pickedCoordinate, editMode, onTogglePickGeometry]);

  const features = featuresQuery.data?.features ?? [];

  const featureFieldNames = useMemo(() => {
    const schemaFields =
      layer?.resource?.schema?.fields
        ?.filter((f) => f.field_type !== 'geometry')
        .map((f) => f.name) ?? [];
    const seen = new Set<string>(schemaFields);
    for (const f of features.slice(0, 30)) {
      for (const k of Object.keys(f.properties ?? {})) {
        seen.add(k);
      }
    }
    return Array.from(seen);
  }, [layer, features]);

  const openEditorForFeature = (feat: MapFeature) => {
    const nextProps: Record<string, string> = {};
    for (const key of featureFieldNames) {
      const v = feat.properties?.[key];
      nextProps[key] = v === null || v === undefined ? '' : String(v);
    }
    for (const [k, v] of Object.entries(feat.properties ?? {})) {
      if (!(k in nextProps)) {
        nextProps[k] = v === null || v === undefined ? '' : String(v);
      }
    }
    setEditingFeature(feat);
    setDraftProps(nextProps);
    setDraftGeomText(feat.geometry ? JSON.stringify(feat.geometry, null, 2) : '');
    setGeomError(null);
    setEditMode('edit');
    onSelectFeature?.(feat);
  };

  // Reset filter & edit panel when active layer changes (unless triggered by an external edit request)
  useEffect(() => {
    if (prevQualifiedNameRef.current === qualifiedName) return;
    prevQualifiedNameRef.current = qualifiedName;
    setAppliedCql('');
    setCqlDraft('');
    if (!externalEditRequest || lastHandledEditNonceRef.current === externalEditRequest.nonce) {
      setEditMode('none');
      setEditingFeature(null);
    }
  }, [qualifiedName, externalEditRequest]);

  // Open inline WFS-T editor directly when requested from GetFeatureInfo popup
  useEffect(() => {
    if (!externalEditRequest) return;
    if (lastHandledEditNonceRef.current === externalEditRequest.nonce) return;
    lastHandledEditNonceRef.current = externalEditRequest.nonce;
    openEditorForFeature(externalEditRequest.feature);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [externalEditRequest]);

  const wfsTransactionMutation = useMutation({
    mutationFn: async (xmlPayload: string) => {
      const ws = layer?.workspace_name;
      const path = ws ? `/geoserver/${encodeURIComponent(ws)}/wfs` : '/geoserver/wfs';
      return apiClient.request<string>(path, {
        method: 'POST',
        headers: { 'Content-Type': 'application/xml' },
        body: xmlPayload,
        responseType: 'text',
      });
    },
    onSuccess: () => {
      toast.success(
        tr('Transaction committed (WFS-T)', '要素事务已提交 (WFS-T)'),
        qualifiedName,
      );
      setEditMode('none');
      setEditingFeature(null);
      onTogglePickGeometry?.(false);
      void queryClient.invalidateQueries({
        queryKey: queryKeys.layerFeatures(activeInstanceId, qualifiedName, appliedCql),
      });
      onMutated?.();
    },
  });

  const openCreateEditor = () => {
    const nextProps: Record<string, string> = {};
    for (const key of featureFieldNames) {
      nextProps[key] = '';
    }
    setEditingFeature(null);
    setDraftProps(nextProps);
    setDraftGeomText(
      JSON.stringify({ type: 'Point', coordinates: [104.1954, 35.8617] }, null, 2),
    );
    setGeomError(null);
    setEditMode('create');
  };

  const handleSubmitEdit = () => {
    if (!qualifiedName) return;
    let parsedGeom: Record<string, unknown> | null = null;
    if (draftGeomText.trim()) {
      try {
        const obj = JSON.parse(draftGeomText) as unknown;
        if (!obj || typeof obj !== 'object' || Array.isArray(obj)) {
          setGeomError(tr('Geometry must be a valid GeoJSON object', '几何必须是合法的 GeoJSON 对象'));
          return;
        }
        parsedGeom = obj as Record<string, unknown>;
        setGeomError(null);
      } catch (err) {
        setGeomError(err instanceof Error ? err.message : 'Invalid JSON');
        return;
      }
    }

    const geometryField = layer?.resource?.schema?.geometry_column ?? 'geom';
    if (editMode === 'create') {
      const xml = buildWfsTransactionInsertXml({
        typeName: qualifiedName,
        properties: draftProps,
        geometry: parsedGeom,
        geometryField,
      });
      wfsTransactionMutation.mutate(xml);
    } else if (editMode === 'edit' && editingFeature) {
      const fid = String(editingFeature.id ?? '1');
      const xml = buildWfsTransactionUpdateXml({
        typeName: qualifiedName,
        featureId: fid,
        properties: draftProps,
        geometry: parsedGeom,
        geometryField,
      });
      wfsTransactionMutation.mutate(xml);
    }
  };

  const handleDeleteFeature = (feat: MapFeature) => {
    if (!qualifiedName || feat.id === undefined) return;
    const xml = buildWfsTransactionDeleteXml({
      typeName: qualifiedName,
      featureId: String(feat.id),
    });
    wfsTransactionMutation.mutate(xml);
  };

  const handleExportCsv = async () => {
    const csv = exportFeaturesToCsv(features);
    await platform.saveFileDialog({
      defaultFileName: `${(layer?.name ?? 'features').replace(/[^a-zA-Z0-9_-]/g, '_')}.csv`,
      content: csv,
      mimeType: 'text/csv;charset=utf-8',
      filters: [{ name: 'CSV', extensions: ['csv'] }],
    });
    toast.success(tr('Exported CSV', '已导出 CSV'), `${features.length} rows`);
  };

  const handleExportGeoJson = async () => {
    const geojson = exportFeaturesToGeoJson(features);
    await platform.saveFileDialog({
      defaultFileName: `${(layer?.name ?? 'features').replace(/[^a-zA-Z0-9_-]/g, '_')}.geojson`,
      content: geojson,
      mimeType: 'application/geo+json;charset=utf-8',
      filters: [{ name: 'GeoJSON', extensions: ['geojson', 'json'] }],
    });
    toast.success(tr('Exported GeoJSON', '已导出 GeoJSON'), `${features.length} features`);
  };

  const handleExportShapefile = async () => {
    if (!qualifiedName || exportingShp) return;
    setExportingShp(true);
    try {
      const ws = layer?.workspace_name;
      const wfsPath = ws ? `/geoserver/${encodeURIComponent(ws)}/wfs` : '/geoserver/wfs';
      const blob = await apiClient.request<Blob>(wfsPath, {
        query: {
          SERVICE: 'WFS',
          VERSION: '2.0.0',
          REQUEST: 'GetFeature',
          typeNames: qualifiedName,
          outputFormat: 'SHAPE-ZIP',
          count: limit,
          CQL_FILTER: appliedCql || undefined,
        },
        responseType: 'blob',
      });
      await platform.saveFileDialog({
        defaultFileName: `${(layer?.name ?? 'features').replace(/[^a-zA-Z0-9_-]/g, '_')}.zip`,
        content: blob,
        mimeType: 'application/zip',
        filters: [{ name: 'Shapefile ZIP', extensions: ['zip'] }],
      });
      toast.success(tr('Exported Shapefile (.zip)', '已导出 Shapefile (.zip)'), qualifiedName);
    } catch {
      // apiClient displays structured error toast automatically
    } finally {
      setExportingShp(false);
    }
  };

  const columns = useMemo<ColumnDef<MapFeature, unknown>[]>(() => {
    const baseCols: ColumnDef<MapFeature, unknown>[] = [
      {
        id: '__actions',
        header: tr('Actions', '操作'),
        enableSorting: false,
        size: 82,
        cell: ({ row }) => {
          const feat = row.original;
          const hasGeom = Boolean(computeGeometryBbox(feat.geometry));
          return (
            <div className="flex items-center gap-1" onClick={(e) => e.stopPropagation()}>
              <button
                type="button"
                title={tr('Zoom to feature', '定位到此要素')}
                disabled={!hasGeom}
                onClick={() => onZoomToFeature?.(feat)}
                className="rounded-md p-1 text-text-muted hover:bg-accent-soft hover:text-accent disabled:opacity-30 transition-colors cursor-pointer"
              >
                <Crosshair className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                title={tr('Edit attribute & geometry (WFS-T)', 'WFS-T 行内编辑属性与几何')}
                onClick={() => openEditorForFeature(feat)}
                className="rounded-md p-1 text-text-muted hover:bg-accent-soft hover:text-accent transition-colors cursor-pointer"
              >
                <Edit3 className="h-3.5 w-3.5" />
              </button>
            </div>
          );
        },
      },
      {
        id: '__fid',
        header: 'FID',
        accessorFn: (row) => row.id ?? '-',
        size: 88,
        cell: ({ getValue }) => (
          <span className="font-mono text-[11px] font-semibold text-accent tabular-nums">
            {String(getValue() ?? '')}
          </span>
        ),
      },
    ];

    const dynamicCols: ColumnDef<MapFeature, unknown>[] = featureFieldNames.map((field) => ({
      id: `prop:${field}`,
      header: field,
      accessorFn: (row) => row.properties?.[field],
      cell: ({ getValue }) => {
        const val = getValue();
        if (val === null || val === undefined) {
          return <span className="font-mono text-[11px] text-text-subtle italic">null</span>;
        }
        if (typeof val === 'number') {
          return (
            <span className="font-mono text-xs text-text-primary tabular-nums">
              {Number.isFinite(val) ? val.toLocaleString() : String(val)}
            </span>
          );
        }
        if (typeof val === 'boolean') {
          return (
            <span
              className={cn(
                'font-mono text-[11px] font-medium',
                val ? 'text-status-ok' : 'text-text-muted',
              )}
            >
              {String(val)}
            </span>
          );
        }
        if (typeof val === 'object') {
          return <span className="font-mono text-[11px] text-text-secondary">{JSON.stringify(val)}</span>;
        }
        return <span className="text-xs text-text-primary">{String(val)}</span>;
      },
    }));

    return [...baseCols, ...dynamicCols];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [featureFieldNames, tr, onZoomToFeature]);

  if (!layer) {
    return (
      <div className="flex h-full w-full items-center justify-center bg-bg-panel border-t border-border-subtle px-4">
        <div className="flex items-center gap-2.5 rounded-xl border border-border-subtle bg-bg-surface px-4 py-2.5 text-xs text-text-muted shadow-xs">
          <Table2 className="h-4 w-4 text-accent shrink-0" />
          <span>
            {tr(
              'Select a vector layer on the map to inspect its CQL2 attribute table and WFS-T editor.',
              '请在地图左侧选择一个矢量图层以开启 CQL2 属性查询与 WFS-T 编辑台。',
            )}
          </span>
        </div>
      </div>
    );
  }

  return (
    <section className="flex h-full w-full flex-col bg-bg-panel border-t border-border-subtle overflow-hidden">
      {/* Studio 2.0 Top CQL2 Query & Action Bar */}
      <div className="flex flex-wrap items-center gap-2 border-b border-border-subtle bg-bg-surface px-3 py-2 shrink-0">
        {/* Layer Anchor */}
        <div className="flex items-center gap-1.5 rounded-lg border border-border-subtle bg-bg-panel px-2 py-1 min-w-0 max-w-[220px] shrink-0">
          <Table2 className="h-3.5 w-3.5 text-accent shrink-0" />
          <span className="font-mono text-[11px] font-semibold text-text-primary truncate" title={qualifiedName}>
            {qualifiedName}
          </span>
        </div>

        {!isVector ? (
          <div className="flex flex-1 items-center justify-between gap-2 min-w-0">
            <Badge variant="warning" dot className="text-[11px]">
              {tr(
                'Raster Layer — Click Map for WMS GetFeatureInfo Pixel Values',
                '栅格图层 — 请点选地图读取 WMS GetFeatureInfo 波段像元值',
              )}
            </Badge>
            {onCollapse && (
              <Button
                size="icon-sm"
                variant="ghost"
                onClick={onCollapse}
                title={tr('Hide attribute panel', '收起属性台')}
              >
                <X className="h-3.5 w-3.5" />
              </Button>
            )}
          </div>
        ) : (
          <>
            {/* Unified Modern CQL2 Query Form */}
            <form
              className="flex flex-1 flex-wrap items-center gap-1.5 min-w-[260px]"
              onSubmit={(e) => {
                e.preventDefault();
                setAppliedCql(cqlDraft.trim());
              }}
            >
              <div
                className={cn(
                  'flex flex-1 min-w-[220px] items-center h-8 rounded-lg border bg-bg-input px-1.5 gap-1.5 transition-all',
                  'border-border-default focus-within:border-accent focus-within:ring-2 focus-within:ring-accent/20',
                  appliedCql && 'border-status-info/50',
                )}
              >
                <span className="inline-flex items-center rounded-md border border-status-info/30 bg-status-info-soft px-1.5 py-0.5 font-mono text-[10px] font-semibold tracking-wider text-status-info shrink-0 select-none">
                  CQL2
                </span>
                <input
                  type="text"
                  aria-label={tr('CQL2 filter expression', 'CQL2 过滤表达式')}
                  className="flex-1 min-w-0 bg-transparent text-xs font-mono text-text-primary placeholder:text-text-subtle focus:outline-none"
                  placeholder={tr(
                    "population > 500000 AND name LIKE 'B%'",
                    "输入 CQL2 表达式，例如 population > 500000 AND name LIKE 'B%'",
                  )}
                  value={cqlDraft}
                  onChange={(e) => setCqlDraft(e.target.value)}
                />
                {cqlDraft.length > 0 && (
                  <button
                    type="button"
                    aria-label={tr('Clear CQL2 filter', '清空筛选')}
                    onClick={() => {
                      setCqlDraft('');
                      setAppliedCql('');
                    }}
                    className="rounded p-0.5 text-text-muted hover:bg-bg-hover hover:text-text-primary transition-colors cursor-pointer shrink-0"
                  >
                    <X className="h-3 w-3" />
                  </button>
                )}
                <button
                  type="submit"
                  className="inline-flex h-6 items-center gap-1 rounded-md bg-accent-soft px-2 text-[11px] font-medium text-accent hover:bg-accent hover:text-text-inverse transition-colors cursor-pointer shrink-0"
                >
                  <Filter className="h-3 w-3" />
                  <span>{tr('Filter', '筛选')}</span>
                </button>
              </div>

              <input
                type="text"
                aria-label={tr('Sort by field', '排序字段')}
                className="h-8 w-24 rounded-lg border border-border-default bg-bg-input px-2 font-mono text-xs text-text-primary placeholder:text-text-subtle transition-colors focus:outline-none focus:border-accent focus:ring-2 focus:ring-accent/20"
                placeholder="sortby (-id)"
                value={sortBy}
                onChange={(e) => setSortBy(e.target.value)}
              />

              <select
                aria-label={tr('Row limit', '最大行数')}
                value={limit}
                onChange={(e) => setLimit(Number(e.target.value))}
                className="h-8 rounded-lg border border-border-default bg-bg-input px-2 font-mono text-xs text-text-primary tabular-nums focus:outline-none focus:border-accent"
              >
                <option value={100}>100</option>
                <option value={500}>500</option>
                <option value={2000}>2000</option>
              </select>
            </form>

            {/* Matched Features Green Pill */}
            <Badge
              variant="success"
              dot
              className="font-mono text-[11px] tabular-nums shrink-0"
              title={tr('Matched features loaded in attribute table', '当前命中并载入属性台的要素数')}
            >
              {tr('Matched', '命中')} {features.length.toLocaleString()}
              {featuresQuery.data?.numberMatched !== undefined
                ? ` / ${featuresQuery.data.numberMatched.toLocaleString()}`
                : ''}
            </Badge>

            {/* Export & Refresh Actions */}
            <div className="flex items-center gap-1 shrink-0">
              <Button
                size="xs"
                variant="outline"
                leftIcon={<Download className="h-3 w-3" />}
                disabled={features.length === 0}
                onClick={() => void handleExportGeoJson()}
              >
                GeoJSON
              </Button>
              <Button
                size="xs"
                variant="outline"
                loading={exportingShp}
                leftIcon={<Download className="h-3 w-3" />}
                disabled={!qualifiedName}
                onClick={() => void handleExportShapefile()}
                title={tr('Export WFS Shapefile (.zip)', '通过 WFS 导出 Shapefile (.zip)')}
              >
                Shapefile
              </Button>
              <Button
                size="xs"
                variant="ghost"
                leftIcon={<Download className="h-3 w-3" />}
                disabled={features.length === 0}
                onClick={() => void handleExportCsv()}
              >
                CSV
              </Button>
              <Button
                size="icon-sm"
                variant="ghost"
                onClick={() => void featuresQuery.refetch()}
                title={tr('Refresh features', '刷新要素列表')}
              >
                <RefreshCw
                  className={cn('h-3.5 w-3.5', featuresQuery.isFetching && 'animate-spin text-accent')}
                />
              </Button>
            </div>

            {/* Primary CTA: + New Feature (WFS-T) */}
            <div className="flex items-center gap-1.5 shrink-0">
              <Button
                size="sm"
                variant="primary"
                leftIcon={<Plus className="h-3.5 w-3.5" />}
                onClick={openCreateEditor}
              >
                {tr('New Feature (WFS-T)', '新增要素 (WFS-T)')}
              </Button>

              {onCollapse && (
                <Button
                  size="icon-sm"
                  variant="ghost"
                  onClick={onCollapse}
                  title={tr('Hide attribute panel', '收起属性台')}
                >
                  <X className="h-3.5 w-3.5" />
                </Button>
              )}
            </div>
          </>
        )}
      </div>

      {!isVector ? (
        <div className="flex flex-1 items-center justify-center p-4 text-xs text-text-muted text-center bg-bg-panel">
          {tr(
            'Raster layers do not expose tabular feature rows. Click anywhere on the map to read raster pixel band values via WMS GetFeatureInfo.',
            '栅格图层不含矢量属性行，请直接点击地图通过 WMS GetFeatureInfo 读取各波段像元值。',
          )}
        </div>
      ) : (
        <div className="flex flex-1 min-h-0 overflow-hidden bg-bg-panel">
          {/* Main Virtualized Attribute Table */}
          <div className="flex flex-1 flex-col overflow-hidden p-2 min-w-0">
            <div className="flex-1 min-h-0 overflow-hidden">
              <DataTable
                data={features}
                columns={columns}
                virtualized
                rowHeight={32}
                maxHeight="100%"
                loading={featuresQuery.isLoading}
                selectedRowId={selectedFeatureId ?? undefined}
                getRowId={(row, idx) => String(row.id ?? idx)}
                onRowClick={(row) => onSelectFeature?.(row)}
                onRowDoubleClick={(row) => onZoomToFeature?.(row)}
                className="rounded-lg border-border-subtle bg-bg-surface shadow-xs"
                emptyMessage={
                  featuresQuery.isError
                    ? tr(
                        'Unable to fetch features from OGC API Features /items endpoint.',
                        '无法从 OGC API Features /items 接口读取要素数据。',
                      )
                    : tr('No matching features found.', '未查询到匹配要素。')
                }
              />
            </div>
          </div>

          {/* Inline Transactional Feature Attribute & Geometry Edit Panel (WFS-T) */}
          {editMode !== 'none' && (
            <aside className="w-[348px] shrink-0 border-l border-border-subtle bg-bg-surface flex flex-col overflow-hidden shadow-sm">
              <div className="flex items-center justify-between border-b border-border-subtle bg-bg-panel/60 px-3 py-2">
                <div className="flex items-center gap-2 min-w-0">
                  <span className="flex h-6 w-6 items-center justify-center rounded-lg bg-accent-soft text-accent shrink-0">
                    {editMode === 'create' ? (
                      <Plus className="h-3.5 w-3.5" />
                    ) : (
                      <Edit3 className="h-3.5 w-3.5" />
                    )}
                  </span>
                  <div className="min-w-0">
                    <div className="text-xs font-semibold text-text-primary truncate">
                      {editMode === 'create'
                        ? tr('Insert Feature', '新增矢量要素')
                        : `${tr('Edit Feature', '行内编辑要素')} #${String(editingFeature?.id ?? '')}`}
                    </div>
                  </div>
                  <Badge variant="success" className="text-[10px] py-0 shrink-0">
                    WFS-T
                  </Badge>
                </div>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  onClick={() => {
                    setEditMode('none');
                    onTogglePickGeometry?.(false);
                  }}
                >
                  <X className="h-3.5 w-3.5" />
                </Button>
              </div>

              <div className="flex-1 overflow-auto p-3 space-y-3">
                {!isTransactional && (
                  <div className="rounded-lg border border-status-warn/35 bg-status-warn-soft px-2.5 py-2 text-[11px] text-status-warn leading-relaxed">
                    {tr(
                      'This store may be read-only; WFS-T commits require a transactional store (PostGIS / GeoPackage / GeoJSON).',
                      '该数据源可能为只读；WFS-T 事务写入需要可写数据源（PostGIS / GeoPackage / GeoJSON）。',
                    )}
                  </div>
                )}

                <div className="space-y-2">
                  <div className="text-[10px] font-semibold uppercase tracking-wider text-text-muted">
                    {tr('Attributes', '属性字段')}
                  </div>
                  {Object.keys(draftProps).length === 0 ? (
                    <div className="rounded-lg border border-border-subtle bg-bg-panel px-2.5 py-2 text-xs text-text-muted">
                      {tr('No non-geometry attributes detected.', '未检测到属性字段。')}
                    </div>
                  ) : (
                    Object.entries(draftProps).map(([field, val]) => (
                      <div key={field} className="space-y-1">
                        <label className="block text-[11px] font-mono text-text-secondary">
                          {field}
                        </label>
                        <Input
                          inputSize="sm"
                          className="font-mono"
                          value={val}
                          onChange={(e) =>
                            setDraftProps((prev) => ({ ...prev, [field]: e.target.value }))
                          }
                        />
                      </div>
                    ))
                  )}
                </div>

                <div className="space-y-1.5 pt-2.5 border-t border-border-subtle">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[10px] font-semibold uppercase tracking-wider text-text-muted">
                      {tr('Geometry (GeoJSON)', '几何图形 (GeoJSON)')}
                    </span>
                    <Button
                      size="xs"
                      variant={pickingGeometry ? 'primary' : 'outline'}
                      leftIcon={<MapPin className="h-3 w-3" />}
                      onClick={() => onTogglePickGeometry?.(!pickingGeometry)}
                    >
                      {pickingGeometry
                        ? tr('Click Map...', '请点击地图...')
                        : tr('Pick Point', '地图拾取点')}
                    </Button>
                  </div>
                  <Textarea
                    className="gs-code-surface font-mono text-[11px] min-h-[96px]"
                    value={draftGeomText}
                    error={Boolean(geomError)}
                    onChange={(e) => {
                      setDraftGeomText(e.target.value);
                      setGeomError(null);
                    }}
                  />
                  {geomError && <div className="text-[11px] text-status-err">{geomError}</div>}
                </div>
              </div>

              <div className="flex items-center justify-between gap-2 border-t border-border-subtle bg-bg-panel/80 px-3 py-2">
                {editMode === 'edit' && editingFeature?.id !== undefined ? (
                  <Button
                    size="xs"
                    variant="destructive"
                    loading={wfsTransactionMutation.isPending}
                    leftIcon={<Trash2 className="h-3 w-3" />}
                    onClick={() => handleDeleteFeature(editingFeature)}
                  >
                    {tr('Delete', '删除')}
                  </Button>
                ) : (
                  <span />
                )}

                <div className="flex items-center gap-1.5">
                  <Button
                    size="xs"
                    variant="ghost"
                    onClick={() => {
                      setEditMode('none');
                      onTogglePickGeometry?.(false);
                    }}
                  >
                    {tr('Cancel', '取消')}
                  </Button>
                  <Button
                    size="xs"
                    variant="primary"
                    loading={wfsTransactionMutation.isPending}
                    leftIcon={<Save className="h-3 w-3" />}
                    onClick={handleSubmitEdit}
                  >
                    {tr('Commit WFS-T', '提交事务')}
                  </Button>
                </div>
              </div>
            </aside>
          )}
        </div>
      )}
    </section>
  );
}
