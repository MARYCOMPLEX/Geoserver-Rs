# GeoServer-RS Protocol & Parameter Support Matrix

> **Decisions**: `D-04` (Supported OGC Classic + Modern OGC APIs + Tiles), `D-14` (Excluded Legacy Protocols)
> **Backlog Coverage**: `OWS-01`–`OWS-15`, `WMS-01`–`WMS-19`, `WFS-01`–`WFS-14`, `WFST-01`–`WFST-10`, `WMTS-01`–`WMTS-11`, `WCS-01`–`WCS-13`, `OAC-01`–`OAC-13`, `OAF`, `OAT`, `OAM`, `OAS`, `OACV`, `OAP`, `DOC-06`

---

## 1. Endpoint Routing & Virtual Service Scopes

All OGC services support **three routing scopes** resolved by `VirtualServiceMiddleware` into `RequestContext.virtual_scope`:

| Scope | Base Path Pattern | Behavior |
| :--- | :--- | :--- |
| **Global** | `/geoserver/{service}` | Exposes all non-isolated workspaces and global layer groups; layer names qualified as `ws:layer` (default workspace may omit prefix). |
| **Workspace Virtual Service** | `/geoserver/{workspace}/{service}` | Scoped to a single workspace (including `isolated` workspaces); Capabilities and operations accept unqualified `layer` names. |
| **Layer Virtual Service** | `/geoserver/{workspace}/{layer}/{service}` | Scoped to a single published layer or workspace layer group. |

Where `{service}` is one of:
- `ows` (unified OWS dispatcher negotiating `SERVICE=WMS|WFS|WCS|WMTS`)
- `wms`, `wfs`, `wcs`
- `gwc/service/wmts`, `gwc/service/tms/1.0.0`, `tiles/{layer}/{z}/{x}/{y}.{ext}`
- `ogc/{features|tiles|maps|styles|coverages|processes}/v1`

Control plane and operational endpoints live outside `/geoserver`:
- `/api/v1/*` — Management REST API (OpenAPI 3.1, mandatory auth in all modes)
- `/api/v1/openapi.json` & `/api/v1/docs` — Offline Scalar API documentation
- `/healthz`, `/readyz` — Kubernetes liveness and readiness probes
- `/metrics` — Prometheus metrics exposition
- `/fonts/{fontstack}/{range}.pbf`, `/sprites/{style}` — Offline MapLibre glyph and sprite services

---

## 2. Classic OGC Web Services (OWS)

### 2.1 WMS (`1.1.1` & `1.3.0`)

| Operation | HTTP Method | Key Parameters Supported | Notes & Standards Compliance |
| :--- | :--- | :--- | :--- |
| `GetCapabilities` | GET / POST | `SERVICE=WMS`, `VERSION`, `UPDATESEQUENCE`, `ACCEPTLANGUAGES` | Layer tree, LayerGroup modes (`SINGLE`/`OPAQUE`/`NAMED`/`CONTAINER`/`EO`), CRS list, styles, dimensions, multilingual titles/abstracts, ETag caching. |
| `GetMap` | GET / POST (SLD) | `LAYERS`, `STYLES`, `SLD`, `SLD_BODY`, `BBOX`, `CRS` (1.3.0) / `SRS` (1.1.1), `WIDTH`, `HEIGHT`, `FORMAT`, `TRANSPARENT`, `BGCOLOR`, `EXCEPTIONS`, `TIME`, `ELEVATION`, `DIM_*`, `CQL_FILTER`, `FILTER`, `FEATUREID`, `ENV`, `FORMAT_OPTIONS` (`dpi`, `antialias`, `layout`), `TILED`, `TILESORIGIN`, `INTERPOLATIONS`, `ANGLE` | **Axis Order**: Strict `Lat/Lon` (`ymin,xmin,ymax,xmax`) for `EPSG:4326` in WMS 1.3.0; `Lon/Lat` in WMS 1.1.1 and `CRS:84`. Remote `SLD` URLs pass through `OutboundUrlGuard`. `TILED=true` hits built-in `gs-tilecache`. |
| `GetFeatureInfo` | GET | All `GetMap` params + `QUERY_LAYERS`, `INFO_FORMAT`, `FEATURE_COUNT`, `X`/`Y` (1.1.1) or `I`/`J` (1.3.0), `BUFFER` | Pixel-accurate hit-testing expanding search window by active `StyleIR` symbolizer size; raster band & RAT sampling. Formats: `application/json`, `text/html` (MiniJinja), `text/plain`, `application/vnd.ogc.gml` (GML 2/3), `text/xml`. |
| `GetLegendGraphic` | GET | `LAYER`, `STYLE`, `RULE`, `SCALE`, `WIDTH`, `HEIGHT`, `FORMAT`, `LEGEND_OPTIONS` (`fontName`, `fontSize`, `forceLabels`, `layout`, `hideEmptyRules`), `BBOX` (dynamic legend) | Per-rule vector swatches, raster ColorMap ramps, JSON legend output (`application/json`), LayerGroup composite legends. |
| `DescribeLayer` | GET | `LAYERS`, `SLD_VERSION` | Returns WFS/WCS linkage metadata for queried layers. |

**WMS Output Formats**: `image/png`, `image/png8`, `image/jpeg`, `image/vnd.jpeg-png` (adaptive transparency), `image/webp` (lossless pure Rust; lossy with `webp-lossy` feature), `image/gif`, `image/svg+xml`, `application/pdf`, `application/json;type=utfgrid`.
**WMS Exception Formats**: `XML` / `application/vnd.ogc.se_xml`, `INIMAGE` / `application/vnd.ogc.se_inimage`, `BLANK` / `application/vnd.ogc.se_blank`, `application/json`.

### 2.2 WFS (`1.1.0` & `2.0.0`) & WFS-T

| Operation | HTTP Method | Key Parameters Supported | Notes & Standards Compliance |
| :--- | :--- | :--- | :--- |
| `GetCapabilities` | GET / POST | `SERVICE=WFS`, `ACCEPTVERSIONS`, `SECTIONS` | Accurately declares `TransactionalWFS` only for writable stores; omits `LockingWFS` unless enabled. |
| `DescribeFeatureType` | GET / POST | `TYPENAMES` / `TYPENAME`, `OUTPUTFORMAT` | Dynamically generates valid GML 3.1 / 3.2 XSD reflecting schema overrides & ACL column allowlists. |
| `GetFeature` | GET / POST | `TYPENAMES` / `TYPENAME`, `PROPERTYNAME`, `BBOX`, `FILTER` (OGC Filter 1.1 / FES 2.0 XML), `CQL_FILTER`, `RESOURCEID` / `FEATUREID`, `SORTBY`, `STARTINDEX`, `COUNT` / `MAXFEATURES`, `SRSNAME`, `RESULTTYPE` (`results`/`hits`), `OUTPUTFORMAT` | End-to-end streaming (no full-dataset buffering). WFS 2.0 `next`/`previous` paging links. Strict URN/HTTP CRS axis order rules. |
| `GetPropertyValue` | GET / POST | `TYPENAMES`, `VALUEREFERENCE`, `FILTER`, `COUNT`, `STARTINDEX` | WFS 2.0 selective attribute extraction. |
| `ListStoredQueries` / `DescribeStoredQueries` / `CreateStoredQuery` / `DropStoredQuery` | GET / POST | `STOREDQUERY_ID` | Built-in `urn:ogc:def:query:OGC-WFS::GetFeatureById` plus user-defined stored queries (admin/authorized). |
| `Transaction` (WFS-T) | POST XML | `Insert`, `Update`, `Replace`, `Delete`, `handle`, `idgen` | Atomic per-store transaction on writable backends (**PostGIS**, **GeoPackage**, optional SQL Server/MySQL). Enforces write ACL & spatial fence check; automatically invalidates affected `gs-tilecache` tile ranges upon commit. |

**WFS Output Formats**: `application/gml+xml; version=3.2`, `text/xml; subtype=gml/3.1.1`, `GML2`, `application/json` (GeoJSON), `text/csv`, `SHAPE-ZIP` (with `.prj` & `.cpg`), `application/geopackage+sqlite3`, `application/flatgeobuf`.

### 2.3 WMTS `1.0.0`, XYZ, TMS & TileJSON

| Protocol | Access Styles & Endpoints | Supported Formats & Features |
| :--- | :--- | :--- |
| **WMTS 1.0.0** | KVP (`/gwc/service/wmts?SERVICE=WMTS&REQUEST=GetCapabilities\|GetTile\|GetFeatureInfo`) & RESTful (`/gwc/service/wmts/rest/{layer}/{style}/{tileMatrixSet}/{z}/{row}/{col}.{ext}`) | Singleflight 3×3 metatiling, dimensions (`TIME`, `ELEVATION`), parameter filters, `ETag`/`Cache-Control`/`304 Not Modified`. |
| **XYZ** | `/geoserver/[{ws}/]tiles/{layer}/{z}/{x}/{y}.{ext}` | Direct PNG, JPEG, WebP, `jpeg-png`, and **MVT (`.pbf`/`.mvt`)** vector tiles. |
| **TMS 1.0.0** | `/geoserver/[{ws}/]gwc/service/tms/1.0.0/{layer}@{gridset}@{ext}/{z}/{x}/{y}.{ext}` | Standard bottom-left Y-axis tile addressing. |
| **TileJSON 3.0** | `/geoserver/[{ws}/]tiles/{layer}/tilejson.json` | Advertises `tiles`, `bounds`, `minzoom`, `maxzoom`, `vector_layers` for MapLibre GL JS & QGIS. |
| **Built-in GridSets** | `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`), Tianditu `CGCS2000` (`EPSG:4490`), plus custom catalog GridSets. | Pre-tiled `PMTiles`/`MBTiles` sources stream tiles directly without re-rendering. |

### 2.4 WCS `2.0.1`

| Operation | HTTP Method | Key Parameters & Extensions |
| :--- | :--- | :--- |
| `GetCapabilities` | GET / POST | Declares Core 2.0.1 + KVP, XML/POST, GeoTIFF, CRS, Scaling, Interpolation, and Range Subsetting conformance classes. |
| `DescribeCoverage` | GET / POST | `COVERAGEID` — Returns GML Coverage Description (DomainSet, RangeType, bands, NoData, CRS, time/elevation dimensions). |
| `GetCoverage` | GET / POST | `COVERAGEID`, `FORMAT` (`image/tiff`, COG params), `SUBSET` (spatial, time, elevation trim/slice), `SUBSETTINGCRS`, `OUTPUTCRS`, `SCALESIZE` / `SCALEFACTOR` / `SCALEAXES` / `SCALEEXTENT`, `INTERPOLATION` (`nearest`/`bilinear`/`bicubic`), `RANGESUBSET`, `OVERVIEWPOLICY` (`QUALITY`/`SPEED`/`NONE`). |

---

## 3. Modern OGC API Suite

Mounted at `/geoserver/ogc/{api}/v1` (global) and `/geoserver/{ws}/ogc/{api}/v1` (workspace virtual service). All modules share common content negotiation (`Accept` header + `?f=` query param), offline HTML views (`MiniJinja`), RFC 7807 `application/problem+json` errors, and merged OpenAPI 3.1 documents.

| OGC API Module | Base Path | Key Endpoints | Key Capabilities & Standards |
| :--- | :--- | :--- | :--- |
| **OGC API - Features** | `/ogc/features/v1` | `/`, `/conformance`, `/api`, `/collections`, `/collections/{id}`, `/collections/{id}/items`, `/collections/{id}/items/{fid}`, `/queryables`, `/sortables`, `/schema` | Part 1 (Core), Part 2 (CRS: `crs`, `bbox-crs`, `Content-Crs`), Part 3 (CQL2-Text & CQL2-JSON filtering), optional Part 4 (CRUD transactions), Part 5 (Schemas). Outputs: GeoJSON, JSON-FG, HTML, CSV, FlatGeobuf. |
| **OGC API - Tiles** | `/ogc/tiles/v1` | `/tileMatrixSets`, `/tileMatrixSets/{tms}`, `/tiles`, `/collections/{id}/tiles`, `/collections/{id}/tiles/{tms}/{z}/{y}/{x}` | Part 1 (Core): Vector tiles (MVT) & map tiles sharing `gs-tilecache` L1/L2 storage and TileMatrixSet JSON. |
| **OGC API - Maps** | `/ogc/maps/v1` | `/map`, `/collections/{id}/map`, `/collections/{id}/styles/{styleId}/map` | `bbox`, `bbox-crs`, `crs`, `width`, `height`, `datetime`, `transparent`, `bgcolor`, `f=png\|jpeg\|webp`. |
| **OGC API - Styles** | `/ogc/styles/v1` | `/styles`, `/styles/{styleId}`, `/styles/{styleId}/metadata`, `/collections/{id}/styles` | Serves SLD 1.0, SE 1.1, and MapLibre Style JSON (rewriting `sources`, `glyphs`, and `sprite` to local server endpoints); authorized CRUD. |
| **OGC API - Coverages** | `/ogc/coverages/v1` | `/collections/{id}/coverage`, `/coverage/domainset`, `/coverage/rangetype` | `subset`, `bbox`, `datetime`, `properties`, `scale-factor`/`scale-size`, `crs`, streaming COG/GeoTIFF output. |
| **OGC API - Processes** | `/ogc/processes/v1` | `/processes`, `/processes/{id}`, `/processes/{id}/execution`, `/jobs`, `/jobs/{jobId}`, `/jobs/{jobId}/results` | Sync & async execution backed by persistent PostgreSQL/SQLite job queue (`FOR UPDATE SKIP LOCKED` in cluster). Built-in operators: buffer, clip, overlay (intersection/union/difference), simplify, reproject, feature stats, raster clip/reclassify/zonal stats/contours/slope-aspect, export package. |

---

## 4. Cross-Cutting Protocol Capabilities

- **Dimensions (`WMS-17`, `MOS-11`)**: `TIME`, `ELEVATION`, and `DIM_*` custom dimensions supporting exact values, intervals (`start/end/resolution`), lists, default value policies (nearest, highest, lowest, fixed), and ImageMosaic granule filtering.
- **Spatial ACL Enforcement (`ACL-12`)**: Every protocol listed in Sections 2 and 3 executes through the same `AclEngine` query/raster plan rewriter — row-level CQL2 filters, column allowlists, and `AllowedArea` polygon clipping / raster masking apply uniformly across WMS, WFS, WFS-T, WCS, WMTS, MVT, GetFeatureInfo, and OGC APIs.
- **SQL Views (`VEC-10`, `CAT-30`)**: Parameterized SQL layers (`viewparams=k1:v1;k2:v2`) enforce mandatory regex validation and parameterized SQL binding — zero string interpolation.
- **WMS Decorations & Rendering Transforms (`LEG-08`, `RTX-01`–`RTX-08`)**: Scalebar, north arrow, watermark, legend overlay, heatmap, point clustering, raster contours, polygonization, wind barbs/arrows, and grid thinning.

---

## 5. Explicitly Excluded Protocols (Decisions `D-02` & `D-14`)

The following legacy protocols are **deliberately not implemented**. See [MIGRATION_GUIDE.md](./MIGRATION_GUIDE.md) for detailed migration impact and replacement workflows.

| Excluded Protocol | Decision | Impact | Recommended Replacement |
| :--- | :--- | :--- | :--- |
| **CSW 2.0.2** | `D-14` | Metadata harvesters relying exclusively on CSW (e.g., GeoNetwork CSW harvest, INSPIRE discovery) cannot harvest directly. | OGC API `/collections` metadata + ISO 19115 `metadataLinks` on layers; deploy a dedicated catalog if CSW is mandatory. |
| **WPS 1.0 / 2.0 (XML)** | `D-14` | Legacy XML-WPS desktop plugins and scripts are unsupported. | **OGC API - Processes** (`/ogc/processes/v1`); SLD-embedded rendering transforms are built directly into `gs-render`. |
| **WCS 1.0.0 / 1.1.x** | `D-14` | Legacy GIS clients restricted to WCS 1.x cannot retrieve coverages. | **WCS 2.0.1** or **OGC API - Coverages**. |
| **Legacy `/geoserver/rest/*` 1:1 Contract** | `D-02` | Legacy Ansible/Terraform/Python scripts targeting `/geoserver/rest/*` require migration. | Clean OpenAPI 3.1 **`/api/v1/*`** control plane (full endpoint mapping in [MIGRATION_GUIDE.md](./MIGRATION_GUIDE.md)). |
| **Vertical Datum / 3D CRS Reprojection** | Review `R1` | Pure-Rust `proj4rs` performs 2D horizontal transformations only; 3D/vertical requests return an explicit error rather than silently dropping Z. | Keep Z values untouched or enable `gdal-ext` / preprocess vertical datums externally. |
