# Arquitectura en Rust puro y capas de crates

GeoServer-RS se estructura como un **Cargo Workspace multicrate por capas**, de alta cohesión y bajo acoplamiento, compuesto por 16 crates de biblioteca principales y 2 aplicaciones ejecutables. La compilación predeterminada **no depende de ninguna JVM ni de bibliotecas dinámicas externas en C/C++**, y permite activar opcionalmente extensiones como `gdal-ext` mediante *feature flags*.

---

## Arquitectura general del sistema

```text
┌────────────────────────────────────────────────────────────────────────────┐
│              Capa de clientes (clientes OGC e interfaz Studio)             │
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
│  crates/gs-store-api ──▶ crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (opc. --features gdal-ext)   │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (import data_dir)│
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Responsabilidades de los crates principales

| Crate / Aplicación | Capa | Responsabilidad principal |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Infraestructura base | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, `DropGuard` de cancelación, errores unificados `GsError` (HTTP/OGC/RFC 7807), UUID v7, cifrado de secretos AES-256-GCM, `MemoryBudget` y `BackgroundTaskRegistry` |
| `crates/gs-geo` | Núcleo geométrico | Modelo geométrico unificado, códecs WKB/EWKB/WKT/GeoJSON/GML, recorte poligonal y operaciones booleanas con `i_overlay`, simplificación geométrica, áreas de influencia (*buffers*) e índices espaciales R-Tree |
| `crates/gs-crs` | Referencia espacial | Registro EPSG integrado sin conexión (incluida la serie completa CGCS2000 `4490–4554`), análisis WKT1/WKT2, transformaciones de coordenadas con `proj4rs`, cumplimiento de orden de ejes OGC y reproyección de cuadros delimitadores |
| `crates/gs-cql2` | Expresiones de filtro | AST de filtros unificado compatible con CQL, ECQL, CQL2-Text, CQL2-JSON y OGC Filter XML, evaluación en memoria y compilación a SQL parametrizado (*pushdown*) |
| `crates/gs-catalog` | Catálogo y persistencia | Modelo de dominio (`Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup`, `Style`), instantáneas sin bloqueos `ArcSwap<CatalogSnapshot>`, repositorios SQLite WAL / PostgreSQL e instantáneas YAML |
| `crates/gs-security` | Seguridad y cercado espacial | Cadena de autenticación JWT/API Key/Basic/OIDC/sesión de escritorio, RBAC, control de acceso espacial en flujo (CQL2 por fila + lista blanca de columnas + recorte poligonal), protección SSRF y `Host`/`Origin` |
| `crates/gs-store-api` | Abstracción de almacenamiento | Traits centrales `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery` y `FeatureBatch` |
| `crates/gs-stores` | Almacenes en Rust puro | Implementaciones nativas para PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic y servicios OWS en cascada |
| `crates/gs-store-gdal` | Extensión opcional | Integración opcional de controladores GDAL/OGR mediante `--features gdal-ext` para formatos heredados poco frecuentes de teledetección o vectoriales |
| `crates/gs-style` | Compilación de estilos | Representación intermedia `StyleIR`, compilador bidireccional entre SLD 1.0/SE 1.1 y MapLibre v8 JSON, informes diagnósticos estructurados y conversión OGC `ScaleDenominator` ↔ `Zoom` |
| `crates/gs-render` | Motor de renderizado | `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + evitación de colisiones `rstar`), `DirectRasterPipeline`, rotulación a lo largo de líneas, codificadores MVT/PNG/JPEG/WebP/SVG/PDF y generación de leyendas |
| `crates/gs-tilecache` | Caché de teselas integrada | Cálculo de cuadrículas `GridSet`, metateselas 3×3 con `Singleflight`, caché L1 `moka` en memoria + L2 en disco/MBTiles/S3, invalidación automática tras WFS-T y motor de precarga |
| `crates/gs-ows` | Protocolos OGC clásicos | Despachador OWS unificado, enrutamiento de servicios virtuales por espacio de trabajo, WMS 1.1.1/1.3.0, WFS 1.1/2.0 (+ WFS-T), WMTS 1.0/XYZ/TMS y WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API modernas | OGC API Features, Tiles, Maps, Styles, Coverages y Processes con especificaciones OpenAPI 3.1 y vistas HTML sin conexión |
| `crates/gs-admin-api` | Plano de administración | API REST fuertemente tipada `/api/v1/*`, registro local sin copia, carga fragmentada reanudable, protocolo de sincronización incremental de clúster y flujo de eventos SSE |
| `crates/gs-migrator` | Motor de migración | Análisis en sala limpia de XML/SLD/JCEKS/reglas de seguridad de `data_dir` de Java GeoServer y generación de informes de migración |
| `apps/gs-server` | Aplicación de servidor | Binario único con CLI y servidor HTTP/HTTPS (incrusta `ui/dist` sin conexión) |
| `apps/gs-desktop` | Estación de trabajo de escritorio | Aplicación nativa Tauri v2 que supervisa `gs-server` como subproceso independiente y aporta bandeja del sistema, arrastre sin copia, llavero nativo y exportación a QGIS |

---

## Lectura técnica en profundidad

Para profundizar en el control del presupuesto de memoria, la coordinación `Singleflight`, el esquema relacional y el modelo de concurrencia, consulte la especificación técnica completa en inglés: [Documento de arquitectura del sistema (ARCHITECTURE.md)](/ARCHITECTURE).
