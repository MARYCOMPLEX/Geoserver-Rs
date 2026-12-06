# Migration vom klassischen Java-GeoServer

GeoServer-RS bewahrt auf Ebene der **räumlichen Domänenbegriffe** (Arbeitsbereich / Workspace, Datenquelle / Store, Layer, Layergruppe / LayerGroup, Stil / Style) sowie der **OGC-Dienstendpunkte** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` einschließlich arbeitsbereichsspezifischer virtueller Dienste) hohe Kompatibilität zum klassischen GeoServer. Bestehende Clients wie **QGIS, OpenLayers, MapLibre, Leaflet, Cesium und ArcGIS** lassen sich in aller Regel ohne Codeänderungen nahtlos umstellen.

Zusätzlich bringt GeoServer-RS mit `gs-migrator` eine im Clean-Room entwickelte automatisierte Migrations-Engine mit, die sowohl per Kommandozeile für Stapelverarbeitungen als auch über den grafischen **Migrationsassistenten** im Studio bedient werden kann.

---

## Migration in vier Schritten

### Schritt 1: Schreibgeschützte Vorabprüfung (Dry-Run)

Vor jeder produktiven Übernahme empfiehlt sich ein `--dry-run`-Lauf. Dabei wird ein strukturierter Migrations-Diagnosebericht mit allen Pfadumleitungen, Stilkonvertierungen und potenziellen Hinweisen erzeugt, ohne den Zielkatalog zu verändern:

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### Schritt 2: Pfadumleitung und sichere Übernahme von Zugangsdaten

- **Umschreibung von Dateipfaden**: Über `--remap-path "ALTER_PRAEFIX=NEUER_PRAEFIX"` (mehrfach angebbar) korrigiert die Engine absolute Dateipfade aus `datastore.xml` und `coveragestore.xml` automatisch.
- **Verschlüsselte Datenquellen-Passwörter**: Wurden PostGIS- oder sonstige Datenbankpasswörter im alten `data_dir` mittels JCEKS-Keystore verschlüsselt, übergeben Sie den Namen einer Umgebungsvariablen für das alte Hauptpasswort via `--master-password-env LEGACY_MASTER_PW` (so gelangt kein Klartextpasswort in die Shell-Historie). Die Migrations-Engine entschlüsselt die Zugangsdaten und verschlüsselt sie unmittelbar mit dem **AES-256-GCM**-Hauptschlüssel von GeoServer-RS neu.
- **Nahtloses Upgrade von Benutzerpasswörtern**: Importierte Alt-Hashes werden als Legacy-Hashes markiert und bei der ersten erfolgreichen Anmeldung des jeweiligen Benutzers transparent auf **Argon2id** hochgestuft.

### Schritt 3: Produktive Migration ausführen (CLI oder Studio-Assistent)

Ausführung über die Kommandozeile:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

Alternativ wählen Sie im Desktop- oder Web-Studio den Bereich **Migration**, geben das Quellverzeichnis sowie eventuelle Pfadumleitungen an und starten den Import per Klick mit direkter Übersicht aller importierten Arbeitsbereiche, Datenquellen, Layer, Layergruppen und Stile (siehe [Cluster-Synchronisierung, Snapshots und Migration](/de/features/cluster-sync-and-snapshots)).

### Schritt 4: Kartenausgabe verifizieren und Verkehr umschalten

1. Prüfen Sie sämtliche Einträge mit Status `EXACT`, `APPROXIMATED` oder `UNSUPPORTED` in der erzeugten `migration-report.json` (beispielsweise Details zu CSS/YSLD-Stilen oder FreeMarker-Vorlagen).
2. Kontrollieren Sie geschäftskritische Layer und Layergruppen im **Karten-Studio** hinsichtlich Koordinatenreferenzsystem, Begrenzungsrahmen, Beschriftungen und Symbolisierung.
3. Schalten Sie nach erfolgreicher Prüfung Ihren Reverse Proxy oder DNS-Eintrag auf GeoServer-RS um.

---

## Bewusste Architekturentscheidungen (vorab berücksichtigen)

Um eine schlanke, strikt typisierte und gehärtete Codebasis zu gewährleisten, verzichtet GeoServer-RS in zwei Bereichen bewusst auf 1:1-Altkompatibilität:

1. **Administrations-REST-API**: Die veraltete XML-Schnittstelle `/geoserver/rest/*` wird nicht nachgebildet. Stattdessen bietet GeoServer-RS eine vollständig neu entworfene, strikt typisierte **OpenAPI-3.1-JSON-API unter `/api/v1/*`** mit verpflichtender Authentifizierung, optimistischer Nebenläufigkeitskontrolle per `ETag` / `If-Match` und Fehlerobjekten nach RFC 7807. Eine vollständige Zuordnungstabelle enthält der [Migrationsleitfaden (EN)](/MIGRATION_GUIDE).
2. **Abgekündigte Altprotokolle**: Die auslaufenden Standards **CSW 2.0.2**, **XML WPS 1.0/2.0** sowie **WCS 1.0/1.1** werden nicht mehr implementiert. Als moderne Nachfolger stehen **OGC API Processes** sowie **WCS 2.0.1 / OGC API Coverages** bereit.
