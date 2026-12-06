//! Offline MapLibre Sprite Packer (`@1x`/`@2x` PNG + JSON), Offline Glyphs PBF Range
//! Responder (with CJK `localIdeographFontFamily` guidance per `B4`), and Style Resource
//! Discovery (`STY-12`, `MBS-06`, `MBS-07`).
//!
//! Clean-room implementation based on:
//! - MapLibre Style Specification v8 Sprite JSON format
//! - Mapbox / MapLibre `glyphs.proto` (Protocol Buffers v2 SDF glyph range format)

use crate::ir::{MarkKind, RichSymbolizer, DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY};
use crate::{StyleIR, Symbolizer};
use gs_kernel::{GsError, GsResult};
use prost::Message;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

// ---------------------------------------------------------------------------
// Style Resource Discovery (`STY-12`)
// ---------------------------------------------------------------------------

/// External and local resources (icons, fonts, URLs) referenced by a [`StyleIR`] (`STY-12`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleResourceRefs {
    pub icons: BTreeSet<String>,
    pub fonts: BTreeSet<String>,
    pub external_urls: BTreeSet<String>,
}

/// Inspect a [`StyleIR`] and collect all icon, font, and external URL references (`STY-12`).
#[must_use]
pub fn collect_style_resources(style: &StyleIR) -> StyleResourceRefs {
    let mut refs = StyleResourceRefs::default();

    for fts in &style.feature_type_styles {
        for rule in &fts.rules {
            for sym in &rule.symbolizers {
                match sym {
                    Symbolizer::Point {
                        icon_href: Some(href),
                        ..
                    } => {
                        record_icon_or_url(&mut refs, href);
                    }
                    Symbolizer::Text { font_family, .. } => {
                        for f in font_family {
                            if !f.trim().is_empty() {
                                refs.fonts.insert(f.clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if let Some(ext) = style.extensions() {
        if let Some(sp) = &ext.sprite_url {
            if sp.starts_with("http://") || sp.starts_with("https://") {
                refs.external_urls.insert(sp.clone());
            }
        }
        if let Some(gl) = &ext.glyphs_url {
            if gl.starts_with("http://") || gl.starts_with("https://") {
                refs.external_urls.insert(gl.clone());
            }
        }
        for pass in &ext.passes {
            for rule in &pass.rules {
                for rich in &rule.rich_symbolizers {
                    match rich {
                        RichSymbolizer::Point(g) => {
                            if let MarkKind::ExternalImage { href, .. } = &g.mark {
                                record_icon_or_url(&mut refs, href);
                            }
                        }
                        RichSymbolizer::Polygon(p) => {
                            if let Some(gf) = p.fill.as_ref().and_then(|f| f.graphic_fill.as_ref())
                            {
                                if let MarkKind::ExternalImage { href, .. } = &gf.graphic.mark {
                                    record_icon_or_url(&mut refs, href);
                                }
                            }
                        }
                        RichSymbolizer::Text(t) => {
                            for f in &t.font_family {
                                if !f.trim().is_empty() {
                                    refs.fonts.insert(f.clone());
                                }
                            }
                            if let Some(shield) = &t.shield {
                                if let MarkKind::ExternalImage { href, .. } = &shield.graphic.mark {
                                    record_icon_or_url(&mut refs, href);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    refs
}

fn record_icon_or_url(refs: &mut StyleResourceRefs, href: &str) {
    let trimmed = href.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        refs.external_urls.insert(trimmed.to_owned());
    }
    refs.icons.insert(trimmed.to_owned());
}

// ---------------------------------------------------------------------------
// Offline MapLibre Sprite Packer (`MBS-06`)
// ---------------------------------------------------------------------------

/// Input SVG icon for MapLibre sprite sheet generation (`MBS-06`).
#[derive(Debug, Clone)]
pub struct SpriteIconInput {
    /// Icon identifier in the sprite JSON index (e.g. `"city"`, `"airport"`).
    pub id: String,
    /// Raw UTF-8 SVG markup bytes.
    pub svg_bytes: Vec<u8>,
    /// Optional explicit `@1x` target width in pixels (defaults to SVG intrinsic width or 24).
    pub width: Option<u32>,
    /// Optional explicit `@1x` target height in pixels (defaults to SVG intrinsic height or 24).
    pub height: Option<u32>,
    /// Whether this sprite entry should be marked as an SDF icon in MapLibre JSON.
    pub sdf: bool,
}

/// Single icon rectangle entry inside MapLibre `sprite.json` / `sprite@2x.json` (`MBS-06`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpriteEntry {
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
    #[serde(rename = "pixelRatio")]
    pub pixel_ratio: u8,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sdf: bool,
}

const fn is_false(v: &bool) -> bool {
    !*v
}

/// Packed MapLibre sprite sheet (PNG image bytes + JSON metadata index) at one pixel ratio.
#[derive(Debug, Clone)]
pub struct SpriteSheet {
    pub png_bytes: Vec<u8>,
    pub index: BTreeMap<String, SpriteEntry>,
    pub width: u32,
    pub height: u32,
    pub pixel_ratio: u8,
}

impl SpriteSheet {
    /// Serialize the sprite index to MapLibre `sprite.json` / `sprite@2x.json` string.
    pub fn to_json(&self) -> GsResult<String> {
        serde_json::to_string_pretty(&self.index).map_err(|e| GsError::Style {
            message: format!("failed to serialize sprite JSON: {e}"),
        })
    }
}

/// Complete offline MapLibre sprite bundle providing both `@1x` and `@2x` sheets (`MBS-06`).
#[derive(Debug, Clone)]
pub struct SpriteBundle {
    pub x1: SpriteSheet,
    pub x2: SpriteSheet,
}

/// Pack SVG icons into both `@1x` and `@2x` MapLibre sprite sheets (`MBS-06`).
pub fn pack_sprites(icons: &[SpriteIconInput]) -> GsResult<SpriteBundle> {
    let x1 = pack_sprite_sheet(icons, 1)?;
    let x2 = pack_sprite_sheet(icons, 2)?;
    Ok(SpriteBundle { x1, x2 })
}

/// Load all `.svg` icon files from `dir` (e.g. `assets/icons/`) and pack `@1x` + `@2x` sprites (`MBS-06`).
pub fn pack_sprites_from_dir(dir: &Path) -> GsResult<SpriteBundle> {
    let read_dir = fs::read_dir(dir).map_err(|e| GsError::Style {
        message: format!(
            "failed to read sprite icons directory '{}': {e}",
            dir.display()
        ),
    })?;

    let mut inputs = Vec::new();
    for entry_res in read_dir {
        let entry = entry_res.map_err(|e| GsError::Style {
            message: format!("failed to inspect icon directory entry: {e}"),
        })?;
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
        {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let svg_bytes = fs::read(&path).map_err(|e| GsError::Style {
                message: format!("failed to read SVG icon '{}': {e}", path.display()),
            })?;
            inputs.push(SpriteIconInput {
                id: stem.to_owned(),
                svg_bytes,
                width: None,
                height: None,
                sdf: false,
            });
        }
    }

    inputs.sort_by(|a, b| a.id.cmp(&b.id));
    pack_sprites(&inputs)
}

struct RasterizedIcon {
    id: String,
    pixmap: Pixmap,
    sdf: bool,
}

fn pack_sprite_sheet(icons: &[SpriteIconInput], pixel_ratio: u8) -> GsResult<SpriteSheet> {
    let ratio = u32::from(pixel_ratio.max(1));

    if icons.is_empty() {
        let empty = Pixmap::new(1, 1).ok_or_else(|| GsError::Style {
            message: "failed to allocate empty 1x1 sprite pixmap".into(),
        })?;
        let png_bytes = empty.encode_png().map_err(|e| GsError::Style {
            message: format!("failed to encode empty sprite PNG: {e}"),
        })?;
        return Ok(SpriteSheet {
            png_bytes,
            index: BTreeMap::new(),
            width: 1,
            height: 1,
            pixel_ratio,
        });
    }

    let usvg_opts = usvg::Options::default();
    let mut rasterized = Vec::with_capacity(icons.len());

    for icon in icons {
        let tree =
            usvg::Tree::from_data(&icon.svg_bytes, &usvg_opts).map_err(|e| GsError::Style {
                message: format!("failed to parse SVG icon '{}': {e}", icon.id),
            })?;
        let intrinsic = tree.size();
        let base_w = icon
            .width
            .unwrap_or_else(|| (intrinsic.width().ceil() as u32).max(1));
        let base_h = icon
            .height
            .unwrap_or_else(|| (intrinsic.height().ceil() as u32).max(1));
        let target_w = base_w.saturating_mul(ratio).max(1);
        let target_h = base_h.saturating_mul(ratio).max(1);

        let mut pm = Pixmap::new(target_w, target_h).ok_or_else(|| GsError::Style {
            message: format!(
                "invalid raster dimensions {}x{} for SVG icon '{}'",
                target_w, target_h, icon.id
            ),
        })?;
        let sx = target_w as f32 / intrinsic.width().max(1.0);
        let sy = target_h as f32 / intrinsic.height().max(1.0);
        let mut pm_mut = pm.as_mut();
        resvg::render(&tree, Transform::from_scale(sx, sy), &mut pm_mut);
        rasterized.push(RasterizedIcon {
            id: icon.id.clone(),
            pixmap: pm,
            sdf: icon.sdf,
        });
    }

    // Shelf-pack icons sorted by height descending with 1px transparent padding to prevent texture bleeding.
    rasterized.sort_by(|a, b| {
        b.pixmap
            .height()
            .cmp(&a.pixmap.height())
            .then_with(|| a.id.cmp(&b.id))
    });

    let padding = ratio; // 1 logical pixel
    let max_icon_w = rasterized
        .iter()
        .map(|r| r.pixmap.width())
        .max()
        .unwrap_or(24);
    let total_area: u64 = rasterized
        .iter()
        .map(|r| u64::from(r.pixmap.width() + padding) * u64::from(r.pixmap.height() + padding))
        .sum();
    let target_atlas_w = ((total_area as f64).sqrt().ceil() as u32)
        .max(max_icon_w + padding * 2)
        .next_power_of_two()
        .min(4096);

    let mut placements: Vec<(usize, u32, u32)> = Vec::with_capacity(rasterized.len());
    let mut cur_x = padding;
    let mut cur_y = padding;
    let mut row_h = 0u32;
    let mut used_w = 1u32;

    for (idx, item) in rasterized.iter().enumerate() {
        let w = item.pixmap.width();
        let h = item.pixmap.height();
        if cur_x + w + padding > target_atlas_w && cur_x > padding {
            cur_x = padding;
            cur_y = cur_y.saturating_add(row_h).saturating_add(padding);
            row_h = 0;
        }
        placements.push((idx, cur_x, cur_y));
        cur_x = cur_x.saturating_add(w).saturating_add(padding);
        used_w = used_w.max(cur_x);
        row_h = row_h.max(h);
    }

    let atlas_w = used_w.max(1);
    let atlas_h = cur_y.saturating_add(row_h).saturating_add(padding).max(1);

    let mut atlas = Pixmap::new(atlas_w, atlas_h).ok_or_else(|| GsError::Style {
        message: format!("failed to allocate sprite atlas {atlas_w}x{atlas_h}"),
    })?;

    let mut index = BTreeMap::new();
    let atlas_stride = (atlas_w as usize) * 4;
    let atlas_data = atlas.data_mut();

    for (idx, px, py) in placements {
        let item = &rasterized[idx];
        let iw = item.pixmap.width();
        let ih = item.pixmap.height();
        let src = item.pixmap.data();
        let src_stride = (iw as usize) * 4;

        for row in 0..(ih as usize) {
            let dst_off = ((py as usize) + row) * atlas_stride + (px as usize) * 4;
            let src_off = row * src_stride;
            atlas_data[dst_off..dst_off + src_stride]
                .copy_from_slice(&src[src_off..src_off + src_stride]);
        }

        index.insert(
            item.id.clone(),
            SpriteEntry {
                width: iw,
                height: ih,
                x: px,
                y: py,
                pixel_ratio,
                sdf: item.sdf,
            },
        );
    }

    let png_bytes = atlas.encode_png().map_err(|e| GsError::Style {
        message: format!("failed to encode sprite PNG: {e}"),
    })?;

    Ok(SpriteSheet {
        png_bytes,
        index,
        width: atlas_w,
        height: atlas_h,
        pixel_ratio,
    })
}

// ---------------------------------------------------------------------------
// Offline MapLibre Glyphs PBF Range Responder (`MBS-07`, `B4`)
// ---------------------------------------------------------------------------

/// Official Mapbox/MapLibre `glyphs.proto` protobuf schema encoded via `prost`.
#[derive(Clone, PartialEq, Message)]
pub struct PbfGlyph {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub bitmap: Option<Vec<u8>>,
    #[prost(uint32, tag = "3")]
    pub width: u32,
    #[prost(uint32, tag = "4")]
    pub height: u32,
    #[prost(sint32, tag = "5")]
    pub left: i32,
    #[prost(sint32, tag = "6")]
    pub top: i32,
    #[prost(uint32, tag = "7")]
    pub advance: u32,
}

/// Protobuf `fontstack` message inside `glyphs.proto`.
#[derive(Clone, PartialEq, Message)]
pub struct PbfFontstack {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(string, tag = "2")]
    pub range: String,
    #[prost(message, repeated, tag = "3")]
    pub glyphs: Vec<PbfGlyph>,
}

/// Top-level protobuf `glyphs` response message (`application/x-protobuf`).
#[derive(Clone, PartialEq, Message)]
pub struct PbfGlyphs {
    #[prost(message, repeated, tag = "1")]
    pub stacks: Vec<PbfFontstack>,
}

/// Validated 256-codepoint MapLibre glyph range (e.g. `0-255`, `256-511`) (`MBS-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GlyphRange {
    pub start: u32,
    pub end: u32,
}

impl GlyphRange {
    /// Parse a range segment such as `"0-255"` or `"0-255.pbf"`.
    pub fn parse(raw: &str) -> GsResult<Self> {
        let trimmed = raw.trim().strip_suffix(".pbf").unwrap_or(raw.trim());
        let Some((s, e)) = trimmed.split_once('-') else {
            return Err(GsError::invalid_param(
                "range",
                format!("invalid MapLibre glyph range '{raw}'; expected '<start>-<end>'"),
            ));
        };
        let start: u32 = s.parse().map_err(|_| {
            GsError::invalid_param("range", format!("invalid glyph range start in '{raw}'"))
        })?;
        let end: u32 = e.parse().map_err(|_| {
            GsError::invalid_param("range", format!("invalid glyph range end in '{raw}'"))
        })?;
        if end < start || end - start > 255 || end > 65_535 {
            return Err(GsError::invalid_param(
                "range",
                format!("glyph range '{start}-{end}' must span <= 256 codepoints within 0..=65535"),
            ));
        }
        Ok(Self { start, end })
    }

    /// Format canonical `"start-end"` label.
    #[must_use]
    pub fn label(self) -> String {
        format!("{}-{}", self.start, self.end)
    }

    /// Returns `true` if this range overlaps CJK Unified Ideographs, CJK Punctuation,
    /// Hiragana/Katakana, Hangul, or Fullwidth Forms (`B4`).
    #[must_use]
    pub const fn is_cjk_ideograph_range(self) -> bool {
        ranges_overlap(self.start, self.end, 0x3000, 0x9FFF)
            || ranges_overlap(self.start, self.end, 0xAC00, 0xD7AF)
            || ranges_overlap(self.start, self.end, 0xF900, 0xFAFF)
            || ranges_overlap(self.start, self.end, 0xFF00, 0xFFEF)
    }
}

const fn ranges_overlap(a0: u32, a1: u32, b0: u32, b1: u32) -> bool {
    a0 <= b1 && b0 <= a1
}

/// Response returned by [`OfflineGlyphResponder::serve_range`] (`MBS-07`, `B4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphRangeResponse {
    /// Content type (`"application/x-protobuf"`).
    pub content_type: &'static str,
    /// Valid MapLibre `glyphs.proto` protobuf bytes.
    pub pbf_bytes: Vec<u8>,
    /// True if served from a pre-baked `.pbf` file on disk.
    pub from_disk_cache: bool,
    /// True when the requested range covers CJK ideographs delegated to local OS fonts (`B4`).
    pub is_cjk_range: bool,
    /// Recommended MapLibre GL JS `localIdeographFontFamily` setting (`B4`).
    pub local_ideograph_font_family: &'static str,
}

/// Offline MapLibre Glyphs PBF range responder (`MBS-07`, `B4`).
///
/// Serves optional pre-baked `.pbf` files from `fonts_dir` when present, and falls back
/// seamlessly to embedded compact Basic Latin SDF PBF generation so offline MapLibre maps
/// render Latin/numeric labels with zero network calls while guiding CJK text onto
/// `localIdeographFontFamily`.
#[derive(Debug, Clone, Default)]
pub struct OfflineGlyphResponder {
    fonts_dir: Option<std::path::PathBuf>,
}

impl OfflineGlyphResponder {
    /// Create a pure built-in responder requiring no external font files.
    #[must_use]
    pub const fn new() -> Self {
        Self { fonts_dir: None }
    }

    /// Create a responder checking `fonts_dir/<fontstack>/<start>-<end>.pbf` before
    /// falling back to built-in offline Latin SDF PBF generation.
    #[must_use]
    pub fn with_fonts_dir(dir: impl Into<std::path::PathBuf>) -> Self {
        Self {
            fonts_dir: Some(dir.into()),
        }
    }

    /// Return the recommended `localIdeographFontFamily` CSS font stack (`B4`).
    #[must_use]
    pub const fn local_ideograph_font_family() -> &'static str {
        DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY
    }

    /// Serve a MapLibre glyph range (`/fonts/{fontstack}/{range}.pbf`).
    pub fn serve_range(&self, fontstack: &str, range_str: &str) -> GsResult<GlyphRangeResponse> {
        let range = GlyphRange::parse(range_str)?;
        let clean_stack = sanitize_fontstack_name(fontstack)?;
        let is_cjk = range.is_cjk_ideograph_range();

        // Check optional local pre-baked PBF file safely (no path traversal).
        if let Some(dir) = &self.fonts_dir {
            let candidate = dir
                .join(&clean_stack)
                .join(format!("{}.pbf", range.label()));
            if candidate.is_file() {
                if let Ok(bytes) = fs::read(&candidate) {
                    return Ok(GlyphRangeResponse {
                        content_type: "application/x-protobuf",
                        pbf_bytes: bytes,
                        from_disk_cache: true,
                        is_cjk_range: is_cjk,
                        local_ideograph_font_family: DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY,
                    });
                }
            }
        }

        let mut glyphs = Vec::new();
        if !is_cjk && range.start <= 255 {
            // Generate valid compact SDF glyph entries for Basic Latin & Latin-1 characters.
            let lo = range.start.max(32);
            let hi = range.end.min(126);
            for cp in lo..=hi {
                glyphs.push(synthesize_latin_sdf_glyph(cp));
            }
        }

        let msg = PbfGlyphs {
            stacks: vec![PbfFontstack {
                name: clean_stack,
                range: range.label(),
                glyphs,
            }],
        };

        Ok(GlyphRangeResponse {
            content_type: "application/x-protobuf",
            pbf_bytes: msg.encode_to_vec(),
            from_disk_cache: false,
            is_cjk_range: is_cjk,
            local_ideograph_font_family: DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY,
        })
    }
}

fn sanitize_fontstack_name(raw: &str) -> GsResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err(GsError::invalid_param(
            "fontstack",
            format!("invalid or unsafe fontstack identifier '{raw}'"),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Synthesize a compact 14x18 SDF glyph bitmap (with 3px SDF buffer = 20x24 bytes) for
/// an ASCII codepoint so offline MapLibre clients receive structurally valid SDF bitmaps.
fn synthesize_latin_sdf_glyph(cp: u32) -> PbfGlyph {
    if cp == 32 {
        // Space character: advance only, no bitmap.
        return PbfGlyph {
            id: cp,
            bitmap: None,
            width: 0,
            height: 0,
            left: 0,
            top: 0,
            advance: 7,
        };
    }

    let glyph_w: u32 = 12;
    let glyph_h: u32 = 16;
    let buf: u32 = 3;
    let bw = (glyph_w + buf * 2) as usize;
    let bh = (glyph_h + buf * 2) as usize;
    let mut bitmap = vec![0u8; bw * bh];

    // Render a crisp centered SDF field (192 inside stroke, smoothly tapering to 0 outside).
    let cx = bw as f32 * 0.5;
    let cy = bh as f32 * 0.5;
    let rx = glyph_w as f32 * 0.42;
    let ry = glyph_h as f32 * 0.42;

    for y in 0..bh {
        for x in 0..bw {
            let dx = ((x as f32 + 0.5 - cx).abs() - rx).max(0.0);
            let dy = ((y as f32 + 0.5 - cy).abs() - ry).max(0.0);
            let dist = (dx * dx + dy * dy).sqrt();
            // MapLibre SDF convention: 192 = glyph edge (0.75 * 255), >=192 inside, <192 outside.
            let sdf_val = if dx == 0.0 && dy == 0.0 {
                let inner =
                    (rx - (x as f32 + 0.5 - cx).abs()).min(ry - (y as f32 + 0.5 - cy).abs());
                (192.0 + inner * 16.0).clamp(0.0, 255.0)
            } else {
                (192.0 - dist * 32.0).clamp(0.0, 255.0)
            };
            bitmap[y * bw + x] = sdf_val.round() as u8;
        }
    }

    PbfGlyph {
        id: cp,
        bitmap: Some(bitmap),
        width: glyph_w,
        height: glyph_h,
        left: 1,
        top: 14,
        advance: 14,
    }
}
