# Dashboard Iniziale Guidata e Importazione Rapida dei Dati

GeoServer-RS Studio semplifica radicalmente l'avvio per chi utilizza un server geospaziale per la prima volta: al posto dei complessi menu annidati tipici dei pannelli GIS tradizionali, il sistema accoglie l'utente con una **Dashboard guidata in tre passaggi: importazione dei dati, esplorazione e stilizzazione cartografica, pubblicazione di servizi standard**.

---

## 1. Dashboard Iniziale (Doppio Tema Scuro e Chiaro)

### Schermata in tema scuro

![Dashboard iniziale di GeoServer-RS Studio in modalità scura](/images/it/01-dashboard-dark.webp)

### Schermata in tema chiaro

![Dashboard iniziale di GeoServer-RS Studio in modalità chiara](/images/it/02-dashboard-light.webp)

### Struttura dell'interfaccia

1. **Menu laterale sinistro raggruppato (larghezza fissa 236 px)**:
   - **Area operativa**: Dashboard guidata, Importazione e pubblicazione dati, Studio Cartografico, Studio degli Stili
   - **Dati geospaziali**: Aree di lavoro, Archivi dati, Gestione layer, Gruppi di layer, Icone e font
   - **Servizi e operatività**: Cache di tile, Attività in background, Sincronizzazione cluster, Migrazione legacy, Snapshot di configurazione, Test protocolli
   - **Governance di sistema**: Controllo di accesso spaziale, Utenti e chiavi, Servizi e impostazioni, Monitoraggio e informazioni
2. **Schede di avvio rapido in 3 passaggi**:
   - **Passaggio 1 (Importazione dati locali)**: accesso diretto alla procedura di importazione drag-and-drop / zero-copy; è possibile trascinare i file direttamente sulla scheda per avviare la procedura.
   - **Passaggio 2 (Esplorazione mappa e stile)**: accesso immediato allo Studio Cartografico interattivo o allo Studio degli Stili.
   - **Passaggio 3 (Pubblicazione e distribuzione)**: collegamento diretto alla console di test OGC e alla sincronizzazione del cluster.
3. **Indicatori KPI operativi principali (quattro schede simmetriche)**: riepilogano in tempo reale il numero di aree di lavoro e archivi dati, i layer pubblicati con il numero di revisione del catalogo (`rev`), il totale degli stili registrati, nonché il tasso di hit e lo spazio occupato dalla cache di tile integrata.
4. **I miei layer spaziali e indirizzi dei servizi cartografici standard (due colonne 50/50)**:
   - A sinistra viene mostrato l'elenco dei layer più recenti, apribili in un clic nello Studio Cartografico.
   - A destra sono elencati gli endpoint standard **WMS 1.3.0 / WFS 2.0.0 / WMTS 1.0.0 / OGC API Features** con copia rapida negli appunti per l'uso diretto in QGIS, OpenLayers, MapLibre o Leaflet.

---

## 2. Importazione Rapida dei Dati e Registrazione Locale Zero-Copy (`/import`)

![Schermata reale della procedura guidata di importazione dati](/images/it/03-import-wizard.webp)

### Formati di dati supportati (Rust puro predefinito, senza GDAL)

| Categoria | Formati supportati | Caratteristiche principali |
| :--- | :--- | :--- |
| **File vettoriali** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Rilevamento automatico dello schema degli attributi, del tipo geometrico e del sistema di riferimento spaziale (inclusa la decodifica dei file `.prj` e `.cpg`) |
| **Immagini raster** | GeoTIFF / COG (`.tif`/`.tiff`), directory mosaico ImageMosaic | Supporto per immagini RGB multibanda, DEM altimetrici monobanda, panoramiche piramidali (overview) e canale di trasparenza NoData |
| **Archivi di tile pre-generati** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Distribuzione diretta pass-through di tile vettoriali e raster senza nuovo rendering |
| **Database spaziali** | PostgreSQL / PostGIS | Configurabile direttamente dalla pagina Archivi dati, con query in streaming su grandi tabelle e scritture transazionali WFS-T |

### Meccanismo di importazione a doppia modalità (Desktop vs Browser Web)

- **Workstation desktop (`gs-desktop`) — Registrazione locale zero-copy**: quando si trascinano o si selezionano file GeoTIFF o GeoPackage locali di dimensioni nell'ordine dei gigabyte, Tauri inoltra il percorso nativo al motore registrando il file sul posto **senza copiarlo e senza duplicare lo spazio su disco**, completando la pubblicazione in pochi secondi.
- **Interfaccia browser web — Caricamento a blocchi con ripresa**: utilizza l'endpoint `/api/v1/import/uploads` con trasferimento chunked e verifica SHA-256, estrae automaticamente gli archivi Shapefile ZIP e completa in un'unica operazione la creazione dell'archivio dati, il calcolo del riquadro di delimitazione e la pubblicazione del layer.
