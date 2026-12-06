# Änderungsprotokoll (Changelog)

Diese Seite dokumentiert alle wesentlichen Funktionserweiterungen, Architekturverbesserungen und Sicherheitskorrekturen der offiziellen Versionen von GeoServer-RS gemäß dem Standard [Keep a Changelog](https://keepachangelog.com/de/1.1.0/).

---

## `v0.1.0` — 2026-12-06 (Erste vollständige Open-Source-Vorschauversion)

### Geodaten-Kern-Engine (`gs-server` und 16 Crates)
- **Geodatenkern in reinem Rust**: Vollständige Implementierung von `gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api` und `gs-migrator` – standardmäßig ohne JVM und ohne externe dynamische Bibliotheken.
- **Vollständiger OGC-Protokollstack**: Unterstützung für WMS 1.1.1/1.3.0, WFS 1.1/2.0 (einschließlich transaktionaler WFS-T-Schreibvorgänge), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 sowie die modernen OGC APIs (Features, Tiles, Maps, Styles, Coverages und Processes).
- **Integrierter Kachel-Cache und Hochlastschutz**: Implementierung von `gs-tilecache` (L1-`moka`-Cache + L2-Dateisystem/MBTiles/S3, 3×3-Metatile-Singleflight, automatische Cache-Invalidierung nach WFS-T) sowie lockfreie Katalog-Lesezugriffe über `ArcSwap<CatalogSnapshot>`.
- **Sicherheit und räumliche Zugriffskontrolle (Spatial ACL)**: Argon2id-Passwort-Hashing, Authentifizierungskette für JWT, API Key, Basic und OIDC, streambasierte räumliche Zugriffskontrolle (CQL2-Zeilenfilter, Spalten-Positivliste, Polygonbeschneidung) sowie durchgängige Audit-Protokollierung.
- **Verifizierte Altsystem-Migration**: Praxisvalidierung anhand des klassischen GeoServer-Beispieldatensatzes `data/release` über Arbeitsbereiche, Vektor- und Rasterdatenquellen, Layergruppen, SLD-Stile und OGC-Kartenausgabe hinweg.

### Dual-Mode-Desktop-Workstation und Studio-2.0-Oberfläche (`gs-desktop` und `ui/`)
- **Native Tauri-v2-Desktop-Shell**: Überwachter Subprozessbetrieb für `gs-server --child` mit gesichertem `stdin`-Token-Handshake, lokaler Zero-Copy-Direktregistrierung, System-Tray-Integration, Fensterfokus-Wiederherstellung und sicherer LAN-Freigabe.
- **Moderne Studio-2.0-Oberfläche**: Vollständig neu gestaltete 22 Kernmodule mit **Obsidian-Dunkelmodus** und **WCAG-AA-Hellmodus**, Drei-Schritt-Start-Dashboard, 236-px-Seitenleiste, globaler Befehlspalette (`Ctrl+K`) und Echtzeit-Diagnosekonsole.
- **100 % offlinefähige variable Open-Source-Schriften**: Lokal eingebettete Schriften `Inter Variable` (mit optischer Skalierung `opsz`), `Noto Sans SC Variable` und `JetBrains Mono Variable` (sämtlich unter SIL OFL 1.1), verifiziert per CI-Audit auf null externe URLs.
- **Härtung von Fehlerbehandlung und Fehlermeldungen**: Filterung roher HTML-Gateway-Fehlerantworten und Deduplizierung von Toast-Benachrichtigungen nach Fehlertyp verhindern Meldungsfluten bei Backend-Neustarts oder Verbindungsabbrüchen.

### Dokumentation und Open-Source-Infrastruktur
- Einführung der offiziellen statischen **VitePress**-Dokumentationswebsite (`docs/`) samt automatisiertem **GitHub-Pages**-Deployment-Workflow (`.github/workflows/docs.yml`), 25 hochauflösenden Live-Screenshots sowie mehrsprachiger Open-Source-Dokumentation.
