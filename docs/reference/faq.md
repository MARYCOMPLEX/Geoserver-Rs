# Frequently Asked Questions and Troubleshooting

## Installation and Startup

### Q1: Does GeoServer-RS require Java, GDAL, or PROJ to be installed?
**No.** The default build produces a statically linked pure-Rust binary with embedded `geo`, `i_overlay`, `proj4rs` (including an offline EPSG/CGCS2000 registry), `tiny-skia`, `cosmic-text`, and SQLite. Enabling the optional `--features gdal-ext` bridge is only necessary when ingesting uncommon legacy raster or CAD formats not covered by native pure-Rust readers.

### Q2: How do I recover if I lost the first-boot administrator password for `gs-server`?
Run the CLI password reset subcommand to generate or set a new Argon2id-hashed password for `admin`:

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### Q3: Why does launching `gs-desktop.exe` on Windows not open a second window?
`gs-desktop` enforces a single-instance lock to protect the local SQLite catalog from concurrent process corruption. If **Minimize to System Tray on Close** is enabled, launching `gs-desktop.exe` focuses and restores the existing window. You can also right-click the system tray icon and choose **Open Workbench** or **Quit**.

---

## Rendering and Styling

### Q4: Why are `EPSG:4326` WMS 1.3.0 requests blank or displaced?
Per the official OGC WMS 1.3.0 specification, `EPSG:4326` uses **latitude-first axis order (`ymin,xmin,ymax,xmax`)**, whereas WMS 1.1.1 and `CRS:84` use **longitude-first order (`xmin,ymin,xmax,ymax`)**. GeoServer-RS strictly follows the OGC specification. If a client sends longitude-first coordinates, specify `CRS=CRS:84` or `VERSION=1.1.1`.

### Q5: Will CJK or multilingual map labels render as missing-glyph boxes inside minimal Linux containers?
**No.** The server embeds a compact fallback font and automatically discovers system fonts plus managed fonts in `<data_dir>/fonts/`. You can also upload custom `.ttf` or `.otf` typefaces (such as Noto Sans CJK) in the **Icons & Fonts** view for immediate use by the renderer.

### Q6: Is a minor difference in label placement between the MapLibre canvas and server WMS imagery expected?
**Yes.** Browser-side MapLibre GL JS renders fast WebGL SDF approximations, whereas `gs-render` on the server performs authoritative `tiny-skia` + `cosmic-text` + `rstar` collision-avoidance placement. Use the **Authoritative Server Preview** or **Swipe Comparison** mode in Map Studio and Style Studio to verify exact server output prior to publishing.

---

## Security and Migration

### Q7: How can desktop users share layers securely over a local network?
Enabling **LAN Sharing** in **System Settings** or the system tray switches the supervised `gs-server` bind address to `0.0.0.0` and **enforces authentication across all endpoints** to prevent unauthenticated access. Issue least-privilege, time-bounded API keys to teammates from the **Security & Keys** view.

### Q8: Do existing QGIS or OpenLayers clients require code changes after migrating from Java GeoServer?
OGC service paths (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts`, and per-workspace virtual services) remain compatible, so mapping clients generally switch over without modification. Only automated administration scripts calling legacy XML `/geoserver/rest/*` endpoints must be updated to target the strongly typed JSON `/api/v1/*` API.
