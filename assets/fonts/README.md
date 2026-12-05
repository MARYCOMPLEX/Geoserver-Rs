# Offline Font Discovery & Fallback Bundling (`assets/fonts/`)

GeoServer-RS renders vector labels server-side using `cosmic-text` (`gs-render`) and serves client-side Latin glyphs for MapLibre GL JS (`/fonts/{fontstack}/{range}.pbf`). To guarantee **zero tofu / missing-glyph boxes** for English and Chinese (CJK) cartographic labels in 100% air-gapped environments (including minimal Distroless Linux containers), font discovery follows a deterministic three-tier fallback chain.

---

## 1. Resolution Priority Order

1. **Data Directory Override (`<data_dir>/fonts/`)** — Highest priority (`OFF-12`). Administrators can drop custom `.ttf`, `.otf`, `.ttc`, or `.woff2` font files here to override any built-in or system font without rebuilding the binary.
2. **Embedded / Bundled OFL Fonts (`assets/fonts/bundled/`)** — Compiled into the binary via `rust-embed` when present at build time (`OFF-06`). Recommended for Distroless / scratch container builds where no `/usr/share/fonts` directory exists.
3. **Host OS System Font Directories** — Automatically scanned by `cosmic-text` (`fontdb`) at startup according to `assets/fonts/font_fallback_registry.json`:
   - **Windows**: `C:\Windows\Fonts`, `%LOCALAPPDATA%\Microsoft\Windows\Fonts`
   - **Linux**: `/usr/share/fonts`, `/usr/local/share/fonts`, `~/.local/share/fonts`, `~/.fonts`
   - **macOS**: `/System/Library/Fonts`, `/Library/Fonts`, `~/Library/Fonts`

---

## 2. MapLibre GL JS CJK Strategy (`OFF-05`, Spec §2.2 #8)

Generating full CJK SDF glyph PBF ranges (`0-255.pbf` through `65280-65535.pbf`) adds 30–60 MB per font weight. Instead, GeoServer-RS uses the hybrid offline strategy:

- **Latin, Punctuation & Symbols (`0-255`, `256-511`, `8192-8447`)**: Served directly from the local `/fonts/{fontstack}/{range}.pbf` endpoint (built from embedded OFL Latin fonts, < 200 KB total).
- **CJK Ideographs (Chinese, Japanese, Korean)**: MapLibre GL JS is configured with `localIdeographFontFamily` mapped to the local OS CJK fallback stack (`'Noto Sans CJK SC', 'Source Han Sans SC', 'Microsoft YaHei', 'PingFang SC', 'WenQuanYi Micro Hei', sans-serif`), ensuring instant offline CJK rendering with zero external requests and minimal binary size.
- **Authoritative Server-Side WMS/WMTS Labels**: Rendered directly by `cosmic-text` + `tiny-skia` using true outline `.ttf`/`.otf` fonts resolved via `font_fallback_registry.json`.

---

## 3. OFL Font Bundling Hook (For Air-Gapped / Distroless Builds)

To keep the source repository lightweight and free of large binary font blobs, `assets/fonts/bundled/` is intentionally empty in Git by default. Air-gapped release builds and Distroless container images populate `assets/fonts/bundled/` prior to `cargo build --release`:

```text
assets/fonts/bundled/
├── OFL.txt                          # Mandatory SIL Open Font License 1.1 notice
├── NotoSans-Regular.ttf             # Latin + Basic Symbols (SIL OFL 1.1)
├── NotoSans-Bold.ttf                # Latin Bold (SIL OFL 1.1)
└── NotoSansSC-Subset-Regular.otf    # GB2312 / General Standard Chinese subset (SIL OFL 1.1)
```

### Recommended Subsetting Command (Optional, Using `fonttools` / `pyftsubset`)

When preparing a compact Distroless image (< 4 MB CJK footprint covering ASCII + 6,763 GB2312 / 8,105 General Standard Chinese Characters):

```bash
pyftsubset NotoSansSC-Regular.otf \
  --unicodes="U+0020-007E,U+2000-206F,U+3000-303F,U+4E00-9FFF,U+FF00-FFEF" \
  --layout-features="kern,liga,ccmp,locl" \
  --output-file="assets/fonts/bundled/NotoSansSC-Subset-Regular.otf"
```

When `assets/fonts/bundled/` contains `.ttf`/`.otf` files, the Rust server (`gs-render`) registers them into `fontdb::Database` before scanning system paths, and CI copies `OFL.txt` into the release `NOTICE` bundle (Spec §11.3).

---

## 4. Machine-Readable Metadata

See [font_fallback_registry.json](./font_fallback_registry.json) for structured platform scan paths, semantic font family aliases (`sans`, `sans-cjk`, `serif`, `monospace`), MapLibre `localIdeographFontFamily` string, and OFL bundling hook declarations.
