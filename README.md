<p align="center">
  <img src="docs/public/logo.svg" width="80" height="80" alt="GeoServer-RS Logo" />
</p>

<h1 align="center">GeoServer-RS</h1>

<p align="center">
  <strong>Clean-room pure-Rust geospatial server and dual-mode desktop GIS workstation built from OGC standards.</strong>
</p>

<p align="center">
  <a href="https://marycomplex.github.io/Geoserver-Rs/"><strong>Documentation</strong></a> ·
  <a href="README_ZH.md">简体中文</a> ·
  <a href="https://marycomplex.github.io/Geoserver-Rs/features/overview">Feature Gallery (25 Screenshots)</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <sub>
    <strong>Documentation Languages (16):</strong><br />
    <a href="https://marycomplex.github.io/Geoserver-Rs/">English</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/zh/">简体中文</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/zh-TW/">繁體中文</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/ja/">日本語</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/ko/">한국어</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/de/">Deutsch</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/fr/">Français</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/es/">Español</a>
    <br />
    <a href="https://marycomplex.github.io/Geoserver-Rs/pt/">Português</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/ru/">Русский</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/ar/">العربية</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/it/">Italiano</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/tr/">Türkçe</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/vi/">Tiếng Việt</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/id/">Bahasa Indonesia</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/hi/">हिन्दी</a>
  </sub>
</p>

<p align="center">
  <a href="LICENSE-APACHE"><img alt="License: Apache-2.0 OR MIT" src="https://img.shields.io/badge/license-Apache--2.0%20OR%20MIT-0f4c81?style=flat-square" /></a>
  <a href="Cargo.toml"><img alt="Rust 1.85+" src="https://img.shields.io/badge/rust-1.85%2B-1e293b?style=flat-square" /></a>
  <a href="docs/OFFLINE_DEPLOYMENT.md"><img alt="Air-Gapped Offline Deployment" src="https://img.shields.io/badge/deployment-100%25%20air--gapped-334155?style=flat-square" /></a>
  <a href="docs/ARCHITECTURE.md"><img alt="Dual Mode: Desktop + Server" src="https://img.shields.io/badge/runtime-Desktop%20%2B%20Server-1e293b?style=flat-square" /></a>
  <a href="https://marycomplex.github.io/Geoserver-Rs/"><img alt="Documentation: 16 Languages" src="https://img.shields.io/badge/docs-16%20languages-0f4c81?style=flat-square" /></a>
</p>

<p align="center">
  <img src="docs/public/images/en/01-dashboard-dark.webp" alt="GeoServer-RS Studio Dark Theme Dashboard" width="100%" />
</p>

> **Affiliation and Clean-Room Notice**: GeoServer-RS is an independent, clean-room Rust project authored strictly from published OGC specifications and open standards. It is **not affiliated with, sponsored by, or endorsed by** OSGeo or the official GeoServer project, and shares no code with the GPL-2.0 Java GeoServer codebase. Compatibility is provided strictly at the OGC protocol and conceptual domain level. See [docs/CLEAN_ROOM_POLICY.md](docs/CLEAN_ROOM_POLICY.md).

---

## Architectural Overview

- **Pure-Rust Geospatial Engine (Zero JVM, Zero External Runtime Dynamic Libraries)**: Built on `tokio`, `axum`, `geo`, `i_overlay`, `rstar`, `proj4rs`, `tiny-skia`, `cosmic-text`, `sqlx` (SQLite WAL and PostgreSQL), and `rustls`. Delivers sub-second cold start, deterministic memory overhead, and zero garbage-collection pauses. Optional GDAL/OGR drivers are isolated behind `--features gdal-ext`.
- **Dual-Mode Desktop Workstation and Cluster Server**: A single Rust engine binary (`gs-server`) powers both a **single-binary headless server / Kubernetes cluster** and a **Tauri v2 native desktop GIS workstation (`gs-desktop`)** with isolated child-process supervision, zero-copy local file registration, system tray integration, QGIS project export, and differential local-to-remote cluster synchronization.
- **Air-Gapped Offline Distribution**: The React 19 Studio frontend, MapLibre GL JS (local CSP worker), Monaco Editor (local language workers), SIL OFL 1.1 variable fonts (`Inter`, `Noto Sans SC`, `JetBrains Mono`), embedded EPSG/CGCS2000 registry, cartographic icons, and offline reference basemap are compiled directly into the server binary. Zero outbound asset URLs are enforced in CI by `ui/scripts/check-offline.mjs`.
- **Classic OGC Web Services and Modern OGC API Suite**:
  - **Classic OWS**: WMS 1.1.1 / 1.3.0, WFS 1.1.0 / 2.0.0 (including transactional WFS-T), WMTS 1.0.0 / XYZ / TMS / TileJSON 3.0, and WCS 2.0.1.
  - **Modern OGC API**: Features, Tiles, Maps, Styles, Coverages, and Processes, with merged OpenAPI 3.1 documents and offline HTML views.
  - **Control Plane**: Strongly typed OpenAPI 3.1 `/api/v1/*` REST API, offline Scalar API documentation (`/api/v1/docs`), declarative GitOps YAML/JSON snapshots, and a clean-room legacy `data_dir` migrator (`gs-migrator`).
- **Unified `StyleIR` and Bidirectional SLD / MapLibre Studio**: Author OGC SLD 1.0, SE 1.1, and MapLibre Style v8 JSON with visual editing wizards, structured lossy Conversion Reports, authoritative server-side preview, split-swipe comparison, and style version rollback.
- **Lock-Free Catalog and Streaming Spatial ACL**: `ArcSwap<CatalogSnapshot>` lock-free reads backed by persistent `imbl` maps and PostgreSQL `LISTEN/NOTIFY` revision catch-up, paired with kernel-enforced RBAC, row-level CQL2 filters, column allowlists, and `i_overlay` polygon spatial fence clipping across every OGC protocol.

---

## Visual Tour

<table>
  <tr>
    <td width="50%">
      <img src="docs/public/images/en/04-map-studio-dark.webp" alt="Interactive Map Studio" />
      <p align="center"><strong>Map Studio</strong> — Multi-layer stack, split-swipe comparison, pixel-accurate GetFeatureInfo, and coordinate HUD</p>
    </td>
    <td width="50%">
      <img src="docs/public/images/en/06-style-studio-dark.webp" alt="Style Studio" />
      <p align="center"><strong>Style Studio</strong> — Bidirectional SLD and MapLibre conversion, Monaco editor, and authoritative server rendering</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/public/images/en/02-dashboard-light.webp" alt="WCAG AA Light Theme Dashboard" />
      <p align="center"><strong>Dual-Theme Studio</strong> — Obsidian Dark and WCAG AA Light themes with bundled offline variable fonts</p>
    </td>
    <td width="50%">
      <img src="docs/public/images/en/19-acl-studio.webp" alt="Spatial ACL Matrix" />
      <p align="center"><strong>Spatial ACL Studio</strong> — Row-level CQL2 filters, attribute allowlists, polygon fences, and rule simulator</p>
    </td>
  </tr>
</table>

See all **25 high-DPI screenshots** across all 22 Studio views in the [Feature Gallery](https://marycomplex.github.io/Geoserver-Rs/features/overview) ([repository source](docs/features/overview.md)).

---

## Quick Start

### 1. Clone the Repository

```bash
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs
```

### 2. Build and Run Headless Server (`gs-server`)

Prerequisites: Rust 1.85+, Node.js 22+, and `pnpm` 9+.

```bash
# 1. Build the 100% offline Studio UI and verify zero external URLs
pnpm --dir ui install
pnpm --dir ui run verify

# 2. Compile the pure-Rust server binary
cargo build --release -p gs-server

# 3. Start the server (prints a one-time Argon2id admin password on first boot)
./target/release/gs-server serve --data-dir ./data_dir --bind 0.0.0.0:8080
```

Open `http://127.0.0.1:8080/` for GeoServer-RS Studio, or `http://127.0.0.1:8080/api/v1/docs` for the offline OpenAPI 3.1 reference.

### 3. Build Native Desktop Workstation (`gs-desktop`)

```bash
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

### 4. Docker and Kubernetes

Multi-stage Distroless Dockerfiles, Docker Compose stacks (SQLite and PostgreSQL HA), Helm charts, and Nginx, Caddy, and systemd templates are located under [`deploy/`](deploy/).

```bash
cd deploy/docker
docker compose -f docker-compose.sqlite.yml up -d
```

---

## Documentation and Technical Specifications

The official multilingual documentation portal is published at **[https://marycomplex.github.io/Geoserver-Rs/](https://marycomplex.github.io/Geoserver-Rs/)** and built from [`docs/`](docs/) with VitePress and automated GitHub Pages deployment ([`.github/workflows/docs.yml`](.github/workflows/docs.yml)):

```bash
pnpm --dir docs install
pnpm --dir docs run docs:dev     # Local development server
pnpm --dir docs run docs:build   # Static output -> docs/.vitepress/dist
```

Key guides and engineering specifications:

- [Introduction and Quick Start](https://marycomplex.github.io/Geoserver-Rs/guide/introduction)
- [Feature Gallery (25 Live Screenshots)](https://marycomplex.github.io/Geoserver-Rs/features/overview)
- [CLI and `/api/v1` Reference](https://marycomplex.github.io/Geoserver-Rs/reference/api-and-cli)
- [System Architecture Specification (`docs/ARCHITECTURE.md`)](docs/ARCHITECTURE.md)
- [OGC Protocol Support Matrix (`docs/PROTOCOL_MATRIX.md`)](docs/PROTOCOL_MATRIX.md)
- [Style Engine Compatibility Matrix (`docs/STYLE_COMPATIBILITY.md`)](docs/STYLE_COMPATIBILITY.md)
- [Air-Gapped Offline Deployment Guide (`docs/OFFLINE_DEPLOYMENT.md`)](docs/OFFLINE_DEPLOYMENT.md)
- [Legacy GeoServer Migration Guide (`docs/MIGRATION_GUIDE.md`)](docs/MIGRATION_GUIDE.md)
- [Security Hardening Guide (`docs/SECURITY_HARDENING.md`)](docs/SECURITY_HARDENING.md)
- [Clean-Room Engineering Policy (`docs/CLEAN_ROOM_POLICY.md`)](docs/CLEAN_ROOM_POLICY.md)

---

## Workspace Layout

| Crate / App | Responsibility |
| :--- | :--- |
| `crates/gs-kernel` | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, `SecurityPrincipal`, cancellation `DropGuard`, `GsError`, UUID v7, AES-256-GCM encryption, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Geometry model, WKB/EWKB/WKT/GeoJSON/GML codecs, `i_overlay` clipping and boolean operations, simplification, buffers, R-tree spatial indexing |
| `crates/gs-crs` | Embedded EPSG and CGCS2000 registry, WKT1/WKT2 parsing, `proj4rs` transforms, OGC axis-order enforcement |
| `crates/gs-cql2` | Unified Filter AST (CQL, ECQL, CQL2-Text, CQL2-JSON, FES XML), in-memory evaluator, parameterized SQL compiler |
| `crates/gs-catalog` | Domain models (`Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup`, `Style`), `ArcSwap<CatalogSnapshot>`, SQLite/PostgreSQL repositories, YAML snapshots |
| `crates/gs-security` | Authentication chain (JWT, API Key, Basic, OIDC, Desktop session token), RBAC, streaming spatial ACL engine, SSRF and Host/Origin guards |
| `crates/gs-store-api` | Core storage traits (`VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `StoreFactory`) |
| `crates/gs-stores` | Pure-Rust stores: PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, cascading OWS |
| `crates/gs-store-gdal` | Optional `--features gdal-ext` adapter crate for GDAL/OGR drivers |
| `crates/gs-style` | Unified `StyleIR`, SLD 1.0/SE 1.1 and MapLibre Style v8 compilers, structured conversion reports, OGC scale/zoom math |
| `crates/gs-render` | `DirectRasterPipeline`, `VectorRenderPipeline` (`tiny-skia`, `cosmic-text`, `rstar`), curved along-line labels, MVT/PNG/JPEG/WebP/SVG/PDF, legends |
| `crates/gs-tilecache` | Built-in tile cache: GridSets, 3×3 metatile singleflight deduplication, `moka` L1 and disk/MBTiles/S3 L2 storage, WFS-T invalidation, seeding |
| `crates/gs-ows` | Classic OGC dispatcher, virtual services, WMS 1.1.1/1.3.0, WFS 1.1.0/2.0.0 + WFS-T, WMTS 1.0.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API Features, Tiles, Maps, Styles, Coverages, and Processes, OpenAPI 3.1, offline HTML views |
| `crates/gs-admin-api` | `/api/v1/*` OpenAPI 3.1 REST API, zero-copy local registration, resumable chunked uploads, sync protocol, SSE observability streams |
| `crates/gs-migrator` | Clean-room importer for legacy Java GeoServer `data_dir` XML, SLD, JCEKS keystores, and security rules |
| `apps/gs-server` | Single-binary headless server and CLI (`serve`, `service`, `config`, `migrate-geoserver`, `db`, `user`, `cache`, `crs`, `version`) |
| `apps/gs-desktop` | Tauri v2 native desktop GIS workstation supervising `gs-server` as an isolated sidecar child process |

---

## Contributing and Security

- Read [CONTRIBUTING.md](CONTRIBUTING.md), [docs/CLEAN_ROOM_POLICY.md](docs/CLEAN_ROOM_POLICY.md), and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) before opening a pull request.
- Report security vulnerabilities privately according to [SECURITY.md](SECURITY.md).

## License

Dual-licensed under either of:

- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))
- **MIT License** ([LICENSE-MIT](LICENSE-MIT))

at your option.
