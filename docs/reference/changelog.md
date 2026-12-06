# Changelog

This page records notable feature additions, architectural changes, and security updates for GeoServer-RS, following the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) specification.

---

## `v0.1.0` — 2026-12-06 (Initial Public Preview)

### Core Spatial Engine (`gs-server` and 16 Crates)
- **Pure-Rust spatial kernel**: Completed the full workspace stack (`gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api`, `gs-migrator`) with zero JVM and zero external shared library dependencies by default.
- **Full OGC protocol coverage**: Implemented WMS 1.1.1/1.3.0, WFS 1.1/2.0 (including transactional WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1, and modern OGC APIs (Features, Tiles, Maps, Styles, Coverages, and Processes).
- **Integrated tile caching and lock-free catalog**: Shipped `gs-tilecache` (L1 `moka` in-memory cache, L2 disk/MBTiles/S3 backends, 3×3 metatile singleflight coalescing, automatic WFS-T invalidation) and lock-free `ArcSwap<CatalogSnapshot>` catalog reads.
- **Security and Spatial ACL**: Implemented Argon2id password hashing, JWT / API Key / Basic / OIDC authentication, streaming Spatial ACL (row-level CQL2 filtering, column allowlists, `i_overlay` polygon clipping), and structured audit logging.
- **Legacy migration validation**: Verified `gs-migrator` end to end against the reference GeoServer `data/release` dataset across workspaces, vector/raster stores, layer groups, SLD styles, and OGC rendering fidelity.

### Dual-Mode Desktop Workstation and Studio 2.0 UI (`gs-desktop` and `ui/`)
- **Tauri v2 native desktop shell**: Supervises `gs-server --child` with `stdin`-delivered ephemeral session tokens, zero-copy local file registration, system tray integration, single-instance window focus restoration, and authenticated LAN sharing.
- **Studio 2.0 web and desktop interface**: Delivered 22 core functional views featuring **Obsidian Dark** and **WCAG AA Daylight** themes, a three-step onboarding dashboard, 236 px grouped sidebar navigation, global command palette (`Ctrl + K`), and live diagnostic drawer.
- **100% offline open-source variable typography**: Bundled `Inter Variable` (with optical sizing `opsz`), `Noto Sans SC Variable`, and `JetBrains Mono Variable` (SIL OFL 1.1), verified by CI zero-external-link checks.
- **Fault-tolerant error handling**: Filtered raw non-JSON gateway HTML error responses and deduplicated toast notifications by error class to prevent alert storms during backend restarts.

### Documentation and Open-Source Infrastructure
- Added the **VitePress** static documentation site (`docs/`) and automated **GitHub Pages** deployment workflow (`.github/workflows/docs.yml`), including 25 live screenshots and full multilingual technical documentation.
