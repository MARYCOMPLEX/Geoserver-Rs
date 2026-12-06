# Domande Frequenti e Risoluzione dei Problemi (FAQ)

## Installazione e Avvio

### D1: È necessario preinstallare Java, GDAL o PROJ per eseguire GeoServer-RS?
**No.** La build predefinita produce un singolo binario collegato staticamente in Rust puro al 100%, che include nativamente `geo`, `i_overlay`, `proj4rs` (con registro offline EPSG e CGCS2000), `tiny-skia`, `cosmic-text` e SQLite. L'adattatore opzionale GDAL (`--features gdal-ext`) è richiesto solo qualora occorra leggere rari formati proprietari storici di telerilevamento o CAD.

### D2: Cosa fare se si è dimenticata la password casuale generata al primo avvio del server headless `gs-server`?
È possibile rigenerare in sicurezza o reimpostare tramite variabile d'ambiente la password dell'utente `admin` (memorizzata con hash Argon2id) eseguendo il comando CLI:

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### D3: Perché su Windows un doppio clic su `gs-desktop.exe` non apre una nuova finestra?
GeoServer-RS Desktop applica un lock a istanza singola per tutelare l'integrità del catalogo. Se in precedenza è stata chiusa la finestra con l'opzione «mantieni in esecuzione nell'area di notifica» attiva, il doppio clic su `gs-desktop.exe` richiama e porta in primo piano la finestra esistente; è inoltre possibile fare clic con il tasto destro sull'icona nella system tray e selezionare **Apri Studio** oppure **Esci**.

---

## Rendering Cartografico e Stili

### D4: Perché una richiesta WMS 1.3.0 in `EPSG:4326` restituisce una mappa spostata o vuota?
Secondo la specifica ufficiale OGC WMS 1.3.0, il parametro `BBOX` per `EPSG:4326` adotta rigorosamente l'**ordine latitudine-prima (`ymin,xmin,ymax,xmax`)**, mentre WMS 1.1.1 e `CRS:84` usano l'**ordine longitudine-prima (`xmin,ymin,xmax,ymax`)**. GeoServer-RS applica scrupolosamente la norma OGC; se il client presuppone l'ordine longitudine-prima, utilizzare `CRS=CRS:84` oppure `VERSION=1.1.1`.

### D5: Nei container Linux offline le etichette multilingue o CJK possono apparire come quadratini mancanti?
**No.** Il motore integra di serie un set compatto di font di fallback e rileva automaticamente i font installati sull'host nonché quelli gestiti in `<data_dir>/fonts/`; inoltre è possibile caricare in qualsiasi momento font personalizzati `.ttf`/`.otf` (ad esempio Noto Sans) dalla pagina **Icone e font** di Studio con attivazione immediata.

### D6: È normale riscontrare lievi differenze nel posizionamento delle etichette tra l'anteprima MapLibre e l'output WMS lato server?
**Sì, è un comportamento atteso.** Nel browser MapLibre GL JS utilizza un rendering rapido approssimato tramite WebGL SDF, mentre lato server `gs-render` esegue un rendering autorevole basato su `tiny-skia`, `cosmic-text` e risoluzione precisa delle collisioni tramite `rstar`. Per validare l'aspetto finale di produzione, utilizzare l'**anteprima autorevole lato server** o il **confronto a tendina** nello Studio Cartografico o nello Studio degli Stili.

---

## Sicurezza e Migrazione

### D7: Come condividere in sicurezza le mappe dalla workstation desktop con colleghi nella rete locale (LAN)?
Attivando la **Condivisione LAN** dalle **Impostazioni di sistema** o dal menu della system tray, `gs-server` passa l'ascolto su `0.0.0.0` e **impone automaticamente l'autenticazione su tutti gli endpoint**, impedendo accessi anonimi non autorizzati. Dalla pagina **Utenti e chiavi** è possibile emettere API Key con privilegi minimi e data di scadenza dedicate ai colleghi.

### D8: Dopo la migrazione da GeoServer Java legacy occorre modificare il codice dei client QGIS o OpenLayers?
I percorsi degli endpoint OGC (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` e i servizi virtuali per area di lavoro) rimangono compatibili, consentendo ai client cartografici di migrare praticamente senza modifiche. Occorre aggiornare esclusivamente gli script di automazione amministrativa dalle vecchie API XML `/geoserver/rest/*` alle nuove API JSON fortemente tipizzate `/api/v1/*`.
