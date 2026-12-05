import { useEffect, useMemo, useState } from 'react';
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

  // Inline attribute & geometry edit state
  const [editMode, setEditMode] = useState<'none' | 'edit' | 'create'>('none');
  const [editingFeature, setEditingFeature] = useState<MapFeature | null>(null);
  const [draftProps, setDraftProps] = useState<Record<string, string>>({});
  const [draftGeomText, setDraftGeomText] = useState('');
  const [geomError, setGeomError] = useState<string | null>(null);

  const qualifiedName = layer?.qualified_name || layer?.name || '';
  const isVector = !layer || layer.kind === 'VECTOR';
  const isTransactional = !store || TRANSACTIONAL_KINDS.has(store.kind);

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

  // Reset edit panel when layer changes
  useEffect(() => {
    setEditMode('none');
    setEditingFeature(null);
    setAppliedCql('');
    setCqlDraft('');
  }, [qualifiedName]);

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

  const columns = useMemo<ColumnDef<MapFeature, unknown>[]>(() => {
    const baseCols: ColumnDef<MapFeature, unknown>[] = [
      {
        id: '__actions',
        header: tr('Actions', '操作'),
        enableSorting: false,
        size: 86,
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
                className="rounded p-1 text-text-muted hover:bg-bg-active hover:text-accent disabled:opacity-30 cursor-pointer"
              >
                <Crosshair className="h-3 w-3" />
              </button>
              <button
                type="button"
                title={tr('Edit attribute & geometry', '编辑属性与几何')}
                onClick={() => openEditorForFeature(feat)}
                className="rounded p-1 text-text-muted hover:bg-bg-active hover:text-accent cursor-pointer"
              >
                <Edit3 className="h-3 w-3" />
              </button>
            </div>
          );
        },
      },
      {
        id: '__fid',
        header: 'FID',
        accessorFn: (row) => row.id ?? '-',
        size: 80,
        cell: ({ getValue }) => (
          <span className="font-mono text-[11px] text-accent">{String(getValue() ?? '')}</span>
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
          return <span className="text-text-muted italic">null</span>;
        }
        if (typeof val === 'object') return JSON.stringify(val);
        return String(val);
      },
    }));

    return [...baseCols, ...dynamicCols];
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [featureFieldNames, tr, onZoomToFeature]);

  if (!layer) {
    return (
      <div className="flex h-full w-full items-center justify-center bg-bg-panel text-xs text-text-muted">
        {tr(
          'Select a vector layer on the map to inspect its virtual-scrolling attribute table.',
          '请在地图中选择一个矢量图层以打开虚拟滚动属性表。',
        )}
      </div>
    );
  }

  return (
    <section className="flex h-full w-full flex-col bg-bg-panel border-t border-border-subtle overflow-hidden">
      {/* Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-2.5 py-1.5 shrink-0">
        <div className="flex items-center gap-2 min-w-0">
          <Table2 className="h-3.5 w-3.5 text-accent shrink-0" />
          <span className="text-xs font-semibold text-text-primary truncate">
            {tr('Attribute Table', '属性表')}
          </span>
          <Badge variant="default" className="font-mono text-[10px] py-0">
            {qualifiedName}
          </Badge>
          {isVector ? (
            <Badge variant="secondary" className="tabular-nums text-[10px] py-0">
              {features.length}
              {featuresQuery.data?.numberMatched !== undefined
                ? ` / ${featuresQuery.data.numberMatched}`
                : ''}{' '}
              {tr('rows', '行')}
            </Badge>
          ) : (
            <Badge variant="warning" className="text-[10px] py-0">
              {tr('Raster Layer (Use Click-to-Identify for Pixel Values)', '栅格图层（请使用地图点选查询像元值）')}
            </Badge>
          )}
          {isVector && isTransactional && (
            <Badge variant="success" className="text-[10px] py-0 hidden md:inline-flex">
              WFS-T
            </Badge>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {isVector && (
            <>
              <Button
                size="xs"
                variant="outline"
                leftIcon={<Plus className="h-3 w-3" />}
                onClick={openCreateEditor}
              >
                {tr('New Feature', '新增要素')}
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
                size="xs"
                variant="ghost"
                leftIcon={<Download className="h-3 w-3" />}
                disabled={features.length === 0}
                onClick={() => void handleExportGeoJson()}
              >
                GeoJSON
              </Button>
              <Button
                size="xs"
                variant="ghost"
                onClick={() => void featuresQuery.refetch()}
                title={tr('Refresh features', '刷新要素')}
              >
                <RefreshCw
                  className={cn('h-3 w-3', featuresQuery.isFetching && 'animate-spin text-accent')}
                />
              </Button>
            </>
          )}
          {onCollapse && (
            <Button size="icon-sm" variant="ghost" onClick={onCollapse} title={tr('Hide table', '收起属性表')}>
              <X className="h-3.5 w-3.5" />
            </Button>
          )}
        </div>
      </div>

      {!isVector ? (
        <div className="flex flex-1 items-center justify-center p-4 text-xs text-text-muted text-center">
          {tr(
            'Raster layers do not expose tabular feature rows. Click anywhere on the map to read raster pixel band values via WMS GetFeatureInfo.',
            '栅格图层不含矢量属性行，请直接点击地图通过 WMS GetFeatureInfo 读取各波段像元值。',
          )}
        </div>
      ) : (
        <div className="flex flex-1 overflow-hidden">
          {/* Left / Main Table Pane */}
          <div className="flex flex-1 flex-col overflow-hidden p-2 gap-1.5 min-w-0">
            {/* Live CQL2 Filter & Server Sort Bar */}
            <form
              className="flex flex-wrap items-center gap-1.5 shrink-0"
              onSubmit={(e) => {
                e.preventDefault();
                setAppliedCql(cqlDraft.trim());
              }}
            >
              <div className="flex-1 min-w-[200px]">
                <Input
                  inputSize="sm"
                  className="font-mono"
                  leftIcon={<Filter className="h-3 w-3" />}
                  placeholder={tr(
                    'CQL2 filter, e.g. population > 500000 AND name LIKE \'B%\'',
                    '输入 CQL2 筛选表达式，例如 population > 500000',
                  )}
                  value={cqlDraft}
                  clearable
                  onClear={() => {
                    setCqlDraft('');
                    setAppliedCql('');
                  }}
                  onChange={(e) => setCqlDraft(e.target.value)}
                />
              </div>

              <Input
                inputSize="sm"
                className="w-32 font-mono"
                placeholder="sortby (e.g. -id)"
                value={sortBy}
                onChange={(e) => setSortBy(e.target.value)}
              />

              <select
                aria-label="Row limit"
                value={limit}
                onChange={(e) => setLimit(Number(e.target.value))}
                className="h-7 rounded-md border border-border-default bg-bg-input px-2 text-xs text-text-primary"
              >
                <option value={100}>100</option>
                <option value={500}>500</option>
                <option value={2000}>2000</option>
              </select>

              <Button type="submit" size="sm" variant="primary">
                {tr('Apply CQL2', '执行筛选')}
              </Button>
            </form>

            {/* Virtualized Table */}
            <div className="flex-1 overflow-hidden">
              <DataTable
                data={features}
                columns={columns}
                virtualized
                rowHeight={28}
                maxHeight="100%"
                loading={featuresQuery.isLoading}
                selectedRowId={selectedFeatureId ?? undefined}
                getRowId={(row, idx) => String(row.id ?? idx)}
                onRowClick={(row) => onSelectFeature?.(row)}
                onRowDoubleClick={(row) => onZoomToFeature?.(row)}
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

          {/* Inline Transactional Feature Attribute & Geometry Edit Panel */}
          {editMode !== 'none' && (
            <aside className="w-[330px] shrink-0 border-l border-border-subtle bg-bg-surface flex flex-col overflow-hidden">
              <div className="flex items-center justify-between border-b border-border-subtle px-3 py-2">
                <div className="flex items-center gap-1.5 min-w-0">
                  <Edit3 className="h-3.5 w-3.5 text-accent shrink-0" />
                  <span className="text-xs font-semibold text-text-primary truncate">
                    {editMode === 'create'
                      ? tr('Insert Feature (WFS-T)', '新增要素 (WFS-T)')
                      : `${tr('Edit Feature', '编辑要素')} #${String(editingFeature?.id ?? '')}`}
                  </span>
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

              <div className="flex-1 overflow-auto p-3 space-y-2.5">
                {!isTransactional && (
                  <div className="rounded border border-status-warn/40 bg-status-warn/10 px-2.5 py-1.5 text-[11px] text-status-warn">
                    {tr(
                      'This store may be read-only; WFS-T commits require a transactional store (PostGIS / GeoPackage / GeoJSON).',
                      '该数据源可能为只读；WFS-T 事务写入需要可写数据源（PostGIS / GeoPackage / GeoJSON）。',
                    )}
                  </div>
                )}

                <div className="space-y-2">
                  <div className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                    {tr('Attributes', '属性字段')}
                  </div>
                  {Object.keys(draftProps).length === 0 ? (
                    <div className="text-xs text-text-muted">
                      {tr('No non-geometry attributes detected.', '未检测到属性字段。')}
                    </div>
                  ) : (
                    Object.entries(draftProps).map(([field, val]) => (
                      <div key={field} className="space-y-0.5">
                        <label className="text-[11px] font-mono text-text-secondary">{field}</label>
                        <Input
                          inputSize="sm"
                          value={val}
                          onChange={(e) =>
                            setDraftProps((prev) => ({ ...prev, [field]: e.target.value }))
                          }
                        />
                      </div>
                    ))
                  )}
                </div>

                <div className="space-y-1.5 pt-2 border-t border-border-subtle">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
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
                    className="font-mono text-[11px] min-h-[96px]"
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

              <div className="flex items-center justify-between gap-2 border-t border-border-subtle bg-bg-panel/60 px-3 py-2">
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
                  <Button size="xs" variant="ghost" onClick={() => setEditMode('none')}>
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
