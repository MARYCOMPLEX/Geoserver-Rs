# Projektübersicht und Kernvorteile

**GeoServer-RS** ist ein Open-Source-Geodatenserver der nächsten Generation sowie eine Dual-Mode-Desktop-GIS-Workstation, die vollständig von Grund auf als **Clean-Room-Implementierung in reinem Rust** entwickelt wurde. Die Plattform ist auf moderne Cloud-native Cluster sowie abgeschottete Behörden- und Unternehmens-Intranets ausgelegt. Sie implementiert die maßgeblichen klassischen OGC-Webdienste ebenso vollständig wie die modernen OGC-API-Spezifikationen und liefert mit dem **GeoServer-RS Studio** eine zeitgemäße, niedrigschwellige Verwaltungsoberfläche im Hell- und Dunkelmodus mit.

> [!NOTE] Hinweis zu Clean-Room-Implementierung und Open-Source-Lizenz
> GeoServer-RS ist eine unabhängige Clean-Room-Implementierung, die strikt auf Basis öffentlich zugänglicher OGC-Spezifikationen entwickelt wurde. Es besteht **keinerlei Zugehörigkeit, Ableitung oder Code-Wiederverwendung** zum offiziellen Java-GeoServer-Projekt der OSGeo (GPL-2.0). Das Projekt steht unter der wirtschaftsfreundlichen Doppellizenz **Apache-2.0 OR MIT**. Einzelheiten zur Compliance finden Sie in der [Clean-Room-Entwicklungsrichtlinie (EN)](/CLEAN_ROOM_POLICY).

---

## Warum GeoServer-RS?

Klassische Java-basierte Geodatenserver stoßen im Produktivbetrieb häufig auf bekannte Grenzen bei Ressourcenverbrauch, Kaltstartzeiten, Offline-Bereitstellung, Multi-Node-Konsistenz und Desktop-Usability. GeoServer-RS adressiert diese ingenieurtechnischen Herausforderungen direkt auf Architekturebene:

| Vergleichsdimension | Klassischer Java-Geodatenserver | GeoServer-RS (reines Rust) |
| :--- | :--- | :--- |
| **Laufzeitumgebung & Abhängigkeiten** | Benötigt JDK, Tomcat, JAI und externe dynamische Bibliotheken | **Statisch gelinkte Einzelbinärdatei**, standardmäßig ohne JVM und ohne externe GDAL/PROJ-Bibliotheken (optional aktivierbares Feature `gdal-ext`) |
| **Startzeit & Speicherbedarf** | Kaltstart 10–30 Sekunden, 1–2 GB Heap im Leerlauf | **Kaltstart im Millisekundenbereich**, wenige Dutzend MB Speicher im Leerlauf, keine GC-Pausen |
| **Offline- & Intranet-Betrieb** | Erfordert oft nachgelagerte Plugins sowie externe Schriften/Frontend-Assets | **100 % offline paketiert** (Web-UI, MapLibre, Monaco, Open-Source-Schriften, EPSG-Datenbank, Grundkarte); automatische CI-Prüfung auf null externe URLs |
| **Betriebsformen** | Ausschließlich webbasierte Administrationsoberfläche | **Dual-Mode: Native Desktop-Workstation (`gs-desktop`) + Headless-Server (`gs-server`)** mit Ein-Klick-Synchronisierung in Produktionscluster |
| **Katalog & Nebenläufigkeit** | Verteilte XML-Dateien auf der Festplatte mit globaler Konfigurationssperre | **SQLite WAL / PostgreSQL** + lockfreie atomare Snapshot-Lesezugriffe über `ArcSwap<CatalogSnapshot>`, Echtzeit-Synchronisierung im Cluster per `LISTEN/NOTIFY` |
| **Stilbearbeitung** | Klassische Klartext-Formulare für SLD-XML | Einheitlicher `StyleIR`-Kern mit **visuellem Klassifikationsassistenten, bidirektionaler SLD/MapLibre-Konvertierung, Diagnosebericht, autoritativer Vorschau und Versions-Rollback** |
| **Räumliche Sicherheit** | Benötigt separates GeoFence-Plugin | **Nativ integrierte räumliche Zugriffskontrolle (Spatial ACL)** mit CQL2-Zeilenfiltern, Feld-Positivlisten und Geofence-Beschneidung einheitlich für WMS, WFS, WMTS, WCS und OGC API |
| **Open-Source-Lizenz** | GPL-2.0 (starkes Copyleft) | **Apache-2.0 / MIT-Doppellizenz** (freundlich für kommerzielle Integration und Eigenentwicklungen) |

---

## Technologiestack im Überblick

- **Asynchroner Server & Steuerungsebene**: `tokio`, `axum`, `tower`, `rustls` (integriertes HTTPS mit Zertifikats-Hot-Reload), OpenAPI 3.1 und integrierte Offline-Scalar-API-Dokumentation.
- **Geodatenkern in reinem Rust**: `geo`, `i_overlay` (hochperformante Polygon-Beschneidung und boolesche Geometrieoperationen), `rstar` (räumlicher R-Tree-Index und Beschriftungskollisionsvermeidung) sowie `proj4rs` (eingebettete EPSG- und CGCS2000-Koordinatentransformationen).
- **Vektor- und Raster-Rendering**: `tiny-skia` (kantengeglättetes Vektor-Rendering), `cosmic-text` (mehrsprachige Textlayout-Engine und linienfolgende Beschriftung) sowie native Reader für GeoTIFF/COG, Shapefile, GeoPackage, FlatGeobuf, GeoParquet, PostGIS, PMTiles und MBTiles.
- **Integrierte Kachel-Cache-Engine (`gs-tilecache`)**: 3×3-Metatiling mit Singleflight-Schutz gegen Cache-Stampedes, L1-In-Memory-Cache via `moka`, L2-Persistenz auf lokalem Dateisystem, in MBTiles oder S3-kompatiblem `object_store` sowie automatische Cache-Invalidierung nach WFS-T-Transaktionen.
- **Desktop-Shell & Frontend-Studio**: Native Tauri-v2-Shell (mit überwachtem `gs-server`-Subprozess) sowie React 19, Tailwind CSS v4, MapLibre GL JS, Monaco Editor und lokal gebündelte variable Open-Source-Schriften (`Inter Variable`, `Noto Sans SC Variable`, `JetBrains Mono Variable`).

---

## Weiterführende Kapitel

- In 5 Minuten starten und den ersten Layer veröffentlichen: [Schnellstart in 5 Minuten](/de/guide/quick-start)
- Alle 22 Kernmodule anhand von 25 Live-Screenshots kennenlernen: [Funktionsübersicht mit Live-Screenshots](/de/features/overview)
- Einsatzszenarien und Zusammenspiel von Desktop-Workstation und Server-Cluster verstehen: [Desktop-Workstation vs. Server-Architektur](/de/guide/desktop-vs-server)
- Bestehende Installationen vom klassischen Java-GeoServer überführen: [Migration vom klassischen Java-GeoServer](/de/guide/migration)
