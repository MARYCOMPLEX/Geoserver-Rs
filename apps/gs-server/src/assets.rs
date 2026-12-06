//! Embedded offline Web UI (`rust-embed` on `../../ui/dist`), offline cartographic assets
//! (`/assets/basemap/...`, `/fonts/{fontstack}/{range}.pbf`, `/sprites/...`, `/schemas/...`),
//! data-dir override resolution (`OFF-01`..`OFF-12`), and embedded offline CRS registry.

use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use geo_types::{Coord, Geometry};
use gs_crs::{AxisOrder, CoordTransform, CrsDefinition, CrsRef, CrsRegistry, CrsUnit};
use gs_kernel::{validate_safe_relative_path, BBox2D, GsError, GsResult};
#[cfg(gs_has_assets)]
use serde::Deserialize;
use serde_json::json;
#[cfg(gs_has_assets)]
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(any(gs_has_ui_dist, gs_has_assets))]
use rust_embed::RustEmbed;

#[cfg(gs_has_ui_dist)]
#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct EmbeddedUiDist;

#[cfg(gs_has_assets)]
#[derive(RustEmbed)]
#[folder = "../../assets/basemap"]
struct EmbeddedBasemapAssets;

#[cfg(gs_has_assets)]
#[derive(RustEmbed)]
#[folder = "../../assets/icons"]
struct EmbeddedIconAssets;

#[cfg(gs_has_assets)]
#[derive(RustEmbed)]
#[folder = "../../assets/fonts"]
struct EmbeddedFontAssets;

#[cfg(gs_has_assets)]
#[derive(RustEmbed)]
#[folder = "../../assets/crs"]
struct EmbeddedCrsAssets;

/// Returns `true` if `ui/dist` was detected and embedded at compile time.
#[must_use]
pub const fn has_embedded_ui() -> bool {
    cfg!(gs_has_ui_dist)
}

/// Returns `true` if offline cartographic `assets/` were embedded at compile time.
#[must_use]
pub const fn has_embedded_assets() -> bool {
    cfg!(gs_has_assets)
}

/// Shared state for serving embedded offline UI and cartographic assets.
#[derive(Debug, Clone)]
pub struct OfflineAssetStore {
    pub data_dir: PathBuf,
    pub version: String,
}

impl OfflineAssetStore {
    #[must_use]
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    /// Resolve a file under `<data_dir>/<subdir>/<rel_path>` safely (blocks `..` traversal, `OFF-12`).
    fn read_data_dir_override(&self, subdir: &str, raw_rel: &str) -> Option<Vec<u8>> {
        let safe_rel = validate_safe_relative_path(raw_rel).ok()?;
        let candidate = self.data_dir.join(subdir).join(safe_rel);
        if candidate.is_file() {
            fs::read(candidate).ok()
        } else {
            None
        }
    }
}

/// Compute a strong quoted SHA-256 ETag (`"sha256-<16hex>"`).
#[must_use]
pub fn compute_etag(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let short_hex = hex::encode(&digest[..12]);
    format!("\"sha256-{short_hex}\"")
}

/// Check `If-None-Match` against `etag` (handles comma-separated ETags and weak `W/` prefix).
#[must_use]
pub fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    raw.split(',').any(|candidate| {
        let trimmed = candidate.trim();
        trimmed == "*" || trimmed == etag || trimmed.strip_prefix("W/") == Some(etag)
    })
}

/// Build an HTTP response with `Content-Type`, `ETag`, `Cache-Control`, and `304 Not Modified` handling.
pub fn build_cached_bytes_response(
    req_headers: &HeaderMap,
    bytes: Bytes,
    content_type: &str,
    cache_control: &str,
) -> Response {
    let etag = compute_etag(&bytes);
    if etag_matches(req_headers, &etag) {
        let mut resp = Response::new(Body::empty());
        *resp.status_mut() = StatusCode::NOT_MODIFIED;
        if let Ok(v) = HeaderValue::from_str(&etag) {
            resp.headers_mut().insert(header::ETAG, v);
        }
        if let Ok(v) = HeaderValue::from_str(cache_control) {
            resp.headers_mut().insert(header::CACHE_CONTROL, v);
        }
        return resp;
    }

    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    if let Ok(v) = HeaderValue::from_str(content_type) {
        resp.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    if let Ok(v) = HeaderValue::from_str(&etag) {
        resp.headers_mut().insert(header::ETAG, v);
    }
    if let Ok(v) = HeaderValue::from_str(cache_control) {
        resp.headers_mut().insert(header::CACHE_CONTROL, v);
    }
    resp
}

/// Serve embedded offline Web UI root (`GET /`) or asset/SPA fallback (`GET /{*path}`).
pub async fn serve_embedded_ui_root(
    State(assets): State<Arc<OfflineAssetStore>>,
    headers: HeaderMap,
) -> Response {
    serve_ui_path(&assets, &headers, "")
}

/// Serve embedded offline Web UI path with ETag, Cache-Control, and SPA fallback to `index.html`.
pub async fn serve_embedded_ui_path(
    State(assets): State<Arc<OfflineAssetStore>>,
    headers: HeaderMap,
    AxumPath(path): AxumPath<String>,
) -> Response {
    serve_ui_path(&assets, &headers, &path)
}

/// Axum fallback handler for embedded offline Web UI assets & SPA routing.
///
/// Handles `GET`/`HEAD` requests by serving static files or falling back to `index.html`
/// while always returning RFC 7807 `404 Not Found` for reserved API/OGC/probe prefixes or
/// non-GET/HEAD methods.
pub async fn serve_embedded_ui_fallback(
    State(assets): State<Arc<OfflineAssetStore>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let trimmed = uri.path().trim_start_matches('/');
    if !matches!(method, Method::GET | Method::HEAD) || is_reserved_non_spa_prefix(trimmed) {
        return (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "application/problem+json")],
            json!({
                "type": "urn:geoserver-rs:problem:not-found",
                "title": "Not Found",
                "status": 404,
                "detail": format!("resource '/{trimmed}' not found"),
                "code": "NOT_FOUND"
            })
            .to_string(),
        )
            .into_response();
    }
    serve_ui_path(&assets, &headers, trimmed)
}

fn serve_ui_path(assets: &OfflineAssetStore, req_headers: &HeaderMap, raw_path: &str) -> Response {
    let trimmed = raw_path.trim_start_matches('/');

    // Never SPA-fallback API, OGC, probe, or asset namespace paths that missed their handler
    if is_reserved_non_spa_prefix(trimmed) {
        return (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "application/problem+json")],
            json!({
                "type": "urn:geoserver-rs:problem:not-found",
                "title": "Not Found",
                "status": 404,
                "detail": format!("resource '/{trimmed}' not found"),
                "code": "NOT_FOUND"
            })
            .to_string(),
        )
            .into_response();
    }

    #[cfg(gs_has_ui_dist)]
    {
        // Try exact static asset match first
        if !trimmed.is_empty() {
            if let Some(file) = EmbeddedUiDist::get(trimmed) {
                let mime = mime_guess::from_path(trimmed)
                    .first_or_octet_stream()
                    .essence_str()
                    .to_owned();
                let cache_control = if trimmed.starts_with("assets/") {
                    "public, max-age=31536000, immutable"
                } else {
                    "public, max-age=300"
                };
                return build_cached_bytes_response(
                    req_headers,
                    Bytes::copy_from_slice(file.data.as_ref()),
                    &mime,
                    cache_control,
                );
            }
        }

        // If caller explicitly requested a missing file extension under `/assets/`, return 404
        if trimmed.starts_with("assets/") {
            return (StatusCode::NOT_FOUND, "static asset not found").into_response();
        }

        // SPA fallback -> index.html
        if let Some(index) = EmbeddedUiDist::get("index.html") {
            return build_cached_bytes_response(
                req_headers,
                Bytes::copy_from_slice(index.data.as_ref()),
                "text/html; charset=utf-8",
                "no-cache",
            );
        }
    }

    // Graceful offline fallback message when `ui/dist` is missing at compile time
    let html = fallback_ui_html(&assets.version);
    build_cached_bytes_response(
        req_headers,
        Bytes::from(html),
        "text/html; charset=utf-8",
        "no-cache",
    )
}

fn is_reserved_non_spa_prefix(path: &str) -> bool {
    const RESERVED: &[&str] = &[
        "api/",
        "api",
        "geoserver/",
        "geoserver",
        "fonts/",
        "sprites/",
        "schemas/",
        "metrics",
        "healthz",
        "readyz",
    ];
    RESERVED
        .iter()
        .any(|prefix| path == *prefix || path.starts_with(prefix))
}

/// Graceful self-contained offline fallback HTML page (zero external URLs, `OFF-11`).
#[must_use]
pub fn fallback_ui_html(version: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>GeoServer-RS {version} — Offline Server</title>
  <style>
    body {{ font-family: system-ui, -apple-system, sans-serif; background: #0f172a; color: #e2e8f0; margin: 0; padding: 2rem; }}
    .card {{ max-width: 720px; margin: 2rem auto; background: #1e293b; border: 1px solid #334155; border-radius: 12px; padding: 1.5rem 2rem; }}
    h1 {{ margin-top: 0; font-size: 1.4rem; color: #38bdf8; }}
    code {{ background: #0f172a; padding: 0.15rem 0.4rem; border-radius: 4px; color: #f8fafc; }}
    a {{ color: #7dd3fc; }}
    ul {{ line-height: 1.8; }}
  </style>
</head>
<body>
  <div class="card">
    <h1>GeoServer-RS v{version}</h1>
    <p>The GeoServer-RS engine is running, but the embedded Web Studio bundle (<code>ui/dist</code>) was not present when this binary was built.</p>
    <p>Build the frontend with <code>pnpm --dir ui build</code> and recompile <code>gs-server</code> to embed the full offline Studio UI.</p>
    <ul>
      <li><a href="/healthz">/healthz</a> — Liveness probe</li>
      <li><a href="/readyz">/readyz</a> — Readiness probe</li>
      <li><a href="/metrics">/metrics</a> — Prometheus metrics</li>
      <li><a href="/geoserver/wms?SERVICE=WMS&amp;REQUEST=GetCapabilities">/geoserver/wms</a> — Classic OGC WMS</li>
      <li><a href="/geoserver/ogc/features/v1">/geoserver/ogc/features/v1</a> — OGC API Features</li>
      <li><a href="/assets/basemap/basemap_style.json">/assets/basemap/basemap_style.json</a> — Built-in Offline Basemap</li>
    </ul>
  </div>
</body>
</html>"#
    )
}

/// Serve built-in offline basemap assets (`/assets/basemap/{*path}`, `OFF-08`, `OFF-12`).
pub async fn serve_basemap_asset(
    State(assets): State<Arc<OfflineAssetStore>>,
    headers: HeaderMap,
    AxumPath(path): AxumPath<String>,
) -> Response {
    let rel = path.trim_start_matches('/');
    let Ok(safe_rel) = validate_safe_relative_path(rel) else {
        return (StatusCode::BAD_REQUEST, "invalid basemap asset path").into_response();
    };
    let safe_str = safe_rel.to_string_lossy().replace('\\', "/");
    let mime = mime_guess::from_path(&safe_str)
        .first_or_octet_stream()
        .essence_str()
        .to_owned();

    // 1. Data-dir override (`<data_dir>/resources/basemap/<path>`)
    if let Some(bytes) = assets.read_data_dir_override("resources/basemap", &safe_str) {
        return build_cached_bytes_response(
            &headers,
            Bytes::from(bytes),
            &mime,
            "public, max-age=3600",
        );
    }

    // 2. Embedded offline basemap assets (`assets/basemap/*`)
    #[cfg(gs_has_assets)]
    if let Some(file) = EmbeddedBasemapAssets::get(&safe_str) {
        return build_cached_bytes_response(
            &headers,
            Bytes::copy_from_slice(file.data.as_ref()),
            &mime,
            "public, max-age=86400",
        );
    }

    // 3. Built-in minimal fallback basemap style if compiled without assets directory
    if safe_str == "basemap_style.json" {
        let minimal = json!({
            "version": 8,
            "name": "GeoServer-RS Minimal Offline Basemap",
            "sources": {},
            "layers": [{
                "id": "background",
                "type": "background",
                "paint": { "background-color": "#CFE2F3" }
            }]
        })
        .to_string();
        return build_cached_bytes_response(
            &headers,
            Bytes::from(minimal),
            "application/json",
            "public, max-age=3600",
        );
    }

    (StatusCode::NOT_FOUND, "basemap asset not found").into_response()
}

/// Serve MapLibre SDF glyph PBFs (`/fonts/{fontstack}/{range}`, `B4`, `MBS-07`, `OFF-04`, `OFF-12`).
pub async fn serve_font_glyphs(
    State(assets): State<Arc<OfflineAssetStore>>,
    headers: HeaderMap,
    AxumPath((fontstack, range)): AxumPath<(String, String)>,
) -> Response {
    let rel = format!("{fontstack}/{range}");
    if validate_safe_relative_path(&rel).is_err() {
        return (StatusCode::BAD_REQUEST, "invalid font glyph path").into_response();
    }

    // 1. Data-dir override (`<data_dir>/fonts/<fontstack>/<range>`)
    if let Some(bytes) = assets.read_data_dir_override("fonts", &rel) {
        return build_cached_bytes_response(
            &headers,
            Bytes::from(bytes),
            "application/x-protobuf",
            "public, max-age=86400",
        );
    }

    // 2. Embedded font assets (`assets/fonts/<fontstack>/<range>`)
    #[cfg(gs_has_assets)]
    if let Some(file) = EmbeddedFontAssets::get(&rel) {
        return build_cached_bytes_response(
            &headers,
            Bytes::copy_from_slice(file.data.as_ref()),
            "application/x-protobuf",
            "public, max-age=86400",
        );
    }

    // 3. Valid MapLibre glyph range (`{start}-{end}.pbf`): generate deterministic minimal valid
    // MapLibre `glyphs` protobuf message (`message glyphs { repeated fontstack stacks = 1; }`)
    // so offline MapLibre clients never fail style loading when CJK uses `localIdeographFontFamily`.
    if let Some(range_label) = parse_glyph_range_pbf(&range) {
        let pbf = encode_minimal_glyph_pbf(&fontstack, &range_label);
        return build_cached_bytes_response(
            &headers,
            Bytes::from(pbf),
            "application/x-protobuf",
            "public, max-age=86400",
        );
    }

    (StatusCode::NOT_FOUND, "font glyph range not found").into_response()
}

/// Serve offline font fallback registry JSON (`/fonts/registry.json`).
pub async fn serve_font_registry(
    State(assets): State<Arc<OfflineAssetStore>>,
    headers: HeaderMap,
) -> Response {
    if let Some(bytes) = assets.read_data_dir_override("fonts", "font_fallback_registry.json") {
        return build_cached_bytes_response(
            &headers,
            Bytes::from(bytes),
            "application/json",
            "public, max-age=3600",
        );
    }

    #[cfg(gs_has_assets)]
    if let Some(file) = EmbeddedFontAssets::get("font_fallback_registry.json") {
        return build_cached_bytes_response(
            &headers,
            Bytes::copy_from_slice(file.data.as_ref()),
            "application/json",
            "public, max-age=86400",
        );
    }

    let fallback = json!({
        "schema_version": "1.0",
        "maplibre": {
            "glyphs_endpoint_template": "/fonts/{fontstack}/{range}.pbf",
            "local_ideograph_font_family": "'Noto Sans CJK SC', 'Microsoft YaHei', sans-serif"
        }
    })
    .to_string();
    build_cached_bytes_response(
        &headers,
        Bytes::from(fallback),
        "application/json",
        "public, max-age=3600",
    )
}

fn parse_glyph_range_pbf(segment: &str) -> Option<String> {
    let stem = segment.strip_suffix(".pbf")?;
    let (start_s, end_s) = stem.split_once('-')?;
    let start: u32 = start_s.parse().ok()?;
    let end: u32 = end_s.parse().ok()?;
    if start <= end && end <= 65535 && (end - start) <= 256 {
        Some(stem.to_owned())
    } else {
        None
    }
}

/// Encode a standards-compliant minimal Mapbox/MapLibre Glyph PBF (`glyphs.proto`):
/// `message glyphs { repeated fontstack stacks = 1; }`
/// `message fontstack { required string name = 1; required string range = 2; }`
fn encode_minimal_glyph_pbf(fontstack: &str, range: &str) -> Vec<u8> {
    let mut stack_msg = Vec::with_capacity(fontstack.len() + range.len() + 8);
    // field 1 (string name): tag (1 << 3) | 2 = 0x0A
    stack_msg.push(0x0A);
    write_varint(&mut stack_msg, fontstack.len() as u64);
    stack_msg.extend_from_slice(fontstack.as_bytes());
    // field 2 (string range): tag (2 << 3) | 2 = 0x12
    stack_msg.push(0x12);
    write_varint(&mut stack_msg, range.len() as u64);
    stack_msg.extend_from_slice(range.as_bytes());

    let mut root = Vec::with_capacity(stack_msg.len() + 4);
    // field 1 (repeated fontstack stacks): tag (1 << 3) | 2 = 0x0A
    root.push(0x0A);
    write_varint(&mut root, stack_msg.len() as u64);
    root.extend_from_slice(&stack_msg);
    root
}

fn write_varint(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

/// Serve MapLibre sprites and offline SVG icon symbols (`/sprites/{*path}`, `MBS-06`, `OFF-07`, `OFF-12`).
pub async fn serve_sprites_asset(
    State(assets): State<Arc<OfflineAssetStore>>,
    headers: HeaderMap,
    AxumPath(path): AxumPath<String>,
) -> Response {
    let rel = path.trim_start_matches('/');
    let Ok(safe_rel) = validate_safe_relative_path(rel) else {
        return (StatusCode::BAD_REQUEST, "invalid sprite path").into_response();
    };
    let safe_str = safe_rel.to_string_lossy().replace('\\', "/");

    // 1. Data-dir override (`<data_dir>/resources/sprites/<path>`)
    if let Some(bytes) = assets.read_data_dir_override("resources/sprites", &safe_str) {
        let mime = mime_guess::from_path(&safe_str)
            .first_or_octet_stream()
            .essence_str()
            .to_owned();
        return build_cached_bytes_response(
            &headers,
            Bytes::from(bytes),
            &mime,
            "public, max-age=3600",
        );
    }

    // 2. MapLibre sprite index JSON (`default.json`, `default@2x.json`)
    if safe_str == "default.json" || safe_str == "default@2x.json" {
        let pixel_ratio = if safe_str.contains("@2x") { 2 } else { 1 };
        let sprite_json = build_default_sprite_index(pixel_ratio);
        return build_cached_bytes_response(
            &headers,
            Bytes::from(sprite_json),
            "application/json",
            "public, max-age=86400",
        );
    }

    // 3. MapLibre sprite sheet PNG (`default.png`, `default@2x.png`)
    if safe_str == "default.png" || safe_str == "default@2x.png" {
        return build_cached_bytes_response(
            &headers,
            Bytes::from_static(MINIMAL_TRANSPARENT_PNG),
            "image/png",
            "public, max-age=86400",
        );
    }

    // 4. Individual SVG icons (`/sprites/icons/<name>.svg` or `/sprites/manifest.json`)
    let icon_key = safe_str.strip_prefix("icons/").unwrap_or(&safe_str);
    if let Some(bytes) = assets.read_data_dir_override("resources/icons", icon_key) {
        let mime = mime_guess::from_path(icon_key)
            .first_or_octet_stream()
            .essence_str()
            .to_owned();
        return build_cached_bytes_response(
            &headers,
            Bytes::from(bytes),
            &mime,
            "public, max-age=3600",
        );
    }

    #[cfg(gs_has_assets)]
    if let Some(file) = EmbeddedIconAssets::get(icon_key) {
        let mime = mime_guess::from_path(icon_key)
            .first_or_octet_stream()
            .essence_str()
            .to_owned();
        return build_cached_bytes_response(
            &headers,
            Bytes::copy_from_slice(file.data.as_ref()),
            &mime,
            "public, max-age=86400",
        );
    }

    (StatusCode::NOT_FOUND, "sprite resource not found").into_response()
}

/// Valid 1x1 transparent PNG bytes for clean offline sprite sheet fallback.
const MINIMAL_TRANSPARENT_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

fn build_default_sprite_index(pixel_ratio: u32) -> String {
    #[cfg(gs_has_assets)]
    if let Some(manifest) = EmbeddedIconAssets::get("manifest.json") {
        if let Ok(parsed) = serde_json::from_slice::<Value>(manifest.data.as_ref()) {
            if let Some(icons) = parsed.get("icons").and_then(Value::as_array) {
                let mut map = serde_json::Map::new();
                for icon in icons {
                    if let Some(id) = icon.get("id").and_then(Value::as_str) {
                        map.insert(
                            id.to_owned(),
                            json!({
                                "x": 0,
                                "y": 0,
                                "width": 1,
                                "height": 1,
                                "pixelRatio": pixel_ratio
                            }),
                        );
                    }
                }
                return Value::Object(map).to_string();
            }
        }
    }
    let _ = pixel_ratio;
    "{}".to_owned()
}

/// Serve local offline OGC XML Schema definitions (`/schemas/{*path}`, `OWS-14`, `OFF-12`).
pub async fn serve_ogc_schema(
    State(assets): State<Arc<OfflineAssetStore>>,
    headers: HeaderMap,
    AxumPath(path): AxumPath<String>,
) -> Response {
    let rel = path.trim_start_matches('/');
    let Ok(safe_rel) = validate_safe_relative_path(rel) else {
        return (StatusCode::BAD_REQUEST, "invalid schema path").into_response();
    };
    let safe_str = safe_rel.to_string_lossy().replace('\\', "/");

    // 1. Data-dir override (`<data_dir>/resources/schemas/<path>`)
    if let Some(bytes) = assets.read_data_dir_override("resources/schemas", &safe_str) {
        let mime = if safe_str.ends_with(".xsd") || safe_str.ends_with(".xml") {
            "application/xml; charset=utf-8"
        } else if safe_str.ends_with(".json") {
            "application/json"
        } else {
            "text/plain; charset=utf-8"
        };
        return build_cached_bytes_response(
            &headers,
            Bytes::from(bytes),
            mime,
            "public, max-age=86400",
        );
    }

    // 2. Built-in clean-room offline OGC schema descriptors (zero external network fetches)
    let built_in: Option<(&'static str, &'static str)> = match safe_str.as_str() {
        "index.json" => Some((
            "application/json",
            r#"{"schemas":["ows/1.1.0/owsExceptionReport.xsd","ows/2.0/owsExceptionReport.xsd","wms/1.3.0/exceptions_1_3_0.xsd","wfs/2.0/wfs.xsd","wcs/2.0/wcsAll.xsd"]}"#,
        )),
        "ows/1.1.0/owsExceptionReport.xsd" => Some((
            "application/xml; charset=utf-8",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="http://www.opengis.net/ows/1.1" xmlns:ows="http://www.opengis.net/ows/1.1" elementFormDefault="qualified">
  <xs:element name="ExceptionReport">
    <xs:complexType>
      <xs:sequence>
        <xs:element name="Exception" maxOccurs="unbounded">
          <xs:complexType>
            <xs:sequence>
              <xs:element name="ExceptionText" type="xs:string" minOccurs="0" maxOccurs="unbounded"/>
            </xs:sequence>
            <xs:attribute name="exceptionCode" type="xs:string" use="required"/>
            <xs:attribute name="locator" type="xs:string" use="optional"/>
          </xs:complexType>
        </xs:element>
      </xs:sequence>
      <xs:attribute name="version" type="xs:string" use="required"/>
    </xs:complexType>
  </xs:element>
</xs:schema>"#,
        )),
        "ows/2.0/owsExceptionReport.xsd" => Some((
            "application/xml; charset=utf-8",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="http://www.opengis.net/ows/2.0" xmlns:ows="http://www.opengis.net/ows/2.0" elementFormDefault="qualified">
  <xs:element name="ExceptionReport">
    <xs:complexType>
      <xs:sequence>
        <xs:element name="Exception" maxOccurs="unbounded">
          <xs:complexType>
            <xs:sequence>
              <xs:element name="ExceptionText" type="xs:string" minOccurs="0" maxOccurs="unbounded"/>
            </xs:sequence>
            <xs:attribute name="exceptionCode" type="xs:string" use="required"/>
            <xs:attribute name="locator" type="xs:string" use="optional"/>
          </xs:complexType>
        </xs:element>
      </xs:sequence>
      <xs:attribute name="version" type="xs:string" use="required"/>
    </xs:complexType>
  </xs:element>
</xs:schema>"#,
        )),
        "wms/1.3.0/exceptions_1_3_0.xsd" => Some((
            "application/xml; charset=utf-8",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="http://www.opengis.net/ogc" elementFormDefault="qualified">
  <xs:element name="ServiceExceptionReport">
    <xs:complexType>
      <xs:sequence>
        <xs:element name="ServiceException" minOccurs="0" maxOccurs="unbounded">
          <xs:complexType>
            <xs:simpleContent>
              <xs:extension base="xs:string">
                <xs:attribute name="code" type="xs:string"/>
                <xs:attribute name="locator" type="xs:string"/>
              </xs:extension>
            </xs:simpleContent>
          </xs:complexType>
        </xs:element>
      </xs:sequence>
      <xs:attribute name="version" type="xs:string" fixed="1.3.0"/>
    </xs:complexType>
  </xs:element>
</xs:schema>"#,
        )),
        "wfs/2.0/wfs.xsd" | "wcs/2.0/wcsAll.xsd" => Some((
            "application/xml; charset=utf-8",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" elementFormDefault="qualified">
  <xs:annotation><xs:documentation>GeoServer-RS offline OGC schema descriptor</xs:documentation></xs:annotation>
</xs:schema>"#,
        )),
        _ => None,
    };

    if let Some((mime, body)) = built_in {
        return build_cached_bytes_response(
            &headers,
            Bytes::from_static(body.as_bytes()),
            mime,
            "public, max-age=86400",
        );
    }

    (StatusCode::NOT_FOUND, "OGC schema not found").into_response()
}

/* -------------------------------------------------------------------------- */
/* Embedded Offline EPSG + User Projections Registry (`CRS-01`, `CRS-19`)     */
/* -------------------------------------------------------------------------- */

#[cfg(gs_has_assets)]
#[derive(Debug, Deserialize)]
struct EpsgRegistryFile {
    entries: Vec<EpsgRegistryEntry>,
}

#[cfg(gs_has_assets)]
#[derive(Debug, Deserialize)]
struct EpsgRegistryEntry {
    code: String,
    name: String,
    proj4: String,
    axis_order: String,
    unit: String,
    area_bbox: Option<[f64; 4]>,
    is_geographic: bool,
}

/// Embedded offline CRS registry loaded from `assets/crs/epsg_registry.json` +
/// optional `<data_dir>/user_projections/epsg.wkt` (`OFF-09`, `CRS-13`, `CRS-19`).
#[derive(Debug, Clone)]
pub struct EmbeddedCrsIndex {
    entries: BTreeMap<String, CrsDefinition>,
}

impl EmbeddedCrsIndex {
    /// Load the embedded EPSG registry and optionally merge custom user projections from `data_dir`.
    #[must_use]
    pub fn load(data_dir: Option<&Path>) -> Self {
        let mut entries = BTreeMap::new();

        #[cfg(gs_has_assets)]
        if let Some(file) = EmbeddedCrsAssets::get("epsg_registry.json") {
            if let Ok(parsed) = serde_json::from_slice::<EpsgRegistryFile>(file.data.as_ref()) {
                for entry in parsed.entries {
                    if let Ok(crs) = CrsRef::parse(&entry.code) {
                        let key = crs.as_auth_code();
                        let axis_order = if entry.axis_order.eq_ignore_ascii_case("NE") {
                            AxisOrder::Ne
                        } else {
                            AxisOrder::En
                        };
                        let unit = match entry.unit.to_ascii_lowercase().as_str() {
                            "degree" => CrsUnit::Degree,
                            "foot" => CrsUnit::Foot,
                            "us_survey_foot" => CrsUnit::UsSurveyFoot,
                            _ => CrsUnit::Metre,
                        };
                        let area_bbox = entry
                            .area_bbox
                            .and_then(|b| BBox2D::new(b[0], b[1], b[2], b[3]));
                        entries.insert(
                            key,
                            CrsDefinition {
                                crs,
                                name: entry.name,
                                proj4: entry.proj4,
                                axis_order,
                                unit,
                                area_bbox,
                                is_geographic: entry.is_geographic,
                            },
                        );
                    }
                }
            }
        }

        // Ensure core CRS definitions are always present even without embedded assets
        if entries.is_empty() {
            for def in fallback_core_crs_defs() {
                entries.insert(def.crs.as_auth_code(), def);
            }
        }

        // Merge user_projections/epsg.wkt (`code=WKT/PROJ` lines, `CRS-13`, `OFF-12`)
        if let Some(dir) = data_dir {
            let custom_path = dir.join("user_projections").join("epsg.wkt");
            if let Ok(content) = fs::read_to_string(custom_path) {
                for line in content.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    if let Some((code_part, def_part)) = trimmed.split_once('=') {
                        let code_clean = code_part.trim();
                        let crs = if code_clean.contains(':') {
                            CrsRef::parse(code_clean)
                        } else {
                            Ok(CrsRef::new("EPSG", code_clean))
                        };
                        if let Ok(crs) = crs {
                            let key = crs.as_auth_code();
                            entries.insert(
                                key.clone(),
                                CrsDefinition {
                                    crs,
                                    name: format!("Custom User Projection ({key})"),
                                    proj4: def_part.trim().to_owned(),
                                    axis_order: AxisOrder::En,
                                    unit: CrsUnit::Metre,
                                    area_bbox: None,
                                    is_geographic: false,
                                },
                            );
                        }
                    }
                }
            }
        }

        Self { entries }
    }

    /// Number of loaded CRS definitions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns true if no CRS entries are loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug)]
struct IdentityTransform {
    crs: CrsRef,
}

impl CoordTransform for IdentityTransform {
    fn source_crs(&self) -> &CrsRef {
        &self.crs
    }

    fn target_crs(&self) -> &CrsRef {
        &self.crs
    }

    fn transform_coord(&self, coord: Coord<f64>) -> GsResult<Coord<f64>> {
        Ok(coord)
    }

    fn transform_bbox(&self, bbox: BBox2D) -> GsResult<BBox2D> {
        Ok(bbox)
    }

    fn transform_geometry(&self, geom: &Geometry<f64>) -> GsResult<Geometry<f64>> {
        Ok(geom.clone())
    }
}

impl CrsRegistry for EmbeddedCrsIndex {
    fn lookup(&self, crs: &CrsRef) -> GsResult<CrsDefinition> {
        let key = crs.as_auth_code();
        self.entries
            .get(&key)
            .cloned()
            .ok_or_else(|| GsError::Crs {
                message: format!("CRS '{key}' not found in embedded registry"),
                code: Some(key),
            })
    }

    fn search(&self, query: &str, limit: usize) -> Vec<CrsDefinition> {
        let q = query.trim().to_ascii_lowercase();
        let max_items = limit.max(1);

        // Exact code hit first (e.g. "4326", "EPSG:4326", "CRS:84")
        let mut exact = Vec::new();
        let mut partial = Vec::new();
        for def in self.entries.values() {
            let auth_code = def.crs.as_auth_code().to_ascii_lowercase();
            let code_only = def.crs.code.to_ascii_lowercase();
            let name_lower = def.name.to_ascii_lowercase();

            if q.is_empty() {
                partial.push(def.clone());
            } else if auth_code == q || code_only == q {
                exact.push(def.clone());
            } else if auth_code.contains(&q) || name_lower.contains(&q) || def.proj4.to_ascii_lowercase().contains(&q) {
                partial.push(def.clone());
            }
        }

        exact.extend(partial);
        exact.truncate(max_items);
        exact
    }

    fn transform(&self, source: &CrsRef, target: &CrsRef) -> GsResult<Arc<dyn CoordTransform>> {
        let _ = self.lookup(source)?;
        let _ = self.lookup(target)?;
        if source == target {
            return Ok(Arc::new(IdentityTransform {
                crs: source.clone(),
            }));
        }
        Err(GsError::UnsupportedOperation {
            operation: "crs.transform".to_owned(),
            message: format!(
                "coordinate transformation '{source}' -> '{target}' requires full gs-crs transform provider"
            ),
        })
    }
}

fn fallback_core_crs_defs() -> Vec<CrsDefinition> {
    vec![
        CrsDefinition {
            crs: CrsRef::epsg(4326),
            name: "WGS 84".to_owned(),
            proj4: "+proj=longlat +datum=WGS84 +no_defs".to_owned(),
            axis_order: AxisOrder::Ne,
            unit: CrsUnit::Degree,
            area_bbox: BBox2D::new(-180.0, -90.0, 180.0, 90.0),
            is_geographic: true,
        },
        CrsDefinition {
            crs: CrsRef::epsg(3857),
            name: "WGS 84 / Pseudo-Mercator".to_owned(),
            proj4: "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs".to_owned(),
            axis_order: AxisOrder::En,
            unit: CrsUnit::Metre,
            area_bbox: BBox2D::new(-180.0, -85.06, 180.0, 85.06),
            is_geographic: false,
        },
        CrsDefinition {
            crs: CrsRef::epsg(4490),
            name: "CGCS2000".to_owned(),
            proj4: "+proj=longlat +ellps=GRS80 +no_defs".to_owned(),
            axis_order: AxisOrder::Ne,
            unit: CrsUnit::Degree,
            area_bbox: BBox2D::new(73.62, 16.7, 134.77, 53.56),
            is_geographic: true,
        },
        CrsDefinition {
            crs: CrsRef::crs84(),
            name: "WGS 84 (OGC CRS84)".to_owned(),
            proj4: "+proj=longlat +datum=WGS84 +no_defs".to_owned(),
            axis_order: AxisOrder::En,
            unit: CrsUnit::Degree,
            area_bbox: BBox2D::new(-180.0, -90.0, 180.0, 90.0),
            is_geographic: true,
        },
    ]
}
