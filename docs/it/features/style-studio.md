# Studio degli Stili (Style Studio)

Lo **Studio degli Stili (Style Studio)** supera il tradizionale flusso manuale basato su file XML prolissi e riavvii ripetitivi, riunendo in un unico ambiente la **procedura guidata di classificazione cromatica, l'editor di codice professionale Monaco, la conversione bidirezionale tra SLD e MapLibre con diagnostica dettagliata, l'anteprima autorevole lato server in tempo reale e il ripristino della cronologia delle versioni**.

---

## Interfaccia Reale (Doppio Tema Scuro e Chiaro)

### Tema scuro

![Studio degli Stili in tema scuro](/images/it/06-style-studio-dark.webp)

### Tema chiaro

![Studio degli Stili in tema chiaro](/images/it/07-style-studio-light.webp)

---

## Funzionalità Principali

1. **Nucleo unificato `StyleIR` e supporto nativo doppio formato**:
   - Supporta nativamente sia **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** sia **MapLibre Style Specification v8 (JSON)**.
   - Durante la modifica e il salvataggio **preserva integralmente il testo sorgente originale e i commenti**, compilando istantaneamente lo stile nel modello fortemente tipizzato `StyleIR` utilizzato dal motore di rendering `gs-render`.
2. **Conversione bidirezionale SLD e MapLibre con report diagnostico**:
   - Un pulsante nella barra degli strumenti converte istantaneamente lo stile tra SLD XML e MapLibre JSON.
   - Applica rigorosamente la formula standard OGC del pixel da 0,28 mm per la conversione tra `ScaleDenominator` e livelli di `Zoom` e genera un **Conversion Report** strutturato che indica per ciascuna regola se la mappatura è `Exact` (esatta), `Approximated` (approssimata) oppure `Unsupported` (supportata esclusivamente nel rendering lato server).
3. **Moduli visuali e procedura guidata di classificazione cromatica**:
   - Consente di configurare colori di riempimento, spessore e tratteggio dei contorni, dimensioni dei simboli puntuali, font e aloni (Halo) delle etichette cartografiche nonché scale cromatiche (`ColorMap`) per raster DEM senza dover scrivere manualmente i tag XML.
   - Calcola automaticamente classificazioni a intervalli uguali o per quantili sugli attributi numerici vettoriali (come popolazione, superficie o quota), generando le relative regole di stile.
4. **Editor di codice Monaco integrato offline**:
   - Integra una distribuzione 100% offline di Monaco Editor (comprensiva di worker locali XML/JSON/CQL2) con font a legature `JetBrains Mono Variable`, salvataggio rapido `Ctrl+S`, evidenziazione della sintassi e **segnalazione inline degli errori** restituiti dal validatore `gs-style`.
5. **Anteprima autorevole lato server in tempo reale e ripristino versioni**:
   - Il pannello di anteprima a destra consente di associare qualsiasi layer reale del catalogo e aggiornare istantaneamente mappa e legenda tramite `/api/v1/styles/preview` e `GetLegendGraphic`.
   - Ogni salvataggio crea automaticamente uno snapshot immutabile della versione dello stile, permettendo di confrontare le differenze e ripristinare una versione precedente in un solo clic.
