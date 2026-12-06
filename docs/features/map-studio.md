# Interactive Map Studio

**Map Studio** provides an integrated canvas for cartographic verification, multi-layer composition, and attribute inspection. It combines locally bundled **MapLibre GL JS** with real-time **WMS and MVT tiles** produced by the pure-Rust `gs-render` engine, supporting WebGL hardware acceleration with automatic fallback to authoritative server-rendered imagery on headless or software-rendered systems.

---

## Live Screenshots (Dark and Light Themes)

### Obsidian Dark Theme

![Interactive Map Studio canvas in Obsidian Dark theme showing multi-layer overlay and GIS HUD](/images/en/04-map-studio-dark.webp)

### WCAG AA Daylight Theme

![Interactive Map Studio canvas in WCAG AA Daylight theme](/images/en/05-map-studio-light.webp)

---

## Core Capabilities

1. **Multi-Layer Stacking and Visibility Control**:
   - Toggle any published vector layer, raster layer, or layer group from the left layer tree, reorder drawing precedence, adjust per-layer opacity sliders, override active styles, and jump directly to layer extents via **Zoom to Layer**.
2. **Client Preview vs. Authoritative Server Rendering Swipe Comparison**:
   - Enable split-screen swipe mode to compare two style revisions side by side or compare WebGL vector tile previews against authoritative server-side `tiny-skia` WMS raster output at the pixel level before publishing.
3. **Pixel-Accurate Feature Inspection (`GetFeatureInfo`)**:
   - Clicking any location on the map dispatches an OGC WMS `GetFeatureInfo` request. The server automatically expands hit-testing buffers according to symbol size, supports both vector attributes and raster band pixel sampling, and renders structured results in the right-hand inspector overlay.
4. **Live CQL2 Dynamic Filtering**:
   - Apply standard `CQL2` filter expressions (for example `PERSONS > 5000000` or spatial predicates such as `S_INTERSECTS(...)`) directly from the workbench to filter rendered features without altering underlying stores or creating duplicate layers.
5. **Floating GIS HUD and Quick Export**:
   - Continuously displays the active CRS (such as `EPSG:3857` or `EPSG:4326`), live pointer coordinates, OGC scale denominator, and zoom level.
   - Copies ready-to-use WMS, WMTS, XYZ, or TileJSON URLs for the current viewport, or exports a native **QGIS (`.qgs`)** project file.
