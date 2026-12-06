# Registro delle Modifiche (Changelog)

Questa pagina documenta le principali evoluzioni funzionali, gli aggiornamenti architetturali e le correzioni di sicurezza delle versioni rilasciate di GeoServer-RS, in conformità con lo standard [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

---

## `v0.1.0` — 2026-12-06 (Prima Anteprima Open Source Completa)

### Motore Geospaziale Principale (`gs-server` e 16 Crate)
- **Nucleo geospaziale in Rust puro**: completata l'implementazione full-stack di `gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api` e `gs-migrator`, senza JVM né librerie dinamiche esterne per impostazione predefinita.
- **Stack completo dei protocolli OGC**: supporto per WMS 1.1.1/1.3.0, WFS 1.1/2.0 (inclusa modifica transazionale WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 e OGC API moderne (Features, Tiles, Maps, Styles, Coverages e Processes).
- **Cache di tile integrata e protezione ad alta concorrenza**: implementazione di `gs-tilecache` (cache L1 `moka` + L2 su disco/MBTiles/S3, metatile 3x3 con deduplicazione Singleflight, invalidazione automatica post-WFS-T) e lettura lock-free del catalogo tramite `ArcSwap<CatalogSnapshot>`.
- **Sicurezza e controllo di accesso spaziale (Spatial ACL)**: autenticazione con password Argon2id, catena JWT / API Key / Basic / OIDC, controllo di accesso spaziale in streaming (filtri CQL2 a livello di riga, allowlist degli attributi e ritaglio tramite recinzione poligonale) e log di audit completo.
- **Validazione della migrazione legacy**: verificata con il dataset classico `data/release` di GeoServer Java la compatibilità di aree di lavoro, archivi dati vettoriali/raster, gruppi di layer, stili SLD e rendering OGC.

### Workstation Desktop a Doppia Modalità e Interfaccia Studio 2.0 (`gs-desktop` e `ui/`)
- **Shell desktop nativa Tauri v2**: supervisione del sottoprocesso indipendente `gs-server --child`, handshake del token di sessione sicuro via `stdin`, registrazione locale zero-copy dei file, permanenza nella system tray, ripristino del focus della finestra e condivisione LAN autenticata.
- **Interfaccia moderna Studio 2.0**: progettazione integrale di 22 viste funzionali con doppio tema **Obsidian Dark** e **WCAG AA Daylight**, Dashboard guidata in 3 passaggi, barra laterale raggruppata da 236 px, tavolozza dei comandi globale (`Ctrl+K`) e console diagnostica inferiore.
- **Font variabili open source 100% offline**: distribuzione locale di `Inter Variable` (con supporto all'asse ottico `opsz`), `Noto Sans SC Variable` e `JetBrains Mono Variable` (tutti sotto licenza SIL OFL 1.1), verificati in CI a zero richieste esterne.
- **Gestione degli errori e resilienza dell'interfaccia**: filtraggio delle risposte HTML grezze provenienti da gateway non JSON e deduplicazione delle notifiche Toast per categoria di errore, prevenendo raffiche di avvisi durante il riavvio o l'indisponibilità del backend.

### Documentazione e Ingegneria Open Source
- Introduzione del sito di documentazione statica basato su **VitePress** (`docs/`) con workflow di pubblicazione automatica su **GitHub Pages** (`.github/workflows/docs.yml`), corredato da 25 schermate reali ad alta definizione e documentazione multilingue open source.
