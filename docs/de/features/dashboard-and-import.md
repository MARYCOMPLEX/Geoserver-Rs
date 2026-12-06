# Start-Dashboard und Ein-Klick-Datenimport

GeoServer-RS Studio wurde gezielt für einen schnellen, barrierearmen Einstieg in die Geodatenserver-Administration entworfen. Anstelle tief verschachtelter klassischer Formularmenüs begrüßt das System den Anwender direkt mit einem klar strukturierten **Drei-Schritt-Workflow: Daten importieren, Karte prüfen und gestalten, Standarddienste veröffentlichen**.

---

## 1. Start-Dashboard (Dunkel- und Hellmodus)

### Live-Screenshot im Dunkelmodus

![GeoServer-RS Studio Start-Dashboard im Dunkelmodus](/images/de/01-dashboard-dark.webp)

### Live-Screenshot im Hellmodus

![GeoServer-RS Studio Start-Dashboard im Hellmodus](/images/de/02-dashboard-light.webp)

### Aufbau der Benutzeroberfläche

1. **Klar gegliederte Seitenleiste links (feste Breite 236 px)**:
   - **Arbeitsplatz**: Start-Dashboard, Daten importieren, Karten-Studio, Stil-Studio
   - **Geodaten**: Arbeitsbereiche, Datenquellen, Layer, Layergruppen, Symbole & Schriften
   - **Dienste & Betrieb**: Kachel-Cache, Hintergrundaufgaben, Cluster-Synchronisierung, Migration, Konfigurations-Snapshots, Protokoll-Konsole
   - **System-Governance**: Räumliche ACL, Sicherheit & Schlüssel, Dienste & Einstellungen, Überwachung & Über
2. **Schnellstart-Karten in drei Schritten**:
   - **Schritt 1 (Lokale Geodaten importieren)**: Direkter Einstieg in den Drag-and-Drop- und Zero-Copy-Assistenten; Dateien können unmittelbar auf die Karte gezogen werden.
   - **Schritt 2 (Karten prüfen und Stile gestalten)**: Direkter Wechsel in das interaktive Karten-Studio oder das Stil-Studio.
   - **Schritt 3 (Dienste publizieren und verteilen)**: Schneller Zugriff auf die OGC-Protokoll-Konsole und die Cluster-Synchronisierung.
3. **Zentrale Betriebs-KPIs (vier symmetrische Kennzahlenkarten)**: Echtzeitübersicht über die Anzahl der Arbeitsbereiche und Datenquellen, veröffentlichte Layer samt Katalogrevision (`rev`), Umfang der Stilbibliothek sowie Trefferquote und Speicherbelegung des integrierten Kachel-Caches.
4. **Meine Geodaten-Layer & Standard-Kartendienst-Endpunkte (50/50-Zweispaltenlayout)**:
   - Die linke Spalte listet die zuletzt aktiven Layer und öffnet sie per Klick direkt im Karten-Studio.
   - Die rechte Spalte stellt kopierfertige Standard-URLs für **WMS 1.3.0, WFS 2.0.0, WMTS 1.0.0 und OGC API Features** zur unmittelbaren Einbindung in QGIS, OpenLayers, MapLibre oder Leaflet bereit.

---

## 2. Ein-Klick-Datenimport und lokale Zero-Copy-Direktregistrierung (`/import`)

![Live-Screenshot des Datenimport-Assistenten](/images/de/03-import-wizard.webp)

### Unterstützte Datenformate (standardmäßig reines Rust, ohne GDAL)

| Kategorie | Unterstützte Formate | Typische Merkmale |
| :--- | :--- | :--- |
| **Vektordateien** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Automatische Erkennung von Attributschema, Geometrietyp und Koordinatenreferenzsystem (inklusive `.prj`- und `.cpg`-Zeichensatzerkennung) |
| **Rasterdaten** | GeoTIFF / COG (`.tif`/`.tiff`), ImageMosaic-Verzeichnisse | Unterstützung für Mehrkanal-RGB, Einkanal-Höhenmodelle (DEM), Pyramiden-Übersichten und NoData-Transparenz |
| **Vorgerenderte Kachelpakete** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Direktes Durchreichen von Vektor- und Rasterkacheln ohne erneutes Rendering |
| **Geodatenbanken** | PostgreSQL / PostGIS | Direktanbindung über den Bereich Datenquellen, geeignet für Streaming-Abfragen auf Großtabellen und transaktionale WFS-T-Schreibzugriffe |

### Dualer Importmechanismus: Desktop-Workstation vs. Webbrowser

- **Desktop-Workstation (`gs-desktop`) – lokale Zero-Copy-Direktregistrierung**: Werden lokale GeoTIFF- oder GeoPackage-Dateien im Gigabyte-Bereich per Drag-and-Drop oder Dateidialog ausgewählt, registriert die Engine den Originalpfad über Tauri direkt – **ohne Dateikopien und ohne doppelten Speicherverbrauch**, innerhalb von Sekunden.
- **Webbrowser – fortsetzbarer Chunked-Upload**: Über `/api/v1/import/uploads` werden Dateien blockweise mit SHA-256-Prüfsumme übertragen; Shapefile-ZIP-Archive werden automatisch entpackt und in einem Schritt als Datenquelle angelegt, mit Begrenzungsrahmen berechnet und als Layer veröffentlicht.
