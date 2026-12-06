# OGC-Standardprotokolle und interaktive Protokoll-Konsole

GeoServer-RS implementiert sowohl die klassischen **OGC Web Services (OWS)** als auch die moderne REST-/JSON-basierte **OGC-API**-Protokollfamilie. Mit der integrierten **OGC-Protokoll-Konsole (OGC Demo Builder)** lassen sich sämtliche Endpunkte, Kartenausgaben und Datenantworten direkt im Studio testen – ohne externe Hilfsmittel wie Postman oder manuelles Zusammensetzen von Abfrageparametern.

---

## Interaktive OGC-Protokoll-Konsole (`/demo`)

![Live-Screenshot der interaktiven OGC-Protokoll-Konsole](/images/de/18-ogc-demo.webp)

### Leistungsmerkmale der Konsole

- **Vorlagen für alle OGC-Protokolle**: Vorgefertigte Anfragegeneratoren für WMS (`GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`), WFS (`GetFeature` in GeoJSON, GML, CSV, FlatGeobuf und SHAPE-ZIP), WMTS (`GetTile`), WCS (`GetCoverage`) sowie OGC API (`Features`, `Tiles`, `Maps`, `Styles`, `Coverages`, `Processes`).
- **Dynamische Kopplung an Katalog-Metadaten**: Nach Auswahl eines veröffentlichten Layers übernimmt die Konsole automatisch dessen realen Begrenzungsrahmen (`BBOX`), das Koordinatenreferenzsystem (`CRS`) und verfügbare Stile – inklusive normgerechter Handhabung der **Breitengrad-zuerst-Achsreihenfolge von `EPSG:4326` unter WMS 1.3.0**.
- **Zweistufige Echtzeit-Antwortanzeige**:
  - Bildantworten (PNG, JPEG, WebP, SVG) werden unmittelbar inline dargestellt und um Renderzeit (in Millisekunden) sowie Dateigröße ergänzt.
  - Textuelle und strukturierte Antworten (XML, GeoJSON, JSON) erscheinen mit Syntaxhervorhebung im eingebetteten Monaco-Editor; zusätzlich stehen fertige `curl`-Kommandos und vollständige Anfrage-URLs per Klick zum Kopieren bereit.

---

## Abgedeckte OGC-Protokolle im Überblick

| Protokollfamilie | Version / Spezifikation | Typische Endpunkte | Wesentliche Fähigkeiten |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`, `DescribeLayer`; unterstützt `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV` sowie die Formate PNG, PNG8, JPEG, WebP, SVG und PDF |
| **WFS & WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Durchgängiges Feature-Streaming ohne vollständige Speicherpufferung, Paginierung, Stored Queries, atomare WFS-T-Transaktionen (PostGIS / GeoPackage) und automatische Cache-Invalidierung |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP und RESTful, 3×3-Metatiles, MVT-Vektorkacheln, ETag und `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities`, `DescribeCoverage`, `GetCoverage`; räumliches und zeitliches Zuschneiden, Reprojektion, Resampling und Kanalauswahl (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | Natives JSON / GeoJSON / OpenAPI 3.1 und offlinefähige HTML-Ansichten mit CQL2-Filterung |

> Die vollständige parameterbezogene Kompatibilitätsübersicht sowie die Routing-Regeln für virtuelle Dienste finden Sie in der [OGC-Protokollmatrix (EN)](/PROTOCOL_MATRIX).
