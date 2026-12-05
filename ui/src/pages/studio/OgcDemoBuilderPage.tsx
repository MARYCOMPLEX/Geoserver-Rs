import React, { Suspense, useEffect, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  BookOpen,
  CheckCircle2,
  Clock,
  Copy,
  Download,
  FileCode2,
  History,
  Play,
  Terminal,
  XCircle,
} from 'lucide-react';
import { apiClient, queryKeys } from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Input,
  Select,
  SplitPane,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  formatBytes,
  formatDurationMs,
} from '@/components/ui';
import {
  buildLayerServiceEndpoints,
  buildWfsTransactionInsertXml,
  toAbsoluteUrl,
  useStudioTr,
} from './studioUtils';

const LazyMonacoCodeEditor = React.lazy(() =>
  import('@/components/editor/MonacoCodeEditor').then((m) => ({ default: m.MonacoCodeEditor })),
);

type ProtocolTab = 'WMS' | 'WFS' | 'WCS' | 'WMTS' | 'OGCAPI';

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

  useEffect(() => {
    if (!selectedLayer && layers[0]) {
      setSelectedLayer(layers[0].qualified_name || layers[0].name);
      if (layers[0].latlon_bbox) {
        const b = layers[0].latlon_bbox;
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

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
      {/* Header & Protocol Selector */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-4 py-2 shrink-0">
        <div className="flex items-center gap-2">
          <FileCode2 className="h-4 w-4 text-accent" />
          <h1 className="text-sm font-semibold text-text-primary">
            {tr('OGC Demo & Request Builder', 'OGC 协议演示与请求构建器')}
          </h1>
        </div>

        <Tabs value={protocol} onValueChange={(v) => setProtocol(v as ProtocolTab)}>
          <TabsList variant="segmented">
            <TabsTrigger variant="segmented" value="WMS">WMS</TabsTrigger>
            <TabsTrigger variant="segmented" value="WFS">WFS</TabsTrigger>
            <TabsTrigger variant="segmented" value="WCS">WCS</TabsTrigger>
            <TabsTrigger variant="segmented" value="WMTS">WMTS / Tiles</TabsTrigger>
            <TabsTrigger variant="segmented" value="OGCAPI">OGC API</TabsTrigger>
          </TabsList>
        </Tabs>
      </div>

      {/* Live Request URL Bar */}
      <div className="flex flex-wrap items-center gap-2 border-b border-border-subtle bg-bg-panel px-4 py-2 shrink-0">
        <Badge
          variant={builtRequest.method === 'POST' ? 'warning' : 'success'}
          className="font-mono shrink-0"
        >
          {builtRequest.method}
        </Badge>
        <code className="flex-1 min-w-[200px] truncate rounded border border-border-default bg-bg-input px-2.5 py-1.5 font-mono text-xs text-text-primary select-all">
          {builtRequest.absoluteUrl}
        </code>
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
            variant="ghost"
            leftIcon={<Terminal className="h-3.5 w-3.5" />}
            onClick={() => void copyText('cURL command', buildCurlSnippet())}
          >
            cURL
          </Button>
        </div>
      </div>

      {/* SplitPane: Left Parameters Builder | Right Live Response & QGIS Guide */}
      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="horizontal"
          primary="first"
          defaultSize={420}
          minSize={300}
          maxSize={640}
          first={
            <div className="flex h-full flex-col overflow-auto bg-bg-panel p-3.5 space-y-3.5">
              {/* Shared Virtual Service & Catalog Pickers */}
              <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-2.5">
                <div className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                  {tr('Target Scope & Catalog Context', '服务作用域与目标图层')}
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                  <div className="space-y-1">
                    <label className="text-[11px] text-text-muted">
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
                    <label className="text-[11px] text-text-muted">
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
              </div>

              {/* Protocol-Specific Parameter Forms */}
              <div className="rounded-md border border-border-subtle bg-bg-surface p-3 space-y-3">
                <div className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                  {protocol} {tr('Request Parameters', '请求参数')}
                </div>

                {protocol === 'WMS' && (
                  <div className="space-y-2.5">
                    <div className="grid grid-cols-2 gap-2">
                      <div className="space-y-1">
                        <label className="text-[11px] text-text-muted">REQUEST</label>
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
                        <label className="text-[11px] text-text-muted">VERSION</label>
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
                        <label className="text-[11px] text-text-muted">STYLES</label>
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
                            <label className="text-[11px] text-text-muted">CRS / SRS</label>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={wmsCrs}
                              onChange={(e) => setWmsCrs(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">FORMAT</label>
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
                          <label className="text-[11px] text-text-muted">BBOX</label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={wmsBbox}
                            onChange={(e) => setWmsBbox(e.target.value)}
                          />
                        </div>

                        <div className="grid grid-cols-2 gap-2">
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">WIDTH</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              value={wmsWidth}
                              onChange={(e) => setWmsWidth(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">HEIGHT</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              value={wmsHeight}
                              onChange={(e) => setWmsHeight(e.target.value)}
                            />
                          </div>
                        </div>

                        {wmsOp === 'GetFeatureInfo' && (
                          <div className="grid grid-cols-2 gap-2">
                            <div className="space-y-1">
                              <label className="text-[11px] text-text-muted">I / X (px)</label>
                              <Input
                                inputSize="sm"
                                type="number"
                                value={wmsInfoX}
                                onChange={(e) => setWmsInfoX(e.target.value)}
                              />
                            </div>
                            <div className="space-y-1">
                              <label className="text-[11px] text-text-muted">J / Y (px)</label>
                              <Input
                                inputSize="sm"
                                type="number"
                                value={wmsInfoY}
                                onChange={(e) => setWmsInfoY(e.target.value)}
                              />
                            </div>
                          </div>
                        )}

                        <div className="space-y-1">
                          <label className="text-[11px] text-text-muted">CQL_FILTER</label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            placeholder="Optional CQL2 filter"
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
                        <label className="text-[11px] text-text-muted">REQUEST</label>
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
                        <label className="text-[11px] text-text-muted">VERSION</label>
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
                            <label className="text-[11px] text-text-muted">count / maxFeatures</label>
                            <Input
                              inputSize="sm"
                              type="number"
                              value={wfsCount}
                              onChange={(e) => setWfsCount(e.target.value)}
                            />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">srsName</label>
                            <Input
                              inputSize="sm"
                              className="font-mono"
                              value={wfsSrs}
                              onChange={(e) => setWfsSrs(e.target.value)}
                            />
                          </div>
                        </div>
                        <div className="space-y-1">
                          <label className="text-[11px] text-text-muted">outputFormat</label>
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
                          <label className="text-[11px] text-text-muted">CQL_FILTER</label>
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
                        <label className="text-[11px] text-text-muted">WFS-T XML Payload</label>
                        <div className="h-52">
                          <Suspense fallback={null}>
                            <LazyMonacoCodeEditor
                              value={wfsTxBody}
                              language="xml"
                              height="100%"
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
                      <label className="text-[11px] text-text-muted">REQUEST (WCS 2.0.1)</label>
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
                          <label className="text-[11px] text-text-muted">format</label>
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
                          <label className="text-[11px] text-text-muted">subset (Longitude / X)</label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={wcsSubsetLon}
                            onChange={(e) => setWcsSubsetLon(e.target.value)}
                          />
                        </div>
                        <div className="space-y-1">
                          <label className="text-[11px] text-text-muted">subset (Latitude / Y)</label>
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
                      <label className="text-[11px] text-text-muted">Tile Operation</label>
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
                              <label className="text-[11px] text-text-muted">TileMatrixSet</label>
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
                              <label className="text-[11px] text-text-muted">Format</label>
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
                            <label className="text-[11px] text-text-muted">Z (Zoom)</label>
                            <Input inputSize="sm" type="number" value={wmtsZ} onChange={(e) => setWmtsZ(e.target.value)} />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">X (Col)</label>
                            <Input inputSize="sm" type="number" value={wmtsX} onChange={(e) => setWmtsX(e.target.value)} />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">Y (Row)</label>
                            <Input inputSize="sm" type="number" value={wmtsY} onChange={(e) => setWmtsY(e.target.value)} />
                          </div>
                        </div>
                      </>
                    )}
                  </div>
                )}

                {protocol === 'OGCAPI' && (
                  <div className="space-y-2.5">
                    <div className="space-y-1">
                      <label className="text-[11px] text-text-muted">OGC API Endpoint</label>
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
                            <label className="text-[11px] text-text-muted">limit</label>
                            <Input inputSize="sm" type="number" value={ogcLimit} onChange={(e) => setOgcLimit(e.target.value)} />
                          </div>
                          <div className="space-y-1">
                            <label className="text-[11px] text-text-muted">bbox</label>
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
                          <label className="text-[11px] text-text-muted">filter (CQL2-Text)</label>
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
                          <label className="text-[11px] text-text-muted">Process ID</label>
                          <Input
                            inputSize="sm"
                            className="font-mono"
                            value={ogcProcessId}
                            onChange={(e) => setOgcProcessId(e.target.value)}
                          />
                        </div>
                        <div className="h-44">
                          <Suspense fallback={null}>
                            <LazyMonacoCodeEditor
                              value={ogcProcessBody}
                              language="json"
                              height="100%"
                              onChange={setOgcProcessBody}
                            />
                          </Suspense>
                        </div>
                      </>
                    )}
                  </div>
                )}
              </div>
            </div>
          }
          second={
            /* Right Pane: Live Response Viewer + Headers + QGIS Connection Guide + History */
            <div className="flex h-full flex-col bg-bg-canvas overflow-hidden">
              <Tabs
                value={responseTab}
                onValueChange={(v) => setResponseTab(v as typeof responseTab)}
                className="flex h-full flex-col overflow-hidden"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-3">
                  <TabsList className="border-b-0 bg-transparent px-0">
                    <TabsTrigger value="body">
                      {tr('Response Body', '实时响应内容')}
                    </TabsTrigger>
                    <TabsTrigger value="headers">
                      {tr('Headers', '响应头')}
                      {response && <Badge variant="secondary">{response.headers.length}</Badge>}
                    </TabsTrigger>
                    <TabsTrigger value="qgis">
                      <BookOpen className="h-3.5 w-3.5" />
                      <span>{tr('QGIS Connection Guide', 'QGIS 连接指南')}</span>
                    </TabsTrigger>
                    <TabsTrigger value="history">
                      <History className="h-3.5 w-3.5" />
                      <span>{tr('History', '历史记录')} ({history.length})</span>
                    </TabsTrigger>
                  </TabsList>

                  {response && (
                    <div className="flex items-center gap-2 py-1 text-[11px] font-mono tabular-nums">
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
                      <span className="inline-flex items-center gap-1 text-text-muted">
                        <Clock className="h-3 w-3" />
                        {formatDurationMs(response.durationMs)}
                      </span>
                      <span className="text-text-muted">{formatBytes(response.sizeBytes)}</span>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        title={tr('Download response', '下载响应文件')}
                        onClick={() => void handleSaveResponse()}
                      >
                        <Download className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  )}
                </div>

                {/* Response Body Tab */}
                <TabsContent value="body" className="flex-1 overflow-hidden p-3 flex flex-col">
                  {!response ? (
                    <div className="flex flex-1 flex-col items-center justify-center text-center text-xs text-text-muted gap-2">
                      <Play className="h-7 w-7 opacity-40" />
                      <p>
                        {tr(
                          'Configure parameters on the left and click Send to inspect live OGC XML, GeoJSON, PNG, GeoTIFF, or MVT responses.',
                          '在左侧选择协议与参数后点击「发送请求」，即可实时查看 XML、GeoJSON、WMS 渲染图像、GeoTIFF 或 MVT 响应。',
                        )}
                      </p>
                    </div>
                  ) : response.kind === 'image' && response.imageUrl ? (
                    <div className="flex flex-1 flex-col items-center justify-center rounded-lg border border-border-subtle bg-[radial-gradient(#334155_1px,transparent_1px)] [background-size:14px_14px] p-4 overflow-auto">
                      <img
                        src={response.imageUrl}
                        alt="OGC Image Response"
                        className="max-h-full max-w-full rounded border border-border-default shadow-lg"
                      />
                    </div>
                  ) : response.kind === 'binary' ? (
                    <div className="rounded-lg border border-border-subtle bg-bg-surface p-4 space-y-3">
                      <div className="flex items-center justify-between">
                        <div>
                          <div className="text-xs font-semibold text-text-primary">
                            {tr('Binary Geospatial Payload', '二进制空间数据响应')}
                          </div>
                          <div className="text-[11px] font-mono text-text-muted">
                            {response.contentType} · {formatBytes(response.sizeBytes)}
                          </div>
                        </div>
                        <Button
                          size="xs"
                          variant="primary"
                          leftIcon={<Download className="h-3 w-3" />}
                          onClick={() => void handleSaveResponse()}
                        >
                          {tr('Save Binary File', '保存二进制文件')}
                        </Button>
                      </div>
                      <div className="rounded border border-border-subtle bg-bg-input p-3 font-mono text-[11px] text-text-secondary break-all">
                        <div className="text-[10px] text-text-muted uppercase mb-1">
                          First 64 Bytes (Hex Header)
                        </div>
                        {response.hexPreview || '—'}
                      </div>
                    </div>
                  ) : (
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
                        />
                      </Suspense>
                    </div>
                  )}
                </TabsContent>

                {/* Response Headers Tab */}
                <TabsContent value="headers" className="flex-1 overflow-auto p-3">
                  {!response ? (
                    <div className="py-10 text-center text-xs text-text-muted">
                      {tr('No response headers yet.', '暂无响应头信息。')}
                    </div>
                  ) : (
                    <div className="rounded-lg border border-border-subtle bg-bg-surface divide-y divide-border-subtle/70 font-mono text-xs">
                      {response.headers.map(([k, v]) => (
                        <div key={k} className="flex items-start gap-3 px-3 py-2">
                          <span className="w-48 shrink-0 font-semibold text-accent">{k}</span>
                          <span className="text-text-secondary break-all">{v}</span>
                        </div>
                      ))}
                    </div>
                  )}
                </TabsContent>

                {/* QGIS Connection Instructions Tab */}
                <TabsContent value="qgis" className="flex-1 overflow-auto p-4 space-y-4">
                  <div className="rounded-lg border border-border-subtle bg-bg-surface p-3.5 space-y-2">
                    <div className="flex items-center justify-between gap-2">
                      <div className="text-xs font-semibold text-text-primary">
                        {tr('QGIS 3.x Quick Connection Instructions', 'QGIS 3.x 桌面客户端接入指南')}
                      </div>
                      <Badge variant="outline">Zero-Token URL Safe</Badge>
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
                  </div>

                  <div className="space-y-2">
                    {[
                      { label: 'WMS / WMTS URL', url: qgisBundle.wms },
                      { label: 'WFS 2.0 URL', url: qgisBundle.wfs },
                      { label: 'OGC API Features URL', url: qgisBundle.ogcApiFeatures },
                      { label: 'WMTS Capabilities', url: qgisBundle.wmts },
                      { label: 'XYZ Raster Tile URL', url: qgisBundle.xyz },
                      { label: 'MVT Vector Tile URL', url: qgisBundle.mvt },
                    ].map((row) => (
                      <div
                        key={row.label}
                        className="flex items-center gap-2 rounded border border-border-subtle bg-bg-surface px-3 py-2"
                      >
                        <span className="w-36 shrink-0 text-xs font-medium text-text-secondary">
                          {row.label}
                        </span>
                        <code className="flex-1 truncate font-mono text-[11px] text-text-primary">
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
                      </div>
                    ))}
                  </div>

                  <div className="rounded-lg border border-border-subtle bg-bg-surface p-3 space-y-2">
                    <div className="flex items-center justify-between">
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
                    <pre className="overflow-auto rounded border border-border-subtle bg-bg-input p-2.5 font-mono text-[11px] text-text-secondary leading-relaxed">
                      {qgisBundle.qgisSnippet}
                    </pre>
                  </div>
                </TabsContent>

                {/* Request History Tab */}
                <TabsContent value="history" className="flex-1 overflow-auto p-3 space-y-1.5">
                  {history.length === 0 ? (
                    <div className="py-10 text-center text-xs text-text-muted">
                      {tr('No requests executed in this session yet.', '当前会话尚未执行任何测试请求。')}
                    </div>
                  ) : (
                    history.map((item) => (
                      <div
                        key={item.id}
                        className="flex items-center justify-between gap-2 rounded border border-border-subtle bg-bg-surface px-3 py-2 text-xs font-mono"
                      >
                        <div className="flex items-center gap-2 min-w-0">
                          <Badge variant={item.status < 400 ? 'success' : 'destructive'}>
                            {item.status}
                          </Badge>
                          <Badge variant="outline">{item.protocol}</Badge>
                          <span className="text-text-secondary shrink-0">{item.method}</span>
                          <span className="truncate text-text-primary">{item.url}</span>
                        </div>
                        <div className="flex items-center gap-2 shrink-0 tabular-nums">
                          <span className="text-[11px] text-text-muted">
                            {formatDurationMs(item.durationMs)}
                          </span>
                          <Button
                            size="xs"
                            variant="ghost"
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
                      </div>
                    ))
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
