# Pure-Rust Architecture and Crate Layering

GeoServer-RS is organized as a modular **Cargo workspace** composed of 16 core library crates and 2 application binaries. The default build requires **no JVM and no external C/C++ GIS shared libraries**, while optional feature flags such as `gdal-ext` enable specialized external drivers on demand.

---

## System Overview

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                   Client Access Layer (OGC Clients & Studio UI)            │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                ▼                                          ▼
┌────────────────────────────────────────────────────────────────────────────┐
│              apps/gs-server (Axum + Tokio + rustls + rust-embed)           │
│         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        │
├───────────────────────────┬──────────────────────────┬─────────────────────┤
│        crates/gs-ows      │     crates/gs-ogcapi     │  crates/gs-admin-api│
│  WMS · WFS/T · WMTS · WCS │ Features/Tiles/Maps/Proc │ CRUD · Sync · Upload│
├───────────────────────────┴──────────────────────────┴─────────────────────┤
│  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    │
│  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   │
│  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-store-api --> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (--features gdal-ext)        │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir)       │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Crate Responsibilities

| Crate / App | Layer | Responsibilities |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Foundation | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, `DropGuard` cancellation tokens, unified `GsError` (HTTP / OGC / RFC 7807), UUID v7, AES-256-GCM key wrapping, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Geometry | Unified geometry model, WKB/EWKB/WKT/GeoJSON/GML codecs, `i_overlay` polygon clipping and boolean operations, simplification, buffering, R-Tree spatial indexing |
| `crates/gs-crs` | Coordinate Systems | Embedded offline EPSG registry (including full CGCS2000 `4490–4554`), WKT1/WKT2 parsing, `proj4rs` coordinate transforms, OGC axis-order compliance, bounding box reprojection |
| `crates/gs-cql2` | Filtering | Unified Filter AST supporting CQL, ECQL, CQL2-Text, CQL2-JSON, and OGC Filter XML parsing, in-memory evaluation, and parameterized SQL pushdown compilation |
| `crates/gs-catalog` | Catalog & Persistence | `Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup`, and `Style` domain models; lock-free `ArcSwap<CatalogSnapshot>` reads; SQLite WAL and PostgreSQL repositories; YAML snapshots |
| `crates/gs-security` | Security & Spatial ACL | JWT / API Key / Basic / OIDC / Desktop session authentication chain, RBAC, streaming Spatial ACL (row-level CQL2, column allowlists, polygon clipping), SSRF and Host/Origin guards |
| `crates/gs-store-api` | Storage Traits | Core abstractions: `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, and `FeatureBatch` |
| `crates/gs-stores` | Pure-Rust Stores | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, and cascading OWS stores |
| `crates/gs-store-gdal` | Optional Extension | Opt-in GDAL/OGR driver bridge via `--features gdal-ext` for specialized legacy raster or vector formats |
| `crates/gs-style` | Styling Engine | Unified `StyleIR`, bidirectional SLD 1.0 / SE 1.1 and MapLibre v8 JSON compilers, structured conversion diagnostic reports, OGC scale denominator to zoom conversion |
| `crates/gs-render` | Rendering Engine | `VectorRenderPipeline` (`tiny-skia`, `cosmic-text`, `rstar` collision avoidance), `DirectRasterPipeline`, curved line labeling, MVT/PNG/JPEG/WebP/SVG/PDF encoders, legend rendering |
| `crates/gs-tilecache` | Tile Cache | GridSet math, 3×3 metatile singleflight coalescing, `moka` L1 memory cache, disk/MBTiles/S3 L2 backends, WFS-T write invalidation, and seeding engine |
| `crates/gs-ows` | Classic OGC Services | Unified OWS dispatcher, virtual service scope routing, WMS 1.1.1/1.3.0, WFS 1.1/2.0 (+ WFS-T), WMTS 1.0/XYZ/TMS, and WCS 2.0.1 |
| `crates/gs-ogcapi` | Modern OGC APIs | OGC API Features, Tiles, Maps, Styles, Coverages, and Processes with OpenAPI 3.1 and offline HTML views |
| `crates/gs-admin-api` | Management API | Strongly typed `/api/v1/*` REST API, zero-copy local registration, chunked resumable uploads, incremental cluster sync protocol, and SSE event streams |
| `crates/gs-migrator` | Migration Engine | Clean-room parser for legacy Java GeoServer `data_dir` XML, SLD, JCEKS, and security configs with diagnostic report generation |
| `apps/gs-server` | Server Binary | Single-binary CLI and HTTP/HTTPS server embedding the offline `ui/dist` bundle |
| `apps/gs-desktop` | Desktop Workstation | Tauri v2 native shell supervising `gs-server --child`, providing tray integration, zero-copy drag-and-drop, OS keyring storage, and QGIS project export |

---

## Further Reading

For memory budget accounting, singleflight locking, database schema specifications, and concurrency internals, see the [System Architecture Specification](/ARCHITECTURE).
