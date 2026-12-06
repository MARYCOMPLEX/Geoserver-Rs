# Changelog

All notable changes to **GeoServer-RS** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-06

### Added
- **Pure-Rust Geospatial Engine (`gs-server` & 16 workspace crates)**:
  - Lock-free catalog snapshots (`ArcSwap<CatalogSnapshot>`) backed by SQLite WAL and PostgreSQL (`LISTEN/NOTIFY` cluster revision catch-up).
  - Native pure-Rust vector, raster, and tile stores: PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles, and cascading OWS (plus optional `gdal-ext` feature crate).
  - Full OGC protocol coverage: WMS 1.1.1/1.3.0, WFS 1.1.0/2.0.0 (+ WFS-T), WMTS 1.0.0 / XYZ / TMS / TileJSON 3.0, WCS 2.0.1, and OGC API Features / Tiles / Maps / Styles / Coverages / Processes.
  - Built-in tile cache (`gs-tilecache`) with `moka` L1 memory cache, disk/MBTiles/S3 L2 cache, 3×3 metatile Singleflight deduplication, and automatic WFS-T tile invalidation.
  - Unified `StyleIR` style engine (`gs-style`) supporting SLD 1.0 / SE 1.1 and MapLibre Style v8 JSON bidirectional conversion with structured diagnostic reports and version rollback.
  - Kernel-level RBAC + Streaming Spatial ACL (`gs-security`) with row-level CQL2 filters, column allowlists, `i_overlay` polygon spatial fence clipping, SSRF guards, and audit logs.
  - Clean-room legacy Java GeoServer `data_dir` migrator (`gs-migrator`), validated against classic GeoServer release datasets.
- **Dual-Mode Tauri v2 Desktop Workstation (`gs-desktop`) & Studio 2.0 UI (`ui/`)**:
  - Supervises `gs-server --child` as an isolated child process with `stdin` CSPRNG session handshakes, zero-copy local path registration, system tray integration, and authenticated LAN sharing.
  - 22 full-featured Studio views with **Obsidian Dark** and **WCAG AA Light** dual themes, 3-step onboarding dashboard, global command palette (`Ctrl+K`), and offline Monaco + MapLibre GL JS integration.
  - 100% air-gapped offline variable font bundle (SIL OFL 1.1: `Inter Variable`, `Noto Sans SC Variable`, `JetBrains Mono Variable`), verified by `ui/scripts/check-offline.mjs`.
  - Resilient error toast deduplication and HTML gateway error sanitization.
- **Open-Source Documentation Site (`docs/`)**:
  - Dedicated VitePress documentation site with GitHub Pages deployment workflow (`.github/workflows/docs.yml`), 25 live high-DPI screenshots across every module, architecture guides, CLI/API references, and bilingual READMEs.
