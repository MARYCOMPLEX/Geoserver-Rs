# Architettura a Doppia Modalità: Workstation Desktop vs Server

Uno dei principali punti di forza ingegneristici di GeoServer-RS è il modello **«un unico motore geospaziale in Rust puro, due modalità operative complementari»**. Sia durante la progettazione cartografica locale su laptop sia in esecuzione su cluster ad alta disponibilità nel data center, il codice sottostante per il calcolo geometrico, la compilazione degli stili, il rendering delle mappe, il controllo di accesso spaziale (Spatial ACL) e il parsing dei protocolli OGC è **riutilizzato al 100%**, eliminando alla radice le discrepanze tra anteprima locale e resa in produzione.

---

## Confronto dell'Architettura a Doppia Modalità

```text
+----------------------------------------------------------------------------+
|                     GeoServer-RS Studio (React 19 UI)                      |
|      Unica interfaccia a doppio tema · 100% offline · Font open source     |
+-------------------+------------------------------------+-------------------+
                    | Tauri IPC + 127.0.0.1 effimero     | HTTP/HTTPS Same-Origin
                    v                                    v
+------------------------------------+   +------------------------------------+
| Modalità A: Workstation Desktop    |   | Modalità B: Server / Cluster       |
| gs-desktop (Tauri v2 Shell)        |   | gs-server (Singolo Binario)        |
+------------------------------------+   +------------------------------------+
| - Supervisiona gs-server --child   |   | - Esecuzione su Linux/Windows/K8s  |
| - Token CSPRNG passato via stdin   |   | - Catalogo SQLite WAL o PostgreSQL |
| - Registrazione locale zero-copy   |   | - Sync snapshot via LISTEN/NOTIFY  |
| - System tray & sharing LAN sicuro |   | - Servizi nativi systemd / Windows |
| - Esportazione progetti QGIS .qgs  |   | - HTTPS rustls e metriche Prom     |
+-------------------+----------------+   +----------------+-------------------+
                    |                                     ^
                    +--- Protocollo Sync (/api/v1/sync/*)-+
                         Analisi Diff · Rilevamento conflitti · Push incrementale
```

---

## Scenari di Utilizzo e Criteri di Scelta

| Criterio | Workstation Desktop Nativa (`gs-desktop`) | Server / Cluster (`gs-server`) |
| :--- | :--- | :--- |
| **Utenti tipici** | Cartografi GIS, analisti geospaziali/telerilevamento, sviluppatori frontend/backend | Amministratori di sistema, architetti di piattaforme GIS, servizi cartografici aziendali |
| **Modalità di avvio** | Doppio clic sull'eseguibile con gestione automatica del sottoprocesso `gs-server` | CLI / `systemd` / Windows Service / Docker / Helm |
| **Importazione dati** | Selettore file nativo del sistema operativo e **registrazione locale zero-copy** tramite percorso | Caricamento a blocchi con ripresa via browser, volumi server montati, connessione diretta PostGIS |
| **Sicurezza predefinita** | Ascolto su `127.0.0.1` su porta effimera + token temporaneo via `stdin`; autenticazione obbligatoria all'attivazione della condivisione LAN | Autenticazione obbligatoria per impostazione predefinita (JWT / API Key / Basic / OIDC), ricaricamento a caldo dei certificati TLS |
| **Protezione dai guasti e modalità provvisoria** | Riavvio automatico con backoff esponenziale, circuit breaker e passaggio immediato alla modalità provvisoria in sola lettura per diagnostica | Isolamento sandbox `systemd` e sonde Kubernetes Liveness/Readiness |
| **Gestione multi-istanza** | Il selettore nella barra superiore passa in un istante tra **motore locale** e qualsiasi **cluster remoto di test o produzione** | Istanza singola o cluster stateless multi-replica dietro load balancer esterno |

---

## Flusso di Lavoro Consigliato per i Team: Cartografia Locale e Pubblicazione sul Cluster

1. **Iterazione rapida locale zero-copy**: sulla propria postazione con `gs-desktop`, collegare direttamente archivi locali di grandi dimensioni (Shapefile, GeoPackage, GeoTIFF), rifinire gli stili SLD o MapLibre nello **Studio degli Stili** e verificare la resa autorevole lato server tramite il confronto a tendina.
2. **Connessione al cluster remoto**: aggiungere dal selettore di istanza superiore o dalla pagina **Sincronizzazione cluster** l'indirizzo e le credenziali del server `gs-server` di collaudo o produzione (su desktop le credenziali sono cifrate nel Keyring nativo del sistema operativo).
3. **Anteprima delle differenze e push incrementale**: nella pagina **Sincronizzazione cluster**, eseguire un confronto `Diff` per ispezionare esattamente le aree di lavoro, i layer e gli stili in aggiunta, modifica o rimozione; verificata l'assenza di conflitti, eseguire `Apply` per una pubblicazione atomica sul cluster di produzione.
4. **Archiviazione degli snapshot e ripristino rapido**: dalla pagina **Snapshot di configurazione**, esportare lo snapshot dichiarativo in formato YAML/JSON in un repository Git per garantire audit GitOps e ripristino della configurazione del catalogo in pochi secondi.
