<p align="center">
  <img src="docs/public/logo.svg" width="84" height="84" alt="GeoServer-RS Logo" />
</p>

<h1 align="center">GeoServer-RS</h1>

<p align="center">
  <strong>A clean-room pure-Rust geospatial server &amp; dual-mode desktop GIS workstation built from OGC standards.</strong>
</p>

<p align="center">
  <a href="README_ZH.md">简体中文</a> ·
  <a href="docs/index.md">Documentation Site (VitePress)</a> ·
  <a href="docs/features/overview.md">Feature Gallery (25 Live Screenshots)</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <img alt="License: Apache-2.0 OR MIT" src="https://img.shields.io/badge/license-Apache--2.0%20OR%20MIT-0284C7.svg" />
  <img alt="Rust 1.85+" src="https://img.shields.io/badge/rust-1.85%2B-orange.svg" />
  <img alt="100% Air-Gapped Offline" src="https://img.shields.io/badge/offline-100%25%20air--gapped-059669.svg" />
  <img alt="Dual Mode: Desktop + Server" src="https://img.shields.io/badge/mode-Desktop%20(Tauri%20v2)%20%2B%20Server-6366F1.svg" />
</p>

<p align="center">
  <img src="docs/public/images/01-dashboard-dark.png" alt="GeoServer-RS Studio Dark Theme Dashboard" width="100%" />
</p>

> **Affiliation & Clean-Room Notice**: GeoServer-RS is an independent, clean-room implementation authored strictly from OGC specifications and public protocol standards. It is **not affiliated with, endorsed by, or derived from** the official OSGeo GeoServer project or its GPL-2.0 Java codebase. Compatibility is provided strictly at the OGC protocol and conceptual domain level. See [docs/CLEAN_ROOM_POLICY.md](docs/CLEAN_ROOM_POLICY.md).

---

## Why GeoServer-RS?

- **Pure-Rust Geospatial Core (Zero JVM, Zero External Runtime Dynamic Libraries)**: Powered by `tokio`, `axum`, `geo`, `i_overlay`, `rstar`, `proj4rs`, `tiny-skia`, `cosmic-text`, `sqlx` (SQLite WAL / PostgreSQL), and `rustls`. Millisecond cold start, tiny memory footprint, no GC pauses. Optional GDAL/OGR drivers are isolated behind `--features gdal-ext`.
- **Dual-Mode Workstation + Cluster Engine**: The same Rust engine (`gs-server`) powers both a **single-binary headless server / K8s cluster** and a **Tauri v2 native desktop GIS workstation (`gs-desktop`)** with zero-copy local file registration, system tray supervision, QGIS project export, and one-click local-to-remote cluster sync.
- **100% Air-Gapped / Offline Ready**: React 19 Studio UI, MapLibre GL JS (local CSP worker), Monaco Editor (local workers), SIL OFL 1.1 variable fonts (`Inter`, `Noto Sans SC`, `JetBrains Mono`), embedded EPSG/CGCS2000 registry, cartographic icons, and offline basemap are compiled directly into the binary — enforced by CI (`node ui/scripts/check-offline.mjs`).
- **Complete Classic OGC + Modern OGC API Coverage**:
  - **Classic OWS**: WMS 1.1.1 / 1.3.0, WFS 1.1.0 / 2.0.0 (+ WFS-T), WMTS 1.0.0 / XYZ / TMS / TileJSON 3.0, WCS 2.0.1
  - **Modern OGC API**: Features, Tiles, Maps, Styles, Coverages, Processes (OpenAPI 3.1 + offline HTML views)
  - **Control Plane**: Strongly typed OpenAPI 3.1 `/api/v1/*` API + offline Scalar docs (`/api/v1/docs`) + GitOps YAML snapshots + legacy `data_dir` migrator (`gs-migrator`)
- **Unified `StyleIR` & Bidirectional SLD ↔ MapLibre Studio**: Author SLD 1.0 / SE 1.1 and MapLibre Style v8 JSON with live visual wizards, structured lossy Conversion Reports, authoritative server preview, swipe comparison, and one-click version rollback.
- **Lock-Free Catalog & Streaming Spatial ACL**: `ArcSwap<CatalogSnapshot>` reads with kernel-enforced RBAC, row-level CQL2 filters, column allowlists, and `i_overlay` polygon spatial fence clipping across every OGC protocol.

---

## Visual Tour

<table>
  <tr>
    <td width="50%">
      <img src="docs/public/images/04-map-studio-dark.png" alt="Interactive Map Studio" />
      <p align="center"><strong>Map Studio</strong> — Multi-layer stack, swipe compare, pixel GetFeatureInfo &amp; GIS HUD</p>
    </td>
    <td width="50%">
      <img src="docs/public/images/06-style-studio-dark.png" alt="Style Studio" />
      <p align="center"><strong>Style Studio</strong> — SLD ↔ MapLibre conversion, Monaco editor &amp; live server render</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/public/images/02-dashboard-light.png" alt="WCAG AA Light Theme" />
      <p align="center"><strong>Dual-Theme Studio</strong> — Obsidian Dark &amp; WCAG AA Light themes with offline Apple-like fonts</p>
    </td>
    <td width="50%">
      <img src="docs/public/images/19-acl-studio.png" alt="Spatial ACL Matrix" />
      <p align="center"><strong>Spatial ACL Studio</strong> — Row CQL2, attribute allowlists, polygon fences &amp; rule simulator</p>
    </td>
  </tr>
</table>

👉 Explore all **25 live high-DPI screenshots** across all 22 views in the [Full Feature Showcase](docs/features/overview.md).

---

## Quick Start

### 1. Build & Run Headless Server (`gs-server`)

```bash
# 1. Build 100% offline Studio UI & verify zero external URLs
pnpm --dir ui install
pnpm --dir ui run verify

# 2. Build pure-Rust server binary
cargo build --release -p gs-server

# 3. Start server (prints one-time Argon2id admin password on first boot)
./target/release/gs-server serve --data-dir ./data_dir --bind 0.0.0.0:8080
```

Open **`http://127.0.0.1:8080/`** for GeoServer-RS Studio, or **`http://127.0.0.1:8080/api/v1/docs`** for offline OpenAPI 3.1 docs.

### 2. Build Native Desktop Workstation (`gs-desktop`)

```bash
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

### 3. Docker & Kubernetes

Pre-configured multi-stage Dockerfiles, Compose stacks, Helm charts, and Nginx/Caddy/systemd templates live under [`deploy/`](deploy/).

```bash
cd deploy/docker && docker compose up -d
```

---

## Documentation Site (VitePress / GitHub Pages)

Full Chinese & technical documentation lives in [`docs/`](docs/) powered by **VitePress**, with automated GitHub Pages deployment configured in [`.github/workflows/docs.yml`](.github/workflows/docs.yml):

```bash
pnpm --dir docs install
pnpm --dir docs run docs:dev     # Local live preview
pnpm --dir docs run docs:build   # Static site output -> docs/.vitepress/dist
```

Key guides & specifications:
- [Project Introduction & Quick Start](docs/guide/introduction.md)
- [Full Feature Gallery (25 Live Screenshots)](docs/features/overview.md)
- [System Architecture (`docs/ARCHITECTURE.md`)](docs/ARCHITECTURE.md)
- [OGC Protocol Support Matrix (`docs/PROTOCOL_MATRIX.md`)](docs/PROTOCOL_MATRIX.md)
- [Style Engine Compatibility (`docs/STYLE_COMPATIBILITY.md`)](docs/STYLE_COMPATIBILITY.md)
- [Air-Gapped Offline Deployment (`docs/OFFLINE_DEPLOYMENT.md`)](docs/OFFLINE_DEPLOYMENT.md)
- [Legacy GeoServer Migration Guide (`docs/MIGRATION_GUIDE.md`)](docs/MIGRATION_GUIDE.md)
- [Security Hardening (`docs/SECURITY_HARDENING.md`)](docs/SECURITY_HARDENING.md)

---

## Workspace Layout

| Crate / App | Responsibility |
| :--- | :--- |
| `crates/gs-kernel` | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, `SecurityPrincipal`, cancellation `DropGuard`, `GsError`, UUID v7, AES-256-GCM crypto, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Geometry model, WKB/EWKB/WKT/GeoJSON/GML codecs, `i_overlay` clipping & booleans, simplification, buffers, R-tree |
| `crates/gs-crs` | Embedded EPSG/CGCS2000 registry, WKT1/WKT2 parsing, `proj4rs` transforms, OGC axis-order compliance |
| `crates/gs-cql2` | Unified Filter AST (CQL/ECQL/CQL2-Text/CQL2-JSON/FES XML), in-memory evaluator, parameterized SQL compiler |
| `crates/gs-catalog` | Domain models (`Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup`, `Style`), `ArcSwap<CatalogSnapshot>`, SQLite/PostgreSQL repos, YAML snapshots |
| `crates/gs-security` | Auth chain (JWT/API Key/Basic/OIDC/Desktop), RBAC, streaming spatial ACL engine, SSRF & Host/Origin guards |
| `crates/gs-store-api` | Core storage traits (`VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `StoreFactory`) |
| `crates/gs-stores` | Pure-Rust stores (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, Mosaic, Cascading) |
| `crates/gs-store-gdal` | Optional `--features gdal-ext` adapter crate for GDAL/OGR drivers |
| `crates/gs-style` | Unified `StyleIR`, SLD 1.0/SE 1.1 ↔ MapLibre Style v8 compilers, conversion reports, OGC scale/zoom math |
| `crates/gs-render` | `DirectRasterPipeline`, `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + `rstar`), along-line labels, MVT/PNG/JPEG/WebP/SVG/PDF, legends |
| `crates/gs-tilecache` | Built-in tile cache: GridSets, 3×3 metatile Singleflight, `moka` L1 + disk/MBTiles/S3 L2, WFS-T invalidation, seeding |
| `crates/gs-ows` | Classic OGC dispatcher, virtual services, WMS 1.1.1/1.3.0, WFS 1.1/2.0 + WFS-T, WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API Features, Tiles, Maps, Styles, Coverages, Processes + OpenAPI 3.1 + offline HTML views |
| `crates/gs-admin-api` | `/api/v1/*` OpenAPI 3.1 REST API, zero-copy local registration, chunked resumable uploads, sync protocol, SSE streams |
| `crates/gs-migrator` | Clean-room importer for legacy Java GeoServer `data_dir` XML/SLD/JCEKS/security rules |
| `apps/gs-server` | Single-binary headless server & CLI (`serve`, `service`, `config`, `migrate-geoserver`, `db`, `user`, `cache`, `crs`, `version`) |
| `apps/gs-desktop` | Tauri v2 native desktop GIS workstation supervising `gs-server` as an isolated sidecar child process |

---

## Contributing & Security

- Please read [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) before opening a pull request.
- Security disclosures follow [SECURITY.md](SECURITY.md).

## License

Dual-licensed under either of:

- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))
- **MIT License** ([LICENSE-MIT](LICENSE-MIT))

at your option.
