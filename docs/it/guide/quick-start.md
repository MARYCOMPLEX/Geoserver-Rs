# Guida Rapida in 5 Minuti

Che si desideri eseguire una **workstation GIS desktop** sul proprio computer o distribuire un **server geospaziale headless** su server Linux/Windows, è possibile completare l'installazione e pubblicare il primo servizio cartografico OGC standard in meno di 5 minuti.

---

## Opzione 1: Eseguire la Workstation Desktop Nativa (`gs-desktop`)

Ideale per cartografi GIS, analisti di dati geospaziali e sviluppo o test in locale. Si avvia con un doppio clic, gestisce automaticamente il motore geospaziale integrato `gs-server` in Rust puro e **non richiede la configurazione manuale di credenziali o porte**.

### Compilazione dal codice sorgente

Prerequisiti:
- **Rust** `1.85+` (il repository include già `.cargo/config.toml`)
- **Node.js** `20+` e **pnpm** `9+`

```bash
# 1. Clona il repository
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. Compila le risorse frontend 100% offline ed esegui la verifica a zero collegamenti esterni
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Compila il motore geospaziale in Rust puro
cargo build --release -p gs-server

# 4. Compila la workstation desktop nativa Tauri v2
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Inclusione del binario Sidecar integrato
> Durante la compilazione di `gs-desktop`, Tauri verifica la presenza del binario in `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`. In fase di sviluppo è sufficiente copiare l'eseguibile `gs-server` appena compilato in tale percorso affinché venga integrato automaticamente nel pacchetto desktop.

All'avvio dell'applicazione desktop si apre direttamente la **Dashboard iniziale guidata**, che consente di pubblicare dati locali in 3 passaggi:

1. Fare clic su **Importa dati** e trascinare file `.shp` / `.gpkg` / `.tif` / `.geojson` / `.fgb` (in modalità desktop la **registrazione locale zero-copy** pubblica immagini e dataset di grandi dimensioni in pochi millisecondi).
2. Aprire lo **Studio Cartografico (Map Studio)** per visualizzare la mappa renderizzata in tempo reale, ordinare i layer, utilizzare il confronto a tendina e interrogare gli elementi sulla mappa.
3. Aprire lo **Studio degli Stili (Style Studio)** per personalizzare la simbologia o esportare SLD / MapLibre JSON standard, quindi copiare in un clic dalla Dashboard gli indirizzi **WMS / WFS / WMTS / OGC API** per l'integrazione con QGIS, OpenLayers o MapLibre.

---

## Opzione 2: Eseguire il Server Headless a Singolo Binario (`gs-server`)

Ideale per server di produzione, container Docker, cluster su reti interne e pipeline CI/CD automatizzate.

```bash
# Avvia il motore completo con Web Studio integrato e servizi OGC
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

Al primo avvio il motore inizializza automaticamente la directory `data_dir` (creando il database di catalogo SQLite WAL e la chiave master AES-256-GCM) e stampa su `stderr` una password iniziale di amministrazione generata casualmente e monouso:

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <password casuale complessa monouso>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Al termine dell'avvio sono immediatamente disponibili i seguenti endpoint:

| Endpoint | Descrizione |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Console web offline integrata **GeoServer-RS Studio** per amministrazione e cartografia |
| `http://127.0.0.1:8080/api/v1/docs` | Documentazione API interattiva offline **OpenAPI 3.1 (Scalar)** |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | Documento di capacità OGC WMS |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | Endpoint moderno OGC API Features |
| `http://127.0.0.1:8080/healthz` e `/metrics` | Sonda di stato e metriche Prometheus |

---

## Opzione 3: Distribuzione Rapida con Docker

Il repository fornisce un Dockerfile multi-stage pronto per la produzione e manifest Docker Compose nella directory `deploy/docker/`:

```bash
cd deploy/docker
docker compose up -d
```

Per gli ambienti di produzione si raccomanda un catalogo su PostgreSQL per la scalabilità orizzontale stateless multi-replica, in combinazione con l'Helm Chart (`deploy/helm/`) su cluster Kubernetes. Per i dettagli completi consultare [Distribuzione in Produzione e Offline](/it/reference/deployment).

---

## Sperimentare Rapidamente con i Dataset di Esempio Integrati

Le directory `assets/sample_data/` e `assets/sample_styles/` del repository includono dati dimostrativi open source clean-room al 100%, pronti per test immediati:

- **Dati vettoriali**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Dati raster**: `sample_dem.tif` (modello altimetrico DEM a singola banda), `sample_rgb.tif` (immagine telerilevata a tre bande RGB)
- **Stili cartografici**: file di esempio nei formati SLD 1.0, SE 1.1 e MapLibre v8 JSON

Trascinando uno qualsiasi di questi file nella pagina **Importazione e pubblicazione dati**, è possibile visualizzare il risultato cartografico nello Studio Cartografico in meno di 10 secondi.
