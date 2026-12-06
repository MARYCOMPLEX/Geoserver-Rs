# Home Dashboard and One-Click Data Import

GeoServer-RS Studio streamlines spatial server onboarding by replacing deeply nested legacy forms with a guided three-step workflow: **Import Data -> Inspect & Style -> Publish Standard Services**.

---

## 1. Home Dashboard (Dark and Light Themes)

### Obsidian Dark Theme

![GeoServer-RS Studio home dashboard in Obsidian Dark theme](/images/en/01-dashboard-dark.webp)

### WCAG AA Daylight Theme

![GeoServer-RS Studio home dashboard in WCAG AA Daylight theme](/images/en/02-dashboard-light.webp)

### Layout Overview

1. **Structured Sidebar Navigation (236 px fixed width)**:
   - **Workbench**: Dashboard, Import & Publish, Map Studio, Style Studio
   - **Spatial Data**: Workspaces, Stores, Layers, Layer Groups, Icons & Fonts
   - **Services & Operations**: Tile Cache, Background Tasks, Cluster Sync, Legacy Migration, Config Snapshots, OGC Demo
   - **System Governance**: Spatial ACL, Security & Keys, Services & Settings, Observability & About
2. **Three-Step Quick-Start Strip**:
   - **Step 1 (Import local geospatial data)**: Opens the drag-and-drop and zero-copy registration wizard; dropping files directly onto the card initiates ingestion.
   - **Step 2 (Inspect maps and edit styles)**: Launches Map Studio or Style Studio directly.
   - **Step 3 (Publish and distribute)**: Navigates to OGC Demo Builder and Cluster Sync.
3. **Operational KPI Summary Cards**: Four symmetrical cards reporting live counts of workspaces and stores, published layers and catalog revision (`rev`), total style definitions, and tile cache hit ratio and disk usage.
4. **Spatial Layers and Standard Service Endpoints (50/50 Split)**:
   - The left panel lists recently active layers with direct links to open them in Map Studio.
   - The right panel provides ready-to-copy **WMS 1.3.0, WFS 2.0.0, WMTS 1.0.0, and OGC API Features** endpoint URLs for QGIS, OpenLayers, MapLibre, and Leaflet.

---

## 2. Data Import Wizard and Zero-Copy Registration (`/import`)

![Data import wizard supporting drag-and-drop upload and local zero-copy registration](/images/en/03-import-wizard.webp)

### Supported Data Formats (Pure Rust by Default, Zero GDAL Dependency)

| Category | Formats | Notes |
| :--- | :--- | :--- |
| **Vector files** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Automatic inference of attribute schema, geometry type, and CRS (including `.prj` and `.cpg` CJK character encoding detection) |
| **Raster imagery** | GeoTIFF / COG (`.tif`/`.tiff`), ImageMosaic directories | Multi-band RGB, single-band elevation DEM, internal pyramid overviews, and NoData transparency masks |
| **Pre-tiled packages** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Direct passthrough serving of vector and raster tiles without re-rendering |
| **Spatial databases** | PostgreSQL / PostGIS | Configured via the Stores view; supports streaming queries on large tables and WFS-T transactional edits |

### Desktop vs. Browser Ingestion Modes

- **Desktop Workstation (`gs-desktop`) — Zero-Copy Local Registration**: Selecting or dropping multi-gigabyte local GeoTIFF or GeoPackage files registers the native file path via Tauri IPC without copying data or duplicating disk usage, publishing layers in milliseconds.
- **Web Browser — Chunked Resumable Upload**: Uploads files via `/api/v1/import/uploads` with chunk resumption and SHA-256 verification, automatically extracts Shapefile ZIP archives, computes spatial bounds, and publishes the store and layer in a single step.
