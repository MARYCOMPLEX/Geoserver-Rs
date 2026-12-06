# Cache di Tile e Centro Attività in Background

GeoServer-RS integra nativamente **`gs-tilecache`**, un motore di cache di tile ad alte prestazioni in Rust puro, che offre distribuzione accelerata delle tile cartografiche e gestione delle attività asincrone senza richiedere l'installazione separata di GeoWebCache o di un cluster Redis.

---

## 1. Gestione della Cache di Tile (`/tile-cache`)

![Schermata reale della gestione della cache di tile](/images/it/13-tile-cache.webp)

### Caratteristiche principali

- **Architettura di cache a due livelli (L1 + L2)**:
  - **Cache L1 in memoria**: basata su `moka` ad alta concorrenza con politica LRU/TinyLFU, garantisce tempi di risposta dell'ordine dei microsecondi per le tile più richieste.
  - **Archiviazione persistente L2**: supporta directory su disco locale, contenitori MBTiles o object storage compatibile S3/MinIO tramite `object_store`.
- **Metatile 3x3 e protezione Singleflight**:
  - In caso di cache miss, il motore renderizza e suddivide un metatile composito 3x3, eliminando il troncamento delle etichette ai bordi delle tile ed evitando che richieste concorrenti sulla stessa area sovraccarichino la CPU con rendering duplicati.
- **Griglie spaziali (GridSet) predefinite**:
  - Include nativamente `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`) e la griglia `CGCS2000` (`EPSG:4490`), oltre al supporto per la definizione di GridSet personalizzati.
- **Configurazione per singolo layer e Seed / Truncate immediati**:
  - Consente di configurare individualmente per ogni layer i formati in cache (PNG, JPEG, WebP, tile vettoriali MVT), l'intervallo di livelli di zoom e i filtri sui parametri, nonché di avviare operazioni di **Seed (pre-generazione della cache)** o **Truncate (pulizia parziale per estensione o completa)**.
  - Quando una transazione **WFS-T** inserisce, modifica o elimina elementi, il motore invalida automaticamente e con precisione le sole tile intersecate dalla geometria modificata.

---

## 2. Centro Attività in Background (`/tasks`)

![Schermata reale del centro attività in background](/images/it/14-tasks.webp)

- **Monitoraggio unificato delle attività asincrone**: raccoglie in un unico pannello tutte le operazioni di pre-generazione della cache (Seed), invalidazione (Truncate), importazione batch dei dati, migrazione da GeoServer legacy e ripristino di snapshot.
- **Avanzamento e log in tempo reale**: trasmette tramite SSE (Server-Sent Events) la percentuale di completamento, il numero di tile elaborate, il tempo trascorso e i log strutturati di esecuzione, con supporto per l'annullamento sicuro delle attività di lunga durata (basato su cancellazione cooperativa tramite `CancellationToken`, senza dispersione di risorse di sistema).
