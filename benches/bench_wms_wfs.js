/**
 * GeoServer-RS Clean-Room WMS / WFS / WCS / Disconnect-Cancel Benchmark (k6)
 *
 * License: Apache-2.0 OR MIT (Clean-Room Decision D-11 / PERF-02 / QA-15 / B7)
 *
 * Measures:
 *   1. WMS 1.3.0 GetMap (PNG & adaptive jpeg-png) + GetFeatureInfo throughput & P99
 *   2. WFS 2.0.0 streaming GetFeature (GeoJSON, GML, CQL_FILTER) & OGC API Features
 *   3. WCS 2.0.1 GetCoverage GeoTIFF subsetting
 *   4. Rapid client-disconnect cancellation resilience (`DropGuard` + `CancellationToken`)
 *
 * Usage:
 *   k6 run benches/bench_wms_wfs.js
 *   k6 run -e GS_BASE_URL=http://127.0.0.1:8080 benches/bench_wms_wfs.js
 */

import http from 'k6/http';
import { check } from 'k6';
import { Trend } from 'k6/metrics';

const BASE_URL = (__ENV.GS_BASE_URL || 'http://127.0.0.1:8080').replace(/\/+$/, '');
const VECTOR_LAYER = __ENV.GS_VECTOR_LAYER || 'e2e:provinces';
const POINT_LAYER = __ENV.GS_POINT_LAYER || 'e2e:cities';
const RASTER_LAYER = __ENV.GS_RASTER_LAYER || 'e2e:sample_dem';
const DURATION = __ENV.GS_DURATION || '20s';
const SUMMARY_OUT = __ENV.GS_SUMMARY_OUT || '';

const wmsLatency = new Trend('gs_wms_getmap_ms', true);
const gfiLatency = new Trend('gs_wms_gfi_ms', true);
const wfsLatency = new Trend('gs_wfs_getfeature_ms', true);
const wcsLatency = new Trend('gs_wcs_getcoverage_ms', true);

// WMS 1.3.0 EPSG:4326 bounding boxes (LatMin,LonMin,LatMax,LonMax) across China
const WMS_BBOXES = [
  '18,73,54,136',
  '28,108,42,124',
  '30,110,38,118',
  '22,102,35,120',
  '31,113,41,123',
];

export const options = {
  scenarios: {
    wms_getmap: {
      executor: 'constant-vus',
      exec: 'wmsWorkload',
      vus: parseInt(__ENV.GS_WMS_VUS || '12', 10),
      duration: DURATION,
    },
    wfs_getfeature: {
      executor: 'constant-vus',
      exec: 'wfsWorkload',
      vus: parseInt(__ENV.GS_WFS_VUS || '12', 10),
      duration: DURATION,
    },
    wcs_getcoverage: {
      executor: 'constant-vus',
      exec: 'wcsWorkload',
      vus: parseInt(__ENV.GS_WCS_VUS || '4', 10),
      duration: DURATION,
    },
    client_disconnect_cancel: {
      executor: 'constant-arrival-rate',
      exec: 'disconnectProbe',
      rate: 5,
      timeUnit: '1s',
      duration: DURATION,
      preAllocatedVUs: 4,
      maxVUs: 8,
    },
  },
  thresholds: {
    'http_req_failed{scenario:wms_getmap}': ['rate<0.01'],
    'http_req_failed{scenario:wfs_getfeature}': ['rate<0.01'],
    'http_req_failed{scenario:wcs_getcoverage}': ['rate<0.01'],
    gs_wms_getmap_ms: ['p(99)<500'],
    gs_wfs_getfeature_ms: ['p(99)<250'],
    gs_wcs_getcoverage_ms: ['p(99)<500'],
  },
};

export function wmsWorkload() {
  const bbox = WMS_BBOXES[(__VU + __ITER) % WMS_BBOXES.length];
  const fmt = (__ITER % 4) === 0 ? 'image/vnd.jpeg-png' : 'image/png';
  const url =
    `${BASE_URL}/geoserver/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap` +
    `&LAYERS=${encodeURIComponent(VECTOR_LAYER)},${encodeURIComponent(POINT_LAYER)}` +
    `&STYLES=&CRS=EPSG:4326&BBOX=${bbox}&WIDTH=256&HEIGHT=256&FORMAT=${encodeURIComponent(fmt)}&TRANSPARENT=true`;

  const res = http.get(url, { tags: { scenario: 'wms_getmap', format: fmt } });
  wmsLatency.add(res.timings.duration);
  check(res, {
    'WMS GetMap 200': (r) => r.status === 200,
    'WMS GetMap non-empty': (r) => r.body && r.body.length > 100,
  });

  if ((__ITER % 5) === 0) {
    const gfiUrl =
      `${BASE_URL}/geoserver/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetFeatureInfo` +
      `&LAYERS=${encodeURIComponent(VECTOR_LAYER)}&QUERY_LAYERS=${encodeURIComponent(VECTOR_LAYER)}` +
      `&STYLES=&CRS=EPSG:4326&BBOX=31,110,37,116&WIDTH=256&HEIGHT=256&I=128&J=128&INFO_FORMAT=application/json`;
    const gfiRes = http.get(gfiUrl, { tags: { scenario: 'wms_getmap', op: 'gfi' } });
    gfiLatency.add(gfiRes.timings.duration);
    check(gfiRes, { 'WMS GFI 200': (r) => r.status === 200 });
  }
}

export function wfsWorkload() {
  const mode = __ITER % 3;
  let url;
  if (mode === 0) {
    url =
      `${BASE_URL}/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature` +
      `&TYPENAMES=${encodeURIComponent(POINT_LAYER)}&OUTPUTFORMAT=application/json` +
      `&CQL_FILTER=${encodeURIComponent("access_tier = 'public'")}`;
  } else if (mode === 1) {
    url =
      `${BASE_URL}/geoserver/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature` +
      `&TYPENAMES=${encodeURIComponent(VECTOR_LAYER)}&COUNT=10`;
  } else {
    url = `${BASE_URL}/geoserver/ogc/features/v1/collections/${encodeURIComponent(POINT_LAYER)}/items?limit=10&f=json`;
  }

  const res = http.get(url, { tags: { scenario: 'wfs_getfeature' } });
  wfsLatency.add(res.timings.duration);
  check(res, {
    'WFS/OAF 200': (r) => r.status === 200,
    'WFS/OAF body non-empty': (r) => r.body && r.body.length > 32,
  });
}

export function wcsWorkload() {
  const url =
    `${BASE_URL}/geoserver/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCoverage` +
    `&COVERAGEID=${encodeURIComponent(RASTER_LAYER)}&FORMAT=image/tiff` +
    `&SUBSET=Long(111,116)&SUBSET=Lat(32,37)`;
  const res = http.get(url, { tags: { scenario: 'wcs_getcoverage' } });
  wcsLatency.add(res.timings.duration);
  check(res, {
    'WCS GetCoverage 200': (r) => r.status === 200,
    'WCS GeoTIFF non-empty': (r) => r.body && r.body.length > 64,
  });
}

export function disconnectProbe() {
  // Intentionally tiny client timeout to drop TCP mid-render and exercise B7 cancellation
  const url =
    `${BASE_URL}/geoserver/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap` +
    `&LAYERS=${encodeURIComponent(VECTOR_LAYER)}&STYLES=&CRS=EPSG:4326` +
    `&BBOX=18,73,54,136&WIDTH=1024&HEIGHT=1024&FORMAT=image/png`;
  http.get(url, { timeout: '15ms', tags: { scenario: 'client_disconnect_cancel' } });
}

export function handleSummary(data) {
  const summaryObj = {
    benchmark: 'geoserver-rs-wms-wfs-wcs',
    base_url: BASE_URL,
    total_requests: data.metrics.http_reqs ? data.metrics.http_reqs.values.count : 0,
    overall_qps: data.metrics.http_reqs ? Number(data.metrics.http_reqs.values.rate.toFixed(2)) : 0,
    wms_getmap_p50_ms: data.metrics.gs_wms_getmap_ms ? Number(data.metrics.gs_wms_getmap_ms.values['p(50)'].toFixed(2)) : 0,
    wms_getmap_p99_ms: data.metrics.gs_wms_getmap_ms ? Number(data.metrics.gs_wms_getmap_ms.values['p(99)'].toFixed(2)) : 0,
    wms_gfi_p99_ms: data.metrics.gs_wms_gfi_ms ? Number(data.metrics.gs_wms_gfi_ms.values['p(99)'].toFixed(2)) : 0,
    wfs_getfeature_p50_ms: data.metrics.gs_wfs_getfeature_ms ? Number(data.metrics.gs_wfs_getfeature_ms.values['p(50)'].toFixed(2)) : 0,
    wfs_getfeature_p99_ms: data.metrics.gs_wfs_getfeature_ms ? Number(data.metrics.gs_wfs_getfeature_ms.values['p(99)'].toFixed(2)) : 0,
    wcs_getcoverage_p99_ms: data.metrics.gs_wcs_getcoverage_ms ? Number(data.metrics.gs_wcs_getcoverage_ms.values['p(99)'].toFixed(2)) : 0,
  };

  const outputs = {
    stdout:
      `\n=== GeoServer-RS WMS / WFS / WCS Benchmark Summary ===\n` +
      `  Overall QPS         : ${summaryObj.overall_qps} req/s (${summaryObj.total_requests} total)\n` +
      `  WMS GetMap P50 / P99: ${summaryObj.wms_getmap_p50_ms} / ${summaryObj.wms_getmap_p99_ms} ms\n` +
      `  WMS GFI P99         : ${summaryObj.wms_gfi_p99_ms} ms\n` +
      `  WFS GetFeature P99  : ${summaryObj.wfs_getfeature_p99_ms} ms\n` +
      `  WCS GetCoverage P99 : ${summaryObj.wcs_getcoverage_p99_ms} ms\n`,
  };
  if (SUMMARY_OUT) {
    outputs[SUMMARY_OUT] = JSON.stringify(summaryObj, null, 2);
  }
  return outputs;
}
