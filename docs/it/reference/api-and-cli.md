# Riferimento Rapido CLI e API `/api/v1`

Il singolo binario `gs-server` integra un'interfaccia completa a riga di comando che copre l'esecuzione del server, la registrazione come servizio di sistema, la gestione degli snapshot di configurazione, la migrazione da GeoServer legacy, la manutenzione del database, il ripristino dell'account amministratore, la pre-generazione della cache di tile e la consultazione offline del registro EPSG.

---

## 1. Sottocomandi CLI Principali

| Comando | Descrizione | Esempio tipico |
| :--- | :--- | :--- |
| `serve` | Avvia il server geospaziale HTTP/HTTPS con Web Studio integrato | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Installa, avvia, arresta o rimuove il servizio Windows Service o Linux systemd | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Valida `geoserver.toml` o importa/esporta snapshot del catalogo YAML/JSON | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Esegue la migrazione automatica da una `data_dir` di GeoServer Java legacy | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Migrazione dello schema, controllo di integrità, backup a caldo e migrazione SQLite verso PostgreSQL | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Ripristina o crea un account amministratore locale (hash Argon2id) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Avvia da riga di comando la pre-generazione (Seed) o pulizia (Truncate) delle piramidi di tile | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Consulta le definizioni offline dei CRS EPSG incorporati (WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | Stampa versione, metadati di compilazione, feature Cargo attive e inventario dei moduli | `gs-server version` |

### Parametri e variabili d'ambiente principali di `serve`

| Parametro CLI | Variabile d'ambiente | Valore predefinito / Descrizione |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Specifica il percorso del file di configurazione `geoserver.toml` (parametro globale) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Specifica la directory radice per catalogo spaziale, SQLite, log e cache |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Indirizzo di ascolto (ad esempio `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Sovrascrive la porta di ascolto |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Percorsi del certificato e della chiave privata HTTPS per `rustls` (con ricaricamento a caldo) |
| `--safe-mode` | — | Avvia in modalità provvisoria in sola lettura disabilitando le estensioni opzionali per la diagnostica |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Imposta il filtro di livello log e il formato di output `text` o `json` |

---

## 2. Panoramica delle API Amministrative `/api/v1/*`

Tutti gli endpoint del piano di controllo amministrativo seguono un contratto uniforme:
- **Autenticazione obbligatoria**: supporta `Authorization: Bearer <JWT>`, `X-API-Key: <key>` o HTTP Basic (il passaggio di token nella query string URL è rigorosamente vietato).
- **OpenAPI 3.1 fortemente tipizzata**: una volta avviato il server, la specifica è disponibile su `/api/v1/openapi.json` e la documentazione interattiva offline Scalar è accessibile su `/api/v1/docs`.
- **Errori standard e controllo della concorrenza**: le risposte d'errore sono conformi a RFC 7807 (`application/problem+json`) con `request_id` incluso; gli endpoint di scrittura supportano il controllo ottimistico tramite `ETag` / `If-Match` e le chiavi di idempotenza `Idempotency-Key`.

### Gruppi principali di endpoint

| Gruppo | Percorsi tipici | Funzionalità |
| :--- | :--- | :--- |
| **Autenticazione e sessioni** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Accesso con emissione JWT, consultazione dell'identità corrente e dei ruoli |
| **Sistema e monitoraggio** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Stato di salute, riepilogo metriche, livello di log dinamico, ricaricamento del catalogo |
| **Catalogo spaziale** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | Operazioni CRUD complete, test di connessione, enumerazione dei layer nativi, pubblicazione massiva, calcolo dei riquadri di delimitazione |
| **Motore degli stili** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | Validazione SLD/MapLibre, report di conversione bidirezionale, anteprima immediata e ripristino di versione |
| **Importazione dati** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Registrazione locale zero-copy su desktop e caricamento web a blocchi con ripresa |
| **Cache di tile e attività** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Statistiche cache, GridSet, avvio di operazioni Seed/Truncate e annullamento di attività |
| **Cluster e snapshot** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Confronto differenze e sincronizzazione verso cluster remoti, import/export snapshot YAML, migrazione legacy |
| **Sicurezza e ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | Gestione RBAC, configurazione e simulazione delle regole di controllo di accesso spaziale ACL, log di audit |
| **Eventi in tempo reale** | `GET /api/v1/events/catalog` | Flusso SSE per notifiche di revisione del catalogo e avanzamento delle attività in background |
