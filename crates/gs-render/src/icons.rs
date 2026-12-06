//! SVG and raster external icon loader, rasterizer (`resvg`), and bounded sprite cache
//! (`RND-09`, `RND-10`).
//!
//! Clean-room implementation supporting `resvg 0.50` SVG rasterization, local data-directory
//! icon resolution with path-traversal guards, in-memory icon registration, and optional
//! SSRF-checked external icon URL hooks.

use dashmap::DashMap;
use gs_kernel::{validate_safe_relative_path, GsError, GsResult};
use gs_security::OutboundUrlGuard;
use image::imageops::FilterType;
use parking_lot::RwLock;
use resvg::usvg;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tiny_skia::{Pixmap, PremultipliedColorU8, Transform};
use url::Url;

/// Maximum raw icon payload size (4 MiB) to defend against SVG/image bombs.
const MAX_ICON_BYTES: usize = 4 * 1024 * 1024;

/// Maximum rasterized icon side length in pixels.
const MAX_ICON_DIM_PX: u32 = 1024;

/// Thread-safe SVG & raster icon cache backed by bounded [`DashMap`] (`RND-09`, `RND-10`).
pub struct IconCache {
    sprites: DashMap<(String, u32, u32), Arc<Pixmap>>,
    max_entries: usize,
    inline_registry: RwLock<HashMap<String, Vec<u8>>>,
    search_dirs: RwLock<Vec<PathBuf>>,
    url_guard: Option<Arc<dyn OutboundUrlGuard>>,
}

impl fmt::Debug for IconCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IconCache")
            .field("cached_sprites", &self.sprites.len())
            .field("max_entries", &self.max_entries)
            .field("registered_icons", &self.inline_registry.read().len())
            .field("search_dirs", &self.search_dirs.read().len())
            .finish()
    }
}

impl Default for IconCache {
    fn default() -> Self {
        Self::new(512)
    }
}

impl IconCache {
    /// Create a new icon cache with maximum `max_entries` cached rasterized sprites.
    #[must_use]
    pub fn new(max_entries: u64) -> Self {
        let cap = (max_entries.max(16) as usize).min(65_536);
        Self {
            sprites: DashMap::with_capacity(cap.min(256)),
            max_entries: cap,
            inline_registry: RwLock::new(HashMap::new()),
            search_dirs: RwLock::new(Vec::new()),
            url_guard: None,
        }
    }

    /// Attach an [`OutboundUrlGuard`] for validating any `http(s)://` icon URLs (`SEC-05`).
    #[must_use]
    pub fn with_url_guard(mut self, guard: Arc<dyn OutboundUrlGuard>) -> Self {
        self.url_guard = Some(guard);
        self
    }

    /// Add a safe local directory (e.g. `data_dir/styles`, `data_dir/styles/icons`, or `assets/icons`) to search.
    pub fn add_search_dir(&self, dir: impl Into<PathBuf>) {
        let path = dir.into();
        if !path.as_os_str().is_empty() {
            let mut dirs = self.search_dirs.write();
            if !dirs.contains(&path) {
                dirs.push(path);
            }
        }
    }

    /// Register an in-memory SVG or raster icon under a logical name (e.g. `"hospital.svg"`).
    pub fn register_icon_bytes(&self, name: impl Into<String>, bytes: Vec<u8>) {
        self.inline_registry.write().insert(name.into(), bytes);
    }

    /// Register an in-memory UTF-8 SVG document under a logical name.
    pub fn register_svg(&self, name: impl Into<String>, svg_xml: impl Into<String>) {
        self.register_icon_bytes(name, svg_xml.into().into_bytes());
    }

    /// Clear all cached rasterized sprites (e.g. after catalog/style reload).
    pub fn invalidate_all(&self) {
        self.sprites.clear();
    }

    /// Number of currently cached rasterized sprites.
    #[must_use]
    pub fn cached_count(&self) -> u64 {
        self.sprites.len() as u64
    }

    /// Resolve, rasterize, and cache an icon referenced by `href` at `width_px × height_px`.
    ///
    /// Supported `href` forms:
    /// - Raw inline SVG XML starting with `<svg`
    /// - `data:image/svg+xml;utf8,...` or `data:image/svg+xml,...`
    /// - Registered logical icon key in memory
    /// - Safe relative filename under configured `search_dirs`
    /// - `file://` rejected for safety; `http(s)://` validated against `OutboundUrlGuard`
    pub fn get_or_rasterize(
        &self,
        href: &str,
        width_px: u32,
        height_px: u32,
    ) -> GsResult<Arc<Pixmap>> {
        let w = width_px.clamp(1, MAX_ICON_DIM_PX);
        let h = height_px.clamp(1, MAX_ICON_DIM_PX);
        let key = (href.to_owned(), w, h);
        if let Some(hit) = self.sprites.get(&key) {
            return Ok(Arc::clone(hit.value()));
        }

        let raw_bytes = self.load_raw_bytes(href)?;
        if raw_bytes.len() > MAX_ICON_BYTES {
            return Err(GsError::PayloadTooLarge {
                limit_bytes: MAX_ICON_BYTES as u64,
            });
        }

        let pixmap = if looks_like_svg(&raw_bytes, href) {
            rasterize_svg_bytes(&raw_bytes, w, h)?
        } else {
            rasterize_image_bytes(&raw_bytes, w, h)?
        };

        let arc = Arc::new(pixmap);
        if self.sprites.len() >= self.max_entries {
            self.sprites.clear();
        }
        self.sprites.insert(key, Arc::clone(&arc));
        Ok(arc)
    }

    /// Resolve, rasterize, and cache an icon/texture at either an explicit square pixel size
    /// (`Some(size)`) or its natural intrinsic dimensions (`None`, preserving PNG/JPEG/WebP/SVG
    /// native tile aspect ratio for repeating `<GraphicFill>` textures) (`RND-09`, `RND-10`).
    pub fn get_or_rasterize_natural(
        &self,
        href: &str,
        explicit_size: Option<u32>,
    ) -> GsResult<Arc<Pixmap>> {
        if let Some(sz) = explicit_size {
            return self.get_or_rasterize(href, sz, sz);
        }

        let key = (href.to_owned(), 0, 0);
        if let Some(hit) = self.sprites.get(&key) {
            return Ok(Arc::clone(hit.value()));
        }

        let raw_bytes = self.load_raw_bytes(href)?;
        if raw_bytes.len() > MAX_ICON_BYTES {
            return Err(GsError::PayloadTooLarge {
                limit_bytes: MAX_ICON_BYTES as u64,
            });
        }

        let pixmap = if looks_like_svg(&raw_bytes, href) {
            let opts = usvg::Options::default();
            let tree = usvg::Tree::from_data(&raw_bytes, &opts).map_err(|e| GsError::Render {
                message: format!("failed to parse SVG icon: {e}"),
            })?;
            let size = tree.size();
            let sw = size.width();
            let sh = size.height();
            let w = if sw.is_finite() && sw > 0.0 {
                (sw.round() as u32).clamp(1, MAX_ICON_DIM_PX)
            } else {
                32
            };
            let h = if sh.is_finite() && sh > 0.0 {
                (sh.round() as u32).clamp(1, MAX_ICON_DIM_PX)
            } else {
                32
            };
            rasterize_svg_bytes(&raw_bytes, w, h)?
        } else {
            rasterize_image_bytes_natural(&raw_bytes)?
        };

        let arc = Arc::new(pixmap);
        if self.sprites.len() >= self.max_entries {
            self.sprites.clear();
        }
        self.sprites.insert(key, Arc::clone(&arc));
        Ok(arc)
    }

    fn load_raw_bytes(&self, href: &str) -> GsResult<Vec<u8>> {
        let trimmed = href.trim();
        if trimmed.is_empty() {
            return Err(GsError::invalid_param("icon_href", "icon href is empty"));
        }

        // 1. Raw inline SVG document
        if trimmed.starts_with("<svg") || trimmed.starts_with("<?xml") {
            return Ok(trimmed.as_bytes().to_vec());
        }

        // 2. Data URI for SVG
        if let Some(rest) = trimmed.strip_prefix("data:image/svg+xml") {
            if let Some(payload) = rest.strip_prefix(";utf8,") {
                return Ok(percent_decode_simple(payload).into_bytes());
            }
            if let Some(payload) = rest.strip_prefix(',') {
                return Ok(percent_decode_simple(payload).into_bytes());
            }
            return Err(GsError::UnsupportedFormat {
                format: "data-uri".to_owned(),
                message: "unsupported data URI encoding for SVG icon".to_owned(),
            });
        }

        // 3. In-memory registry
        if let Some(bytes) = self.inline_registry.read().get(trimmed) {
            return Ok(bytes.clone());
        }

        // 4. Remote HTTP(S) URLs are rejected unless allowed by OutboundUrlGuard (offline-first).
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let parsed = Url::parse(trimmed).map_err(|e| {
                GsError::invalid_param("icon_href", format!("invalid icon URL: {e}"))
            })?;
            if let Some(guard) = &self.url_guard {
                guard.validate_url(&parsed)?;
            }
            return Err(GsError::UnsupportedOperation {
                operation: "remote_icon_fetch".to_owned(),
                message: format!(
                    "offline-first renderer does not fetch uncached remote icon URL '{trimmed}'; preload into IconCache"
                ),
            });
        }

        // 5. Local relative path lookup in configured search directories
        let without_scheme = trimmed
            .strip_prefix("file:")
            .filter(|rest| !rest.starts_with('/'))
            .unwrap_or(trimmed);
        let rel_candidate = without_scheme.strip_prefix("./").unwrap_or(without_scheme);
        let safe_rel = validate_safe_relative_path(rel_candidate)?;
        let dirs = self.search_dirs.read().clone();
        for dir in dirs {
            let candidate = dir.join(&safe_rel);
            if candidate.is_file() {
                return read_bounded_file(&candidate);
            }
            // Convenience fallback: allow "hospital" -> "hospital.svg"
            if candidate.extension().is_none() {
                let svg_cand = candidate.with_extension("svg");
                if svg_cand.is_file() {
                    return read_bounded_file(&svg_cand);
                }
            }
        }

        Err(GsError::not_found("icon", trimmed))
    }
}

fn read_bounded_file(path: &Path) -> GsResult<Vec<u8>> {
    let meta = std::fs::metadata(path).map_err(|e| GsError::Render {
        message: format!("failed to stat icon '{}': {e}", path.display()),
    })?;
    if meta.len() > MAX_ICON_BYTES as u64 {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: MAX_ICON_BYTES as u64,
        });
    }
    std::fs::read(path).map_err(|e| GsError::Render {
        message: format!("failed to read icon '{}': {e}", path.display()),
    })
}

fn looks_like_svg(bytes: &[u8], href: &str) -> bool {
    if href.to_ascii_lowercase().ends_with(".svg") || href.starts_with("data:image/svg+xml") {
        return true;
    }
    let prefix = std::str::from_utf8(&bytes[..bytes.len().min(256)]).unwrap_or("");
    let trimmed = prefix.trim_start();
    trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && trimmed.contains("<svg"))
}

/// Rasterize an SVG byte buffer into a premultiplied [`tiny_skia::Pixmap`] via `resvg` (`RND-09`).
pub fn rasterize_svg_bytes(svg_data: &[u8], width_px: u32, height_px: u32) -> GsResult<Pixmap> {
    let w = width_px.clamp(1, MAX_ICON_DIM_PX);
    let h = height_px.clamp(1, MAX_ICON_DIM_PX);
    let opts = usvg::Options::default();
    let tree = usvg::Tree::from_data(svg_data, &opts).map_err(|e| GsError::Render {
        message: format!("failed to parse SVG icon: {e}"),
    })?;
    let size = tree.size();
    let sw = size.width().max(1e-3);
    let sh = size.height().max(1e-3);
    let scale = (w as f32 / sw).min(h as f32 / sh);
    let tx = (w as f32 - sw * scale) * 0.5;
    let ty = (h as f32 - sh * scale) * 0.5;

    let mut pixmap = Pixmap::new(w, h).ok_or_else(|| GsError::Render {
        message: format!("failed to allocate {w}x{h} icon pixmap"),
    })?;
    let transform = Transform::from_scale(scale, scale).post_translate(tx, ty);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(pixmap)
}

/// Rasterize a PNG/JPEG/GIF/WebP byte buffer at its natural intrinsic dimensions (clamped to
/// `MAX_ICON_DIM_PX` preserving aspect ratio) into a premultiplied [`tiny_skia::Pixmap`] (`RND-10`).
fn rasterize_image_bytes_natural(img_data: &[u8]) -> GsResult<Pixmap> {
    let img = image::load_from_memory(img_data).map_err(|e| GsError::Render {
        message: format!("failed to decode raster icon: {e}"),
    })?;
    let rgba = if img.width() > MAX_ICON_DIM_PX || img.height() > MAX_ICON_DIM_PX {
        img.resize(MAX_ICON_DIM_PX, MAX_ICON_DIM_PX, FilterType::Triangle)
            .to_rgba8()
    } else {
        img.to_rgba8()
    };
    let w = rgba.width().max(1);
    let h = rgba.height().max(1);
    let mut pixmap = Pixmap::new(w, h).ok_or_else(|| GsError::Render {
        message: format!("failed to allocate {w}x{h} raster texture pixmap"),
    })?;
    let pixels = pixmap.pixels_mut();
    for (dst, src) in pixels.iter_mut().zip(rgba.pixels()) {
        let [r, g, b, a] = src.0;
        let alpha = f32::from(a) / 255.0;
        let pr = (f32::from(r) * alpha).round() as u8;
        let pg = (f32::from(g) * alpha).round() as u8;
        let pb = (f32::from(b) * alpha).round() as u8;
        *dst = PremultipliedColorU8::from_rgba(pr, pg, pb, a)
            .unwrap_or(PremultipliedColorU8::TRANSPARENT);
    }
    Ok(pixmap)
}

/// Rasterize a PNG/JPEG/GIF/WebP byte buffer into a premultiplied [`tiny_skia::Pixmap`] (`RND-10`).
pub fn rasterize_image_bytes(img_data: &[u8], width_px: u32, height_px: u32) -> GsResult<Pixmap> {
    let w = width_px.clamp(1, MAX_ICON_DIM_PX);
    let h = height_px.clamp(1, MAX_ICON_DIM_PX);
    let img = image::load_from_memory(img_data).map_err(|e| GsError::Render {
        message: format!("failed to decode raster icon: {e}"),
    })?;
    let resized = img.resize_exact(w, h, FilterType::Triangle).to_rgba8();
    let mut pixmap = Pixmap::new(w, h).ok_or_else(|| GsError::Render {
        message: format!("failed to allocate {w}x{h} raster icon pixmap"),
    })?;
    let pixels = pixmap.pixels_mut();
    for (dst, src) in pixels.iter_mut().zip(resized.pixels()) {
        let [r, g, b, a] = src.0;
        let alpha = f32::from(a) / 255.0;
        let pr = (f32::from(r) * alpha).round() as u8;
        let pg = (f32::from(g) * alpha).round() as u8;
        let pb = (f32::from(b) * alpha).round() as u8;
        *dst = PremultipliedColorU8::from_rgba(pr, pg, pb, a)
            .unwrap_or(PremultipliedColorU8::TRANSPARENT);
    }
    Ok(pixmap)
}

fn percent_decode_simple(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
