import React, { Suspense, useEffect, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  BookOpen,
  CheckCircle2,
  Clock,
  Copy,
  Crosshair,
  Download,
  FileCode2,
  History,
  Layers,
  Play,
  RotateCcw,
  Sparkles,
  Terminal,
  Trash2,
  XCircle,
} from 'lucide-react';
import { apiClient, queryKeys } from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  Input,
  Select,
  SplitPane,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  cn,
  formatBytes,
  formatDurationMs,
} from '@/components/ui';
import {
  buildLayerServiceEndpoints,
  buildWfsTransactionInsertXml,
  formatRelativeTime,
  toAbsoluteUrl,
  useStudioTr,
} from './studioUtils';

const LazyMonacoCodeEditor = React.lazy(() =>
  import('@/components/editor/MonacoCodeEditor').then((m) => ({ default: m.MonacoCodeEditor })),
);

type ProtocolTab = 'WMS' | 'WFS' | 'WCS' | 'WMTS' | 'OGCAPI';
type ImageBackdropMode = 'map' | 'checker' | 'surface';

interface ResponseSnapshot {
  status: number;
  statusText: string;
  ok: boolean;
  durationMs: number;
  contentType: string;
  sizeBytes: number;
  headers: Array<[string, string]>;
  kind: 'image' | 'json' | 'xml' | 'text' | 'binary';
  textBody?: string;
  imageUrl?: string;
  hexPreview?: string;
  rawBlob?: Blob;
  url: string;
  method: 'GET' | 'POST';
  timestamp: string;
}

interface HistoryEntry {
  id: string;
  protocol: ProtocolTab;
  method: 'GET' | 'POST';
  url: string;
  contentType?: string;
  body?: string;
  status: number;
  durationMs: number;
  timestamp: string;
}

interface PresetTemplate {
  id: string;
  labelEn: string;
  labelZh: string;
  method: 'GET' | 'POST';
  apply: () => void;
}

const DEFAULT_PROCESS_BODY = JSON.stringify(
  {
    inputs: {
      geometry: {
        type: 'Point',
        coordinates: [116.3974, 39.9093],
      },
      distance: 0.05,
    },
  },
  null,
  2,
);

const ADAPTIVE_CHECKERBOARD_STYLE: React.CSSProperties = {
  backgroundColor: 'var(--gs-bg-panel)',
  backgroundImage:
    'linear-gradient(45deg, var(--gs-bg-active) 25%, transparent 25%), linear-gradient(-45deg, var(--gs-bg-active) 25%, transparent 25%), linear-gradient(45deg, transparent 75%, var(--gs-bg-active) 75%), linear-gradient(-45deg, transparent 75%, var(--gs-bg-active) 75%)',
  backgroundSize: '16px 16px',
  backgroundPosition: '0 0, 0 8px, 8px -8px, -8px 0px',
};

const PROTOCOL_ITEMS: Array<{ value: ProtocolTab; label: string; shortDesc: string }> = [
  { value: 'WMS', label: 'WMS', shortDesc: '1.3.0 / 1.1.1' },
  { value: 'WFS', label: 'WFS', shortDesc: '2.0.0 / WFS-T' },
  { value: 'WCS', label: 'WCS', shortDesc: '2.0.1' },
  { value: 'WMTS', label: 'WMTS / Tiles', shortDesc: 'XYZ / MVT' },
  { value: 'OGCAPI', label: 'OGC API', shortDesc: 'Features / Processes' },
];

export function OgcDemoBuilderPage() {
  const tr = useStudioTr();
  const platform = usePlatform();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 100 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 100 }),
    retry: false,
  });
  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.layers.list({ page_size: 200 }),
    retry: false,
  });
  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.styles.list({ page_size: 200 }),
    retry: false,
  });

  const workspaces = workspacesQuery.data?.items ?? [];
  const layers = layersQuery.data?.items ?? [];
  const styles = stylesQuery.data?.items ?? [];

  // Shared context pickers
  const [protocol, setProtocol] = useState<ProtocolTab>('WMS');
  const [workspaceScope, setWorkspaceScope] = useState('__global__');
  const [selectedLayer, setSelectedLayer] = useState('');
  const [selectedStyle, setSelectedStyle] = useState('');
  const [activePresetId, setActivePresetId] = useState<string | null>('wms-getmap');

  // WMS params
  const [wmsOp, setWmsOp] = useState<'GetCapabilities' | 'GetMap' | 'GetFeatureInfo' | 'GetLegendGraphic'>('GetMap');
  const [wmsVersion, setWmsVersion] = useState<'1.3.0' | '1.1.1'>('1.3.0');
  const [wmsCrs, setWmsCrs] = useState('EPSG:4326');
  const [wmsBbox, setWmsBbox] = useState('-180,-90,180,90');
  const [wmsWidth, setWmsWidth] = useState('512');
  const [wmsHeight, setWmsHeight] = useState('320');
  const [wmsFormat, setWmsFormat] = useState('image/png');
  const [wmsCql, setWmsCql] = useState('');
  const [wmsInfoX, setWmsInfoX] = useState('256');
  const [wmsInfoY, setWmsInfoY] = useState('160');

  // WFS params
  const [wfsOp, setWfsOp] = useState<'GetCapabilities' | 'DescribeFeatureType' | 'GetFeature' | 'Transaction'>('GetFeature');
  const [wfsVersion, setWfsVersion] = useState<'2.0.0' | '1.1.0'>('2.0.0');
  const [wfsCount, setWfsCount] = useState('25');
  const [wfsFormat, setWfsFormat] = useState('application/json');
  const [wfsSrs, setWfsSrs] = useState('EPSG:4326');
  const [wfsCql, setWfsCql] = useState('');
  const [wfsTxBody, setWfsTxBody] = useState(() =>
    buildWfsTransactionInsertXml({
      typeName: 'demo:cities',
      properties: { name: 'New Station', population: 120000 },
      geometry: { type: 'Point', coordinates: [116.4, 39.9] },
    }),
  );

  // WCS params
  const [wcsOp, setWcsOp] = useState<'GetCapabilities' | 'DescribeCoverage' | 'GetCoverage'>('GetCapabilities');
  const [wcsFormat, setWcsFormat] = useState('image/tiff');
  const [wcsSubsetLon, setWcsSubsetLon] = useState('Long(-180,180)');
  const [wcsSubsetLat, setWcsSubsetLat] = useState('Lat(-90,90)');

  // WMTS params
  const [wmtsOp, setWmtsOp] = useState<'GetCapabilities' | 'GetTile' | 'XYZ' | 'MVT'>('GetCapabilities');
  const [wmtsMatrixSet, setWmtsMatrixSet] = useState('EPSG:3857');
  const [wmtsZ, setWmtsZ] = useState('2');
  const [wmtsX, setWmtsX] = useState('2');
  const [wmtsY, setWmtsY] = useState('1');
  const [wmtsFormat, setWmtsFormat] = useState('image/png');

  // OGC API params
  const [ogcApiEndpoint, setOgcApiEndpoint] = useState<
    | 'features-landing'
    | 'features-collections'
    | 'features-items'
    | 'tiles-landing'
    | 'maps-landing'
    | 'styles-list'
    | 'coverages-landing'
    | 'processes-list'
    | 'processes-execute'
  >('features-items');
  const [ogcLimit, setOgcLimit] = useState('20');
  const [ogcBbox, setOgcBbox] = useState('');
  const [ogcFilter, setOgcFilter] = useState('');
  const [ogcProcessId, setOgcProcessId] = useState('buffer');
  const [ogcProcessBody, setOgcProcessBody] = useState(DEFAULT_PROCESS_BODY);

  // Execution & response viewer state
  const [sending, setSending] = useState(false);
  const [response, setResponse] = useState<ResponseSnapshot | null>(null);
  const [responseTab, setResponseTab] = useState<'body' | 'headers' | 'qgis' | 'history'>('body');
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [imageBackdropMode, setImageBackdropMode] = useState<ImageBackdropMode>('map');

  useEffect(() => {
    const firstLayer = layers[0];
    if (!selectedLayer && firstLayer) {
      setSelectedLayer(firstLayer.qualified_name || firstLayer.name);
      if (firstLayer.latlon_bbox) {
        const b = firstLayer.latlon_bbox;
        setWmsBbox(`${b.min_x.toFixed(4)},${b.min_y.toFixed(4)},${b.max_x.toFixed(4)},${b.max_y.toFixed(4)}`);
      }
    }
  }, [layers, selectedLayer]);

  // Revoke previous object URL when response image changes
  useEffect(() => {
    const imgUrl = response?.imageUrl;
    return () => {
      if (imgUrl) URL.revokeObjectURL(imgUrl);
    };
  }, [response?.imageUrl]);

  const wsParam = workspaceScope === '__global__' ? undefined : workspaceScope;
  const effectiveLayer = selectedLayer || 'demo:cities';

  const matchedLayer = useMemo(
    () => layers.find((l) => (l.qualified_name || l.name) === selectedLayer),
    [layers, selectedLayer],
  );

  const fitSelectedLayerBbox = (target: 'wms' | 'ogc') => {
    const b = matchedLayer?.latlon_bbox;
    if (!b) {
      toast.info(
        tr('No layer BBOX metadata', '当前图层无经纬度范围元数据'),
        tr('Enter minx,miny,maxx,maxy manually.', '请手动输入 minx,miny,maxx,maxy。'),
      );
      return;
    }
    const formatted = `${b.min_x.toFixed(4)},${b.min_y.toFixed(4)},${b.max_x.toFixed(4)},${b.max_y.toFixed(4)}`;
    if (target === 'wms') {
      setWmsBbox(formatted);
    } else {
      setOgcBbox(formatted);
    }
    toast.success(tr('Fitted to layer BBOX', '已自动填充图层范围'), formatted);
  };

  // Protocol-aware quick preset templates
  const presets = useMemo<PresetTemplate[]>(() => {
    const layerBboxStr = matchedLayer?.latlon_bbox
      ? `${matchedLayer.latlon_bbox.min_x.toFixed(4)},${matchedLayer.latlon_bbox.min_y.toFixed(4)},${matchedLayer.latlon_bbox.max_x.toFixed(4)},${matchedLayer.latlon_bbox.max_y.toFixed(4)}`
      : null;

    if (protocol === 'WMS') {
      return [
        {
          id: 'wms-getmap',
          labelEn: 'GetMap PNG',
          labelZh: 'GetMap 渲染图',
          method: 'GET',
          apply: () => {
            setWmsOp('GetMap');
            setWmsVersion('1.3.0');
            setWmsFormat('image/png');
            if (layerBboxStr) setWmsBbox(layerBboxStr);
            setActivePresetId('wms-getmap');
          },
        },
        {
          id: 'wms-caps',
          labelEn: 'GetCapabilities',
          labelZh: '能力文档 XML',
          method: 'GET',
          apply: () => {
            setWmsOp('GetCapabilities');
            setWmsVersion('1.3.0');
            setActivePresetId('wms-caps');
          },
        },
        {
          id: 'wms-info',
          labelEn: 'GetFeatureInfo',
          labelZh: '要素识别 JSON',
          method: 'GET',
          apply: () => {
            setWmsOp('GetFeatureInfo');
            setWmsVersion('1.3.0');
            if (layerBboxStr) setWmsBbox(layerBboxStr);
            setActivePresetId('wms-info');
          },
        },
        {
          id: 'wms-legend',
          labelEn: 'GetLegendGraphic',
          labelZh: '图例 PNG',
          method: 'GET',
          apply: () => {
            setWmsOp('GetLegendGraphic');
            setWmsVersion('1.3.0');
            setActivePresetId('wms-legend');
          },
        },
      ];
    }

    if (protocol === 'WFS') {
      return [
        {
          id: 'wfs-geojson',
          labelEn: 'GetFeature GeoJSON',
          labelZh: '要素 GeoJSON',
          method: 'GET',
          apply: () => {
            setWfsOp('GetFeature');
            setWfsVersion('2.0.0');
            setWfsFormat('application/json');
            setWfsCount('25');
            setActivePresetId('wfs-geojson');
          },
        },
        {
          id: 'wfs-csv',
          labelEn: 'Export CSV',
          labelZh: '导出 CSV',
          method: 'GET',
          apply: () => {
            setWfsOp('GetFeature');
            setWfsVersion('2.0.0');
            setWfsFormat('text/csv');
            setWfsCount('50');
            setActivePresetId('wfs-csv');
          },
        },
        {
          id: 'wfs-describe',
          labelEn: 'DescribeFeatureType',
          labelZh: '表结构 XSD',
          method: 'GET',
          apply: () => {
            setWfsOp('DescribeFeatureType');
            setWfsVersion('2.0.0');
            setActivePresetId('wfs-describe');
          },
        },
        {
          id: 'wfs-tx',
          labelEn: 'WFS-T Insert',
          labelZh: 'WFS-T 事务写入',
          method: 'POST',
          apply: () => {
            setWfsOp('Transaction');
            setWfsVersion('2.0.0');
            setWfsTxBody(
              buildWfsTransactionInsertXml({
                typeName: effectiveLayer,
                properties: { name: 'New Station', population: 120000 },
                geometry: { type: 'Point', coordinates: [116.4, 39.9] },
              }),
            );
            setActivePresetId('wfs-tx');
          },
        },
      ];
    }

    if (protocol === 'WCS') {
      return [
        {
          id: 'wcs-caps',
          labelEn: 'GetCapabilities',
          labelZh: 'WCS 能力文档',
          method: 'GET',
          apply: () => {
            setWcsOp('GetCapabilities');
            setActivePresetId('wcs-caps');
          },
        },
        {
          id: 'wcs-describe',
          labelEn: 'DescribeCoverage',
          labelZh: '覆盖元数据',
          method: 'GET',
          apply: () => {
            setWcsOp('DescribeCoverage');
            setActivePresetId('wcs-describe');
          },
        },
        {
          id: 'wcs-geotiff',
          labelEn: 'GetCoverage GeoTIFF',
          labelZh: '提取 GeoTIFF',
          method: 'GET',
          apply: () => {
            setWcsOp('GetCoverage');
            setWcsFormat('image/tiff');
            setActivePresetId('wcs-geotiff');
          },
        },
      ];
    }

    if (protocol === 'WMTS') {
      return [
        {
          id: 'wmts-caps',
          labelEn: 'WMTS Capabilities',
          labelZh: 'WMTS 能力文档',
          method: 'GET',
          apply: () => {
            setWmtsOp('GetCapabilities');
            setActivePresetId('wmts-caps');
          },
        },
        {
          id: 'wmts-tile',
          labelEn: 'GetTile PNG',
          labelZh: '标准栅格瓦片',
          method: 'GET',
          apply: () => {
            setWmtsOp('GetTile');
            setWmtsMatrixSet('EPSG:3857');
            setWmtsFormat('image/png');
            setActivePresetId('wmts-tile');
          },
        },
        {
          id: 'wmts-xyz',
          labelEn: 'XYZ Tile',
          labelZh: 'XYZ 瓦片',
          method: 'GET',
          apply: () => {
            setWmtsOp('XYZ');
            setActivePresetId('wmts-xyz');
          },
        },
        {
          id: 'wmts-mvt',
          labelEn: 'MVT Vector (.pbf)',
          labelZh: 'MVT 矢量瓦片',
          method: 'GET',
          apply: () => {
            setWmtsOp('MVT');
            setActivePresetId('wmts-mvt');
          },
        },
      ];
    }

    return [
      {
        id: 'ogc-items',
        labelEn: 'Features Items',
        labelZh: '要素集 Items',
        method: 'GET',
        apply: () => {
          setOgcApiEndpoint('features-items');
          setOgcLimit('20');
          setActivePresetId('ogc-items');
        },
      },
      {
        id: 'ogc-collections',
        labelEn: 'Collections',
        labelZh: '数据集列表',
        method: 'GET',
        apply: () => {
          setOgcApiEndpoint('features-collections');
          setActivePresetId('ogc-collections');
        },
      },
      {
        id: 'ogc-tiles',
        labelEn: 'Tiles v1',
        labelZh: 'Tiles v1 入口',
        method: 'GET',
        apply: () => {
          setOgcApiEndpoint('tiles-landing');
          setActivePresetId('ogc-tiles');
        },
      },
      {
        id: 'ogc-styles',
        labelEn: 'Styles v1',
        labelZh: '样式列表',
        method: 'GET',
        apply: () => {
          setOgcApiEndpoint('styles-list');
          setActivePresetId('ogc-styles');
        },
      },
      {
        id: 'ogc-process',
        labelEn: 'Execute Buffer',
        labelZh: '缓冲区分析 POST',
        method: 'POST',
        apply: () => {
          setOgcApiEndpoint('processes-execute');
          setOgcProcessId('buffer');
          setOgcProcessBody(DEFAULT_PROCESS_BODY);
          setActivePresetId('ogc-process');
        },
      },
    ];
  }, [protocol, effectiveLayer, matchedLayer]);

  // Compute live request method, relative path, and full display URL
  const builtRequest = useMemo<{
    method: 'GET' | 'POST';
    relativeUrl: string;
    absoluteUrl: string;
    contentType?: string;
    body?: string;
  }>(() => {
    const wsPrefix = wsParam ? `/geoserver/${encodeURIComponent(wsParam)}` : '/geoserver';

    if (protocol === 'WMS') {
      const q = new URLSearchParams({ SERVICE: 'WMS', VERSION: wmsVersion, REQUEST: wmsOp });
      if (wmsOp === 'GetMap') {
        q.set('LAYERS', effectiveLayer);
        q.set('STYLES', selectedStyle);
        q.set(wmsVersion === '1.3.0' ? 'CRS' : 'SRS', wmsCrs);
        q.set('BBOX', wmsBbox);
        q.set('WIDTH', wmsWidth || '512');
        q.set('HEIGHT', wmsHeight || '320');
        q.set('FORMAT', wmsFormat);
        q.set('TRANSPARENT', 'true');
        if (wmsCql.trim()) q.set('CQL_FILTER', wmsCql.trim());
      } else if (wmsOp === 'GetFeatureInfo') {
        q.set('LAYERS', effectiveLayer);
        q.set('QUERY_LAYERS', effectiveLayer);
        q.set('STYLES', selectedStyle);
        q.set(wmsVersion === '1.3.0' ? 'CRS' : 'SRS', wmsCrs);
        q.set('BBOX', wmsBbox);
        q.set('WIDTH', wmsWidth || '512');
        q.set('HEIGHT', wmsHeight || '320');
        q.set(wmsVersion === '1.3.0' ? 'I' : 'X', wmsInfoX || '256');
        q.set(wmsVersion === '1.3.0' ? 'J' : 'Y', wmsInfoY || '160');
        q.set('INFO_FORMAT', 'application/json');
      } else if (wmsOp === 'GetLegendGraphic') {
        q.set('LAYER', effectiveLayer);
        if (selectedStyle) q.set('STYLE', selectedStyle);
        q.set('FORMAT', 'image/png');
      }
      const rel = `${wsPrefix}/wms?${q.toString()}`;
      return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
    }

    if (protocol === 'WFS') {
      if (wfsOp === 'Transaction') {
        const rel = `${wsPrefix}/wfs`;
        return {
          method: 'POST',
          relativeUrl: rel,
          absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)),
          contentType: 'application/xml',
          body: wfsTxBody,
        };
      }
      const q = new URLSearchParams({ SERVICE: 'WFS', VERSION: wfsVersion, REQUEST: wfsOp });
      if (wfsOp === 'DescribeFeatureType') {
        q.set(wfsVersion === '2.0.0' ? 'typeNames' : 'typeName', effectiveLayer);
      } else if (wfsOp === 'GetFeature') {
        q.set(wfsVersion === '2.0.0' ? 'typeNames' : 'typeName', effectiveLayer);
        q.set(wfsVersion === '2.0.0' ? 'count' : 'maxFeatures', wfsCount || '25');
        q.set('outputFormat', wfsFormat);
        q.set('srsName', wfsSrs);
        if (wfsCql.trim()) q.set('CQL_FILTER', wfsCql.trim());
      }
      const rel = `${wsPrefix}/wfs?${q.toString()}`;
      return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
    }

    if (protocol === 'WCS') {
      const q = new URLSearchParams({ SERVICE: 'WCS', VERSION: '2.0.1', REQUEST: wcsOp });
      if (wcsOp === 'DescribeCoverage' || wcsOp === 'GetCoverage') {
        q.set('coverageId', effectiveLayer);
      }
      if (wcsOp === 'GetCoverage') {
        q.set('format', wcsFormat);
        if (wcsSubsetLon.trim()) q.append('subset', wcsSubsetLon.trim());
        if (wcsSubsetLat.trim()) q.append('subset', wcsSubsetLat.trim());
      }
      const rel = `${wsPrefix}/wcs?${q.toString()}`;
      return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
    }

    if (protocol === 'WMTS') {
      if (wmtsOp === 'XYZ') {
        const rel = `/geoserver/tiles/${encodeURIComponent(effectiveLayer)}/${wmtsZ}/${wmtsX}/${wmtsY}.png`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      if (wmtsOp === 'MVT') {
        const rel = `/geoserver/gwc/service/tms/1.0.0/${encodeURIComponent(effectiveLayer)}/${wmtsZ}/${wmtsX}/${wmtsY}.pbf`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      const q = new URLSearchParams({ SERVICE: 'WMTS', VERSION: '1.0.0', REQUEST: wmtsOp });
      if (wmtsOp === 'GetTile') {
        q.set('LAYER', effectiveLayer);
        q.set('STYLE', selectedStyle || 'default');
        q.set('TILEMATRIXSET', wmtsMatrixSet);
        q.set('TILEMATRIX', `${wmtsMatrixSet}:${wmtsZ}`);
        q.set('TILEROW', wmtsY);
        q.set('TILECOL', wmtsX);
        q.set('FORMAT', wmtsFormat);
      }
      const rel = `${wsPrefix}/gwc/service/wmts?${q.toString()}`;
      return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
    }

    // OGC API family
    switch (ogcApiEndpoint) {
      case 'features-landing': {
        const rel = `${wsPrefix}/ogc/features/v1?f=json`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      case 'features-collections': {
        const rel = `${wsPrefix}/ogc/features/v1/collections?f=json`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      case 'features-items': {
        const q = new URLSearchParams({ f: 'json', limit: ogcLimit || '20' });
        if (ogcBbox.trim()) q.set('bbox', ogcBbox.trim());
        if (ogcFilter.trim()) q.set('filter', ogcFilter.trim());
        const rel = `${wsPrefix}/ogc/features/v1/collections/${encodeURIComponent(effectiveLayer)}/items?${q.toString()}`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      case 'tiles-landing': {
        const rel = `${wsPrefix}/ogc/tiles/v1?f=json`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      case 'maps-landing': {
        const rel = `${wsPrefix}/ogc/maps/v1?f=json`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      case 'styles-list': {
        const rel = `${wsPrefix}/ogc/styles/v1/styles?f=json`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      case 'coverages-landing': {
        const rel = `${wsPrefix}/ogc/coverages/v1/collections?f=json`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      case 'processes-list': {
        const rel = `${wsPrefix}/ogc/processes/v1/processes?f=json`;
        return { method: 'GET', relativeUrl: rel, absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)) };
      }
      case 'processes-execute': {
        const rel = `${wsPrefix}/ogc/processes/v1/processes/${encodeURIComponent(ogcProcessId || 'buffer')}/execution`;
        return {
          method: 'POST',
          relativeUrl: rel,
          absoluteUrl: toAbsoluteUrl(apiClient.buildUrl(rel)),
          contentType: 'application/json',
          body: ogcProcessBody,
        };
      }
    }
  }, [
    wsParam,
    protocol,
    wmsVersion,
    wmsOp,
    effectiveLayer,
    selectedStyle,
    wmsCrs,
    wmsBbox,
    wmsWidth,
    wmsHeight,
    wmsFormat,
    wmsCql,
    wmsInfoX,
    wmsInfoY,
    wfsOp,
    wfsVersion,
    wfsCount,
    wfsFormat,
    wfsSrs,
    wfsCql,
    wfsTxBody,
    wcsOp,
    wcsFormat,
    wcsSubsetLon,
    wcsSubsetLat,
    wmtsOp,
    wmtsMatrixSet,
    wmtsZ,
    wmtsX,
    wmtsY,
    wmtsFormat,
    ogcApiEndpoint,
    ogcLimit,
    ogcBbox,
    ogcFilter,
    ogcProcessId,
    ogcProcessBody,
  ]);

  const executeRequest = async (override?: {
    protocol?: ProtocolTab;
    method: 'GET' | 'POST';
    relativeUrl: string;
    contentType?: string;
    body?: string;
  }) => {
    const req = override ?? builtRequest;
    const reqProtocol = override?.protocol ?? protocol;
    setSending(true);
    const start = performance.now();
    try {
      const target = useInstanceStore.getState().getActiveTarget();
      const base = target.baseUrl.replace(/\/+$/, '');
      const url = `${base}${req.relativeUrl}`;
      const headers = new Headers();
      if (req.contentType) headers.set('Content-Type', req.contentType);
      if (target.token) {
        if (target.authKind === 'api_key') headers.set('X-API-Key', target.token);
        else if (target.authKind === 'basic')
          headers.set('Authorization', target.token.startsWith('Basic ') ? target.token : `Basic ${target.token}`);
        else
          headers.set('Authorization', target.token.startsWith('Bearer ') ? target.token : `Bearer ${target.token}`);
      }

      const res = await fetch(url, {
        method: req.method,
        headers,
        body: req.method === 'POST' ? req.body : undefined,
        credentials: base === '' ? 'same-origin' : 'omit',
      });
      const elapsed = performance.now() - start;
      const contentType = res.headers.get('content-type') ?? 'application/octet-stream';
      const headerPairs: Array<[string, string]> = [];
      res.headers.forEach((v, k) => headerPairs.push([k, v]));

      const blob = await res.blob();
      const lowerCt = contentType.toLowerCase();

      let kind: ResponseSnapshot['kind'] = 'text';
      let textBody: string | undefined;
      let imageUrl: string | undefined;
      let hexPreview: string | undefined;

      if (lowerCt.startsWith('image/') && !lowerCt.includes('tiff') && !lowerCt.includes('svg')) {
        kind = 'image';
        imageUrl = URL.createObjectURL(blob);
      } else if (lowerCt.includes('json')) {
        kind = 'json';
        const rawText = await blob.text();
        try {
          textBody = JSON.stringify(JSON.parse(rawText), null, 2);
        } catch {
          textBody = rawText;
        }
      } else if (lowerCt.includes('xml') || lowerCt.includes('html') || lowerCt.includes('svg')) {
        kind = 'xml';
        textBody = await blob.text();
      } else if (
        lowerCt.includes('tiff') ||
        lowerCt.includes('protobuf') ||
        lowerCt.includes('mapbox-vector-tile') ||
        lowerCt.includes('octet-stream')
      ) {
        kind = 'binary';
        const slice = new Uint8Array(await blob.slice(0, 64).arrayBuffer());
        hexPreview = Array.from(slice)
          .map((b) => b.toString(16).padStart(2, '0').toUpperCase())
          .join(' ');
      } else {
        kind = 'text';
        textBody = await blob.text();
      }

      const snapshot: ResponseSnapshot = {
        status: res.status,
        statusText: res.statusText || (res.ok ? 'OK' : 'Error'),
        ok: res.ok,
        durationMs: elapsed,
        contentType,
        sizeBytes: blob.size,
        headers: headerPairs,
        kind,
        textBody,
        imageUrl,
        hexPreview,
        rawBlob: blob,
        url: toAbsoluteUrl(url),
        method: req.method,
        timestamp: new Date().toISOString(),
      };

      setResponse(snapshot);
      setResponseTab('body');
      setHistory((prev) =>
        [
          {
            id: `req-${Date.now()}`,
            protocol: reqProtocol,
            method: req.method,
            url: req.relativeUrl,
            contentType: req.contentType,
            body: req.body,
            status: res.status,
            durationMs: elapsed,
            timestamp: snapshot.timestamp,
          },
          ...prev,
        ].slice(0, 15),
      );
    } catch (err) {
      toast.error(
        tr('Request failed', '请求执行失败'),
        err instanceof Error ? err.message : String(err),
      );
    } finally {
      setSending(false);
    }
  };

  const buildCurlSnippet = () => {
    const parts = [`curl -X ${builtRequest.method}`];
    if (builtRequest.contentType) {
      parts.push(`-H "Content-Type: ${builtRequest.contentType}"`);
    }
    parts.push(`-H "Authorization: Bearer <YOUR_TOKEN>"`);
    if (builtRequest.method === 'POST' && builtRequest.body) {
      parts.push(`--data-raw '${builtRequest.body.replace(/'/g, "'\\''")}'`);
    }
    parts.push(`"${builtRequest.absoluteUrl}"`);
    return parts.join(' \\\n  ');
  };

  const qgisBundle = useMemo(
    () => buildLayerServiceEndpoints(effectiveLayer, wsParam),
    [effectiveLayer, wsParam],
  );

  const copyText = async (label: string, value: string) => {
    await platform.copyToClipboard(value);
    toast.success(tr('Copied to clipboard', '已复制'), label);
  };

  const handleSaveResponse = async () => {
    if (!response?.rawBlob) return;
    const ext =
      response.kind === 'image'
        ? 'png'
        : response.kind === 'json'
          ? 'json'
          : response.kind === 'xml'
            ? 'xml'
            : response.contentType.includes('tiff')
              ? 'tif'
              : 'bin';
    await platform.saveFileDialog({
      defaultFileName: `ogc_${protocol.toLowerCase()}_response.${ext}`,
      content: response.rawBlob,
      mimeType: response.contentType,
    });
  };

  const responseLineCount = useMemo(
    () => (response?.textBody ? response.textBody.split('\n').length : 0),
    [response?.textBody],
  );

  const postBodyBytes = useMemo(
    () => (builtRequest.body ? new Blob([builtRequest.body]).size : 0),
    [builtRequest.body],
  );

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
      {/* Studio 2.0 Unified Page Header + Protocol Segmented Capsule */}
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle bg-bg-surface px-5 py-3.5 shrink-0">
        <div className="flex items-center gap-3 min-w-0">
          <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-accent/25 bg-accent-soft text-accent">
            <FileCode2 className="h-4.5 w-4.5" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-base font-semibold tracking-tight text-text-primary truncate">
                {tr('OGC Protocol Debugger & Builder', 'OGC 协议调试器与请求构建器')}
              </h1>
              <Badge variant="info" dot>
                OWS · OGC API
              </Badge>
            </div>
            <p className="text-xs text-text-muted truncate mt-0.5">
              {tr(
                'Construct, execute, and inspect live WMS, WFS/WFS-T, WCS, WMTS, and OGC API requests with zero external tools.',
                '交互构建、实时调试并重放 WMS / WFS / WFS-T / WCS / WMTS 与 OGC API 全协议请求与响应。',
              )}
            </p>
          </div>
        </div>

        {/* Modern Protocol Segmented Capsule */}
        <Tabs
          value={protocol}
          onValueChange={(v) => {
            setProtocol(v as ProtocolTab);
            setActivePresetId(null);
          }}
        >
          <TabsList
            variant="segmented"
            className="rounded-full bg-bg-panel p-1 border border-border-default/80 gap-0.5"
          >
            {PROTOCOL_ITEMS.map((item) => (
              <TabsTrigger
                key={item.value}
                variant="segmented"
                value={item.value}
                title={item.shortDesc}
                className="rounded-full px-3.5 py-1.5 text-xs font-medium data-[state=active]:bg-accent data-[state=active]:text-text-inverse data-[state=active]:border-transparent data-[state=active]:shadow-xs"
              >
                {item.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      </header>

      {/* Main Split Workspace: Left Parameter Builder Cards | Right Live Request & Response Preview */}
      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          primary="first"
          defaultSize={436}
          minSize={320}
          maxSize={640}
          first={
            <div className="flex h-full flex-col overflow-auto bg-bg-panel/65 p-4 space-y-3.5">
              {/* Quick Preset Templates Card */}
              <Card elevated className="p-3.5 space-y-2.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                    <Sparkles className="h-3.5 w-3.5 text-accent" />
                    <span>{tr('Quick Presets', '预设模板')}</span>
                  </div>
                  <Badge variant="outline" className="font-mono text-[10px]">
                    {protocol}
                  </Badge>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {presets.map((preset) => {
                    const isActive = activePresetId === preset.id;
                    return (
                      <button
                        key={preset.id}
                        type="button"
                        onClick={preset.apply}
                        className={cn(
                          'inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] font-medium transition-all cursor-pointer select-none',
                          isActive
                            ? 'border-accent/50 bg-accent-soft text-accent shadow-xs'
                            : 'border-border-subtle bg-bg-panel text-text-secondary hover:border-border-default hover:bg-bg-hover hover:text-text-primary',
                        )}
                      >
                        <span>{tr(preset.labelEn, preset.labelZh)}</span>
                        {preset.method === 'POST' && (
                          <span className="font-mono text-[9px] uppercase text-status-warn">POST</span>
                        )}
                      </button>
                    );
                  })}
                </div>
              </Card>

              {/* Target Scope & Catalog Context Card */}
              <Card elevated className="p-3.5 space-y-3">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                    <Layers className="h-3.5 w-3.5 text-accent" />
                    <span>{tr('Target Scope & Catalog Context', '服务作用域与目标图层')}</span>
                  </div>
                  <Badge variant="secondary" className="tabular-nums text-[10px]">
                    {layers.length} {tr('layers', '图层')}
                  </Badge>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                  <div className="space-y-1">
                    <label className="text-[11px] font-medium text-text-secondary">
                      {tr('Virtual Workspace', '工作区虚拟服务')}
                    </label>
                    <Select
                      size="sm"
                      value={workspaceScope}
                      onValueChange={setWorkspaceScope}
                      options={[
                        { value: '__global__', label: tr('Global (/geoserver/...)', '全局服务') },
                        ...workspaces.map((ws) => ({ value: ws.name, label: ws.name })),
                      ]}
                    />
                  </div>
                  <div className="space-y-1">
                    <label className="text-[11px] font-medium text-text-secondary">
                      {tr('Layer / Collection', '图层 / 集合名')}
                    </label>
                    <Input
                      inputSize="sm"
                      className="font-mono"
                      list="gs-demo-layers"
                      value={selectedLayer}
                      placeholder="workspace:layer"
                      onChange={(e) => setSelectedLayer(e.target.value)}
                    />
                    <datalist id="gs-demo-layers">
                      {layers.map((l) => (
                        <option key={l.id} value={l.qualified_name || l.name} />
                      ))}
                    </datalist>
                  </div>
                </div>

                {matchedLayer && (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border-subtle bg-bg-panel/80 px-2.5 py-1.5 text-[11px]">
                    <div className="flex items-center gap-1.5 min-w-0">
                      <Badge variant="default" className="text-[10px] py-0">
                        {matchedLayer.kind}
                      </Badge>
                      <span className="font-mono text-text-muted truncate">
                        {matchedLayer.declared_srs || 'EPSG:4326'}
                      </span>
                    </div>
                    {matchedLayer.latlon_bbox && (
                      <span className="font-mono text-[10px] text-text-subtle tabular-nums">
                        [{matchedLayer.latlon_bbox.min_x.toFixed(2)}, {matchedLayer.latlon_bbox.min_y.toFixed(2)},{' '}
                        {matchedLayer.latlon_bbox.max_x.toFixed(2)}, {matchedLayer.latlon_bbox.max_y.toFixed(2)}]
                      </span>
                    )}
                  </div>
                )}
              </Card>

              {/* Protocol-Specific Request Parameter Card */}
              <Card elevated className="p-3.5 space-y-3">
                <div className="flex items-center justify-between gap-2">
                  <div className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                    {protocol} {tr('Request Parameters', '请求参数')}
                  </div>
                  <Badge
                    variant={builtRequest.method === 'POST' ? 'warning' : 'success'}
                    className="font-mono text-[10px]"
                  >
                    {builtRequest.method}
                  </Badge>
                </div>

                {protocol === 'WMS' && (
                  <div className="space-y-2.5">
                    <div className="grid grid-cols-2 gap-2">
                      <div className="space-y-1">
                        <label className="text-[11px] font-medium text-text-secondary">REQUEST</label>
                        <Select
                          size="sm"
                          value={wmsOp}
                          onValueChange={(v) => setWmsOp(v as typeof wmsOp)}
                          options={[
                            { value: 'GetCapabilities', label: 'GetCapabilities' },
                            { value: 'GetMap', label: 'GetMap' },
                            { value: 'GetFeatureInfo', label: 'GetFeatureInfo' },
                            { value: 'GetLegendGraphic', label: 'GetLegendGraphic' },
                          ]}
                        />
                      </div>
                      <div className="space-y-1">
                        <label className="text-[11px] font-medium text-text-secondary">VERSION</label>
                        <Select
                          size="sm"
                          value={wmsVersion}
                          onValueChange={(v) => setWmsVersion(v as '1.3.0' | '1.1.1')}
                          options={[
                            { value: '1.3.0', label: '1.3.0' },
                            { value: '1.1.1', label: '1.1.1' },
                          ]}
                        />
                      </div>
                    </div>

                    {(wmsOp === 'GetMap' || wmsOp === 'GetFeatureInfo' || wmsOp === 'GetLegendGraphic') && (
                      <div className="space-y-1">
                        <label className="text-[11px] font-medium text-text-secondary">STYLES</label>
                        <Select
                          size="sm"
                          value={selectedStyle || '__default__'}
                          onValueChange={(v) => setSelectedStyle(v === '__default__' ? '' : v)}
                          options={[
                            { value: '__default__', label: tr('Default style', '默认样式') },
                            ...styles.map((s) => ({ value: s.name, label: s.name })),
                          ]}
                        />
                      </div>
                    )}

                    {(wmsOp === 'GetMap' || wmsOp === 'GetFeatureInfo') && (
                      <>
                        <div className="grid grid-cols-2 gap-2">
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">CRS / SRS</label>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={wmsCrs}
                              onChange={(e) => setWmsCrs(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">FORMAT</label>
                            <Select
                              size="sm"
                              value={wmsFormat}
                              onValueChange={setWmsFormat}
                              options={[
                                { value: 'image/png', label: 'image/png' },
                                { value: 'image/jpeg', label: 'image/jpeg' },
                                { value: 'image/webp', label: 'image/webp' },
                              ]}
                            />
                          </div>
                        </div>

                        <div className="space-y-1">
                          <div className="flex items-center justify-between">
                            <label className="text-[11px] font-medium text-text-secondary">BBOX</label>
                            <button
                              type="button"
                              onClick={() => fitSelectedLayerBbox('wms')}
                              className="inline-flex items-center gap-1 text-[10px] font-medium text-accent hover:text-accent-hover cursor-pointer"
                            >
                              <Crosshair className="h-3 w-3" />
                              <span>{tr('Fit layer', '匹配图层范围')}</span>
                            </button>
                          </div>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={wmsBbox}
                            onChange={(e) => setWmsBbox(e.target.value)}
                          />
                        </div>

                        <div className="grid grid-cols-2 gap-2">
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">WIDTH</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={wmsWidth}
                              onChange={(e) => setWmsWidth(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">HEIGHT</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={wmsHeight}
                              onChange={(e) => setWmsHeight(e.target.value)}
                            />
                          </div>
                        </div>

                        {wmsOp === 'GetFeatureInfo' && (
                          <div className="grid grid-cols-2 gap-2">
                            <div className="space-y-1">
                              <label className="text-[11px] font-medium text-text-secondary">I / X (px)</label>
                              <Input
                                inputSize="sm"
                                type="number"
                                className="font-mono tabular-nums"
                                value={wmsInfoX}
                                onChange={(e) => setWmsInfoX(e.target.value)}
                              />
                            </div>
                            <div className="space-y-1">
                              <label className="text-[11px] font-medium text-text-secondary">J / Y (px)</label>
                              <Input
                                inputSize="sm"
                                type="number"
                                className="font-mono tabular-nums"
                                value={wmsInfoY}
                                onChange={(e) => setWmsInfoY(e.target.value)}
                              />
                            </div>
                          </div>
                        )}

                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">CQL_FILTER</label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder={tr('Optional CQL2 filter', '可选 CQL2 过滤表达式')}
                            value={wmsCql}
                            onChange={(e) => setWmsCql(e.target.value)}
                          />
                        </div>
                      </>
                    )}
                  </div>
                )}

                {protocol === 'WFS' && (
                  <div className="space-y-2.5">
                    <div className="grid grid-cols-2 gap-2">
                      <div className="space-y-1">
                        <label className="text-[11px] font-medium text-text-secondary">REQUEST</label>
                        <Select
                          size="sm"
                          value={wfsOp}
                          onValueChange={(v) => setWfsOp(v as typeof wfsOp)}
                          options={[
                            { value: 'GetCapabilities', label: 'GetCapabilities' },
                            { value: 'DescribeFeatureType', label: 'DescribeFeatureType' },
                            { value: 'GetFeature', label: 'GetFeature' },
                            { value: 'Transaction', label: 'Transaction (WFS-T POST)' },
                          ]}
                        />
                      </div>
                      <div className="space-y-1">
                        <label className="text-[11px] font-medium text-text-secondary">VERSION</label>
                        <Select
                          size="sm"
                          value={wfsVersion}
                          onValueChange={(v) => setWfsVersion(v as '2.0.0' | '1.1.0')}
                          options={[
                            { value: '2.0.0', label: '2.0.0' },
                            { value: '1.1.0', label: '1.1.0' },
                          ]}
                        />
                      </div>
                    </div>

                    {wfsOp === 'GetFeature' && (
                      <>
                        <div className="grid grid-cols-2 gap-2">
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">count / maxFeatures</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={wfsCount}
                              onChange={(e) => setWfsCount(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">srsName</label>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={wfsSrs}
                              onChange={(e) => setWfsSrs(e.target.value)}
                            />
                          </div>
                        </div>
                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">outputFormat</label>
                          <Select
                            size="sm"
                            value={wfsFormat}
                            onValueChange={setWfsFormat}
                            options={[
                              { value: 'application/json', label: 'GeoJSON (application/json)' },
                              { value: 'application/gml+xml; version=3.2', label: 'GML 3.2' },
                              { value: 'text/csv', label: 'CSV' },
                            ]}
                          />
                        </div>
                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">CQL_FILTER</label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="e.g. population > 100000"
                            value={wfsCql}
                            onChange={(e) => setWfsCql(e.target.value)}
                          />
                        </div>
                      </>
                    )}

                    {wfsOp === 'Transaction' && (
                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <label className="text-[11px] font-medium text-text-secondary">
                            {tr('WFS-T XML Payload', 'WFS-T XML 事务报文')}
                          </label>
                          <button
                            type="button"
                            onClick={() =>
                              setWfsTxBody(
                                buildWfsTransactionInsertXml({
                                  typeName: effectiveLayer,
                                  properties: { name: 'New Station', population: 120000 },
                                  geometry: { type: 'Point', coordinates: [116.4, 39.9] },
                                }),
                              )
                            }
                            className="inline-flex items-center gap-1 text-[10px] font-medium text-accent hover:text-accent-hover cursor-pointer"
                          >
                            <RotateCcw className="h-3 w-3" />
                            <span>{tr('Sync Layer XML', '同步图层模板')}</span>
                          </button>
                        </div>
                        <div className="h-52 rounded-lg overflow-hidden gs-code-surface">
                          <Suspense fallback={null}>
                            <LazyMonacoCodeEditor
                              value={wfsTxBody}
                              language="xml"
                              height="100%"
                              className="border-0 rounded-none"
                              onChange={setWfsTxBody}
                            />
                          </Suspense>
                        </div>
                      </div>
                    )}
                  </div>
                )}

                {protocol === 'WCS' && (
                  <div className="space-y-2.5">
                    <div className="space-y-1">
                      <label className="text-[11px] font-medium text-text-secondary">REQUEST (WCS 2.0.1)</label>
                      <Select
                        size="sm"
                        value={wcsOp}
                        onValueChange={(v) => setWcsOp(v as typeof wcsOp)}
                        options={[
                          { value: 'GetCapabilities', label: 'GetCapabilities' },
                          { value: 'DescribeCoverage', label: 'DescribeCoverage' },
                          { value: 'GetCoverage', label: 'GetCoverage' },
                        ]}
                      />
                    </div>
                    {wcsOp === 'GetCoverage' && (
                      <>
                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">format</label>
                          <Select
                            size="sm"
                            value={wcsFormat}
                            onValueChange={setWcsFormat}
                            options={[
                              { value: 'image/tiff', label: 'GeoTIFF (image/tiff)' },
                              { value: 'image/png', label: 'PNG (image/png)' },
                            ]}
                          />
                        </div>
                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">
                            subset (Longitude / X)
                          </label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={wcsSubsetLon}
                            onChange={(e) => setWcsSubsetLon(e.target.value)}
                          />
                        </div>
                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">
                            subset (Latitude / Y)
                          </label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={wcsSubsetLat}
                            onChange={(e) => setWcsSubsetLat(e.target.value)}
                          />
                        </div>
                      </>
                    )}
                  </div>
                )}

                {protocol === 'WMTS' && (
                  <div className="space-y-2.5">
                    <div className="space-y-1">
                      <label className="text-[11px] font-medium text-text-secondary">
                        {tr('Tile Operation', '瓦片协议操作')}
                      </label>
                      <Select
                        size="sm"
                        value={wmtsOp}
                        onValueChange={(v) => setWmtsOp(v as typeof wmtsOp)}
                        options={[
                          { value: 'GetCapabilities', label: 'WMTS 1.0.0 GetCapabilities' },
                          { value: 'GetTile', label: 'WMTS 1.0.0 GetTile' },
                          { value: 'XYZ', label: 'XYZ Raster Tile (/tiles/{layer}/{z}/{x}/{y}.png)' },
                          { value: 'MVT', label: 'MVT Vector Tile (.pbf)' },
                        ]}
                      />
                    </div>
                    {wmtsOp !== 'GetCapabilities' && (
                      <>
                        {wmtsOp === 'GetTile' && (
                          <div className="grid grid-cols-2 gap-2">
                            <div className="space-y-1">
                              <label className="text-[11px] font-medium text-text-secondary">TileMatrixSet</label>
                              <Select
                                size="sm"
                                value={wmtsMatrixSet}
                                onValueChange={setWmtsMatrixSet}
                                options={[
                                  { value: 'EPSG:3857', label: 'EPSG:3857 (WebMercator)' },
                                  { value: 'EPSG:4326', label: 'EPSG:4326 (WGS84)' },
                                  { value: 'EPSG:4490', label: 'EPSG:4490 (CGCS2000)' },
                                ]}
                              />
                            </div>
                            <div className="space-y-1">
                              <label className="text-[11px] font-medium text-text-secondary">Format</label>
                              <Select
                                size="sm"
                                value={wmtsFormat}
                                onValueChange={setWmtsFormat}
                                options={[
                                  { value: 'image/png', label: 'image/png' },
                                  { value: 'image/webp', label: 'image/webp' },
                                  { value: 'application/vnd.mapbox-vector-tile', label: 'MVT (.pbf)' },
                                ]}
                              />
                            </div>
                          </div>
                        )}
                        <div className="grid grid-cols-3 gap-2">
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">Z (Zoom)</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={wmtsZ}
                              onChange={(e) => setWmtsZ(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">X (Col)</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={wmtsX}
                              onChange={(e) => setWmtsX(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">Y (Row)</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={wmtsY}
                              onChange={(e) => setWmtsY(e.target.value)}
                            />
                          </div>
                        </div>
                      </>
                    )}
                  </div>
                )}

                {protocol === 'OGCAPI' && (
                  <div className="space-y-2.5">
                    <div className="space-y-1">
                      <label className="text-[11px] font-medium text-text-secondary">OGC API Endpoint</label>
                      <Select
                        size="sm"
                        value={ogcApiEndpoint}
                        onValueChange={(v) => setOgcApiEndpoint(v as typeof ogcApiEndpoint)}
                        options={[
                          { value: 'features-landing', label: 'Features v1 — Landing Page' },
                          { value: 'features-collections', label: 'Features v1 — Collections' },
                          { value: 'features-items', label: 'Features v1 — Collection Items' },
                          { value: 'tiles-landing', label: 'Tiles v1 — Landing Page' },
                          { value: 'maps-landing', label: 'Maps v1 — Landing Page' },
                          { value: 'styles-list', label: 'Styles v1 — List Styles' },
                          { value: 'coverages-landing', label: 'Coverages v1 — Collections' },
                          { value: 'processes-list', label: 'Processes v1 — List Processes' },
                          { value: 'processes-execute', label: 'Processes v1 — Execute (POST)' },
                        ]}
                      />
                    </div>

                    {ogcApiEndpoint === 'features-items' && (
                      <>
                        <div className="grid grid-cols-2 gap-2">
                          <div className="space-y-1">
                            <label className="text-[11px] font-medium text-text-secondary">limit</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              className="font-mono tabular-nums"
                              value={ogcLimit}
                              onChange={(e) => setOgcLimit(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <div className="flex items-center justify-between">
                              <label className="text-[11px] font-medium text-text-secondary">bbox</label>
                              <button
                                type="button"
                                onClick={() => fitSelectedLayerBbox('ogc')}
                                className="inline-flex items-center gap-0.5 text-[10px] font-medium text-accent hover:text-accent-hover cursor-pointer"
                              >
                                <Crosshair className="h-2.5 w-2.5" />
                                <span>{tr('Fit', '匹配')}</span>
                              </button>
                            </div>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              placeholder="minx,miny,maxx,maxy"
                              value={ogcBbox}
                              onChange={(e) => setOgcBbox(e.target.value)}
                            />
                          </div>
                        </div>
                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">filter (CQL2-Text)</label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="e.g. name LIKE 'Bei%'"
                            value={ogcFilter}
                            onChange={(e) => setOgcFilter(e.target.value)}
                          />
                        </div>
                      </>
                    )}

                    {ogcApiEndpoint === 'processes-execute' && (
                      <>
                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">Process ID</label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={ogcProcessId}
                            onChange={(e) => setOgcProcessId(e.target.value)}
                          />
                        </div>
                        <div className="space-y-1">
                          <label className="text-[11px] font-medium text-text-secondary">
                            {tr('JSON Execution Inputs', 'JSON 执行请求体')}
                          </label>
                          <div className="h-44 rounded-lg overflow-hidden gs-code-surface">
                            <Suspense fallback={null}>
                              <LazyMonacoCodeEditor
                                value={ogcProcessBody}
                                language="json"
                                height="100%"
                                className="border-0 rounded-none"
                                onChange={setOgcProcessBody}
                              />
                            </Suspense>
                          </div>
                        </div>
                      </>
                    )}
                  </div>
                )}
              </Card>
            </div>
          }
          second={
            /* Right Pane: Live Request URL Bar + HTTP Status/Latency Badges + Response Viewer */
            <div className="flex h-full flex-col bg-bg-canvas overflow-hidden">
              {/* Live Request Preview Bar */}
              <div className="border-b border-border-subtle bg-bg-surface px-4 py-3 space-y-2 shrink-0">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge
                    variant={builtRequest.method === 'POST' ? 'warning' : 'success'}
                    className="font-mono font-semibold px-2.5 py-1 shrink-0"
                  >
                    {builtRequest.method}
                  </Badge>
                  <div className="gs-code-surface flex-1 min-w-[200px] rounded-lg px-3 py-1.5 overflow-hidden">
                    <code className="block truncate font-mono text-xs text-text-primary select-all">
                      {builtRequest.absoluteUrl}
                    </code>
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    <Button
                      size="sm"
                      variant="primary"
                      loading={sending}
                      leftIcon={<Play className="h-3.5 w-3.5" />}
                      onClick={() => void executeRequest()}
                    >
                      {tr('Send', '发送请求')}
                    </Button>
                    <Button
                      size="sm"
                      variant="outline"
                      leftIcon={<Copy className="h-3.5 w-3.5" />}
                      onClick={() => void copyText('OGC URL', builtRequest.absoluteUrl)}
                    >
                      {tr('Copy URL', '复制 URL')}
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      leftIcon={<Terminal className="h-3.5 w-3.5" />}
                      onClick={() => void copyText('cURL command', buildCurlSnippet())}
                    >
                      cURL
                    </Button>
                  </div>
                </div>

                {/* Live Request Summary & HTTP Status / Latency Telemetry Strip */}
                <div className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
                  <div className="flex flex-wrap items-center gap-1.5 text-text-muted font-mono min-w-0">
                    <Badge variant="default" className="text-[10px]">
                      {protocol}
                    </Badge>
                    <span className="truncate">
                      {wsParam ? `/geoserver/${wsParam}` : '/geoserver (global)'}
                    </span>
                    {builtRequest.contentType && (
                      <>
                        <span className="text-text-subtle">·</span>
                        <span>{builtRequest.contentType}</span>
                        <span className="text-text-subtle">·</span>
                        <span className="tabular-nums">{formatBytes(postBodyBytes)}</span>
                      </>
                    )}
                  </div>

                  {response && (
                    <div className="flex flex-wrap items-center gap-1.5 font-mono tabular-nums shrink-0">
                      <Badge variant={response.ok ? 'success' : 'destructive'}>
                        {response.ok ? (
                          <CheckCircle2 className="h-3 w-3" />
                        ) : (
                          <XCircle className="h-3 w-3" />
                        )}
                        <span>
                          {response.status} {response.statusText}
                        </span>
                      </Badge>
                      <Badge variant="info">
                        <Clock className="h-3 w-3" />
                        <span>{formatDurationMs(response.durationMs)}</span>
                      </Badge>
                      <Badge variant="secondary">{formatBytes(response.sizeBytes)}</Badge>
                    </div>
                  )}
                </div>
              </div>

              {/* Response Tabs + Content */}
              <Tabs
                value={responseTab}
                onValueChange={(v) => setResponseTab(v as typeof responseTab)}
                className="flex flex-1 flex-col overflow-hidden"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-panel/75 px-4 shrink-0">
                  <TabsList variant="underline" className="w-auto border-b-0 bg-transparent px-0">
                    <TabsTrigger variant="underline" value="body">
                      {tr('Response Body', '实时响应内容')}
                    </TabsTrigger>
                    <TabsTrigger variant="underline" value="headers">
                      {tr('Headers', '响应头')}
                      {response && (
                        <Badge variant="secondary" className="text-[10px] px-1.5 py-0">
                          {response.headers.length}
                        </Badge>
                      )}
                    </TabsTrigger>
                    <TabsTrigger variant="underline" value="qgis">
                      <BookOpen className="h-3.5 w-3.5" />
                      <span>{tr('QGIS Connection Guide', 'QGIS 连接指南')}</span>
                    </TabsTrigger>
                    <TabsTrigger variant="underline" value="history">
                      <History className="h-3.5 w-3.5" />
                      <span>
                        {tr('History', '历史记录')} ({history.length})
                      </span>
                    </TabsTrigger>
                  </TabsList>

                  {response && (
                    <div className="flex items-center gap-1.5 py-1.5">
                      {response.textBody !== undefined && (
                        <Button
                          size="xs"
                          variant="ghost"
                          leftIcon={<Copy className="h-3 w-3" />}
                          onClick={() => void copyText('Response Body', response.textBody ?? '')}
                        >
                          {tr('Copy Body', '复制响应')}
                        </Button>
                      )}
                      <Button
                        size="xs"
                        variant="outline"
                        leftIcon={<Download className="h-3 w-3" />}
                        onClick={() => void handleSaveResponse()}
                      >
                        {tr('Save', '保存')}
                      </Button>
                    </div>
                  )}
                </div>

                {/* Response Body Tab */}
                <TabsContent value="body" className="flex-1 overflow-hidden p-4 flex flex-col">
                  {!response ? (
                    <div className="flex flex-1 flex-col items-center justify-center rounded-xl border border-border-subtle gs-map-backdrop p-6">
                      <div className="gs-glass-hud max-w-md rounded-2xl p-6 text-center space-y-3">
                        <div className="mx-auto flex h-11 w-11 items-center justify-center rounded-xl border border-accent/30 bg-accent-soft text-accent">
                          <Play className="h-5 w-5" />
                        </div>
                        <div className="space-y-1">
                          <h2 className="text-sm font-semibold text-text-primary">
                            {tr('Ready to Execute OGC Request', '准备就绪，随时发起协议调试')}
                          </h2>
                          <p className="text-xs text-text-muted leading-relaxed">
                            {tr(
                              'Select a preset or customize parameters on the left, then click Send to inspect live WMS PNG renders, GeoJSON, GML/XML capabilities, GeoTIFF, or MVT payloads.',
                              '在左侧选择预设模板或调整协议参数，点击「发送请求」即可实时预览 WMS 地图图像、GeoJSON、XML 能力文档、GeoTIFF 或 MVT 响应。',
                            )}
                          </p>
                        </div>
                        <div className="pt-1">
                          <Button
                            size="sm"
                            variant="primary"
                            loading={sending}
                            leftIcon={<Play className="h-3.5 w-3.5" />}
                            onClick={() => void executeRequest()}
                          >
                            {tr('Execute Current Request', '立即发送当前请求')}
                          </Button>
                        </div>
                      </div>
                    </div>
                  ) : response.kind === 'image' && response.imageUrl ? (
                    <div
                      className={cn(
                        'relative flex flex-1 flex-col items-center justify-center rounded-xl border border-border-subtle p-6 overflow-auto',
                        imageBackdropMode === 'map' && 'gs-map-backdrop',
                        imageBackdropMode === 'surface' && 'bg-bg-surface',
                      )}
                      style={imageBackdropMode === 'checker' ? ADAPTIVE_CHECKERBOARD_STYLE : undefined}
                    >
                      {/* Floating Glass HUD Controls */}
                      <div className="gs-glass-hud absolute right-3 top-3 z-10 flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[11px]">
                        <span className="font-mono text-text-muted px-1">{response.contentType}</span>
                        <div className="h-3.5 w-px bg-border-default" />
                        {(['map', 'checker', 'surface'] as const).map((mode) => (
                          <button
                            key={mode}
                            type="button"
                            onClick={() => setImageBackdropMode(mode)}
                            className={cn(
                              'rounded-full px-2 py-0.5 text-[10px] font-medium transition-colors cursor-pointer',
                              imageBackdropMode === mode
                                ? 'bg-accent text-text-inverse'
                                : 'text-text-secondary hover:bg-bg-hover hover:text-text-primary',
                            )}
                          >
                            {mode === 'map'
                              ? tr('Map Grid', '经纬底图')
                              : mode === 'checker'
                                ? tr('Checker', '棋盘格')
                                : tr('Surface', '纯色面')}
                          </button>
                        ))}
                      </div>

                      <img
                        src={response.imageUrl}
                        alt="OGC Image Response"
                        className="max-h-full max-w-full rounded-lg border border-border-default shadow-md"
                      />
                    </div>
                  ) : response.kind === 'binary' ? (
                    <Card elevated className="p-5 space-y-4">
                      <div className="flex flex-wrap items-center justify-between gap-3">
                        <div className="space-y-0.5">
                          <div className="text-sm font-semibold text-text-primary">
                            {tr('Binary Geospatial Payload', '二进制空间数据响应')}
                          </div>
                          <div className="text-xs font-mono text-text-muted">
                            {response.contentType} · {formatBytes(response.sizeBytes)}
                          </div>
                        </div>
                        <Button
                          size="sm"
                          variant="primary"
                          leftIcon={<Download className="h-3.5 w-3.5" />}
                          onClick={() => void handleSaveResponse()}
                        >
                          {tr('Save Binary File', '保存二进制文件')}
                        </Button>
                      </div>
                      <div className="gs-code-surface rounded-lg p-3.5 text-xs text-text-secondary break-all leading-relaxed">
                        <div className="text-[10px] font-sans font-semibold text-text-muted uppercase tracking-wider mb-1.5">
                          {tr('First 64 Bytes (Hex Header)', '前 64 字节十六进制文件头')}
                        </div>
                        {response.hexPreview || '—'}
                      </div>
                    </Card>
                  ) : (
                    <div className="gs-code-surface flex flex-1 min-h-0 flex-col rounded-xl overflow-hidden">
                      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface/90 px-3.5 py-2 font-sans text-[11px]">
                        <div className="flex items-center gap-2 min-w-0">
                          <Badge variant="info" className="uppercase font-mono text-[10px]">
                            {response.kind}
                          </Badge>
                          <span className="font-mono text-text-muted truncate">{response.contentType}</span>
                        </div>
                        <span className="font-mono text-text-subtle tabular-nums">
                          {responseLineCount} {tr('lines', '行')} · {formatBytes(response.sizeBytes)}
                        </span>
                      </div>
                      <div className="flex-1 min-h-0">
                        <Suspense fallback={null}>
                          <LazyMonacoCodeEditor
                            value={response.textBody ?? ''}
                            language={
                              response.kind === 'json'
                                ? 'json'
                                : response.kind === 'xml'
                                  ? 'xml'
                                  : 'plaintext'
                            }
                            readOnly
                            height="100%"
                            className="border-0 rounded-none bg-transparent"
                          />
                        </Suspense>
                      </div>
                    </div>
                  )}
                </TabsContent>

                {/* Response Headers Tab */}
                <TabsContent value="headers" className="flex-1 overflow-auto p-4">
                  {!response ? (
                    <div className="py-12 text-center text-xs text-text-muted">
                      {tr('No response headers yet.', '暂无响应头信息。')}
                    </div>
                  ) : (
                    <Card elevated className="overflow-hidden">
                      <div className="grid grid-cols-[200px_1fr] border-b border-border-subtle bg-bg-panel/80 px-4 py-2 text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                        <span>{tr('Header Name', '响应头字段')}</span>
                        <span>{tr('Value', '值')}</span>
                      </div>
                      <div className="divide-y divide-border-subtle/70 font-mono text-xs">
                        {response.headers.map(([k, v]) => (
                          <div
                            key={k}
                            className="grid grid-cols-1 sm:grid-cols-[200px_1fr] items-start gap-2 px-4 py-2.5 transition-colors hover:bg-bg-hover/60"
                          >
                            <span className="font-semibold text-accent break-all">{k}</span>
                            <span className="text-text-secondary break-all select-all">{v}</span>
                          </div>
                        ))}
                      </div>
                    </Card>
                  )}
                </TabsContent>

                {/* QGIS Connection Instructions Tab */}
                <TabsContent value="qgis" className="flex-1 overflow-auto p-4 space-y-4">
                  <Card elevated className="p-4 space-y-2.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="text-xs font-semibold text-text-primary">
                        {tr('QGIS 3.x Quick Connection Instructions', 'QGIS 3.x 桌面客户端接入指南')}
                      </div>
                      <Badge variant="success" dot>
                        Zero-Token URL Safe
                      </Badge>
                    </div>
                    <ol className="list-decimal list-inside space-y-1.5 text-xs text-text-secondary leading-relaxed">
                      <li>
                        {tr(
                          'Open QGIS → Layer → Data Source Manager, then choose WMS/WMTS, WFS / OGC API Features, or Vector Tiles.',
                          '打开 QGIS → 图层 → 数据源管理器，选择 WMS/WMTS、WFS / OGC API Features 或矢量瓦片 (Vector Tiles)。',
                        )}
                      </li>
                      <li>
                        {tr(
                          'Click New Connection and paste one of the endpoint URLs below.',
                          '点击「新建连接」，粘贴下方对应协议的服务地址。',
                        )}
                      </li>
                      <li>
                        {tr(
                          'For authenticated servers, add a Basic or API Header configuration inside QGIS Authentication Manager (never append secrets to query strings).',
                          '若服务器已启用认证，请在 QGIS 认证管理器中配置 Header 或 Basic 凭据（切勿将密钥拼接到 URL 查询参数）。',
                        )}
                      </li>
                    </ol>
                  </Card>

                  <div className="space-y-2">
                    {[
                      { label: 'WMS / WMTS URL', url: qgisBundle.wms },
                      { label: 'WFS 2.0 URL', url: qgisBundle.wfs },
                      { label: 'OGC API Features URL', url: qgisBundle.ogcApiFeatures },
                      { label: 'WMTS Capabilities', url: qgisBundle.wmts },
                      { label: 'XYZ Raster Tile URL', url: qgisBundle.xyz },
                      { label: 'MVT Vector Tile URL', url: qgisBundle.mvt },
                    ].map((row) => (
                      <Card
                        key={row.label}
                        className="flex flex-wrap sm:flex-nowrap items-center gap-2.5 px-3.5 py-2.5"
                      >
                        <span className="w-40 shrink-0 text-xs font-medium text-text-secondary">
                          {row.label}
                        </span>
                        <code className="gs-code-surface flex-1 min-w-0 truncate rounded-md px-2.5 py-1 font-mono text-[11px] text-text-primary select-all">
                          {row.url}
                        </code>
                        <Button
                          size="xs"
                          variant="secondary"
                          leftIcon={<Copy className="h-3 w-3" />}
                          onClick={() => void copyText(row.label, row.url)}
                        >
                          {tr('Copy', '复制')}
                        </Button>
                      </Card>
                    ))}
                  </div>

                  <Card elevated className="p-4 space-y-2.5">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-xs font-semibold text-text-primary">
                        {tr('PyQGIS Console Snippet', 'PyQGIS 控制台一键加载脚本')}
                      </span>
                      <Button
                        size="xs"
                        variant="subtle"
                        leftIcon={<Copy className="h-3 w-3" />}
                        onClick={() => void copyText('PyQGIS Snippet', qgisBundle.qgisSnippet)}
                      >
                        {tr('Copy Python', '复制脚本')}
                      </Button>
                    </div>
                    <pre className="gs-code-surface overflow-auto rounded-lg p-3 font-mono text-[11px] text-text-secondary leading-relaxed select-all">
                      {qgisBundle.qgisSnippet}
                    </pre>
                  </Card>
                </TabsContent>

                {/* Request History Tab */}
                <TabsContent value="history" className="flex-1 overflow-auto p-4 space-y-2.5">
                  {history.length === 0 ? (
                    <div className="py-12 text-center text-xs text-text-muted">
                      {tr('No requests executed in this session yet.', '当前会话尚未执行任何测试请求。')}
                    </div>
                  ) : (
                    <>
                      <div className="flex items-center justify-between">
                        <span className="text-[11px] font-medium text-text-muted">
                          {tr('Recent requests (up to 15)', '最近执行的请求（保留 15 条）')}
                        </span>
                        <Button
                          size="xs"
                          variant="ghost"
                          leftIcon={<Trash2 className="h-3 w-3" />}
                          onClick={() => setHistory([])}
                        >
                          {tr('Clear History', '清空记录')}
                        </Button>
                      </div>
                      <div className="space-y-2">
                        {history.map((item) => (
                          <Card
                            key={item.id}
                            className="flex flex-wrap sm:flex-nowrap items-center justify-between gap-2.5 px-3.5 py-2.5 text-xs font-mono hover:border-border-default transition-colors"
                          >
                            <div className="flex items-center gap-2 min-w-0">
                              <Badge variant={item.status < 400 ? 'success' : 'destructive'}>
                                {item.status}
                              </Badge>
                              <Badge variant="outline">{item.protocol}</Badge>
                              <Badge variant={item.method === 'POST' ? 'warning' : 'secondary'}>
                                {item.method}
                              </Badge>
                              <span className="truncate text-text-primary">{item.url}</span>
                            </div>
                            <div className="flex items-center gap-2 shrink-0 tabular-nums">
                              <span className="text-[11px] text-text-subtle">
                                {formatRelativeTime(item.timestamp)}
                              </span>
                              <Badge variant="info" className="text-[10px]">
                                {formatDurationMs(item.durationMs)}
                              </Badge>
                              <Button
                                size="xs"
                                variant="subtle"
                                leftIcon={<Play className="h-3 w-3" />}
                                onClick={() =>
                                  void executeRequest({
                                    protocol: item.protocol,
                                    method: item.method,
                                    relativeUrl: item.url,
                                    contentType: item.contentType,
                                    body: item.body,
                                  })
                                }
                              >
                                {tr('Replay', '重放')}
                              </Button>
                            </div>
                          </Card>
                        ))}
                      </div>
                    </>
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
