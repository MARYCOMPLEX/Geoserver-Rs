/**
 * Shared helpers, bilingual translator, OGC URL builders, WFS-T payload builders,
 * geometry bbox extractor, CSV/GeoJSON exporters, and QGIS connection generators
 * for GeoServer-RS Studio pages.
 *
 * Clean-room implementation (Apache-2.0 OR MIT). 100% offline — zero external CDN URLs.
 */

import { useCallback } from 'react';
import { apiClient } from '@/api/client';
import type { BoundingBox, FeatureCollectionResponse, ServiceType } from '@/api/types';
import { translatePhrase } from '@/i18n/phraseEngine';
import { useWorkbenchStore, type LocaleCode } from '@/store/workbenchStore';

/* -------------------------------------------------------------------------- */
/* Multilingual Studio Text Helper (reacts live to 16-language LocaleSwitcher)*/
/* -------------------------------------------------------------------------- */

export function useStudioLocale(): LocaleCode {
  return useWorkbenchStore((s) => s.locale);
}

export function useStudioTr(): (en: string, zh: string) => string {
  const locale = useWorkbenchStore((s) => s.locale);
  const localeRevision = useWorkbenchStore((s) => s.localeRevision);
  return useCallback(
    (en: string, zh: string) => translatePhrase(locale, en, zh),
    [locale, localeRevision],
  );
}

/* -------------------------------------------------------------------------- */
/* Safe Dynamic Absolute URL Resolution (zero hardcoded http(s):// strings)   */
/* -------------------------------------------------------------------------- */

export function toAbsoluteUrl(urlOrPath: string): string {
  if (!urlOrPath) return '';
  if (/^[a-z]+:\/\//i.test(urlOrPath)) return urlOrPath;
  if (typeof window !== 'undefined' && window.location?.origin) {
    const normalized = urlOrPath.startsWith('/') ? urlOrPath : `/${urlOrPath}`;
    return `${window.location.origin}${normalized}`;
  }
  return urlOrPath;
}

/* -------------------------------------------------------------------------- */
/* Time & Format Helpers                                                      */
/* -------------------------------------------------------------------------- */

export function formatUptime(secs: number): string {
  if (!Number.isFinite(secs) || secs < 0) return '-';
  const days = Math.floor(secs / 86400);
  const hours = Math.floor((secs % 86400) / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  const rem = Math.floor(secs % 60);
  if (days > 0) return `${days}d ${hours}h ${mins}m`;
  if (hours > 0) return `${hours}h ${mins}m ${rem}s`;
  if (mins > 0) return `${mins}m ${rem}s`;
  return `${rem}s`;
}

export function formatRelativeTime(iso: string, locale?: LocaleCode): string {
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso;
  const resolvedLocale = locale ?? useWorkbenchStore.getState().locale;
  const deltaSec = Math.round((ts - Date.now()) / 1000);
  const absSec = Math.abs(deltaSec);

  if (typeof Intl !== 'undefined' && typeof Intl.RelativeTimeFormat === 'function') {
    try {
      const rtf = new Intl.RelativeTimeFormat(resolvedLocale, { numeric: 'auto' });
      if (absSec < 5) return rtf.format(0, 'second');
      if (absSec < 60) return rtf.format(deltaSec, 'second');
      const deltaMin = Math.round(deltaSec / 60);
      if (Math.abs(deltaMin) < 60) return rtf.format(deltaMin, 'minute');
      const deltaHr = Math.round(deltaSec / 3600);
      if (Math.abs(deltaHr) < 24) return rtf.format(deltaHr, 'hour');
      const deltaDays = Math.round(deltaSec / 86400);
      if (Math.abs(deltaDays) < 30) return rtf.format(deltaDays, 'day');
      const deltaMonths = Math.round(deltaSec / (86400 * 30));
      if (Math.abs(deltaMonths) < 12) return rtf.format(deltaMonths, 'month');
      const deltaYears = Math.round(deltaSec / (86400 * 365));
      return rtf.format(deltaYears, 'year');
    } catch {
      // Fall through to safe fallback below
    }
  }

  const diffSec = Math.max(0, Math.round((Date.now() - ts) / 1000));
  const isZh = resolvedLocale === 'zh-CN';
  if (diffSec < 5) return isZh ? '刚刚' : 'just now';
  if (diffSec < 60) return isZh ? `${diffSec} 秒前` : `${diffSec}s ago`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return isZh ? `${diffMin} 分钟前` : `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return isZh ? `${diffHr} 小时前` : `${diffHr}h ago`;
  const diffDays = Math.floor(diffHr / 24);
  return isZh ? `${diffDays} 天前` : `${diffDays}d ago`;
}

export function formatPct(ratio: number): string {
  if (!Number.isFinite(ratio)) return '0.0%';
  const pct = ratio <= 1 ? ratio * 100 : ratio;
  return `${Math.max(0, Math.min(100, pct)).toFixed(1)}%`;
}

/* -------------------------------------------------------------------------- */
/* Coordinate & Geometry BBox Utilities                                       */
/* -------------------------------------------------------------------------- */

export function lngLatToMercator(lng: number, lat: number): [number, number] {
  const clampedLat = Math.max(-85.05112878, Math.min(85.05112878, lat));
  const x = (lng * 20037508.34) / 180;
  const yRad = Math.log(Math.tan(((90 + clampedLat) * Math.PI) / 360)) / (Math.PI / 180);
  const y = (yRad * 20037508.34) / 180;
  return [x, y];
}

export function mercatorBboxFromLngLat(bbox: [number, number, number, number]): [number, number, number, number] {
  const [minX, minY] = lngLatToMercator(bbox[0], bbox[1]);
  const [maxX, maxY] = lngLatToMercator(bbox[2], bbox[3]);
  return [minX, minY, maxX, maxY];
}

export function normalizeBoundingBoxTuple(bbox?: BoundingBox): [number, number, number, number] | null {
  if (!bbox) return null;
  if (
    !Number.isFinite(bbox.min_x) ||
    !Number.isFinite(bbox.min_y) ||
    !Number.isFinite(bbox.max_x) ||
    !Number.isFinite(bbox.max_y)
  ) {
    return null;
  }
  return [bbox.min_x, bbox.min_y, bbox.max_x, bbox.max_y];
}

function walkCoords(coords: unknown, acc: [number, number, number, number]): void {
  if (!Array.isArray(coords) || coords.length === 0) return;
  if (typeof coords[0] === 'number' && typeof coords[1] === 'number') {
    const x = coords[0];
    const y = coords[1];
    if (x < acc[0]) acc[0] = x;
    if (y < acc[1]) acc[1] = y;
    if (x > acc[2]) acc[2] = x;
    if (y > acc[3]) acc[3] = y;
    return;
  }
  for (const item of coords) {
    walkCoords(item, acc);
  }
}

export function computeGeometryBbox(
  geometry: Record<string, unknown> | null | undefined,
): [number, number, number, number] | null {
  if (!geometry) return null;
  const acc: [number, number, number, number] = [Infinity, Infinity, -Infinity, -Infinity];
  if (geometry.type === 'GeometryCollection' && Array.isArray(geometry.geometries)) {
    for (const g of geometry.geometries) {
      if (g && typeof g === 'object') {
        const sub = computeGeometryBbox(g as Record<string, unknown>);
        if (sub) {
          acc[0] = Math.min(acc[0], sub[0]);
          acc[1] = Math.min(acc[1], sub[1]);
          acc[2] = Math.max(acc[2], sub[2]);
          acc[3] = Math.max(acc[3], sub[3]);
        }
      }
    }
  } else {
    walkCoords(geometry.coordinates, acc);
  }
  if (!Number.isFinite(acc[0])) return null;
  // Pad single point slightly so fitBounds works cleanly
  if (acc[0] === acc[2] && acc[1] === acc[3]) {
    return [acc[0] - 0.01, acc[1] - 0.01, acc[2] + 0.01, acc[3] + 0.01];
  }
  return acc;
}

/* -------------------------------------------------------------------------- */
/* OGC WMS GetFeatureInfo & WFS-T Helpers                                     */
/* -------------------------------------------------------------------------- */

export function buildWmsGetFeatureInfoUrl(params: {
  layers: string;
  queryLayers?: string;
  bbox: string;
  width: number;
  height: number;
  x: number;
  y: number;
  crs?: string;
  version?: '1.1.1' | '1.3.0';
  infoFormat?: string;
  featureCount?: number;
  workspace?: string;
  cqlFilter?: string;
}): string {
  const version = params.version ?? '1.3.0';
  const is130 = version === '1.3.0';
  const path = params.workspace
    ? `/geoserver/${encodeURIComponent(params.workspace)}/wms`
    : '/geoserver/wms';
  return apiClient.buildUrl(path, {
    SERVICE: 'WMS',
    VERSION: version,
    REQUEST: 'GetFeatureInfo',
    LAYERS: params.layers,
    QUERY_LAYERS: params.queryLayers ?? params.layers,
    STYLES: '',
    [is130 ? 'CRS' : 'SRS']: params.crs ?? 'EPSG:4326',
    BBOX: params.bbox,
    WIDTH: Math.max(1, Math.round(params.width)),
    HEIGHT: Math.max(1, Math.round(params.height)),
    [is130 ? 'I' : 'X']: Math.max(0, Math.round(params.x)),
    [is130 ? 'J' : 'Y']: Math.max(0, Math.round(params.y)),
    INFO_FORMAT: params.infoFormat ?? 'application/json',
    FEATURE_COUNT: params.featureCount ?? 10,
    CQL_FILTER: params.cqlFilter,
  });
}

function escapeXml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&apos;');
}

function geometryToGmlSnippet(geometry: Record<string, unknown> | null): string | null {
  if (!geometry || typeof geometry.type !== 'string') return null;
  const coords = geometry.coordinates;
  if (geometry.type === 'Point' && Array.isArray(coords) && coords.length >= 2) {
    return `<gml:Point srsName="EPSG:4326"><gml:pos>${Number(coords[0])} ${Number(coords[1])}</gml:pos></gml:Point>`;
  }
  if (geometry.type === 'LineString' && Array.isArray(coords)) {
    const posList = coords
      .filter((pt): pt is number[] => Array.isArray(pt) && pt.length >= 2)
      .map((pt) => `${Number(pt[0])} ${Number(pt[1])}`)
      .join(' ');
    return `<gml:LineString srsName="EPSG:4326"><gml:posList>${posList}</gml:posList></gml:LineString>`;
  }
  if (geometry.type === 'Polygon' && Array.isArray(coords) && Array.isArray(coords[0])) {
    const ring = (coords[0] as unknown[])
      .filter((pt): pt is number[] => Array.isArray(pt) && pt.length >= 2)
      .map((pt) => `${Number(pt[0])} ${Number(pt[1])}`)
      .join(' ');
    return `<gml:Polygon srsName="EPSG:4326"><gml:exterior><gml:LinearRing><gml:posList>${ring}</gml:posList></gml:LinearRing></gml:exterior></gml:Polygon>`;
  }
  return null;
}

/**
 * Clean-room WFS 2.0.0 Transaction XML builder using standard OGC namespaces only.
 */
export function buildWfsTransactionUpdateXml(opts: {
  typeName: string;
  featureId: string;
  properties: Record<string, unknown>;
  geometry?: Record<string, unknown> | null;
  geometryField?: string;
}): string {
  const propBlocks = Object.entries(opts.properties)
    .filter(([k]) => k !== '__fid')
    .map(([k, v]) => {
      const valueText = v === null || v === undefined ? '' : escapeXml(String(v));
      return [
        '    <wfs:Property>',
        `      <wfs:ValueReference>${escapeXml(k)}</wfs:ValueReference>`,
        `      <wfs:Value>${valueText}</wfs:Value>`,
        '    </wfs:Property>',
      ].join('\n');
    });

  const gml = geometryToGmlSnippet(opts.geometry ?? null);
  if (gml) {
    propBlocks.push(
      [
        '    <wfs:Property>',
        `      <wfs:ValueReference>${escapeXml(opts.geometryField ?? 'geom')}</wfs:ValueReference>`,
        `      <wfs:Value>${gml}</wfs:Value>`,
        '    </wfs:Property>',
      ].join('\n'),
    );
  }

  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<wfs:Transaction service="WFS" version="2.0.0"',
    '  xmlns:wfs="http://www.opengis.net/wfs/2.0"',
    '  xmlns:fes="http://www.opengis.net/fes/2.0"',
    '  xmlns:gml="http://www.opengis.net/gml/3.2">',
    `  <wfs:Update typeName="${escapeXml(opts.typeName)}">`,
    ...propBlocks,
    '    <fes:Filter>',
    `      <fes:ResourceId rid="${escapeXml(opts.featureId)}" />`,
    '    </fes:Filter>',
    '  </wfs:Update>',
    '</wfs:Transaction>',
  ].join('\n');
}

export function buildWfsTransactionInsertXml(opts: {
  typeName: string;
  properties: Record<string, unknown>;
  geometry?: Record<string, unknown> | null;
  geometryField?: string;
}): string {
  const localTag = opts.typeName.includes(':')
    ? (opts.typeName.split(':')[1] ?? opts.typeName)
    : opts.typeName;
  const fieldTags = Object.entries(opts.properties)
    .filter(([k]) => k !== '__fid')
    .map(([k, v]) => `      <${escapeXml(k)}>${escapeXml(v === null || v === undefined ? '' : String(v))}</${escapeXml(k)}>`);
  const gml = geometryToGmlSnippet(opts.geometry ?? null);
  if (gml) {
    const geomTag = escapeXml(opts.geometryField ?? 'geom');
    fieldTags.push(`      <${geomTag}>${gml}</${geomTag}>`);
  }
  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<wfs:Transaction service="WFS" version="2.0.0"',
    '  xmlns:wfs="http://www.opengis.net/wfs/2.0"',
    '  xmlns:gml="http://www.opengis.net/gml/3.2">',
    '  <wfs:Insert>',
    `    <${escapeXml(localTag)}>`,
    ...fieldTags,
    `    </${escapeXml(localTag)}>`,
    '  </wfs:Insert>',
    '</wfs:Transaction>',
  ].join('\n');
}

export function buildWfsTransactionDeleteXml(opts: { typeName: string; featureId: string }): string {
  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<wfs:Transaction service="WFS" version="2.0.0"',
    '  xmlns:wfs="http://www.opengis.net/wfs/2.0"',
    '  xmlns:fes="http://www.opengis.net/fes/2.0">',
    `  <wfs:Delete typeName="${escapeXml(opts.typeName)}">`,
    '    <fes:Filter>',
    `      <fes:ResourceId rid="${escapeXml(opts.featureId)}" />`,
    '    </fes:Filter>',
    '  </wfs:Delete>',
    '</wfs:Transaction>',
  ].join('\n');
}

/* -------------------------------------------------------------------------- */
/* CSV & GeoJSON Export Helpers                                               */
/* -------------------------------------------------------------------------- */

function escapeCsvCell(val: unknown): string {
  if (val === null || val === undefined) return '';
  const str = typeof val === 'object' ? JSON.stringify(val) : String(val);
  if (/[",\r\n]/.test(str)) {
    return `"${str.replace(/"/g, '""')}"`;
  }
  return str;
}

export function exportFeaturesToCsv(features: FeatureCollectionResponse['features']): string {
  if (features.length === 0) return 'fid\n';
  const keySet = new Set<string>();
  for (const f of features) {
    for (const k of Object.keys(f.properties ?? {})) {
      keySet.add(k);
    }
  }
  const keys = Array.from(keySet);
  const header = ['fid', ...keys].map(escapeCsvCell).join(',');
  const rows = features.map((f, idx) => {
    const cells = [f.id ?? idx + 1, ...keys.map((k) => f.properties?.[k])];
    return cells.map(escapeCsvCell).join(',');
  });
  return [header, ...rows].join('\r\n');
}

export function exportFeaturesToGeoJson(features: FeatureCollectionResponse['features']): string {
  return JSON.stringify(
    {
      type: 'FeatureCollection',
      features,
    },
    null,
    2,
  );
}

/* -------------------------------------------------------------------------- */
/* OGC Service URL & QGIS Connection Snippet Generators                       */
/* -------------------------------------------------------------------------- */

export interface ServiceEndpointBundle {
  wms: string;
  wmsGetCapabilities: string;
  wfs: string;
  wfsGetCapabilities: string;
  wcs: string;
  wmts: string;
  xyz: string;
  mvt: string;
  ogcApiFeatures: string;
  ogcApiTiles: string;
  qgisSnippet: string;
}

export function buildLayerServiceEndpoints(qualifiedLayer: string, workspace?: string): ServiceEndpointBundle {
  const ws = workspace ?? (qualifiedLayer.includes(':') ? qualifiedLayer.split(':')[0] : undefined);
  const wms = toAbsoluteUrl(apiClient.ogc.wmsBaseUrl(ws));
  const wfs = toAbsoluteUrl(apiClient.ogc.wfsBaseUrl(ws));
  const wcs = toAbsoluteUrl(apiClient.ogc.wcsBaseUrl(ws));
  const wmts = toAbsoluteUrl(apiClient.ogc.wmtsBaseUrl(ws));
  const xyz = toAbsoluteUrl(apiClient.ogc.xyzTileUrl(qualifiedLayer, 'png'));
  const mvt = toAbsoluteUrl(apiClient.ogc.mvtTileUrl(qualifiedLayer));
  const ogcApiFeatures = toAbsoluteUrl(apiClient.ogc.ogcApiFeaturesUrl(ws));
  const ogcApiTiles = toAbsoluteUrl(apiClient.ogc.ogcApiTilesUrl(ws));

  const wmsGetCapabilities = `${wms}?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities`;
  const wfsGetCapabilities = `${wfs}?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetCapabilities`;

  const qgisSnippet = [
    `# QGIS 3.x Connection Guide for "${qualifiedLayer}"`,
    `# 1) WMS/WMTS: Layer -> Add Layer -> Add WMS/WMTS Layer -> New`,
    `#    URL: ${wms}`,
    `# 2) WFS / OGC API Features: Layer -> Add Layer -> Add WFS Layer -> New`,
    `#    WFS URL: ${wfs}`,
    `#    OGC API URL: ${ogcApiFeatures}`,
    `# 3) Vector Tiles (MVT): Browser -> Vector Tiles -> New Generic Connection`,
    `#    URL: ${mvt}`,
    ``,
    `# PyQGIS Console Quick-Add Snippet:`,
    `from qgis.core import QgsRasterLayer, QgsProject`,
    `uri = f"crs=EPSG:3857&format=image/png&layers=${qualifiedLayer}&styles=&url=${wms}"`,
    `layer = QgsRasterLayer(uri, "${qualifiedLayer} (WMS)", "wms")`,
    `if layer.isValid(): QgsProject.instance().addMapLayer(layer)`,
  ].join('\n');

  return {
    wms,
    wmsGetCapabilities,
    wfs,
    wfsGetCapabilities,
    wcs,
    wmts,
    xyz,
    mvt,
    ogcApiFeatures,
    ogcApiTiles,
    qgisSnippet,
  };
}

export interface GlobalOgcEndpointDescriptor {
  serviceType: ServiceType;
  code: string;
  label: string;
  version: string;
  pathLabel: string;
  baseUrl: string;
  capabilitiesUrl: string;
  demoRoute: string;
}

export function buildGlobalOgcEndpoints(workspace?: string): GlobalOgcEndpointDescriptor[] {
  const wsPrefix = workspace ? `/geoserver/${encodeURIComponent(workspace)}` : '/geoserver';
  const wms = toAbsoluteUrl(apiClient.ogc.wmsBaseUrl(workspace));
  const wfs = toAbsoluteUrl(apiClient.ogc.wfsBaseUrl(workspace));
  const wcs = toAbsoluteUrl(apiClient.ogc.wcsBaseUrl(workspace));
  const wmts = toAbsoluteUrl(apiClient.ogc.wmtsBaseUrl(workspace));
  const ogcApi = toAbsoluteUrl(apiClient.ogc.ogcApiFeaturesUrl(workspace));

  return [
    {
      serviceType: 'WMS',
      code: 'WMS',
      label: 'Web Map Service',
      version: '1.3.0 / 1.1.1',
      pathLabel: `${wsPrefix}/wms`,
      baseUrl: wms,
      capabilitiesUrl: `${wms}?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities`,
      demoRoute: '/demo?service=WMS',
    },
    {
      serviceType: 'WFS',
      code: 'WFS',
      label: 'Web Feature Service',
      version: '2.0.0 / 1.1.0',
      pathLabel: `${wsPrefix}/wfs`,
      baseUrl: wfs,
      capabilitiesUrl: `${wfs}?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetCapabilities`,
      demoRoute: '/demo?service=WFS',
    },
    {
      serviceType: 'WCS',
      code: 'WCS',
      label: 'Web Coverage Service',
      version: '2.0.1',
      pathLabel: `${wsPrefix}/wcs`,
      baseUrl: wcs,
      capabilitiesUrl: `${wcs}?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCapabilities`,
      demoRoute: '/demo?service=WCS',
    },
    {
      serviceType: 'WMTS',
      code: 'WMTS',
      label: 'Web Map Tile Service',
      version: '1.0.0 / XYZ',
      pathLabel: `${wsPrefix}/gwc/service/wmts`,
      baseUrl: wmts,
      capabilitiesUrl: `${wmts}?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetCapabilities`,
      demoRoute: '/demo?service=WMTS',
    },
    {
      serviceType: 'OGCAPI',
      code: 'OGC API',
      label: 'OGC API Features & Tiles',
      version: 'v1 JSON / MVT',
      pathLabel: `${wsPrefix}/ogc/features/v1`,
      baseUrl: ogcApi,
      capabilitiesUrl: ogcApi,
      demoRoute: '/demo?service=OGCAPI',
    },
  ];
}

export function getProtocolQps(
  protocolQps: Record<string, number> | undefined,
  serviceType: ServiceType,
): number | null {
  if (!protocolQps) return null;
  const target = serviceType.toLowerCase();
  let sum = 0;
  let matched = false;
  for (const [key, val] of Object.entries(protocolQps)) {
    const norm = key.toLowerCase().replace(/[\s_-]+/g, '');
    if (
      norm === target ||
      (target === 'ogcapi' && (norm === 'ogcapi' || norm === 'ogcapifeatures' || norm === 'ogcapitiles'))
    ) {
      sum += val;
      matched = true;
    }
  }
  return matched ? sum : null;
}
