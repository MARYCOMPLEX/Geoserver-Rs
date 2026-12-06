# Funktionsübersicht mit Live-Screenshots

Dieses Kapitel dokumentiert alle 22 Kernmodule des **GeoServer-RS Studio** anhand von **25 hochauflösenden Live-Screenshots einer real betriebenen `gs-server`-Instanz in reinem Rust** (im Dunkel- und Hellmodus). Sämtliche abgebildeten Arbeitsbereiche, Datenquellen, 24 Vektor- und Raster-Layer, 4 zusammengesetzten Layergruppen, 27 SLD-Stile und 13 räumlichen ACL-Regeln stammen aus einem produktiv laufenden `gs-server` – **ohne Mock-Daten und ohne externe CDN-Abrufe**.

---

## Modul-Navigationsmatrix

| Kategorie | Kernansichten | Funktionsschwerpunkte | Detaildokumentation |
| :--- | :--- | :--- | :--- |
| **Arbeitsplatz** | Start-Dashboard, Datenimport | 3-Schritt-Einstieg, Drag-and-Drop-Zero-Copy-Import, Ein-Klick-Kopieren von OGC-Endpunkten, Hell-/Dunkelmodus | [Details ansehen](/de/features/dashboard-and-import) |
| **Kartographie & Styling** | Karten-Studio, Stil-Studio | Live-Überlagerung mehrerer Layer, Wischvergleich, pixelgenaue Feature-Abfrage, bidirektionale SLD/MapLibre-Konvertierung, Klassifikationsassistent | [Karten-Studio](/de/features/map-studio) · [Stil-Studio](/de/features/style-studio) |
| **Geodatenkatalog** | Arbeitsbereiche, Datenquellen, Layer, Layergruppen, Symbole & Schriften | Einheitliche Verwaltung von Vektor-, Raster- und Kachelquellen, automatische CRS-Erkennung, Begrenzungsrahmen-Berechnung, Layergruppen und Offline-Ressourcen | [Details ansehen](/de/features/catalog-management) |
| **Caching & Betrieb** | Kachel-Cache, Hintergrundaufgaben | Zweistufiger L1/L2-Cache, 3×3-Metatiles, GridSet-Verwaltung, Seed-/Truncate-Aufträge und Echtzeit-Fortschrittsprotokolle | [Details ansehen](/de/features/tile-cache-and-tasks) |
| **Sync & Migration** | Cluster-Synchronisierung, Migration, Konfigurations-Snapshots | Inkrementelle Diff/Apply-Synchronisierung zwischen Desktop und Cluster, Ein-Klick-Migration aus Java-`data_dir`, GitOps-YAML-Snapshots | [Details ansehen](/de/features/cluster-sync-and-snapshots) |
| **Protokoll-Tests** | OGC-Protokoll-Konsole | Interaktive Erstellung von WMS-, WFS-, WCS-, WMTS- und OGC-API-Anfragen mit Live-Karten- und GeoJSON/XML-Vorschau | [Details ansehen](/de/features/ogc-protocols) |
| **Sicherheits-Governance** | Räumliche ACL, Sicherheitszentrum | RBAC-Benutzer, Rollen und API Keys, Geofence-Beschneidung und CQL2-Zeilenfilterung, Regelsimulator, Audit-Logs | [Details ansehen](/de/features/security-and-acl) |
| **Monitoring & Konfiguration** | Dienste, Systemeinstellungen, Überwachung, Über, Anmeldung | Protokollspezifische Aktivierung und Quoten, Prometheus-Metriken, dynamische Log-Level-Anpassung im laufenden Betrieb, duale Anmeldung | [Details ansehen](/de/features/observability-and-settings) |

---

## Hell- und Dunkelmodus

GeoServer-RS Studio bietet zwei vollständig ausgearbeitete Design-Token-Systeme – **Obsidian Dark (`#080C12`)** und das kontrastreiche **WCAG-AA-Tageslicht-Theme (`#F3F5F8`)** – in Kombination mit lokal eingebetteten variablen Open-Source-Schriften (`Inter Variable`, `Noto Sans SC Variable`, `JetBrains Mono Variable`). Der Wechsel erfolgt flackerfrei per Klick in der Kopfzeile:

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/de/01-dashboard-dark.webp" alt="Start-Dashboard im Dunkelmodus" />
    <div class="gs-shot-caption">Obsidian-Dunkelmodus (augenfreundlich für längere Kartographie-Sitzungen)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/de/02-dashboard-light.webp" alt="Start-Dashboard im Hellmodus" />
    <div class="gs-shot-caption">WCAG-AA-Hellmodus (hohe Lesbarkeit in hellen Büroumgebungen)</div>
  </div>
</div>

---

## Globale Schnellfunktionen

- **Globale Befehlspalette (`Ctrl + K` / `Cmd + K`)**: Von jeder Ansicht aus lassen sich per unscharfer Suche sämtliche Layer, Stile, Arbeitsbereiche und Funktionsmodule direkt ansteuern.
- **Instanzwechsler in der Kopfzeile**: In der Desktop-Workstation wechseln Sie per Klick nahtlos zwischen der **lokalen eingebetteten Engine** und beliebig vielen **Remote-Produktions- oder Testinstanzen von `gs-server`**.
- **Echtzeit-Statusleiste am unteren Rand**: Zeigt dauerhaft den Verbindungsstatus der Engine, die aktuelle Katalogrevision (`rev`), Koordinatenreferenzsystem, Mauskoordinaten und Zoomstufe der Karte sowie den ausklappbaren **Echtzeit-Diagnosemonitor** an.
