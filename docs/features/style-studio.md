# Style Studio

**Style Studio** replaces manual, unvalidated XML editing with an integrated cartographic authoring environment combining a **visual classification wizard, offline Monaco Editor, bidirectional SLD and MapLibre conversion with diagnostics, authoritative live server rendering, and immutable version rollback**.

---

## Live Screenshots (Dark and Light Themes)

### Obsidian Dark Theme

![Style Studio in Obsidian Dark theme with Monaco Editor, diagnostic report, and live server preview](/images/en/06-style-studio-dark.webp)

### WCAG AA Daylight Theme

![Style Studio in WCAG AA Daylight theme](/images/en/07-style-studio-light.webp)

---

## Core Capabilities

1. **Unified `StyleIR` Core with Native Dual-Format Storage**:
   - Natively supports **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** and **MapLibre Style Specification v8 (JSON)**.
   - Preserves original source formatting and comments upon save while compiling immediately to the strongly typed `StyleIR` consumed by `gs-render`.
2. **Bidirectional SLD and MapLibre Conversion with Diagnostic Reporting**:
   - Convert between SLD XML and MapLibre JSON directly from the toolbar.
   - Converts `ScaleDenominator` and `Zoom` levels using the OGC 0.28 mm standardized pixel size formula and emits a structured **Conversion Report** categorizing every rule as `Exact`, `Approximated`, or `Unsupported` (server-side only).
3. **Visual Style Forms and Classification Wizard**:
   - Configure fills, stroke widths, dash arrays, point markers, text labels with halos, and raster DEM `ColorMap` ramps through structured UI controls without memorizing XML tags.
   - Automatically generates equal-interval and quantile choropleth rules from numeric vector attributes (such as population, area, or elevation).
4. **Bundled Offline Monaco Code Editor**:
   - Embeds a 100% offline Monaco Editor (with local XML, JSON, and CQL2 workers) and `JetBrains Mono Variable`, supporting `Ctrl + S` saves, syntax highlighting, and inline diagnostic squiggles returned by the `gs-style` validator.
5. **Live Authoritative Server Preview and Version Rollback**:
   - Bind any catalog layer to the right-hand preview pane to invoke `/api/v1/styles/preview` and `GetLegendGraphic` on demand.
   - Every save records an immutable style revision, allowing side-by-side diff inspection and one-click rollback to prior versions.

> For the complete rule-by-rule SLD/SE and MapLibre compatibility specification, refer to the [Style Compatibility Reference](/STYLE_COMPATIBILITY).
