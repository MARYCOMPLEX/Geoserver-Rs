# GeoServer-RS Style Engine & Format Compatibility Matrix

> **Decisions**: `D-05` (Unified `StyleIR`, Lossy SLD ↔ MapLibre Conversion with Conversion Report, Authoritative Server-Side Rendering)
> **Review Reference**: [SPEC_REVIEW.md](./SPEC_REVIEW.md) Issue `B5`
> **Backlog Coverage**: `STY-01`–`STY-15`, `SLD-01`–`SLD-12`, `MBS-01`–`MBS-08`, `LBL-01`–`LBL-13`, `DOC-05`

---

## 1. Core Architectural Contract

1. **`StyleIR` is the Single Source of Truth**: Both **OGC SLD 1.0 / SE 1.1 XML** and **MapLibre Style Specification v8 JSON** are import/export frontends targeting the strongly typed `StyleIR` stored in `styles.compiled_ir_json`. Original source text (`styles.raw_content`) is preserved verbatim with comments and formatting.
2. **Conversion Is Explicitly Lossy**: SLD (nested rules, multiple `FeatureTypeStyle` compositing passes, `ScaleDenominator`, `GraphicFill`, raster `ColorMap`, vendor options) and MapLibre Style (zoom-interpolated expressions, client-side vector tile `source-layer` layers, WebGL SDF text) have fundamentally different semantic models. Every import or conversion produces a machine-readable **Conversion Report** listing exact, approximated, and unsupported elements.
3. **Authoritative vs. Approximate Rendering**:
   - **Authoritative Preview**: Server-side CPU rendering via `tiny-skia` + `cosmic-text` + `rstar` collision avoidance (`WMS` / `WMTS` / `OGC API Maps` / `GetLegendGraphic`).
   - **Approximate Preview**: Client-side WebGL rendering via MapLibre GL JS in GeoServer-RS Studio. Pixel-identical output and identical label placement between client WebGL and server `tiny-skia` are **explicitly not guaranteed**; the Studio UI clearly labels vector preview as *Approximate* and provides a one-click split/swipe comparison against the authoritative server raster render.

---

## 2. Zoom Level ↔ Scale Denominator Conversion (`STY-07`)

SLD expresses visibility thresholds using **Scale Denominator** (`MinScaleDenominator` / `MaxScaleDenominator`), whereas MapLibre uses **Zoom Level** (`minzoom` / `maxzoom`). GeoServer-RS standardizes conversion using the **OGC standard pixel size** of $0.28\text{ mm}$ ($0.00028\text{ m}$, corresponding to $\approx 90.714\text{ DPI}$):

### Formula (Web Mercator `EPSG:3857`)
For Earth equatorial circumference $C = 2\pi R \approx 40{,}075{,}016.686\text{ m}$, tile size $T \in \{256, 512\}\text{ px}$, and reference latitude $\phi$ (default equator $\phi = 0^\circ$ during static style conversion):

$$\text{Resolution}(z, \phi) = \frac{C \cdot \cos(\phi)}{T \cdot 2^z} \quad [\text{m/px}]$$

$$\text{ScaleDenominator}(z, \phi) = \frac{\text{Resolution}(z, \phi)}{0.00028}$$

$$z(\text{Scale}, \phi) = \log_2\!\left(\frac{C \cdot \cos(\phi)}{T \cdot 0.00028 \cdot \text{Scale}}\right)$$

### Important Practical Caveats
- **256 px vs. 512 px Tile Offset**: MapLibre Style JSON assumes **512 px** vector tiles by default, whereas classic WMTS/WMS tile grids often use **256 px**. Converting between 256 px and 512 px shifts $z$ by exactly **1.0 zoom level** ($z_{512} = z_{256} - 1$). `gs-style` explicitly tracks `tile_size` during conversion.
- **Latitude Dependence**: In Web Mercator, ground scale varies by $\cos(\phi)$. A rule converted statically at $\phi = 0^\circ$ triggers at slightly different ground scales at high latitudes (e.g., at $60^\circ\text{N}$, $\cos(60^\circ) = 0.5$, a full 1-zoom difference). Server-side WMS rendering always computes true scale denominator from the request BBOX, CRS, and DPI.

| Zoom (256 px tile) | Zoom (512 px MapLibre) | Scale Denominator (at Equator, 0.28 mm/px) |
| :---: | :---: | ---: |
| `0` | — | `559,082,264` |
| `5` | `4` | `17,471,321` |
| `10` | `9` | `545,979` |
| `14` | `13` | `34,124` |
| `18` | `17` | `2,133` |

---

## 3. Conversion Report Schema (`STY-09`)

Every SLD ↔ `StyleIR` ↔ MapLibre conversion emits a structured diagnostic report:

```json
{
  "source_format": "SLD_10",
  "target_format": "MAPLIBRE_JSON",
  "summary": {
    "exact": 14,
    "approximated": 3,
    "unsupported": 1
  },
  "diagnostics": [
    {
      "severity": "approximated",
      "code": "SCALE_LATITUDE_DEPENDENT",
      "location": "FeatureTypeStyle[0]/Rule[2]/MaxScaleDenominator",
      "message": "Converted MaxScaleDenominator=50000 to minzoom=12.45 (512px tile, equator reference); Mercator latitude scaling differs away from equator."
    },
    {
      "severity": "unsupported",
      "code": "RASTER_COLORMAP_UNSUPPORTED_IN_MAPLIBRE",
      "location": "FeatureTypeStyle[1]/Rule[0]/RasterSymbolizer/ColorMap",
      "message": "Dynamic SLD Raster ColorMap cannot be natively expressed in MapLibre raster layers; use WMS/OGC API Maps raster rendering."
    }
  ]
}
```

---

## 4. Element-by-Element Compatibility Matrix (`DOC-05`)

Legend: **Full** = lossless / exact support | **Approx** = supported with documented approximation (logged in Conversion Report) | **Server-Only** = rendered accurately by `gs-render`, cannot export natively to MapLibre | **Unsupported** = ignored with warning in Conversion Report.

### 4.1 Structure, Rules & Filters

| Feature | SLD 1.0 / SE 1.1 → `StyleIR` | `StyleIR` → MapLibre v8 | MapLibre v8 → `StyleIR` | Server `gs-render` |
| :--- | :---: | :---: | :---: | :---: |
| Single `FeatureTypeStyle` & flat `Rule`s | Full | Full | Full | Full |
| Multiple `FeatureTypeStyle` (z-pass compositing, e.g., road casings) | Full | Full (flattened ordered layers) | Full | Full |
| `MinScaleDenominator` / `MaxScaleDenominator` ↔ `minzoom` / `maxzoom` | Full | Approx (equator reference) | Approx | Full |
| `ElseFilter` | Full | Approx (negated filter) | N/A | Full |
| OGC Filter / CQL2 attribute predicates (`=`, `!=`, `<`, `IN`, `AND`, `OR`) | Full | Full (`["all", ...]`, `["=="]` etc.) | Full | Full |
| Spatial predicates inside style Rule filters (`INTERSECTS`, `DWITHIN`) | Full | Unsupported (client MVT limitation) | Unsupported | Full |
| Dynamic `env()` function parameters | Full | Approx (substituted with defaults) | Approx | Full |
| `Recode` / `Categorize` / `Interpolate` functions | Full | Full (`match` / `step` / `interpolate`) | Full | Full |
| Rendering Transformations (`<Transformation>` heatmap/contours/cluster) | Full | Unsupported (except `heatmap` Approx) | Approx (`heatmap`) | Full |

### 4.2 Vector Symbolizers (Fill, Stroke, Point, Circle)

| Feature | SLD 1.0 / SE 1.1 → `StyleIR` | `StyleIR` → MapLibre v8 | MapLibre v8 → `StyleIR` | Server `gs-render` |
| :--- | :---: | :---: | :---: | :---: |
| Solid Polygon Fill (`fill`, `fill-opacity`) | Full | Full (`fill` layer) | Full | Full |
| Pattern / GraphicFill (`fill-pattern`) | Full | Approx (rasterized to sprite) | Full | Full |
| Stroke color, width, opacity, linejoin, linecap | Full | Full (`line` layer) | Full | Full |
| Dash arrays (`stroke-dasharray`) & dash offset | Full | Approx (offset ignored in MapLibre) | Full | Full |
| Perpendicular line offset (`line-offset`) | Full | Full | Full | Full |
| Multi-stroke / casing / hatched lines | Full | Full (multiple layers) | Full | Full |
| Well-known Marks (`circle`, `square`, `triangle`, `star`, `cross`, `x`) | Full | Full (`circle` or sprite `symbol`) | Full | Full |
| WKT geometry marks (`wkt://...`) | Full | Approx (baked to sprite) | N/A | Full |
| External SVG / PNG `ExternalGraphic` | Full | Full (packed into `/sprites`) | Full | Full |
| MapLibre `background` layer | N/A | Full | Full | Full |
| MapLibre `fill-extrusion` (3D buildings) | N/A | Full | Approx (2D flat fill fallback) | Approx (2D flat fill) |

### 4.3 Labeling & Text Symbolizers (`LBL-01`–`LBL-13`)

| Feature | SLD 1.0 / SE 1.1 → `StyleIR` | `StyleIR` → MapLibre v8 | MapLibre v8 → `StyleIR` | Server `gs-render` |
| :--- | :---: | :---: | :---: | :---: |
| Font family, size, weight, color, opacity | Full | Full | Full | Full |
| Text Halo (`fill`, `radius`) | Full | Full (`text-halo-*`) | Full | Full |
| Point placement (anchor, offset, rotation) | Full | Full | Full | Full |
| Line placement & curved `followLine` (`symbol-placement: line`) | Full | Full | Full | Full (custom glyph-run path layout) |
| Polygon interior placement (`Polylabel` / pole of inaccessibility) | Full | Full | Full | Full |
| Global cross-layer collision detection (`conflictResolution`) | Full | Approx (different client algorithm) | Approx | Full (`rstar` R-tree) |
| Vendor options: `group`, `spaceAround`, `repeat`, `autoWrap`, `priority`, `maxDisplacement`, `goodnessOfFit`, `partials`, `labelAllGroup` | Full | Partial Approx (mapped where MapLibre supports `symbol-spacing`, `text-padding`, `text-max-width`, `symbol-sort-key`) | Partial | Full |
| Shield / Graphic background behind label | Full | Approx (`icon-text-fit`) | Approx | Full |
| CJK / Arabic / Devanagari BiDi & complex text shaping | Full | Approx (CJK via `localIdeographFontFamily`) | Approx | Full (`cosmic-text` + embedded fallback fonts) |

### 4.4 Raster Symbolizers (`RRND-01`–`RRND-12`)

| Feature | SLD 1.0 / SE 1.1 → `StyleIR` | `StyleIR` → MapLibre v8 | MapLibre v8 → `StyleIR` | Server `gs-render` |
| :--- | :---: | :---: | :---: | :---: |
| Raster opacity, brightness, contrast, saturation | Full | Full (`raster` layer) | Full | Full |
| `ChannelSelection` (RGB / Gray band mapping) | Full | Server-Only | N/A | Full |
| `ColorMap` (`ramp`, `intervals`, `values` + opacity stops) | Full | Server-Only | N/A | Full |
| `ContrastEnhancement` (MinMax, Percentile, StdDev, Gamma, Histogram) | Full | Server-Only | N/A | Full |
| `ShadedRelief` / `hillshade` | Full | Approx (`hillshade` DEM source) | Approx | Full |

---

## 5. Offline Glyphs & Sprites for MapLibre (`MBS-06`, `MBS-07`, `OFF-04`, `OFF-05`)

To stay 100% air-gapped without bloating the server binary with tens of megabytes of CJK SDF glyph PBFs:
- **Latin & Symbol Glyphs**: Served locally from `/fonts/{fontstack}/{range}.pbf` using embedded compact PBF ranges.
- **CJK Ideographs**: MapLibre GL JS in GeoServer-RS Studio and exported MapLibre styles configure `localIdeographFontFamily: "'PingFang SC', 'Microsoft YaHei', 'Noto Sans CJK SC', sans-serif"`, delegating CJK glyph rasterization directly to the client OS fonts.
- **Server-Side Raster Text**: Uses `cosmic-text` backed by embedded fallback fonts (ASCII + common CJK subset), host OS font discovery, and `<data_dir>/fonts/` overrides — guaranteeing zero missing-glyph tofu boxes even inside minimal Distroless Linux containers.
- **Sprites**: GeoServer-RS dynamically packs referenced SVG/PNG symbols into `@1x` and `@2x` sprite sheets served from `/sprites/{style}.png` and `/sprites/{style}.json`.
