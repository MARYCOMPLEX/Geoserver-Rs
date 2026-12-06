# Protocoles standards OGC et console de débogage en ligne

GeoServer-RS implémente simultanément la pile classique **OGC Web Services (OWS)** et la nouvelle génération de spécifications REST/JSON **OGC API**, tout en intégrant une **console de débogage OGC interactive (*OGC Demo Builder*)** permettant de tester chaque point d'entrée cartographique ou attributaire directement depuis Studio, sans recourir à Postman ni assembler manuellement des URL.

---

## Console de débogage protocolaire en ligne (`/demo`)

![Capture d'écran de la console de débogage OGC en ligne](/images/fr/18-ogc-demo.webp)

### Capacités principales de la console

- **Génération en un clic de requêtes multiprotocoles** : modèles intégrés pour WMS (`GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`), WFS (`GetFeature` en GeoJSON, GML, CSV, FlatGeobuf, SHAPE-ZIP), WMTS (`GetTile`), WCS (`GetCoverage`), ainsi que les API OGC (`Features`, `Tiles`, `Maps`, `Styles`, `Coverages`, `Processes`).
- **Remplissage dynamique des paramètres de couche** : la sélection d'une couche publiée renseigne automatiquement son emprise réelle (`BBOX`), son système de coordonnées (`CRS`) et ses styles disponibles, tout en respectant les règles normatives telles que **l'ordre d'axes latitude en premier pour `EPSG:4326` en WMS 1.3.0**.
- **Rendu bimode des réponses en temps réel** :
  - Les réponses graphiques (PNG, JPEG, WebP, SVG) s'affichent directement en ligne avec le temps de rendu en millisecondes et la taille utile ;
  - Les réponses textuelles ou structurées (XML, GeoJSON, JSON) s'affichent avec coloration syntaxique dans l'éditeur Monaco intégré, avec copie en un clic de la commande `curl` ou de l'URL complète.

---

## Couverture complète des protocoles OGC

| Famille de protocoles | Versions / Spécifications | Points d'entrée types | Capacités clés |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`, `DescribeLayer` ; support de `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV` et des formats PNG, PNG8, JPEG, WebP, SVG et PDF |
| **WFS et WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Diffusion d'entités en flux de bout en bout (sans mise en tampon globale en mémoire), pagination, *Stored Queries*, transactions atomiques WFS-T (PostGIS / GeoPackage) et invalidation automatique du cache |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP et RESTful, métatuiles 3×3, tuiles vectorielles MVT, `ETag` et `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities`, `DescribeCoverage`, `GetCoverage` ; découpage spatial et temporel, reprojection, rééchantillonnage et sélection de bandes (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | JSON, GeoJSON, OpenAPI 3.1 natifs, vues HTML hors ligne et filtrage CQL2 |

> Pour la matrice complète paramètre par paramètre et les règles de routage des services virtuels, consultez la [matrice de prise en charge des protocoles OGC (EN)](/PROTOCOL_MATRIX).
