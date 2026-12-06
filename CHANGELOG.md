# Changelog

All notable changes to **GeoServer-RS** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-06

### Added

- **Pure-Rust Geospatial Engine (`gs-server` and 16 workspace crates)**:
  - Lock-free catalog snapshots (`ArcSwap<CatalogSnapshot>`) backed by SQLite WAL for single-node deployments and PostgreSQL with `LISTEN/NOTIFY` revision catch-up for multi-node clusters.
  - Native pure-Rust vector, raster, and tile stores: PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles, and cascading OWS, plus an optional `gdal-ext` Cargo feature adapter.
  - Full classic OGC and modern OGC API coverage: WMS 1.1.1/1.3.0, WFS 1.1.0/2.0.0 (including WFS-T), WMTS 1.0.0, XYZ, TMS, TileJSON 3.0, WCS 2.0.1, and OGC API Features, Tiles, Maps, Styles, Coverages, and Processes.
  - Built-in tile cache (`gs-tilecache`) combining a `moka` L1 in-memory cache with disk, MBTiles, or S3-compatible L2 storage, 3×3 metatile singleflight deduplication, and automatic WFS-T tile invalidation.
  - Unified `StyleIR` compilation engine (`gs-style`) supporting SLD 1.0, SE 1.1, and MapLibre Style v8 JSON bidirectional conversion with structured lossy diagnostic reports and version rollback.
  - Kernel-enforced RBAC and streaming Spatial ACL (`gs-security`) providing row-level CQL2 filters, attribute allowlists, `i_overlay` polygon spatial fence clipping, outbound SSRF protection, and audit logging.
  - Clean-room legacy Java GeoServer `data_dir` migrator (`gs-migrator`) with dry-run reporting and credential re-encryption.
- **Dual-Mode Tauri v2 Desktop Workstation (`gs-desktop`) and Studio UI (`ui/`)**:
  - Supervises `gs-server --child` as an isolated child process with `stdin` CSPRNG session handshakes, zero-copy local path registration, system tray supervision, and authenticated LAN sharing.
  - 22 operational Studio views supporting Obsidian Dark and WCAG AA Light themes, a 3-step onboarding dashboard, global command palette (`Ctrl+K`), and offline MapLibre GL JS and Monaco Editor workers.
  - Self-contained air-gapped typography bundle (SIL OFL 1.1: `Inter Variable`, `Noto Sans SC Variable`, `JetBrains Mono Variable`), enforced in CI by `ui/scripts/check-offline.mjs`.
  - Resilient error notification deduplication and gateway error sanitization.
- **Multilingual Documentation Site (`docs/`) and Repository Governance**:
  - VitePress documentation portal deployed via GitHub Actions (`.github/workflows/docs.yml`) to `https://marycomplex.github.io/Geoserver-Rs/` with full support for 16 languages (`en`, `zh`, `zh-TW`, `ja`, `ko`, `de`, `fr`, `es`, `pt`, `ru`, `ar`, `it`, `tr`, `vi`, `id`, `hi`).
  - 25 high-DPI screenshots covering all 22 Studio modules, formal architectural specifications, protocol matrices, CLI and `/api/v1/*` references, and bilingual root READMEs.

[0.1.0]: https://github.com/MARYCOMPLEX/Geoserver-Rs/releases/tag/v0.1.0
