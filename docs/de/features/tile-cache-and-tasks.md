# Kachel-Cache und Hintergrundaufgaben

GeoServer-RS verfügt über eine nativ integrierte, vollständig in Rust entwickelte Kachel-Cache-Engine (**`gs-tilecache`**). Dadurch stehen hochdurchsatzfähige Kartenkachel-Beschleunigung und asynchrone Auftragssteuerung ohne separaten GeoWebCache- oder Redis-Cluster unmittelbar bereit.

---

## 1. Kachel-Cache-Verwaltung (`/tile-cache`)

![Live-Screenshot der Kachel-Cache-Verwaltung](/images/de/13-tile-cache.webp)

### Kernfunktionen

- **Zweistufige L1/L2-Cache-Architektur**:
  - **L1-Hotspot-In-Memory-Cache**: Hochgradig nebenläufiger LRU-/TinyLFU-Cache auf Basis von `moka` mit Antwortzeiten im Mikrosekundenbereich für stark frequentierte Kacheln.
  - **L2-Persistenter Speicher**: Unterstützt lokale Dateisystemverzeichnisse, MBTiles sowie S3-/MinIO-kompatiblen Objektspeicher über `object_store`.
- **3×3-Metatiling mit Singleflight-Schutz**:
  - Bei einem Cache-Miss rendert die Engine eine zusammenhängende 3×3-Metakachel und zerlegt sie anschließend in Einzelkacheln. Dies verhindert abgeschnittene Beschriftungen an Kachelgrenzen und schützt die CPU durch Singleflight-Koaleszierung vor gleichzeitigen Mehrfachberechnungen unter hoher Last.
- **Vorkonfigurierte Kachelmatrizen (GridSets)**:
  - Standardmäßig enthalten sind `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`) und das Tianditu-Standardgitter `CGCS2000` (`EPSG:4490`); eigene benutzerdefinierte GridSets können jederzeit ergänzt werden.
- **Layer-spezifische Konfiguration sowie Seeding und Bereinigung**:
  - Für jeden Layer lassen sich Ausgabeformate (PNG, JPEG, WebP, MVT-Vektorkacheln), Zoomstufenbereiche und Parameterfilter individuell festlegen sowie Aufträge zum **Seeding (Vorberechnung)** und **Truncate (räumliche oder vollständige Bereinigung)** per Klick anstoßen.
  - Bei Schreibtransaktionen über **WFS-T** invalidiert die Engine automatisch und präzise ausschließlich die vom geänderten Geometrie-Begrenzungsrahmen betroffenen Kachelbereiche.

---

## 2. Hintergrundaufgaben (`/tasks`)

![Live-Screenshot der Hintergrundaufgaben-Zentrale](/images/de/14-tasks.webp)

- **Zentrale Überwachung asynchroner Aufträge**: Gebündelte Übersicht über alle Kachel-Seeding-, Kachel-Truncate-, Stapelimport-, Migrations- und Snapshot-Wiederherstellungsaufträge.
- **Echtzeit-Fortschritt und Protokollierung**: Über Server-Sent Events (SSE) übermittelt der Server laufend Fortschrittsprozente, verarbeitete Kachelanzahlen, Laufzeiten und strukturierte Ausführungsprotokolle. Langlaufende Aufträge lassen sich kooperativ über `CancellationToken` abbrechen, ohne Systemressourcen zu blockieren.
