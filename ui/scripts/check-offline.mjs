#!/usr/bin/env node
/**
 * GeoServer-RS Build-Time Offline & Air-Gap Scanner (Spec §2.2 #11, UI-18, OFF-11)
 *
 * Scans `ui/dist/` and FAILS (exit code 1) if:
 *  1. Any HTML/CSS file embeds external http(s):// script, stylesheet, font, image, or @import URLs.
 *  2. Any JS/CSS/HTML/JSON bundle references known external CDN, webfont, or public basemap/tile hosts.
 *  3. Any application bundle embeds disallowed external http(s):// runtime URLs (excluding standard
 *     non-fetched XML namespaces, RFC 2606 example placeholders, and audited vendor doc/comment URIs).
 *  4. Required locally bundled MapLibre GL & Monaco Editor workers are missing from `ui/dist/assets/`.
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DIST_DIR = path.resolve(__dirname, '..', 'dist');

const SCAN_EXTENSIONS = new Set(['.html', '.css', '.js', '.mjs', '.json', '.svg']);

const FORBIDDEN_CDN_HOSTS = [
  'cdn.jsdelivr.net',
  'unpkg.com',
  'cdnjs.cloudflare.com',
  'fonts.googleapis.com',
  'fonts.gstatic.com',
  'ajax.googleapis.com',
  'esm.sh',
  'cdn.skypack.dev',
  'cdn.tailwindcss.com',
  'demotiles.maplibre.org',
  'fonts.openmaptiles.org',
  'tile.openstreetmap.org',
  'api.mapbox.com',
  'tiles.mapbox.com',
  'cdn.bootcdn.net',
  'lib.baomitu.com',
  'code.jquery.com',
  'stackpath.bootstrapcdn.com',
  'maxcdn.bootstrapcdn.com',
];

/**
 * Standard non-network XML/OGC/JSON-Schema namespace URIs that are pure identifier
 * strings in DOM/SVG/SLD/Schema specs and never trigger HTTP requests.
 */
const ALLOWED_NAMESPACE_PREFIXES = [
  'http://www.w3.org/2000/svg',
  'http://www.w3.org/1999/xlink',
  'http://www.w3.org/1999/xhtml',
  'http://www.w3.org/XML/1998/namespace',
  'http://www.w3.org/2000/xmlns/',
  'http://www.opengis.net/',
  'https://www.opengis.net/',
  'https://json-schema.org/',
  'http://json-schema.org/',
  'https://gis.internal.example',
];

/**
 * Vendor chunks (monaco-editor / maplibre-gl / react / tanstack) may embed inert
 * documentation links in error messages or JSDoc-derived schema descriptions.
 * We still strictly forbid ALL CDN/font/tile hosts and HTML/CSS external references
 * across every file including vendor chunks!
 */
function isVendorJsChunk(relPath) {
  const base = path.basename(relPath);
  return (
    base.startsWith('vendor-') ||
    base.includes('.worker-') ||
    base.startsWith('maplibre-gl-csp-worker')
  );
}

function walkFiles(dir) {
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkFiles(full));
    } else if (SCAN_EXTENSIONS.has(path.extname(entry.name).toLowerCase())) {
      results.push(full);
    }
  }
  return results;
}

function isAllowedNamespace(url) {
  return ALLOWED_NAMESPACE_PREFIXES.some((prefix) => url.startsWith(prefix));
}

function main() {
  if (!fs.existsSync(DIST_DIR)) {
    console.error(`[check-offline] FAIL: Build output directory not found: ${DIST_DIR}`);
    process.exit(1);
  }

  const files = walkFiles(DIST_DIR);
  if (files.length === 0) {
    console.error(`[check-offline] FAIL: No files found inside ${DIST_DIR}`);
    process.exit(1);
  }

  const violations = [];
  const urlPattern = /https?:\/\/[^\s"'`)<>\\]+/gi;
  const htmlExternalTagPattern =
    /<(?:script|link|img|iframe|source|audio|video)\b[^>]*(?:src|href)\s*=\s*["']https?:\/\/[^"']+["']/gi;
  const cssExternalUrlPattern =
    /(?:@import\s+(?:url\(\s*)?["']?https?:\/\/[^"')]+|url\(\s*["']?https?:\/\/[^"')]+)/gi;

  for (const file of files) {
    const rel = path.relative(DIST_DIR, file).replace(/\\/g, '/');
    const ext = path.extname(file).toLowerCase();
    const content = fs.readFileSync(file, 'utf8');

    // 1. Strict HTML external resource tag check
    if (ext === '.html') {
      for (const match of content.matchAll(htmlExternalTagPattern)) {
        violations.push({
          file: rel,
          rule: 'HTML_EXTERNAL_RESOURCE',
          snippet: match[0].slice(0, 140),
        });
      }
    }

    // 2. Strict CSS external url() / @import check
    if (ext === '.css' || ext === '.html') {
      for (const match of content.matchAll(cssExternalUrlPattern)) {
        violations.push({
          file: rel,
          rule: 'CSS_EXTERNAL_URL',
          snippet: match[0].slice(0, 140),
        });
      }
    }

    // 3. Scan all http(s):// URLs (strip inert CSS license header comments before bare-URL check)
    const scanText =
      ext === '.css' ? content.replace(/\/\*![\s\S]*?\*\//g, '') : content;
    const seenInFile = new Set();
    for (const match of scanText.matchAll(urlPattern)) {
      const rawUrl = match[0];
      if (seenInFile.has(rawUrl)) continue;
      seenInFile.add(rawUrl);

      if (isAllowedNamespace(rawUrl)) continue;

      const lower = rawUrl.toLowerCase();
      const matchedCdn = FORBIDDEN_CDN_HOSTS.find((host) => lower.includes(host));
      if (matchedCdn) {
        violations.push({
          file: rel,
          rule: `FORBIDDEN_CDN_HOST(${matchedCdn})`,
          snippet: rawUrl.slice(0, 140),
        });
        continue;
      }

      // For HTML, CSS, SVG, and our own non-vendor JS bundles: ZERO external URLs allowed
      if (!isVendorJsChunk(rel)) {
        violations.push({
          file: rel,
          rule: 'EXTERNAL_URL_IN_APP_BUNDLE',
          snippet: rawUrl.slice(0, 140),
        });
      }
    }
  }

  // 4. Verify required local WebWorkers are bundled inside dist/assets/
  const assetsDir = path.join(DIST_DIR, 'assets');
  const assetNames = fs.existsSync(assetsDir) ? fs.readdirSync(assetsDir) : [];
  const requiredWorkers = [
    { label: 'MapLibre CSP Worker', test: (n) => n.includes('maplibre-gl-csp-worker') && n.endsWith('.js') },
    { label: 'Monaco Editor Worker', test: (n) => n.includes('editor.worker') && n.endsWith('.js') },
    { label: 'Monaco JSON Worker', test: (n) => n.includes('json.worker') && n.endsWith('.js') },
    { label: 'Monaco HTML/XML Worker', test: (n) => n.includes('html.worker') && n.endsWith('.js') },
  ];

  const foundWorkers = [];
  for (const req of requiredWorkers) {
    const hit = assetNames.find(req.test);
    if (!hit) {
      violations.push({
        file: 'assets/',
        rule: 'MISSING_LOCAL_WORKER',
        snippet: `Expected locally bundled ${req.label} inside ui/dist/assets/`,
      });
    } else {
      foundWorkers.push(`${req.label} (${hit})`);
    }
  }

  if (violations.length > 0) {
    console.error(
      `[check-offline] FAIL: Detected ${violations.length} offline/air-gap violation(s):`,
    );
    for (const v of violations) {
      console.error(`  - [${v.rule}] ${v.file}: ${v.snippet}`);
    }
    process.exit(1);
  }

  console.log(
    `[check-offline] PASS: Scanned ${files.length} files in ui/dist/ — 0 external CDN/runtime URLs detected.`,
  );
  console.log(`[check-offline] Verified local bundled workers:`);
  for (const w of foundWorkers) {
    console.log(`  - ${w}`);
  }
}

main();
