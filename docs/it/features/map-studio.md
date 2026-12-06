# Studio Cartografico Interattivo (Map Studio)

Lo **Studio Cartografico (Map Studio)** è l'ambiente di visualizzazione integrato dedicato alla verifica cartografica quotidiana, al controllo della sovrapposizione multi-layer e all'interrogazione degli attributi degli elementi. Combina una distribuzione locale 100% offline di **MapLibre GL JS** con le **tile WMS e MVT** generate in tempo reale dal motore lato server in Rust puro `gs-render`, supportando l'accelerazione hardware GPU con fallback automatico al rendering autorevole lato server in assenza di GPU.

---

## Interfaccia Reale (Doppio Tema Scuro e Chiaro)

### Tema scuro

![Studio Cartografico interattivo in tema scuro](/images/it/04-map-studio-dark.webp)

### Tema chiaro

![Studio Cartografico interattivo in tema chiaro](/images/it/05-map-studio-light.webp)

---

## Funzionalità Principali

1. **Sovrapposizione multi-layer e controllo della visibilità in tempo reale**:
   - L'albero dei layer a sinistra consente di attivare o disattivare qualsiasi layer vettoriale, raster o gruppo di layer pubblicato, modificarne l'ordine di sovrapposizione, regolarne l'opacità tramite cursore, cambiare lo stile associato ed eseguire lo zoom diretto sull'estensione geografica del layer (Zoom to Layer).
2. **Confronto a tendina tra anteprima client e rendering autorevole server (Swipe)**:
   - Permette di attivare istantaneamente una vista divisa a tendina scorrevole per confrontare fianco a fianco versioni diverse dello stile sullo stesso layer, oppure le tile vettoriali WebGL rispetto al rendering raster WMS autorevole generato lato server con `tiny-skia`, garantendo la piena fedeltà al pixel prima della pubblicazione in produzione.
3. **Ispezione puntuale degli elementi (`GetFeatureInfo`)**:
   - Un clic su qualsiasi elemento della mappa invia automaticamente una richiesta OGC WMS `GetFeatureInfo` (il server amplia dinamicamente la tolleranza di selezione in base alla dimensione del simbolo attivo, supportando sia elementi vettoriali sia il campionamento dei valori di banda dei pixel raster) e visualizza la tabella strutturata degli attributi nel pannello laterale destro.
4. **Filtro dinamico in tempo reale con CQL2**:
   - Senza modificare i dati sorgente né creare nuovi layer, è possibile inserire direttamente un'espressione di filtro `CQL2` standard (ad esempio `PERSONS > 5000000` o un predicato spaziale `S_INTERSECTS(...)`) per filtrare istantaneamente gli elementi visualizzati sulla mappa.
5. **HUD cartografico in sovrimpressione e condivisione rapida**:
   - Visualizza in tempo reale il sistema di riferimento di coordinate corrente (ad esempio `EPSG:3857` / `EPSG:4326`), le coordinate geografiche del cursore, il denominatore di scala conforme a OGC e il livello di zoom.
   - Consente di copiare in un clic gli URL WMS / WMTS / XYZ / TileJSON corrispondenti alla vista attiva o di esportare un file di progetto nativo **QGIS (`.qgs`)** apribile direttamente in QGIS.
