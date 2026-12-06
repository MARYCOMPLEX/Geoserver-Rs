# Architecture en pur Rust et couches de crates

GeoServer-RS repose sur une **architecture modulaire en couches dans un espace de travail Cargo multi-crates** à forte cohésion et faible couplage, composée de 16 crates bibliothèques fondamentales et de 2 applications exécutables. La compilation par défaut **ne dépend d'aucune JVM ni d'aucune bibliothèque dynamique SIG C/C++ externe**, tout en permettant d'activer à la demande des extensions optionnelles telles que `gdal-ext` par indicateur de fonctionnalité (*Feature Flag*).

---

## Architecture macroscopique du système

```text
┌────────────────────────────────────────────────────────────────────────────┐
│             Couche clients (Clients OGC et Interface Studio UI)            │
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
│                      └── crates/gs-store-gdal (opt. --features gdal-ext)   │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (import data_dir)│
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Responsabilités des crates principales

| Crate / Application | Couche | Responsabilités principales |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Infrastructure | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, garde d'annulation `DropGuard`, type d'erreur unifié `GsError` (HTTP/OGC/RFC 7807), UUID v7, chiffrement de clés AES-256-GCM, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Géométrie | Modèle géométrique unifié, encodage/décodage WKB/EWKB/WKT/GeoJSON/GML, découpage polygonal et opérations booléennes `i_overlay`, simplification géométrique, zones tampons, indexation spatiale R-Tree |
| `crates/gs-crs` | Systèmes de coordonnées | Registre EPSG hors ligne embarqué (incluant la série complète CGCS2000 `4490–4554`), analyse WKT1/WKT2, transformations `proj4rs`, conformité d'ordre d'axes OGC, reprojection d'emprises |
| `crates/gs-cql2` | Filtrage | Arbre syntaxique de filtres unifié (*Filter AST*), analyse CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML, évaluation en mémoire et compilation en clauses SQL paramétrées |
| `crates/gs-catalog` | Catalogue et persistance | Modèles métier `Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup`, `Style`, instantanés sans verrou `ArcSwap<CatalogSnapshot>`, dépôts SQLite WAL / PostgreSQL, instantanés YAML |
| `crates/gs-security` | Sécurité et ACL spatial | Chaîne d'authentification JWT / clé API / Basic / OIDC / session bureautique, RBAC, contrôle d'accès spatial en flux (CQL2 par ligne + liste blanche de colonnes + découpage polygonal), protections SSRF et Host/Origin |
| `crates/gs-store-api` | Abstraction de stockage | Traits fondamentaux : `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, `FeatureBatch` |
| `crates/gs-stores` | Entrepôts pur Rust | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, services OWS en cascade |
| `crates/gs-store-gdal` | Extension optionnelle | Connecteur optionnel aux pilotes GDAL/OGR via `--features gdal-ext` pour les formats historiques ou spécialisés de télédétection et de vecteurs |
| `crates/gs-style` | Compilation de styles | Représentation unifiée `StyleIR`, compilateur bidirectionnel SLD 1.0 / SE 1.1 et MapLibre v8 JSON, rapport structuré de diagnostic de conversion, conversion du dénominateur d'échelle OGC vers le niveau de zoom |
| `crates/gs-render` | Moteur de rendu | `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + évitement `rstar`), `DirectRasterPipeline`, étiquetage curviligne, encodeurs MVT/PNG/JPEG/WebP/SVG/PDF et rendu de légendes |
| `crates/gs-tilecache` | Cache de tuiles intégré | Calcul de grilles *GridSet*, protection *Singleflight* sur métatuiles 3×3, cache mémoire L1 `moka` + stockage L2 disque/MBTiles/S3, invalidation post-WFS-T et moteur de pré-génération |
| `crates/gs-ows` | Protocoles OGC classiques | Répartiteur OWS unifié, routage de services virtuels par espace de travail, WMS 1.1.1/1.3.0, WFS 1.1/2.0 (+T), WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API modernes | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + vues HTML hors ligne |
| `crates/gs-admin-api` | Plan de contrôle | API REST fortement typée `/api/v1/*`, enregistrement local zéro copie, téléversement fragmenté avec reprise, protocole de synchronisation incrémentale de cluster, flux d'événements SSE |
| `crates/gs-migrator` | Moteur de migration | Analyse en salle blanche des répertoires `data_dir` GeoServer Java (XML, SLD, JCEKS, règles de sécurité) et génération du rapport de migration |
| `apps/gs-server` | Application serveur | Binaire unique combinant CLI et serveur HTTP/HTTPS (embarquant les ressources hors ligne `ui/dist`) |
| `apps/gs-desktop` | Poste de travail | Coquille bureautique native Tauri v2 supervisant `gs-server` en sous-processus dédié, avec barre d'état, glisser-déposer zéro copie, trousseau système et export QGIS |

---

## Pour approfondir

Pour découvrir les détails internes relatifs au budget mémoire, aux verrous *Singleflight*, au schéma de base de données et au modèle de concurrence, consultez la spécification d'architecture complète : [Livre blanc d'architecture système (ARCHITECTURE.md)](/ARCHITECTURE).
