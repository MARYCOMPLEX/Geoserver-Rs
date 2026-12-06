# Architettura in Rust Puro e Stratificazione dei Crate

GeoServer-RS adotta un'**architettura modulare Cargo Workspace multi-crate** ad alta coesione e basso accoppiamento, composta da 16 crate di libreria principali e 2 applicazioni eseguibili. La compilazione predefinita **non dipende da alcuna JVM né da librerie dinamiche GIS C/C++ esterne**, pur consentendo di abilitare su richiesta estensioni opzionali come `gdal-ext` tramite feature flag.

---

## Architettura di Sistema ad Alto Livello

```text
+----------------------------------------------------------------------------+
|               Livello Client (Client OGC e GeoServer-RS Studio)            |
|  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  |
+---------------+------------------------------------------+-----------------+
                | /geoserver/{wms,wfs,wcs,wmts,ogc/*}      | /api/v1/* (OpenAPI 3.1)
                v                                          v
+----------------------------------------------------------------------------+
|              apps/gs-server (Axum + Tokio + rustls + rust-embed)           |
|         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        |
+---------------------------+--------------------------+---------------------+
|        crates/gs-ows      |     crates/gs-ogcapi     |  crates/gs-admin-api|
|  WMS · WFS/T · WMTS · WCS | Features/Tiles/Maps/Proc | CRUD · Sync · Upload|
+---------------------------+--------------------------+---------------------+
|  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    |
|  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   |
|  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           |
+----------------------------------------------------------------------------+
|  crates/gs-store-api --> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   |
|                      +-- crates/gs-store-gdal (opz. --features gdal-ext)   |
+----------------------------------------------------------------------------+
|  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        |
|  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (import data_dir)|
|  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  |
+----------------------------------------------------------------------------+
```

---

## Responsabilità dei Crate Principali

| Crate / App | Livello | Responsabilità principali |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Infrastruttura | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, `DropGuard` per cancellazione cooperativa, errori unificati `GsError` (HTTP/OGC/RFC 7807), UUID v7, cifratura chiavi AES-256-GCM, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Nucleo geometrico | Modello geometrico unificato, codec WKB/EWKB/WKT/GeoJSON/GML, ritaglio poligonale e operazioni booleane `i_overlay`, semplificazione geometrica, buffer, indicizzazione spaziale R-Tree |
| `crates/gs-crs` | Riferimento spaziale | Registro EPSG offline incorporato (inclusa l'intera serie CGCS2000 `4490–4554`), parser WKT1/WKT2, trasformazioni di coordinate `proj4rs`, conformità all'ordine degli assi OGC, riproiezione dei riquadri di delimitazione |
| `crates/gs-cql2` | Espressioni di filtro | AST unificato dei filtri con parsing CQL, ECQL, CQL2-Text, CQL2-JSON e OGC Filter XML, valutazione in memoria e compilazione SQL parametrizzata per push-down |
| `crates/gs-catalog` | Catalogo e persistenza | Modello di dominio `Workspace`/`Store`/`Resource`/`Layer`/`LayerGroup`/`Style`, snapshot lock-free `ArcSwap<CatalogSnapshot>`, repository SQLite WAL e PostgreSQL, snapshot YAML |
| `crates/gs-security` | Sicurezza e Spatial ACL | Catena di autenticazione JWT/API Key/Basic/OIDC/sessione desktop, RBAC, controllo di accesso spaziale in streaming (CQL2 a livello di riga, allowlist colonne e ritaglio poligonale), protezione SSRF e Host/Origin |
| `crates/gs-store-api` | Astrazione storage | Trait principali `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, `FeatureBatch` |
| `crates/gs-stores` | Storage in Rust puro | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, Cascading OWS |
| `crates/gs-store-gdal` | Estensione opzionale | Integrazione opzionale dei driver GDAL/OGR tramite `--features gdal-ext` per formati storici specialistici di telerilevamento o vettoriali |
| `crates/gs-style` | Compilazione stili | Modello unificato `StyleIR`, compilatore bidirezionale SLD 1.0/SE 1.1 e MapLibre v8 JSON, report diagnostico strutturato di conversione, conversione scala OGC / Zoom |
| `crates/gs-render` | Motore di rendering | `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + risoluzione collisioni `rstar`), `DirectRasterPipeline`, etichettatura lungo linea, encoder MVT/PNG/JPEG/WebP/SVG/PDF e rendering legende |
| `crates/gs-tilecache` | Cache di tile integrata | Calcolo griglie GridSet, metatile 3x3 con deduplicazione Singleflight, cache L1 in memoria `moka` + L2 su disco/MBTiles/S3, invalidazione post-WFS-T e motore di Seed |
| `crates/gs-ows` | Protocolli OGC classici | Dispatcher OWS unificato, routing dei servizi virtuali per area di lavoro, WMS 1.1.1/1.3.0, WFS 1.1/2.0(+T), WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API moderne | OGC API Features, Tiles, Maps, Styles, Coverages e Processes + OpenAPI 3.1 + viste HTML offline |
| `crates/gs-admin-api` | Piano di controllo | API REST fortemente tipizzata `/api/v1/*`, registrazione locale zero-copy, caricamento a blocchi con ripresa, protocollo di sincronizzazione incrementale del cluster, flusso eventi SSE |
| `crates/gs-migrator` | Motore di migrazione | Parsing clean-room di XML, SLD, JCEKS e regole di sicurezza da `data_dir` di GeoServer Java legacy e generazione dei report di migrazione |
| `apps/gs-server` | Applicazione server | Singolo binario CLI e server HTTP/HTTPS (con risorse `ui/dist` offline incorporate) |
| `apps/gs-desktop` | Workstation desktop | Shell desktop nativa Tauri v2 che supervisiona `gs-server` come sottoprocesso indipendente e integra system tray, drag-and-drop zero-copy, Keyring di sistema ed esportazione QGIS |

---

## Approfondimenti

Per i dettagli di basso livello relativi al budget di memoria, ai lock Singleflight, allo schema del database e al modello di concorrenza, consultare il whitepaper tecnico completo in lingua inglese: [Whitepaper di Architettura di Sistema (ARCHITECTURE.md)](/ARCHITECTURE).
