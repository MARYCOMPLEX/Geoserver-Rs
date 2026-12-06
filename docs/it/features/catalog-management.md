# Gestione del Catalogo Spaziale (Aree di Lavoro, Archivi Dati, Layer, Gruppi e Risorse)

GeoServer-RS adotta il modello gerarchico a quattro livelli consolidato nell'ambito GIS — **Area di lavoro (Workspace) / Archivio dati (Store) / Layer / Gruppo di layer (LayerGroup)** — archiviando i metadati in modo unificato su **SQLite WAL** (istanza singola / desktop) o **PostgreSQL** (cluster ad alta disponibilità). Sul percorso di lettura, `ArcSwap<CatalogSnapshot>` garantisce **letture concorrenti su snapshot completamente lock-free nell'ordine dei nanosecondi**.

---

## 1. Gestione delle Aree di Lavoro (`/workspaces`)

![Schermata reale della gestione delle aree di lavoro](/images/it/08-workspaces.webp)

- **Associazione univoca al namespace**: ogni area di lavoro è vincolata a un `namespace_uri` univoco e mappa automaticamente endpoint dedicati di servizi virtuali (ad esempio `/geoserver/{workspace}/wms` e `/geoserver/{workspace}/wfs`).
- **Area di lavoro predefinita e modalità isolata (`isolated`)**: l'area di lavoro predefinita consente di omettere il prefisso dell'area di lavoro nelle richieste OGC; attivando la modalità isolata, le risorse diventano accessibili esclusivamente tramite l'endpoint virtuale dedicato dell'area di lavoro, favorendo la separazione multi-tenant.

---

## 2. Gestione degli Archivi Dati (`/stores`)

![Schermata reale della gestione degli archivi dati](/images/it/09-stores.webp)

- **Astrazione unificata multimodale**: consente di amministrare in un'unica vista archivi vettoriali, raster, mosaici di immagini, archivi di tile pre-generati e servizi OGC remoti in cascata (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles, Cascading WMS/WMTS/WFS).
- **Test di connessione e scansione sul posto**: include la verifica immediata della connettività, l'enumerazione automatica delle tabelle o dei layer nativi presenti nell'archivio e la pubblicazione massiva (`batch-publish`).
- **Protezione crittografica delle credenziali**: tutte le password di connessione ai database e le chiavi dei servizi esterni sono cifrate con **AES-256-GCM** e mascherate nelle risposte API, senza mai essere trasmesse in chiaro al frontend.

---

## 3. Gestione dei Layer (`/layers`)

![Schermata reale della gestione dei layer](/images/it/10-layers.webp)

- **Ricerca completa sul catalogo e filtri multidimensionali**: consente di filtrare rapidamente per area di lavoro, archivio dati, tipologia di layer (vettoriale, raster o tile) e stato di attivazione, mostrando nome qualificato (`ws:layer`), sistema di riferimento (`CRS`), stile predefinito e stato dei limiti geografici.
- **Configurazione granulare della pubblicazione**: nella vista di dettaglio è possibile impostare la strategia di riproiezione del CRS, ricalcolare i riquadri di delimitazione nativi e geografici (`compute-bounds`), abilitare le dimensioni temporali e altimetriche (`TIME`/`ELEVATION`), selezionare il sottoinsieme di attributi esposti e definire espressioni regolari di validazione per i parametri delle SQL View.
- **Accesso immediato all'anteprima**: ogni riga offre collegamenti rapidi diretti allo **Studio Cartografico** e allo **Studio degli Stili**.

---

## 4. Gestione dei Gruppi di Layer (`/layer-groups`)

![Schermata reale della gestione dei gruppi di layer](/images/it/11-layer-groups.webp)

- **Composizione di mappe di base complesse**: permette di combinare più layer vettoriali, raster o sottogruppi in un ordine di disegno definito e pubblicarli come unico layer logico.
- **Supporto completo delle 5 modalità OGC LayerGroup**: `SINGLE` (layer composito unificato), `OPAQUE` (contenitore opaco), `NAMED` (albero espandibile), `CONTAINER` (contenitore puramente strutturale) ed `EO` (Earth Observation), con anteprima cartografica composta in tempo reale e generazione della legenda unificata.

---

## 5. Libreria di Icone, Simboli e Font Offline (`/resources`)

![Schermata reale della libreria di simboli e font offline](/images/it/12-resources.webp)

- **Gestione centralizzata delle risorse cartografiche offline**: raccoglie simboli puntuali SVG/PNG, file di font personalizzati `.ttf`/`.otf` e modelli MiniJinja per le risposte `GetFeatureInfo`.
- **Rendering tipografico affidabile offline**: il motore combina automaticamente i font caricati con i font open source di fallback incorporati registrandoli nel motore tipografico `cosmic-text` ed espone localmente gli endpoint offline `/fonts/{fontstack}/{range}.pbf` e `/sprites/{style}`.
