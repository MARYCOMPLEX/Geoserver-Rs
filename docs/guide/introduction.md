# Introduction and Core Capabilities

**GeoServer-RS** is an open-source geospatial data server and dual-mode desktop GIS workstation implemented from scratch in **pure Rust**. Designed for both cloud-native clusters and air-gapped enterprise intranets, it implements classic OGC Web Services (OWS) alongside the modern OGC API suite, paired with **GeoServer-RS Studio**—an integrated web and desktop console supporting light and dark themes.

> [!NOTE] Clean-Room Implementation and Licensing
> GeoServer-RS is an independent clean-room implementation written strictly from public OGC specifications. It has **no affiliation, derivation, or shared code** with the OSGeo Java GeoServer project (GPL-2.0). GeoServer-RS is dual-licensed under **Apache-2.0 OR MIT**. See the [Clean-Room Development Policy](/CLEAN_ROOM_POLICY) for compliance details.

---

## Architectural Comparison

Traditional Java-based GIS servers carry operational overhead in memory footprint, cold-start latency, offline packaging, multi-node catalog consistency, and desktop authoring ergonomics. GeoServer-RS addresses these constraints at the engine level:

| Dimension | Traditional Java GIS Server | GeoServer-RS (Pure Rust) |
| :--- | :--- | :--- |
| **Runtime and dependencies** | Requires JDK, servlet container (Tomcat), JAI, and external native libraries | **Statically linked single binary** with zero JVM and zero external GDAL/PROJ shared libraries by default (optional `gdal-ext` feature) |
| **Startup latency and memory** | 10–30 s cold start; 1–2 GB baseline JVM heap | **Millisecond cold start**; tens of megabytes idle memory; no garbage-collection pauses |
| **Air-gapped deployment** | Often relies on external plugins, CDN assets, or system font packages | **100% self-contained binary** (Studio UI, MapLibre GL JS, Monaco Editor, variable fonts, EPSG registry, reference basemap), enforced by CI zero-external-URL checks |
| **Deployment form factors** | Web administration UI only | **Native desktop workstation (`gs-desktop`) + headless server (`gs-server`)** sharing one engine, with incremental local-to-cluster sync |
| **Catalog storage and locking** | Scattered XML files on disk with global configuration locks | **SQLite WAL / PostgreSQL** with lock-free `ArcSwap<CatalogSnapshot>` reads and PostgreSQL `LISTEN/NOTIFY` cluster synchronization |
| **Cartographic styling workflow** | Plain-text XML forms for SLD authoring | Unified `StyleIR` core with **visual classification wizard, bidirectional SLD/MapLibre conversion, diagnostic reports, authoritative server preview, and version rollback** |
| **Spatial access control** | Requires separate plugin installation (such as GeoFence) | **Native kernel-level Spatial ACL** with row-level CQL2 filtering, attribute column allowlists, and polygon fence clipping enforced uniformly across WMS, WFS, WMTS, WCS, and OGC APIs |
| **Open-source license** | GPL-2.0 (copyleft) | **Apache-2.0 OR MIT** dual license |

---

## Core Technology Stack

- **Async HTTP server and control plane**: `tokio`, `axum`, `tower`, `rustls` (with hot-reloading TLS certificates), OpenAPI 3.1 specification, and offline Scalar API documentation.
- **Pure-Rust spatial geometry and CRS**: `geo`, `i_overlay` (polygon clipping and boolean operations), `rstar` (R-Tree spatial indexing and label collision avoidance), and `proj4rs` (embedded EPSG / CGCS2000 coordinate transformations).
- **Vector and raster rendering**: `tiny-skia` (anti-aliased 2D vector rendering), `cosmic-text` (multilingual text shaping and curved line labeling), and native readers for GeoTIFF/COG, Shapefile, GeoPackage, FlatGeobuf, GeoParquet, PostGIS, PMTiles, and MBTiles.
- **Integrated tile cache (`gs-tilecache`)**: 3×3 metatile rendering with singleflight request coalescing, `moka` L1 in-memory cache, local disk / MBTiles / S3-compatible `object_store` L2 storage, and automatic invalidation on WFS-T writes.
- **Desktop shell and Studio UI**: Tauri v2 native desktop shell supervising an isolated `gs-server` subprocess, paired with React 19, Tailwind CSS v4, MapLibre GL JS, Monaco Editor, and bundled open-source variable fonts (`Inter Variable`, `Noto Sans SC Variable`, and `JetBrains Mono Variable`).

---

## Next Steps

- Deploy locally and publish your first layer in five minutes: [Quick Start](/guide/quick-start)
- Inspect all 22 Studio modules with live screenshots: [Feature Overview](/features/overview)
- Compare desktop and server topologies and team workflows: [Desktop Workstation vs. Server](/guide/desktop-vs-server)
- Plan an automated migration from legacy Java GeoServer: [Migrating from Java GeoServer](/guide/migration)
