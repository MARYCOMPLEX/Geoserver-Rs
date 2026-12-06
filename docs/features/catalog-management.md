# Spatial Catalog Management (Workspaces, Stores, Layers, Layer Groups, Resources)

GeoServer-RS implements the established **Workspace -> Store -> Layer -> LayerGroup** four-tier catalog model. Metadata is persisted in **SQLite WAL** (single-node and desktop deployments) or **PostgreSQL** (multi-replica clusters), while the read path serves queries through `ArcSwap<CatalogSnapshot>` for **lock-free, nanosecond-scale snapshot reads**.

---

## 1. Workspaces (`/workspaces`)

![Workspaces management view showing namespace URIs and virtual service isolation settings](/images/en/08-workspaces.webp)

- **Namespace URI binding**: Each workspace binds a unique `namespace_uri` and exposes dedicated virtual service endpoints (such as `/geoserver/{workspace}/wms` and `/geoserver/{workspace}/wfs`).
- **Default and isolated workspaces (`isolated`)**: The default workspace allows omitting the workspace prefix in OGC requests. Marking a workspace as `isolated` restricts its resources exclusively to its virtual service endpoints, supporting multi-tenant segregation.

---

## 2. Stores (`/stores`)

![Stores management view listing vector, raster, tile, and database connections](/images/en/09-stores.webp)

- **Unified multimodal store abstraction**: Manages vector, raster, mosaic, pre-tiled, and cascading OGC stores in a single view: PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles, and cascading WMS/WMTS/WFS.
- **Connection testing and native discovery**: Validates store connectivity on demand, enumerates native tables or coverages, and supports one-click `batch-publish`.
- **Encrypted credentials**: Database passwords and remote service tokens are encrypted at rest with **AES-256-GCM** and redacted in all API responses so plaintext secrets are never returned to clients.

---

## 3. Layers (`/layers`)

![Layers catalog table with CRS indicators, default styles, and quick preview links](/images/en/10-layers.webp)

- **Multi-dimensional catalog search**: Filter published layers by workspace, store, layer type (vector, raster, tile), and enabled state. Each entry shows the qualified name (`ws:layer`), native CRS, default style, and bounding box status.
- **Publishing configuration**: Configure CRS reprojection policies, recompute native and WGS 84 bounds (`compute-bounds`), define `TIME` / `ELEVATION` dimensions, restrict exposed attributes, and set regex validation patterns for SQL View parameters.
- **Direct workbench links**: Every row provides direct actions to open the layer in **Map Studio** or **Style Studio**.

---

## 4. Layer Groups (`/layer-groups`)

![Layer Groups editor showing ordered member layers and OGC group mode selection](/images/en/11-layer-groups.webp)

- **Composite basemap orchestration**: Combine multiple vector layers, raster coverages, or nested layer groups in an explicit drawing order published as a single logical layer.
- **All five OGC LayerGroup modes**: Supports `SINGLE`, `OPAQUE`, `NAMED`, `CONTAINER`, and `EO` (Earth Observation) modes, with real-time composite map previews and merged legend graphics.

---

## 5. Icons, Symbols, and Offline Fonts (`/resources`)

![Icons, symbols, and offline fonts resource manager](/images/en/12-resources.webp)

- **Centralized offline cartographic assets**: Manage SVG/PNG point markers, custom `.ttf`/`.otf` font files, and MiniJinja templates for `GetFeatureInfo` HTML output.
- **Guaranteed offline glyph rendering**: Uploaded fonts are merged automatically with bundled open-source fallback fonts inside the `cosmic-text` text shaper and served locally via `/fonts/{fontstack}/{range}.pbf` and `/sprites/{style}` without external network access.
