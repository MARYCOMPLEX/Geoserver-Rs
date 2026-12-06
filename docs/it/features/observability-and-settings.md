# Configurazione dei Servizi, Monitoraggio Operativo e Autenticazione

Oltre all'organizzazione dei dati spaziali e alla produzione cartografica, GeoServer-RS Studio mette a disposizione una suite completa di strumenti amministrativi per ambienti di produzione, che comprende la governance per singolo protocollo, l'osservabilità in tempo reale, l'autodiagnosi offline e l'autenticazione multi-istanza.

---

## 1. Attivazione Globale e Parametri dei Servizi OGC (`/services`)

![Schermata reale della configurazione dei servizi OGC](/images/it/21-services.webp)

- **Governance granulare per protocollo**: consente di abilitare o disabilitare indipendentemente **WMS, WFS, WMTS, WCS e OGC API** (alla disattivazione, il relativo endpoint risponde immediatamente con `404 / ServiceDisabled`, riducendo la superficie d'attacco).
- **Quote e metadati di servizio**: permette di configurare titolo pubblico, descrizione, dimensione massima in pixel per singola richiesta cartografica, limite massimo di elementi per pagina WFS, impostazioni predefinite di antialiasing e strategie di caching, con possibilità di sovrascrittura a livello di singola area di lavoro.

---

## 2. Impostazioni Globali di Sistema (`/settings`)

![Schermata reale delle impostazioni globali di sistema](/images/it/22-settings.webp)

- **Configurazione dell'istanza e parametri operativi**: centralizza l'URL base del proxy pubblico (`proxy_base_url`), la codifica dei caratteri, la precisione numerica, le informazioni di contatto e le quote predefinite di qualità del servizio (QoS) sulla concorrenza.
- **Funzionalità dedicate alla workstation desktop**: in modalità `gs-desktop` consente di gestire più profili locali di `data_dir`, configurare la permanenza in background nell'area di notifica di sistema alla chiusura della finestra e attivare in un clic la **condivisione LAN autenticata**.

---

## 3. Monitoraggio e Osservabilità (`/observability`)

![Schermata reale del pannello di monitoraggio e diagnostica](/images/it/23-observability.webp)

- **Pannello metriche in tempo reale**: raccoglie e visualizza automaticamente il throughput delle richieste (QPS), le latenze P50/P95/P99, la concorrenza attiva, il livello del budget di memoria, il numero di revisione dello snapshot del catalogo (`rev`) e lo stato di salute del pool di connessioni al database.
- **Endpoint Prometheus nativo**: `/metrics` espone metriche testuali standard Prometheus integrabili direttamente con Grafana; `/healthz` e `/readyz` si integrano nativamente con le sonde di stato Kubernetes.
- **Regolazione dinamica del livello di log senza riavvio**: consente di modificare a caldo dall'interfaccia l'espressione filtro di `tracing` (ad esempio passando temporaneamente da `info` a `gs_render=debug,info`) per analizzare problemi di rendering o query SQL senza interrompere il servizio.

---

## 4. Informazioni di Sistema e Inventario Moduli (`/about`)

![Schermata reale della pagina Informazioni di GeoServer-RS](/images/it/24-about.webp)

- Mostra in modo immediato la versione corrente del motore, i feature flag di compilazione attivi, lo stato del registro dei moduli principali in Rust puro (attivo, degradato o disabilitato), la dichiarazione di doppia licenza open source (`Apache-2.0 OR MIT`) e l'informativa sull'implementazione indipendente clean-room.

---

## 5. Autenticazione in Doppia Modalità (`/login`)

![Schermata reale della pagina di accesso e autenticazione](/images/it/25-login.webp)

- Progettata per server headless e cluster remoti, supporta l'accesso tramite **nome utente e password (Argon2id + JWT)** oppure tramite **API Key**; quando dalla workstation desktop ci si collega al motore locale integrato, la shell Tauri esegue automaticamente l'handshake sicuro senza password tramite il token di sessione trasmesso via `stdin`.
