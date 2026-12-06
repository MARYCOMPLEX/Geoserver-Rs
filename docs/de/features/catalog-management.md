# Geodatenkatalog-Verwaltung (Arbeitsbereiche, Datenquellen, Layer, Layergruppen, Ressourcen)

GeoServer-RS führt das bewährte vierstufige GIS-Katalogmodell (**Arbeitsbereich -> Datenquelle -> Layer -> Layergruppe**) fort und speichert sämtliche Metadaten zentral in **SQLite WAL** (Einzelinstanz / Desktop) oder **PostgreSQL** (hochverfügbarer Cluster). Auf der Leseseite ermöglicht `ArcSwap<CatalogSnapshot>` **vollständig lockfreie, atomare Snapshot-Lesezugriffe im Nanosekundenbereich**.

---

## 1. Arbeitsbereiche (`/workspaces`)

![Live-Screenshot der Arbeitsbereichsverwaltung](/images/de/08-workspaces.webp)

- **Eindeutige Namensraum-Bindung**: Jeder Arbeitsbereich ist fest an eine eindeutige `namespace_uri` gebunden und exponiert automatisch dedizierte virtuelle Dienstendpunkte (z. B. `/geoserver/{workspace}/wms` und `/geoserver/{workspace}/wfs`).
- **Standard- und isolierte Arbeitsbereiche (`isolated`)**: Im Standard-Arbeitsbereich kann das Arbeitsbereichspräfix in OGC-Anfragen entfallen. Aktivierte Isolation begrenzt die Sichtbarkeit eines Arbeitsbereichs strikt auf dessen eigene virtuelle Endpunkte – ideal für mandantenfähige Szenarien.

---

## 2. Datenquellen (`/stores`)

![Live-Screenshot der Datenquellenverwaltung](/images/de/09-stores.webp)

- **Einheitliche multimodale Speicherabstraktion**: Zentrale Verwaltung von Vektor-, Raster-, Mosaik-, Kachel- und kaskadierten Remote-OGC-Datenquellen in einer gemeinsamen Oberfläche (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles sowie Cascading WMS/WMTS/WFS).
- **Verbindungstest und direkte Bestandsaufnahme**: Ein-Klick-Konnektivitätsprüfung, automatische Auflistung sämtlicher nativer Tabellen bzw. Layer einer Datenquelle sowie stapelweise Veröffentlichung (`batch-publish`).
- **Verschlüsselter Schutz von Zugangsdaten**: Alle Datenbankpasswörter und externen Dienstschlüssel werden mittels **AES-256-GCM** verschlüsselt abgelegt und in API-Antworten strikt maskiert – Klartextwerte verlassen den Server zu keinem Zeitpunkt.

---

## 3. Layer-Verwaltung (`/layers`)

![Live-Screenshot der Layer-Verwaltung](/images/de/10-layers.webp)

- **Vollständige Katalogsuche und mehrdimensionale Filterung**: Schnelle Filterung nach Arbeitsbereich, Datenquelle, Layertyp (Vektor / Raster / Kachel) und Aktivierungsstatus; die Tabelle zeigt qualifizierten Namen (`ws:layer`), Koordinatenreferenzsystem (`CRS`), Standardstil und Begrenzungsrahmen-Status übersichtlich an.
- **Granulare Publikationsparameter**: In der Detailansicht lassen sich Reprojektionsstrategien, die Neuberechnung nativer und geografischer Begrenzungsrahmen (`compute-bounds`), Zeit- und Höhendimensionen (`TIME` / `ELEVATION`), Attributbeschränkungen sowie reguläre Validierungsausdrücke für parametrisierte SQL-Views festlegen.
- **Direkte Verknüpfung zur Vorschau**: Jede Tabellenzeile bietet Direktlinks in das **Karten-Studio** sowie das **Stil-Studio**.

---

## 4. Layergruppen (`/layer-groups`)

![Live-Screenshot der Layergruppen-Verwaltung](/images/de/11-layer-groups.webp)

- **Zusammengesetzte Kartenkompositionen**: Beliebige Vektor- und Raster-Layer sowie verschachtelte Untergruppen lassen sich in definierter Zeichenreihenfolge zu einem einzigen logischen Layer bündeln.
- **Vollständige Unterstützung aller fünf OGC-LayerGroup-Modi**: `SINGLE` (einheitlicher kombinierter Layer), `OPAQUE` (undurchsichtiger Container), `NAMED` (aufklappbarer Baum), `CONTAINER` (reiner Strukturknoten) sowie `EO` (Erdbeobachtungsmodus) – jeweils inklusive Live-Kompositvorschau und kombinierter Legende.

---

## 5. Symbole und Offline-Schriften (`/resources`)

![Live-Screenshot der Symbol- und Schriftartenverwaltung](/images/de/12-resources.webp)

- **Zentrale Verwaltung kartographischer Offline-Ressourcen**: Einheitliche Ablage für SVG-/PNG-Punktsymbole, benutzerdefinierte `.ttf`- und `.otf`-Schriftdateien sowie MiniJinja-Vorlagen für `GetFeatureInfo`-Ausgaben.
- **Sichere Offline-Typografie ohne Ersatzzeichen**: Hochgeladene Schriftarten werden automatisch gemeinsam mit den eingebetteten Open-Source-Fallback-Schriften in der `cosmic-text`-Engine registriert und lokal über `/fonts/{fontstack}/{range}.pbf` sowie `/sprites/{style}` ausgeliefert.
