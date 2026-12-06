# Sincronizzazione Cluster, Migrazione Legacy e Snapshot di Configurazione

Per coprire l'intero ciclo di vita operativo dei dati geospaziali aziendali — **dalla migrazione di sistemi storici, alla cartografia su workstation desktop, fino alla pubblicazione su cluster di produzione e al ripristino GitOps** — GeoServer-RS offre nativamente tre strumenti operativi dedicati.

---

## 1. Sincronizzazione di Cluster e Istanze Remote (`/sync`)

![Schermata reale della sincronizzazione di cluster e istanze remote](/images/it/15-sync.webp)

- **Analisi dichiarativa delle differenze (`Diff`)**: selezionata un'istanza remota `gs-server` di destinazione dalla workstation desktop o dal nodo di controllo, il sistema calcola automaticamente le differenze strutturate (aggiunte, modifiche, eliminazioni e conflitti) su aree di lavoro, archivi dati, layer, gruppi di layer, stili e regole ACL.
- **Protezione ottimistica dai conflitti e push atomico**: verifica eventuali modifiche concorrenti sull'istanza remota tramite revisione del catalogo ed `ETag`, evitando sovrascritture accidentali in produzione; dopo la verifica dell'elenco delle modifiche, applica l'aggiornamento incrementale con `Apply` e registra la cronologia completa della sincronizzazione per scopi di audit e tracciabilità.

---

## 2. Procedura Guidata di Migrazione da GeoServer Java Legacy (`/migration`)

![Schermata reale della procedura guidata di migrazione da GeoServer Java legacy](/images/it/16-migration.webp)

- **Analisi automatizzata della `data_dir`**: esegue il parsing clean-room di aree di lavoro, namespace, archivi dati vettoriali e raster, layer, gruppi di layer, stili SLD, regole di sicurezza e configurazioni GWC presenti nella directory legacy.
- **Flusso di pre-verifica orientato alla sicurezza**:
  - Consente di abilitare preliminarmente la modalità **Dry-Run** per ispezionare l'elenco delle entità rilevate, le regole di riscrittura dei percorsi (`OLD_PREFIX=NEW_PREFIX`) e la diagnostica puntuale delle eventuali conversioni approssimate o non supportate.
  - Verificato il report, avvia l'importazione definitiva con un solo clic senza necessità di script manuali.

---

## 3. Snapshot di Configurazione e Ripristino GitOps (`/snapshots`)

![Schermata reale degli snapshot di configurazione e ripristino GitOps](/images/it/17-snapshots.webp)

- **Snapshot dichiarativi leggibili da sistemi e operatori**: esporta in un clic l'intero catalogo spaziale (aree di lavoro, configurazioni degli archivi dati, layer, gruppi di layer, stili e impostazioni dei servizi) in un **file snapshot YAML o JSON** con ordinamento deterministico, pronto per essere archiviato in Git per revisione del codice e tracciamento delle modifiche.
- **Oscuramento sicuro e strategie di importazione flessibili**: l'esportazione rimuove per impostazione predefinita i segreti in chiaro; in fase di ripristino o clonazione tra ambienti è possibile scegliere tra le strategie `Skip` (ignora risorse esistenti), `Overwrite` (sovrascrive e aggiorna) o `Fail` (interrompe in caso di conflitto), consentendo la ricostruzione completa del catalogo in pochi secondi in caso di disaster recovery o attivazione di nuovi data center.
