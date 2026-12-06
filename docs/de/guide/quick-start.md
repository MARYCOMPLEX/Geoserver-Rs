# Schnellstart in 5 Minuten

Unabhängig davon, ob Sie GeoServer-RS lokal als **Desktop-GIS-Workstation** auf Ihrem Arbeitsrechner betreiben oder als **Headless-Geodatenserver** auf einem Linux- bzw. Windows-Server bereitstellen möchten: In weniger als 5 Minuten ist das System einsatzbereit und publiziert Ihren ersten standardkonformen OGC-Kartendienst.

---

## Option 1: Native Desktop-Workstation ausführen (`gs-desktop`)

Ideal für GIS-Kartographen, Geodatenanalysten sowie die lokale Entwicklung und Qualitätssicherung. Ein Doppelklick startet die Anwendung und verwaltet den eingebetteten `gs-server`-Geodatenkern automatisch – **ohne manuelle Konto-, Passwort- oder Portkonfiguration**.

### Aus dem Quellcode kompilieren

Voraussetzungen:
- **Rust** `1.85+` (das Repository enthält bereits die vorkonfigurierte `.cargo/config.toml`)
- **Node.js** `20+` und **pnpm** `9+`

```bash
# 1. Repository klonen
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. Vollständig offlinefähige Frontend-Assets bauen und Zero-External-URL-Audit ausführen
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Geodaten-Engine in reinem Rust kompilieren
cargo build --release -p gs-server

# 4. Native Tauri-v2-Desktop-Workstation kompilieren
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Integrierte Sidecar-Engine paketieren
> Beim Bau von `gs-desktop` prüft Tauri den Pfad `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`. Kopieren Sie während der Entwicklung einfach die soeben kompilierte `gs-server`-Binärdatei an diesen Ort, um sie automatisch in das Desktop-Paket einzubinden.

Nach dem Start öffnet die Anwendung unmittelbar das **Start-Dashboard**, über das lokale Geodaten in 3 Schritten veröffentlicht werden:

1. Klicken Sie auf **„Daten importieren“** und ziehen Sie `.shp`-, `.gpkg`-, `.tif`-, `.geojson`- oder `.fgb`-Dateien direkt in das Fenster (die Desktop-Workstation nutzt **lokale Zero-Copy-Direktregistrierung** und veröffentlicht selbst große Rasterdaten im Millisekundenbereich).
2. Prüfen Sie die Live-Kartendarstellung im **Karten-Studio** – inklusive Layer-Reihenfolge, Wischvergleich und interaktiver Feature-Abfrage per Klick.
3. Passen Sie die Symbolisierung im **Stil-Studio** an, exportieren Sie standardkonformes SLD oder MapLibre JSON und kopieren Sie die fertigen **WMS-, WFS-, WMTS- oder OGC-API-Endpunkte** per Klick für QGIS, OpenLayers oder MapLibre.

---

## Option 2: Headless-Server als Einzelbinärdatei ausführen (`gs-server`)

Geeignet für dedizierte Server, Docker-Container, abgeschottete Intranet-Cluster und automatisierte CI/CD-Pipelines.

```bash
# Vollständige Engine mit eingebettetem Web-Studio und OGC-Diensten starten
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

Beim ersten Start initialisiert die Engine automatisch das Verzeichnis `data_dir` (SQLite-WAL-Katalogdatenbank und AES-256-GCM-Hauptschlüssel) und gibt ein einmalig generiertes, kryptografisch starkes initiales Administratorpasswort auf `stderr` aus:

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <einmaliges starkes Zufallspasswort>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Nach dem Start stehen folgende Endpunkte unmittelbar bereit:

| Endpunkt | Beschreibung |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Eingebettetes, offlinefähiges **GeoServer-RS Studio** für Administration und Kartographie |
| `http://127.0.0.1:8080/api/v1/docs` | Offline nutzbare, interaktive **OpenAPI-3.1-Dokumentation (Scalar)** |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | OGC-WMS-Capabilities-Dokument |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | Moderner Einstiegspunkt für OGC API Features |
| `http://127.0.0.1:8080/healthz` & `/metrics` | Health-Probes und Prometheus-Metriken |

---

## Option 3: Schnelles Deployment mit Docker

Im Verzeichnis `deploy/docker/` stellt das Repository ein produktionsreifes Multi-Stage-Dockerfile sowie eine Compose-Vorlage bereit:

```bash
cd deploy/docker
docker compose up -d
```

Für produktive Multi-Replica-Umgebungen empfiehlt sich der Einsatz von PostgreSQL als Katalogdatenbank in Kombination mit dem mitgelieferten Helm Chart (`deploy/helm/`) für Kubernetes. Details dazu finden Sie unter [Produktiv- und Offline-Deployment](/de/reference/deployment).

---

## Sofortstart mit mitgelieferten Beispieldaten

Die Verzeichnisse `assets/sample_data/` und `assets/sample_styles/` enthalten 100 % quelloffene Clean-Room-Beispieldaten für sofortige Tests:

- **Vektordaten**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Rasterdaten**: `sample_dem.tif` (Einkanal-Höhenmodell DEM), `sample_rgb.tif` (Dreikanal-Fernerkundungsbild)
- **Kartenstile**: Beispielstile in SLD 1.0, SE 1.1 sowie MapLibre v8 JSON

Ziehen Sie eine beliebige dieser Dateien in den Bereich **Daten importieren**, um innerhalb von Sekunden das erste gerenderte Kartenbild im Karten-Studio zu prüfen.
