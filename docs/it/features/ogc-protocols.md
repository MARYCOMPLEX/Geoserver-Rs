# Protocolli Standard OGC e Console Interattiva di Test

GeoServer-RS implementa simultaneamente i classici **OGC Web Services (OWS)** e la nuova famiglia di specifiche **OGC API** basate su REST/JSON, integrando una **console interattiva di test OGC (OGC Demo Builder)** che permette di verificare istantaneamente il rendering e i payload restituiti da ogni endpoint senza dover utilizzare client esterni o comporre manualmente gli URL.

---

## Console Interattiva di Test OGC (`/demo`)

![Schermata reale della console interattiva di test OGC](/images/it/18-ogc-demo.webp)

### Capacità principali della console

- **Generazione immediata di richieste per tutti i protocolli**: include modelli pronti all'uso per WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`, WFS `GetFeature` (GeoJSON, GML, CSV, FlatGeobuf, SHAPE-ZIP), WMTS `GetTile`, WCS `GetCoverage` e per le specifiche OGC API `Features`, `Tiles`, `Maps`, `Styles`, `Coverages` e `Processes`.
- **Compilazione dinamica dei parametri dal catalogo**: selezionando qualsiasi layer pubblicato, la console popola automaticamente il riquadro di delimitazione reale (`BBOX`), il sistema di riferimento (`CRS`) e gli stili disponibili, gestendo automaticamente dettagli normativi come l'**ordine degli assi latitudine-longitudine per `EPSG:4326` in WMS 1.3.0**.
- **Visualizzazione della risposta in doppia modalità**:
  - Le risposte immagine (PNG, JPEG, WebP, SVG) vengono mostrate direttamente inline con misurazione della latenza di rendering in millisecondi e della dimensione del payload.
  - Le risposte testuali e strutturate (XML, GeoJSON, JSON) vengono formattate con evidenziazione della sintassi nell'editor Monaco integrato, con pulsanti rapidi per copiare il comando `curl` o l'URL completo della richiesta.

---

## Copertura Completa dei Protocolli OGC

| Famiglia di protocolli | Versioni / Specifiche | Endpoint principali | Capacità chiave |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`, `DescribeLayer`; supporto per `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV` e formati di output multipli (PNG, PNG8, JPEG, WebP, SVG, PDF) |
| **WFS e WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Interrogazione in streaming end-to-end (senza buffering completo in memoria), paginazione, Stored Queries, modifica transazionale atomica WFS-T (PostGIS / GeoPackage) con invalidazione automatica della cache |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP e RESTful, metatile 3x3, tile vettoriali MVT, supporto ETag e `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities`, `DescribeCoverage`, `GetCoverage`; supporto per ritaglio spaziale/temporale, riproiezione, ricampionamento e selezione di bande (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | JSON / GeoJSON / OpenAPI 3.1 nativi, viste HTML navigabili offline e filtraggio CQL2 |

> Per l'elenco completo dei parametri supportati e delle regole di instradamento dei servizi virtuali, consultare la [Matrice di Supporto dei Protocolli OGC (EN)](/PROTOCOL_MATRIX).
