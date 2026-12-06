# Panoramica Completa delle Funzionalità

Questa sezione illustra attraverso **25 schermate reali ad alta definizione acquisite da un'istanza attiva del motore geospaziale in Rust puro `gs-server`** tutti i 22 moduli funzionali di GeoServer-RS Studio (sia in tema scuro sia in tema chiaro). Tutte le aree di lavoro, gli archivi dati, i 24 layer vettoriali e raster, i 4 gruppi di layer compositi, i 27 stili SLD e le 13 regole di controllo di accesso spaziale (ACL) visibili nelle immagini provengono da un'istanza `gs-server` realmente in esecuzione, **senza dati simulati e senza richieste verso CDN esterni**.

---

## Mappa di Navigazione dei Moduli

| Categoria | Pagine principali | Funzionalità chiave | Guida illustrata |
| :--- | :--- | :--- | :--- |
| **Area operativa** | Dashboard guidata, Importazione dati | Procedura guidata in 3 passaggi, importazione drag-and-drop zero-copy, copia immediata degli URL OGC standard, doppio tema chiaro/scuro | [Dettagli](/it/features/dashboard-and-import) |
| **Cartografia e stili** | Studio Cartografico, Studio degli Stili | Sovrapposizione multi-layer in tempo reale, confronto a tendina, ispezione puntuale degli elementi, conversione bidirezionale SLD / MapLibre, procedura guidata di classificazione cromatica | [Studio Cartografico](/it/features/map-studio) · [Studio degli Stili](/it/features/style-studio) |
| **Catalogo spaziale** | Aree di lavoro, Archivi dati, Layer, Gruppi di layer, Simboli e font | Gestione unificata di sorgenti vettoriali, raster e tile, rilevamento automatico del CRS, calcolo dei limiti geografici, gruppi di layer compositi, libreria offline di icone e font | [Dettagli](/it/features/catalog-management) |
| **Cache di tile e attività** | Cache di tile, Centro attività in background | Cache a due livelli L1/L2, metatile 3x3, gestione GridSet, operazioni di Seed/Truncate e log di avanzamento in tempo reale | [Dettagli](/it/features/tile-cache-and-tasks) |
| **Sincronizzazione e migrazione** | Sincronizzazione cluster, Migrazione legacy, Snapshot di configurazione | Sincronizzazione incrementale Diff/Apply da workstation locale a cluster remoto, migrazione automatizzata da `data_dir` Java, snapshot dichiarativi YAML GitOps | [Dettagli](/it/features/cluster-sync-and-snapshots) |
| **Test protocolli** | Console interattiva di test OGC | Composizione guidata di richieste WMS / WFS / WCS / WMTS / OGC API con anteprima cartografica immediata e risposta GeoJSON/XML evidenziata | [Dettagli](/it/features/ogc-protocols) |
| **Governance della sicurezza** | Controllo di accesso spaziale ACL, Centro di sicurezza | Utenti, ruoli e API Key RBAC, recinzioni poligonali e filtri CQL2 a livello di riga, simulatore di regole, log di audit | [Dettagli](/it/features/security-and-acl) |
| **Monitoraggio e configurazione** | Servizi OGC, Impostazioni di sistema, Monitoraggio, Informazioni, Accesso | Attivazione e limiti per protocollo, metriche Prometheus, regolazione dinamica dei livelli di log, accesso multi-modalità | [Dettagli](/it/features/observability-and-settings) |

---

## Design a Doppio Tema Chiaro e Scuro

GeoServer-RS Studio integra due sistemi completi di design token: **Obsidian Dark (`#080C12`)** e **WCAG AA Daylight (`#F3F5F8`)**, abbinati a font variabili open source pacchettizzati offline (`Inter Variable`, `Noto Sans SC Variable` e `JetBrains Mono Variable`), commutabili istantaneamente senza sfarfallii dalla barra di navigazione superiore:

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/it/01-dashboard-dark.webp" alt="Dashboard iniziale in tema scuro" />
    <div class="gs-shot-caption">Tema Obsidian Dark (progettato per sessioni cartografiche prolungate)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/it/02-dashboard-light.webp" alt="Dashboard iniziale in tema chiaro" />
    <div class="gs-shot-caption">Tema chiaro WCAG AA (elevata leggibilità in ambienti d'ufficio luminosi)</div>
  </div>
</div>

---

## Strumenti Globali di Produttività

- **Tavolozza dei comandi globale (`Ctrl + K` / `Cmd + K`)**: accessibile da qualsiasi vista per eseguire ricerche fuzzy su tutti i layer, stili, aree di lavoro e sezioni dell'interfaccia e raggiungere direttamente la risorsa desiderata.
- **Selettore di istanza nella barra superiore**: su workstation desktop consente di passare istantaneamente tra il **motore locale integrato** e qualsiasi numero di **istanze remote `gs-server` di collaudo o produzione**.
- **Barra di stato inferiore in tempo reale**: mostra costantemente lo stato della connessione al motore, il numero di revisione del catalogo (`rev`), il CRS attivo, le coordinate geografiche correnti e il livello di zoom, oltre al pulsante per aprire la **console diagnostica in tempo reale**.
