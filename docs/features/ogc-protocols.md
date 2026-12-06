# OGC Protocols and Interactive Demo Builder

GeoServer-RS implements both classic **OGC Web Services (OWS)** and the modern REST/JSON **OGC API** suite, accompanied by an integrated **OGC Demo Builder** for constructing requests and inspecting rendered images or structured payloads directly inside Studio.

---

## Interactive OGC Demo Builder (`/demo`)

![OGC Demo Builder interface showing live request parameters and rendered response inspection](/images/en/18-ogc-demo.webp)

### Core Capabilities

- **One-click request templates across protocols**: Prebuilt request builders for WMS (`GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`), WFS (`GetFeature` in GeoJSON, GML, CSV, FlatGeobuf, and SHAPE-ZIP), WMTS (`GetTile`), WCS (`GetCoverage`), and OGC APIs (`Features`, `Tiles`, `Maps`, `Styles`, `Coverages`, `Processes`).
- **Catalog-aware parameter population**: Selecting any published layer automatically fills its spatial `BBOX`, native `CRS`, and available styles, including strict adherence to **WMS 1.3.0 `EPSG:4326` latitude-first axis ordering**.
- **Dual-mode response inspector**:
  - Image responses (PNG, JPEG, WebP, SVG) render inline with millisecond timing and payload byte counts.
  - Structured text responses (XML, GeoJSON, JSON) open in the bundled Monaco Editor with syntax highlighting and one-click `curl` command or URL copy.

---

## Supported OGC Protocol Matrix

| Protocol Family | Versions / Specifications | Endpoints | Key Capabilities |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1`, `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`, `DescribeLayer`; supports `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV`, and PNG/PNG8/JPEG/WebP/SVG/PDF output |
| **WFS & WFS-T** | `1.1.0`, `2.0.0` | `/geoserver/[ws/]wfs` | End-to-end streaming feature serialization (no full-dataset buffering), pagination, Stored Queries, atomic WFS-T transactions (PostGIS / GeoPackage) with automatic cache invalidation |
| **WMTS / XYZ / TMS** | WMTS `1.0.0`, TMS `1.0.0`, TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP and RESTful bindings, 3×3 metatiles, MVT vector tiles, `ETag` and `304 Not Modified` caching |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities`, `DescribeCoverage`, `GetCoverage`; spatial and temporal subsetting, reprojection, resampling, and band subsetting (`RANGESUBSET`) |
| **OGC API** | Features, Tiles, Maps, Styles, Coverages, Processes | `/geoserver/ogc/{api}/v1` | Native JSON, GeoJSON, OpenAPI 3.1, and offline HTML landing views with CQL2 filtering |

> For the complete parameter-level compliance matrix and virtual service routing rules, see the [OGC Protocol Matrix](/PROTOCOL_MATRIX).
