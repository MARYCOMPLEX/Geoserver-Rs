# GeoServer-RS

A clean-room Rust geospatial server and dual-mode desktop GIS workstation built from OGC standards.

> **Affiliation & Clean-Room Notice**: GeoServer-RS is an independent, clean-room implementation authored strictly from OGC specifications and public protocol standards. It is **not affiliated with, endorsed by, or derived from** the official OSGeo GeoServer project or its GPL-2.0 Java codebase. Compatibility is provided strictly at the OGC protocol and conceptual domain level.

## Highlights

- **Dual-Mode Topology**: One async Rust engine (`gs-server` on `axum` + `tokio`) powering both a single-binary headless server / horizontally scalable cluster and a Tauri v2 native desktop workstation (`gs-desktop`) that supervises `gs-server` as an isolated child process.
- **No External Runtime Dynamic Libraries by Default**: Pure-Rust-first spatial stack (`geo`, `i_overlay`, `rstar`, `proj4rs`, `tiny-skia`, `cosmic-text`, `quick-xml`, `sqlx` SQLite/PostgreSQL, `rustls`/`ring`), with optional GDAL/OGR support behind the `gdal-ext` Cargo feature.
- **100% Air-Gapped / Offline Ready**: Embedded Web UI (`rust-embed`), embedded EPSG registry, fallback fonts, offline icons/basemap, and zero external CDN requests.
- **OGC Protocol Coverage**:
  - Classic OGC: WMS 1.1.1/1.3.0, WFS 1.1.0/2.0.0 (including WFS-T), WMTS 1.0.0 / XYZ / TMS / TileJSON, WCS 2.0.1
  - Modern OGC API: Features, Tiles, Maps, Styles, Coverages, Processes (with OpenAPI 3.1)
  - Control Plane: `/api/v1/*` OpenAPI 3.1 management API + local-to-remote sync + legacy `data_dir` migrator
- **Lock-Free Catalog & Streaming Spatial ACL**: `ArcSwap<CatalogSnapshot>` backed by `imbl` persistent maps and SQLite WAL / PostgreSQL (`LISTEN/NOTIFY` revision catch-up), with row-level CQL2, attribute whitelists, and polygon spatial fence clipping applied across all protocols.

## Workspace Layout

| Crate / App | Responsibility |
| :--- | :--- |
| `crates/gs-kernel` | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, `SecurityPrincipal`, cancellation `DropGuard`, `GsError` (HTTP/OGC/RFC 7807), typed UUID v7 IDs, name validation, `CatalogEvent`, `Secret<T>`, AES-256-GCM crypto, `MemoryBudget`, `BackgroundTaskRegistry`, `catch_unwind`, `ModuleStatus` |
| `crates/gs-geo` | Unified geometry model, WKB/EWKB/WKT/GeoJSON/GML codecs, `i_overlay` clipping & booleans, simplification, buffers, R-tree |
| `crates/gs-crs` | Embedded EPSG registry, WKT1/WKT2 parsing, `proj4rs` coordinate transforms, OGC axis-order compliance, bbox reprojection |
| `crates/gs-cql2` | Unified filter/expression AST, CQL/ECQL/CQL2-Text/CQL2-JSON/OGC Filter XML parsers, in-memory evaluator, parameterized SQL compiler |
| `crates/gs-catalog` | Domain models (`Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup`, `Style`), `ArcSwap<CatalogSnapshot>`, SQLite/PostgreSQL repositories, YAML snapshots |
| `crates/gs-security` | Auth chain (JWT/API Key/Basic/OIDC/Desktop session), RBAC, streaming spatial ACL engine, SSRF & Host/Origin guards |
| `crates/gs-store-api` | Core storage traits (`VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `StoreFactory`), `VectorQuery`, `FeatureSchema`, `FeatureBatch`, `RasterReadPlan` |
| `crates/gs-stores` | Pure-Rust vector/raster/tile stores (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, Mosaic, Cascading) |
| `crates/gs-store-gdal` | Optional `gdal-ext` feature crate adapting GDAL/OGR drivers |
| `crates/gs-style` | Unified `StyleIR`, lossy SLD 1.0/SE 1.1 & MapLibre Style v8 compilers with conversion reports, zoom/scale math |
| `crates/gs-render` | `DirectRasterPipeline`, `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + `rstar`), along-line labeling, MVT/PNG/JPEG/WebP encoders, render transforms, legends |
| `crates/gs-tilecache` | Built-in tile cache: GridSets, 3x3 metatile Singleflight, `moka` L1 + `object_store` L2, WFS-T invalidation, seeding |
| `crates/gs-ows` | Classic OGC dispatcher, virtual service routing, WMS 1.1.1/1.3.0, WFS 1.1/2.0 + WFS-T, WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API Features, Tiles, Maps, Styles, Coverages, Processes + OpenAPI 3.1 + offline HTML views |
| `crates/gs-admin-api` | `/api/v1/*` management REST API, zero-copy registration, resumable uploads, sync protocol, SSE live streams |
| `crates/gs-migrator` | Clean-room importer for legacy GeoServer `data_dir` XML/SLD/keystore formats |
| `apps/gs-server` | Headless server & CLI (`serve`, `serve --child`, `service`, `config`, `db`, `migrate-geoserver`, `cache`) |
| `apps/gs-desktop` | Tauri v2 native desktop shell supervising `gs-server` as an isolated sidecar child process |

## Building

This repository configures `.cargo/config.toml` to use the `rsproxy.cn` sparse crates.io mirror directly.

```bash
cargo check --workspace
cargo test --workspace
```

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.
