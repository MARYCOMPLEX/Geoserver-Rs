# Interaktives Karten-Studio

Das **Karten-Studio (Map Studio)** bildet die zentrale interaktive Arbeitsfläche für die tägliche kartographische Prüfung, die Kontrolle mehrerer überlagerter Layer und die punktgenaue Attributabfrage. Technisch kombiniert es lokal eingebettetes **MapLibre GL JS** mit Echtzeit-**WMS- und MVT-Kacheln** aus der Rust-Rendering-Engine `gs-render` und schaltet in Umgebungen ohne GPU automatisch auf autoritatives Server-Rendering um.

---

## Live-Ansichten (Dunkel- und Hellmodus)

### Live-Screenshot im Dunkelmodus

![Interaktives Karten-Studio im Dunkelmodus](/images/de/04-map-studio-dark.webp)

### Live-Screenshot im Hellmodus

![Interaktives Karten-Studio im Hellmodus](/images/de/05-map-studio-light.webp)

---

## Zentrale Funktionsmerkmale

1. **Multi-Layer-Überlagerung und Sichtbarkeitssteuerung**:
   - Im linken Layer-Baum lassen sich beliebige veröffentlichte Vektor- und Raster-Layer sowie Layergruppen aktivieren, in ihrer Zeichenreihenfolge sortieren, in der Deckkraft stufenlos regeln, mit alternativen Stilen verknüpfen und per Klick exakt auf ihren Begrenzungsrahmen zentrieren (*Zoom to Layer*).
2. **Wischvergleich zwischen Client-Vorschau und autoritativem Server-Rendering (Swipe)**:
   - Im geteilten Wischmodus lassen sich unterschiedliche Stilversionen eines Layers oder WebGL-Vektorkacheln direkt neben dem autoritativen serverseitigen `tiny-skia`-WMS-Rasterbild verschieben und pixelgenau vergleichen – so werden Abweichungen vor der Produktivfreigabe zuverlässig ausgeschlossen.
3. **Pixelgenaue Feature-Abfrage (`GetFeatureInfo`)**:
   - Ein Klick auf ein beliebiges Objekt in der Karte löst automatisch eine OGC-WMS-`GetFeatureInfo`-Abfrage aus (der Server erweitert den Suchpuffer dynamisch anhand der aktuellen Symbolgröße und unterstützt sowohl Vektorattribute als auch Raster-Pixelwerte je Kanal) und zeigt das strukturierte Ergebnis im rechten Detailpanel an.
4. **Dynamische Echtzeit-Filterung via CQL2**:
   - Ohne Datenbestände zu kopieren oder neue Layer anzulegen, können direkt im Karten-Studio standardisierte `CQL2`-Ausdrücke (etwa `PERSONS > 5000000` oder räumliche Prädikate wie `S_INTERSECTS(...)`) angewendet werden, um die Darstellung unmittelbar einzuschränken.
5. **Schwebendes GIS-HUD und schnelles Teilen**:
   - Laufende Anzeige des aktiven Koordinatenreferenzsystems (z. B. `EPSG:3857` oder `EPSG:4326`), der aktuellen Mauskoordinaten, der OGC-Maßstabszahl und der Zoomstufe.
   - Ein-Klick-Kopieren der korrespondierenden WMS-, WMTS-, XYZ- und TileJSON-Links sowie Export einer nativen **QGIS-Projektdatei (`.qgs`)** zum direkten Weiterarbeiten in QGIS.
