# Architektur in reinem Rust und Crate-Schichtenmodell

GeoServer-RS folgt einer stark kohäsiven, lose gekoppelten **Multi-Crate-Schichtenarchitektur in einem Cargo-Workspace** aus 16 Kernbibliotheks-Crates und 2 ausführbaren Anwendungen. Der Standard-Build benötigt **weder eine JVM noch externe C-/C++-GIS-Bibliotheken** und erlaubt bei Bedarf die gezielte Zuschaltung optionaler Erweiterungen wie `gdal-ext` über Cargo-Feature-Flags.

---

## Makroarchitektur im Überblick

```text
┌────────────────────────────────────────────────────────────────────────────┐
│             Client-Zugriffsschicht (OGC-Clients & Studio-UI)               │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                v                                          v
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
│                      └── crates/gs-store-gdal (opt. --features gdal-ext)   │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir Import)│
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Verantwortlichkeiten der Kern-Crates

| Crate / App | Architekturschicht | Kernverantwortung |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Infrastrukturschicht | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, Abbruch-Token `DropGuard`, einheitliches `GsError` (HTTP/OGC/RFC 7807), UUID v7, AES-256-GCM-Schlüsselkapselung, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Räumliche Basisschicht | Einheitliches Geometriemodell, WKB-/EWKB-/WKT-/GeoJSON-/GML-Codecs, `i_overlay`-Polygonbeschneidung und boolesche Operationen, Geometrievereinfachung, Pufferung, R-Tree-Raumindex |
| `crates/gs-crs` | Koordinatenreferenzschicht | Eingebettetes Offline-EPSG-Verzeichnis (inklusive gesamter CGCS2000-Reihe `4490–4554`), WKT1-/WKT2-Parser, `proj4rs`-Koordinatentransformation, OGC-Achsreihenfolge, Begrenzungsrahmen-Reprojektion |
| `crates/gs-cql2` | Filterausdrucksschicht | Einheitlicher Filter-AST mit Parsing für CQL, ECQL, CQL2-Text, CQL2-JSON und OGC Filter XML, In-Memory-Auswertung sowie parametrisiertem SQL-Pushdown |
| `crates/gs-catalog` | Katalog & Persistenz | Domänenmodelle für `Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup` und `Style`, lockfreie `ArcSwap<CatalogSnapshot>`-Snapshots, SQLite-WAL- und PostgreSQL-Repositories, YAML-Snapshots |
| `crates/gs-security` | Sicherheit & Geofencing | Authentifizierungskette für JWT, API Key, Basic, OIDC und Desktop-Sitzungen, RBAC, streambasierte räumliche ACL (Zeilen-CQL2, Spalten-Positivliste, Polygonbeschneidung), SSRF- und Host-/Origin-Schutz |
| `crates/gs-store-api` | Speicherabstraktion | Kern-Traits `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery` und `FeatureBatch` |
| `crates/gs-stores` | Speicherimplementierungen in reinem Rust | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic sowie Cascading OWS |
| `crates/gs-store-gdal` | Optionale Erweiterungsschicht | Über `--features gdal-ext` zuschaltbarer GDAL-/OGR-Adapter für seltene historische Fernerkundungs- und Vektorformate |
| `crates/gs-style` | Stil-Kompilierung | Einheitliche `StyleIR`, bidirektionaler Compiler zwischen SLD 1.0 / SE 1.1 und MapLibre v8 JSON, strukturierte Konvertierungsdiagnose, OGC-Maßstab-zu-Zoom-Umrechnung |
| `crates/gs-render` | Rendering-Engine | `VectorRenderPipeline` (`tiny-skia`, `cosmic-text`, `rstar`-Kollisionsvermeidung), `DirectRasterPipeline`, linienfolgende Beschriftungen, MVT-/PNG-/JPEG-/WebP-/SVG-/PDF-Encoder und Legenden-Rendering |
| `crates/gs-tilecache` | Integrierter Kachel-Cache | GridSet-Kachelberechnung, 3×3-Metatile-Singleflight, L1-Speichercache (`moka`) + L2-Dateisystem/MBTiles/S3, WFS-T-Invalidierung und Seeding-Engine |
| `crates/gs-ows` | Klassische OGC-Protokolle | Einheitlicher OWS-Dispatcher, Routing virtueller Dienste, WMS 1.1.1/1.3.0, WFS 1.1/2.0 (+T), WMTS 1.0/XYZ/TMS und WCS 2.0.1 |
| `crates/gs-ogcapi` | Moderne OGC APIs | OGC API Features, Tiles, Maps, Styles, Coverages und Processes inklusive OpenAPI 3.1 und offlinefähiger HTML-Ansichten |
| `crates/gs-admin-api` | Administrations-Steuerungsebene | Strikt typisierte REST-API `/api/v1/*`, lokale Zero-Copy-Registrierung, Chunked-Resumable-Upload, inkrementelles Cluster-Sync-Protokoll und SSE-Ereignisstrom |
| `crates/gs-migrator` | Migrations-Engine | Clean-Room-Parser für klassische Java-GeoServer-`data_dir`-Verzeichnisse (XML, SLD, JCEKS, Sicherheitsregeln) samt strukturiertem Migrationsbericht |
| `apps/gs-server` | Server-Anwendung | Einzelbinär-CLI und HTTP-/HTTPS-Server mit eingebettetem Offline-`ui/dist` |
| `apps/gs-desktop` | Desktop-Workstation | Native Tauri-v2-Shell, überwacht `gs-server` als Subprozess und bietet System-Tray, Zero-Copy-Drag-and-Drop, System-Keyring und QGIS-Export |

---

## Weiterführende technische Dokumentation

Tiefgehende Details zu Speicherbudget-Steuerung, Singleflight-Sperren, Datenbankschemata und Nebenläufigkeitsmodellen finden Sie in der vollständigen englischsprachigen Spezifikation: [Systemarchitektur-Spezifikation (ARCHITECTURE.md)](/ARCHITECTURE).
