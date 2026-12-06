# Distribuzione in Produzione e Ambienti Offline

GeoServer-RS è progettato nativamente per tre scenari operativi principali: **reti governative o aziendali isolate/offline (air-gapped), server fisici o virtuali Linux/Windows tradizionali e cluster cloud-native Kubernetes**.

---

## 1. Distribuzione Offline su Singolo Host Linux (`systemd`)

1. Copiare il singolo binario compilato `gs-server` e il file di configurazione di esempio `geoserver.example.toml` sull'host offline di destinazione (non è necessaria l'installazione di JDK, GDAL, PROJ o OpenSSL):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Generare una chiave master AES-256-GCM da 32 byte per la cifratura delle credenziali degli archivi dati (conservarne una copia sicura e non committarla mai nel repository del codice):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Validare la configurazione e installare il servizio di sistema:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Distribuzione su Cluster Docker e Kubernetes

La directory `deploy/` del repository include asset completi per containerizzazione e orchestrazione:

- **Docker / Compose**: disponibili in `deploy/docker/`, con build multi-stage che produce immagini compatte, pronte per l'importazione e l'esecuzione in reti interne isolate.
- **Helm Chart**: disponibile in `deploy/helm/`, preconfigurato con sonde `/healthz` (Liveness), `/readyz` (Readiness), `/metrics` (Prometheus ServiceMonitor) e scalabilità orizzontale automatica (HPA).
- **Modelli di reverse proxy**: disponibili in `deploy/proxy/`, comprensivi di template hardened per Nginx, Caddy e systemd, con inoltro corretto di `X-Forwarded-Proto`, `X-Forwarded-Host` e flussi SSE (con buffering disabilitato).

### Architettura consigliata per cluster stateless multi-replica

Quando si distribuiscono 2 o più repliche di `gs-server`:
1. **Database di catalogo**: utilizzare **PostgreSQL** al posto di SQLite locale (il comando `gs-server db migrate-to-postgres` consente di migrare agevolmente un'istanza SQLite esistente verso PostgreSQL). Le modifiche al catalogo vengono propagate all'intero cluster in pochi millisecondi tramite `LISTEN/NOTIFY` di PostgreSQL, aggiornando atomicamente `ArcSwap<CatalogSnapshot>`.
2. **Cache di tile L2 condivisa**: configurare un object storage condiviso compatibile S3 / MinIO (`object_store`) o un volume ad alte prestazioni condiviso per evitare rendering ridondanti tra i nodi.
3. **Chiave master condivisa**: tutte le repliche del cluster devono condividere la medesima `GS_MASTER_KEY` per decifrare le credenziali degli archivi dati memorizzate nel database.

---

## 3. Compilazione dal Codice Sorgente in Ambienti Completamente Isolati (Air-Gapped)

Se il dominio di sicurezza di destinazione vieta qualsiasi connessione verso Internet, è possibile preparare preventivamente il pacchetto delle dipendenze offline su una macchina di staging connessa:

```bash
# Preparazione della cache offline delle dipendenze Rust e frontend in ambiente connesso
cargo vendor vendor/
pnpm --dir ui fetch

# Dopo aver trasferito repository + vendor/ + pnpm-store/ nella rete isolata, compilare offline
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

Per ulteriori dettagli sulla gestione dei certificati interni, sul sandboxing di sicurezza e sulla verifica dei pacchetti offline, consultare la [Specifica di Distribuzione Offline e Intranet (EN)](/OFFLINE_DEPLOYMENT).
