/**
 * GeoServer-RS Clean-Room Tile Throughput & Singleflight Stampede Benchmark (k6)
 *
 * License: Apache-2.0 OR MIT (Clean-Room Decision D-11 / PERF-02 / TILE-08)
 *
 * Measures:
 *   1. Warm L1 tile throughput (QPS) & P50/P95/P99 latency for PNG + MVT `.pbf`
 *   2. L1 cache hit rate (`X-Cache` / `X-GS-Cache` / `X-Tile-Cache`) & ETag 304
 *   3. Singleflight thundering-herd coalescing ratio (50 concurrent VUs hitting
 *      one uncached metatile simultaneously -> ideally 1 backend render)
 *   4. Mixed WMTS 1.0.0 KVP + XYZ + OGC API Tiles traffic
 *
 * Usage:
 *   k6 run benches/bench_tiles.js
 *   k6 run -e GS_BASE_URL=http://127.0.0.1:8080 -e GS_LAYER=e2e:provinces benches/bench_tiles.js
 */

import http from 'k6/http';
import { check } from 'k6';
import { Counter, Rate, Trend } from 'k6/metrics';

const BASE_URL = (__ENV.GS_BASE_URL || 'http://127.0.0.1:8080').replace(/\/+$/, '');
const LAYER = __ENV.GS_LAYER || 'e2e:provinces';
const WARM_VUS = parseInt(__ENV.GS_VUS || '32', 10);
const WARM_DURATION = __ENV.GS_DURATION || '20s';
const STAMPEDE_VUS = parseInt(__ENV.GS_STAMPEDE_VUS || '50', 10);
const SUMMARY_OUT = __ENV.GS_SUMMARY_OUT || '';

// Custom telemetry metrics
const tilePngLatency = new Trend('gs_tile_png_latency_ms', true);
const tileMvtLatency = new Trend('gs_tile_mvt_latency_ms', true);
const stampedeLatency = new Trend('gs_singleflight_stampede_ms', true);
const l1HitRate = new Rate('gs_tile_l1_hit_rate');
const etag304Rate = new Rate('gs_tile_etag_304_rate');
const stampedeTotal = new Counter('gs_stampede_requests_total');
const stampedeMisses = new Counter('gs_stampede_render_misses');

// Deterministic slippy tile coordinates over Central/Eastern China (EPSG:3857)
const WARM_TILES = [
  { z: 4, x: 13, y: 6 },
  { z: 4, x: 12, y: 6 },
  { z: 5, x: 26, y: 12 },
  { z: 5, x: 26, y: 13 },
  { z: 5, x: 25, y: 12 },
  { z: 5, x: 25, y: 13 },
];

// Cold tile chosen via run-unique timestamp salt within zoom 8 over China (x=204..216, y=96..108)
const COLD_Z = parseInt(__ENV.GS_COLD_Z || '8', 10);
const COLD_X = parseInt(__ENV.GS_COLD_X || String(204 + (Math.floor(Date.now() / 1000) % 12)), 10);
const COLD_Y = parseInt(__ENV.GS_COLD_Y || String(96 + (Math.floor(Date.now() / 1000) % 12)), 10);

export const options = {
  scenarios: {
    singleflight_stampede: {
      executor: 'per-vu-iterations',
      exec: 'singleflightStampede',
      vus: STAMPEDE_VUS,
      iterations: 1,
      startTime: '0s',
      maxDuration: '30s',
    },
    warm_l1_tiles: {
      executor: 'constant-vus',
      exec: 'warmL1Tiles',
      vus: WARM_VUS,
      duration: WARM_DURATION,
      startTime: '3s',
    },
    mixed_wmts_ogcapi_tiles: {
      executor: 'constant-vus',
      exec: 'mixedProtocols',
      vus: Math.max(4, Math.floor(WARM_VUS / 4)),
      duration: WARM_DURATION,
      startTime: '3s',
    },
  },
  thresholds: {
    http_req_failed: ['rate<0.01'],
    gs_tile_png_latency_ms: ['p(99)<100'],
    gs_tile_mvt_latency_ms: ['p(99)<120'],
    gs_tile_l1_hit_rate: ['rate>0.80'],
  },
};

function readCacheHeader(headers) {
  for (const key of Object.keys(headers)) {
    const lk = key.toLowerCase();
    if (lk === 'x-cache' || lk === 'x-gs-cache' || lk === 'x-tile-cache' || lk === 'x-cache-status') {
      return String(headers[key] || '').toUpperCase();
    }
  }
  return '';
}

function extractRenderMetric(metricsBody) {
  let total = 0;
  const lines = String(metricsBody || '').split('\n');
  for (const line of lines) {
    if (line.startsWith('#') || !line.trim()) continue;
    if (/tile.*(?:render|miss).*_total\b/i.test(line)) {
      const parts = line.trim().split(/\s+/);
      const val = parseFloat(parts[parts.length - 1]);
      if (!Number.isNaN(val)) {
        total += val;
      }
    }
  }
  return total;
}

export function setup() {
  // Pre-warm L1 tile set so warm_l1_tiles measures steady-state cache throughput
  let sampleEtag = '';
  for (const t of WARM_TILES) {
    const pngRes = http.get(`${BASE_URL}/geoserver/tiles/${encodeURIComponent(LAYER)}/${t.z}/${t.x}/${t.y}.png`);
    if (!sampleEtag && pngRes.headers && pngRes.headers.ETag) {
      sampleEtag = String(pngRes.headers.ETag);
    }
    http.get(`${BASE_URL}/geoserver/tiles/${encodeURIComponent(LAYER)}/${t.z}/${t.x}/${t.y}.pbf`);
  }
  const metricsBefore = http.get(`${BASE_URL}/metrics`);
  return {
    sampleEtag,
    coldTile: { z: COLD_Z, x: COLD_X, y: COLD_Y },
    rendersBefore: metricsBefore.status === 200 ? extractRenderMetric(metricsBefore.body) : null,
  };
}

export function singleflightStampede(data) {
  const ct = data.coldTile;
  const url = `${BASE_URL}/geoserver/tiles/${encodeURIComponent(LAYER)}/${ct.z}/${ct.x}/${ct.y}.png`;
  const res = http.get(url, { tags: { scenario: 'singleflight_stampede' } });

  stampedeTotal.add(1);
  stampedeLatency.add(res.timings.duration);

  const cacheHdr = readCacheHeader(res.headers || {});
  if (cacheHdr.includes('MISS') || cacheHdr.includes('RENDER')) {
    stampedeMisses.add(1);
  }

  check(res, {
    'stampede status 200': (r) => r.status === 200,
    'stampede non-empty png': (r) => r.body && r.body.length > 64,
  });
}

export function warmL1Tiles(data) {
  const tile = WARM_TILES[(__VU + __ITER) % WARM_TILES.length];
  const isMvt = (__ITER % 3) === 0;
  const ext = isMvt ? 'pbf' : 'png';
  const url = `${BASE_URL}/geoserver/tiles/${encodeURIComponent(LAYER)}/${tile.z}/${tile.x}/${tile.y}.${ext}`;

  const res = http.get(url, { tags: { tile_format: ext } });
  const cacheHdr = readCacheHeader(res.headers || {});
  l1HitRate.add(cacheHdr.includes('HIT') || cacheHdr.includes('L1'));

  if (isMvt) {
    tileMvtLatency.add(res.timings.duration);
  } else {
    tilePngLatency.add(res.timings.duration);
  }

  check(res, {
    'warm tile status 200': (r) => r.status === 200,
    'warm tile non-empty': (r) => r.body && r.body.length > 0,
  });

  // Periodic conditional ETag validation probe
  if (data.sampleEtag && (__ITER % 20) === 0) {
    const cond = http.get(
      `${BASE_URL}/geoserver/tiles/${encodeURIComponent(LAYER)}/${WARM_TILES[0].z}/${WARM_TILES[0].x}/${WARM_TILES[0].y}.png`,
      { headers: { 'If-None-Match': data.sampleEtag }, tags: { tile_format: 'etag304' } },
    );
    etag304Rate.add(cond.status === 304);
  }
}

export function mixedProtocols() {
  const tile = WARM_TILES[(__VU + __ITER) % WARM_TILES.length];
  let res;
  if ((__ITER % 2) === 0) {
    res = http.get(
      `${BASE_URL}/geoserver/gwc/service/wmts?SERVICE=WMTS&VERSION=1.0.0&REQUEST=GetTile` +
        `&LAYER=${encodeURIComponent(LAYER)}&STYLE=&TILEMATRIXSET=WebMercatorQuad` +
        `&TILEMATRIX=${tile.z}&TILEROW=${tile.y}&TILECOL=${tile.x}&FORMAT=image/png`,
      { tags: { protocol: 'wmts' } },
    );
  } else {
    res = http.get(
      `${BASE_URL}/geoserver/ogc/tiles/v1/collections/${encodeURIComponent(LAYER)}/tiles/WebMercatorQuad/${tile.z}/${tile.y}/${tile.x}`,
      { tags: { protocol: 'ogcapi_tiles' } },
    );
  }
  check(res, {
    'mixed protocol status 200': (r) => r.status === 200,
  });
}

export function handleSummary(data) {
  const reqs = data.metrics.http_reqs ? data.metrics.http_reqs.values.count : 0;
  const qps = data.metrics.http_reqs ? data.metrics.http_reqs.values.rate : 0;
  const p99Png = data.metrics.gs_tile_png_latency_ms ? data.metrics.gs_tile_png_latency_ms.values['p(99)'] : 0;
  const p99Mvt = data.metrics.gs_tile_mvt_latency_ms ? data.metrics.gs_tile_mvt_latency_ms.values['p(99)'] : 0;
  const stampTotal = data.metrics.gs_stampede_requests_total ? data.metrics.gs_stampede_requests_total.values.count : 0;
  const stampMiss = data.metrics.gs_stampede_render_misses ? data.metrics.gs_stampede_render_misses.values.count : 1;
  const coalescingRatio = stampTotal > 0 ? stampTotal / Math.max(1, stampMiss) : 1.0;

  const summaryObj = {
    benchmark: 'geoserver-rs-tiles',
    base_url: BASE_URL,
    layer: LAYER,
    total_requests: reqs,
    tile_qps: Number(qps.toFixed(2)),
    png_p99_ms: Number(p99Png.toFixed(2)),
    mvt_p99_ms: Number(p99Mvt.toFixed(2)),
    l1_hit_rate: data.metrics.gs_tile_l1_hit_rate ? Number(data.metrics.gs_tile_l1_hit_rate.values.rate.toFixed(4)) : 0,
    singleflight_stampede_vus: stampTotal,
    singleflight_render_misses: stampMiss,
    singleflight_coalescing_ratio: Number(coalescingRatio.toFixed(2)),
  };

  const outputs = {
    stdout:
      `\n=== GeoServer-RS Tile Benchmark Summary ===\n` +
      `  Tile QPS                     : ${summaryObj.tile_qps} req/s (${summaryObj.total_requests} total)\n` +
      `  PNG Tile P99                 : ${summaryObj.png_p99_ms} ms\n` +
      `  MVT Tile P99                 : ${summaryObj.mvt_p99_ms} ms\n` +
      `  L1 Cache Hit Rate            : ${(summaryObj.l1_hit_rate * 100).toFixed(1)}%\n` +
      `  Singleflight Coalescing Ratio: ${summaryObj.singleflight_coalescing_ratio}x ` +
      `(${summaryObj.singleflight_stampede_vus} VUs -> ${summaryObj.singleflight_render_misses} render miss)\n`,
  };
  if (SUMMARY_OUT) {
    outputs[SUMMARY_OUT] = JSON.stringify(summaryObj, null, 2);
  }
  return outputs;
}
