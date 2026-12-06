# Introduzione al Progetto e Vantaggi Principali

**GeoServer-RS** è un **server geospaziale open source di nuova generazione e una workstation GIS desktop a doppia modalità**, realizzato interamente da zero in **Rust puro con approccio clean-room**. Progettato per cluster cloud-native moderni e reti aziendali o governative isolate offline, implementa in modo completo sia i principali protocolli geospaziali OGC classici sia la nuova generazione di specifiche OGC API, integrando l'ambiente visuale **GeoServer-RS Studio** con doppio tema chiaro/scuro.

> [!NOTE] Dichiarazione Clean-Room e Licenza Open Source
> GeoServer-RS è un'implementazione clean-room scritta in modo indipendente a partire dalle specifiche pubbliche OGC e **non ha alcuna affiliazione, derivazione o riutilizzo di codice** con il progetto ufficiale OSGeo Java GeoServer (GPL-2.0). Il progetto è rilasciato sotto doppia licenza open source **Apache-2.0 OR MIT**, favorevole all'integrazione commerciale. Per la politica di conformità completa, consultare la [Politica di Sviluppo Clean-Room](/CLEAN_ROOM_POLICY).

---

## Perché scegliere GeoServer-RS?

I server GIS tradizionali basati su Java presentano da tempo criticità legate al consumo di risorse, ai tempi di avvio a freddo, alla complessità della distribuzione offline, alla coerenza tra nodi multipli e all'esperienza d'uso desktop. GeoServer-RS affronta queste sfide ingegneristiche riprogettando l'intera architettura alla base:

| Dimensione di confronto | Server GIS Java tradizionale | GeoServer-RS (Rust puro) |
| :--- | :--- | :--- |
| **Runtime e dipendenze** | Richiede JDK / Tomcat / JAI / librerie dinamiche esterne | **Singolo binario a compilazione statica**, zero JVM e zero librerie dinamiche GDAL/PROJ esterne per impostazione predefinita (estensione opzionale `gdal-ext`) |
| **Avvio e impronta di memoria** | Avvio a freddo di 10–30 secondi, 1–2 GB di heap residente a riposo | **Avvio a freddo in millisecondi**, consumo a riposo di poche decine di MB, nessuna pausa GC |
| **Distribuzione in rete isolata** | Spesso richiede plugin esterni, font o risorse frontend da CDN | **Pacchettizzazione offline al 100%** (UI frontend + MapLibre + Monaco + font open source + registro EPSG + mappa di base), validata in CI con 0 URL esterni |
| **Modalità di utilizzo** | Solo interfaccia di amministrazione web | **Workstation desktop nativa (`gs-desktop`) + server headless (`gs-server`) a doppia modalità**, con configurazione locale e sincronizzazione immediata verso il cluster di produzione |
| **Catalogo e concorrenza** | File XML frammentati su disco + lock globale di configurazione | **SQLite WAL / PostgreSQL** + lettura atomica lock-free su `ArcSwap<CatalogSnapshot>`, con sincronizzazione in tempo reale via `LISTEN/NOTIFY` nei cluster |
| **Ingegneria degli stili** | Modifica manuale di SLD tramite moduli di testo tradizionali | Nucleo unificato `StyleIR`, **procedura guidata di classificazione cromatica + conversione bidirezionale SLD / MapLibre + report diagnostico + anteprima autorevole + ripristino versioni** |
| **Sicurezza geospaziale** | Richiede l'installazione aggiuntiva del plugin GeoFence | **Controllo di accesso spaziale (Spatial ACL) nativo nel kernel**, con filtri CQL2 a livello di riga, allowlist degli attributi e ritaglio poligonale, applicato trasversalmente a WMS/WFS/WMTS/WCS/OGC API |
| **Licenza open source** | GPL-2.0 (copyleft forte) | **Doppia licenza Apache-2.0 / MIT** (adatta a integrazioni commerciali e sviluppi derivati) |

---

## Panoramica dello Stack Tecnologico

- **Servizi asincroni e piano di controllo**: `tokio`, `axum`, `tower`, `rustls` (con ricaricamento a caldo dei certificati HTTPS), OpenAPI 3.1 e documentazione interattiva offline Scalar
- **Motore geospaziale in Rust puro**: `geo`, `i_overlay` (ritaglio poligonale e operazioni booleane ad alte prestazioni), `rstar` (indicizzazione spaziale R-Tree e risoluzione delle collisioni delle etichette), `proj4rs` (trasformazioni di proiezione integrate con supporto EPSG e CGCS2000)
- **Rendering vettoriale e raster**: `tiny-skia` (rendering vettoriale con antialiasing), `cosmic-text` (composizione tipografica multilingue ed etichettatura lungo linea), lettori nativi per GeoTIFF/COG, Shapefile, GeoPackage, FlatGeobuf, GeoParquet, PostGIS, PMTiles e MBTiles
- **Motore di cache di tile integrato (`gs-tilecache`)**: composizione di metatile 3x3 con deduplicazione Singleflight, cache L1 in memoria `moka` + cache L2 su disco locale / MBTiles / S3 tramite `object_store`, invalidazione automatica in seguito a transazioni WFS-T
- **Shell desktop e frontend Studio**: shell desktop nativa Tauri v2 (supervisione del sottoprocesso indipendente `gs-server`) + React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Editor + font variabili open source offline (`Inter Variable` + `Noto Sans SC Variable` + `JetBrains Mono Variable`)

---

## Prossimi Passi

- Vuoi avviare il sistema e pubblicare il tuo primo layer in 5 minuti? Consulta la [Guida rapida in 5 minuti](/it/guide/quick-start)
- Vuoi esplorare le schermate reali di tutti i 22 moduli funzionali? Consulta la [Panoramica completa delle funzionalità](/it/features/overview)
- Vuoi approfondire come scegliere e combinare modalità desktop e server? Consulta [Workstation Desktop vs Server a Doppia Modalità](/it/guide/desktop-vs-server)
- Stai pianificando la migrazione da un'installazione GeoServer Java esistente? Consulta [Migrazione da GeoServer Java Legacy](/it/guide/migration)
