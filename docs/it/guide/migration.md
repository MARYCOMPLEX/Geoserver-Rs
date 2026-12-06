# Migrazione da GeoServer Java Legacy

GeoServer-RS mantiene un elevato grado di coerenza con la versione Java classica sia nei **concetti del dominio geospaziale** (aree di lavoro / Workspace, archivi dati / Store, layer / Layer, gruppi di layer / LayerGroup, stili / Style) sia nei **percorsi degli endpoint OGC** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` e servizi virtuali per area di lavoro). I client applicativi esistenti basati su **QGIS, OpenLayers, MapLibre, Leaflet, Cesium e ArcGIS** possono generalmente effettuare la transizione senza modifiche al codice.

Inoltre, GeoServer-RS integra `gs-migrator`, un motore di migrazione automatica sviluppato in modalità clean-room, utilizzabile sia da riga di comando per migrazioni batch sia tramite la **Procedura guidata di migrazione legacy** in interfaccia grafica.

---

## Processo di Migrazione in Quattro Fasi

### Fase 1: Verifica preliminare in sola lettura (Dry-Run)

Si raccomanda vivamente di eseguire preliminarmente il comando con `--dry-run` per generare un report diagnostico strutturato che verifichi mappature di percorso, conversioni degli stili e potenziali avvisi senza alterare il catalogo di destinazione:

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### Fase 2: Riscrittura dei percorsi e migrazione sicura delle credenziali

- **Riscrittura dei percorsi file**: utilizzare `--remap-path "vecchio_prefisso=nuovo_prefisso"` (ripetibile più volte) per aggiornare automaticamente i percorsi assoluti presenti nei file `datastore.xml` e `coveragestore.xml` legacy.
- **Password cifrate degli archivi dati**: se la `data_dir` di origine utilizza un keystore JCEKS per cifrare le credenziali dei database (come PostGIS), specificare tramite `--master-password-env LEGACY_MASTER_PW` il nome della variabile d'ambiente contenente la password master (evitando di esporre password in chiaro nella cronologia della shell). Il motore di migrazione decifra le credenziali e le ricifra immediatamente nel nuovo catalogo con la chiave master **AES-256-GCM** di GeoServer-RS.
- **Aggiornamento trasparente delle password utente**: gli hash legacy importati vengono contrassegnati come storici e aggiornati in modo trasparente ad **Argon2id** al primo accesso riuscito di ciascun utente su GeoServer-RS.

### Fase 3: Esecuzione della migrazione effettiva (CLI o procedura guidata in Studio)

Esecuzione da riga di comando:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

In alternativa, nella pagina **Migrazione legacy** di GeoServer-RS Studio (desktop o web), è possibile selezionare la directory sorgente, configurare le regole di riscrittura dei percorsi e avviare l'importazione guidata monitorando in tempo reale il dettaglio di aree di lavoro, archivi dati, layer, gruppi di layer e stili importati (si veda [Sincronizzazione Cluster, Snapshot e Migrazione Legacy](/it/features/cluster-sync-and-snapshots)).

### Fase 4: Verifica del rendering e commutazione del traffico

1. Esaminare in `migration-report.json` ogni voce classificata come `EXACT`, `APPROXIMATED` o `UNSUPPORTED` (ad esempio i dettagli relativi a stili CSS/YSLD o modelli FreeMarker).
2. Verificare nello **Studio Cartografico** i layer e i gruppi di layer prioritari, controllando sistema di riferimento (CRS), riquadro di delimitazione, etichettatura e resa degli stili.
3. Conclusa la validazione, indirizzare il traffico dal reverse proxy o dal DNS verso GeoServer-RS.

---

## Scelte Architetturali Intenzionali (da Valutare Preventivamente)

Per preservare snellezza del codice, tipizzazione forte e sicurezza elevata, GeoServer-RS non emula intenzionalmente la compatibilità 1:1 con due componenti storici della versione legacy:

1. **API REST del piano di controllo amministrativo**: le interfacce XML legacy `/geoserver/rest/*` non sono replicate; al loro posto è esposta la nuova API amministrativa **OpenAPI 3.1 JSON fortemente tipizzata `/api/v1/*`**, con autenticazione obbligatoria, controllo ottimistico della concorrenza tramite `ETag` / `If-Match` e risposte d'errore conformi a RFC 7807. La tabella di corrispondenza completa è disponibile nella [Guida Ingegneristica alla Migrazione (EN)](/MIGRATION_GUIDE).
2. **Protocolli obsoleti dismessi**: non sono implementati i protocolli ormai superati **CSW 2.0.2**, **XML WPS 1.0/2.0** e **WCS 1.0/1.1**, sostituiti dai corrispondenti standard moderni **OGC API Processes** e **WCS 2.0.1 / OGC API Coverages**.
