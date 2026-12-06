# Protocolos estándar OGC y consola interactiva de depuración

GeoServer-RS implementa simultáneamente la familia clásica **OGC Web Services (OWS)** y la nueva generación de especificaciones REST/JSON **OGC API**, e incluye una **consola interactiva OGC (OGC Demo Builder)** que permite validar cada mapa renderizado y cada carga útil directamente desde el navegador sin abrir Postman ni redactar URL manualmente.

---

## Consola interactiva de protocolos (`/demo`)

![Captura real de la consola interactiva de protocolos OGC](/images/es/18-ogc-demo.webp)

### Capacidades clave de la consola

- **Plantillas instantáneas para todos los protocolos**: generadores integrados para WMS (`GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`), WFS `GetFeature` (GeoJSON, GML, CSV, FlatGeobuf, SHAPE-ZIP), WMTS `GetTile`, WCS `GetCoverage` y OGC API (`Features`, `Tiles`, `Maps`, `Styles`, `Coverages` y `Processes`).
- **Vinculación dinámica con capas y parámetros reales**: al elegir cualquier capa publicada se rellenan automáticamente su cuadro delimitador (`BBOX`), su `CRS` y sus estilos disponibles, aplicando de forma automática detalles normativos como el **orden de ejes latitud-longitud en WMS 1.3.0 para `EPSG:4326`**.
- **Inspección dual de respuestas en tiempo real**:
  - Las respuestas de imagen (PNG, JPEG, WebP, SVG) se previsualizan en línea junto con el tiempo de renderizado en milisegundos y el tamaño de respuesta.
  - Las respuestas textuales o estructuradas (XML, GeoJSON, JSON) se muestran con resaltado de sintaxis en el editor Monaco integrado y permiten copiar con un clic el comando `curl` o la URL completa de la solicitud.

---

## Cobertura completa de protocolos OGC

| Familia de protocolos | Versiones / especificaciones | Puntos de acceso habituales | Capacidades principales |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic` y `DescribeLayer`; compatibilidad con `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV` y múltiples formatos de salida (PNG, PNG8, JPEG, WebP, SVG, PDF) |
| **WFS y WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Consultas de entidades en flujo continuo de extremo a extremo (sin almacenamiento completo en memoria), paginación, `Stored Queries`, edición transaccional atómica WFS-T (PostGIS / GeoPackage) e invalidación automática de caché |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | Interfaces KVP y RESTful, metateselas 3×3, teselas vectoriales MVT y negociación `ETag` / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities`, `DescribeCoverage` y `GetCoverage`; recorte espacial y temporal, reproyección, remuestreo y selección de bandas (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | Respuestas nativas JSON / GeoJSON / OpenAPI 3.1, vistas HTML navegables sin conexión y soporte de filtrado CQL2 |

> Para consultar la compatibilidad detallada por parámetro y las reglas de enrutamiento de servicios virtuales, véase [Matriz de protocolos OGC (EN)](/PROTOCOL_MATRIX).
