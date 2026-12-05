# Migration Guide: Legacy Java GeoServer to GeoServer-RS

> **Decisions**: `D-02` (Concept & OGC Client Compatible; New Control Plane; Automated `data_dir` Importer), `D-14` (Excluded Protocols)
> **Backlog Coverage**: `MIG-01`–`MIG-16`, `LIC-17`, `LIC-18`, `DOC-04`

---

## 1. Compatibility Overview

GeoServer-RS preserves the **geospatial domain model** (`Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup`, `Style`) and **OGC service endpoints** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts`, and workspace virtual services), so existing **QGIS, OpenLayers, MapLibre, Leaflet, ArcGIS, and Cesium** clients can switch endpoints with zero or minimal URL changes.

However, under Decisions **D-02** and **D-14**, GeoServer-RS intentionally breaks backward compatibility in two areas:
1. **Management REST API**: Legacy `/geoserver/rest/*` is **not** emulated 1:1. It is replaced by a clean, OpenAPI 3.1-typed `/api/v1/*` API (mapping table in §4).
2. **Excluded Legacy Protocols**: **CSW 2.0.2**, **XML WPS 1.0/2.0**, and **WCS 1.0/1.1** are not implemented (impact and replacement strategies in §5).

---

## 2. Conceptual & Storage Mapping

| Legacy Java GeoServer Concept | GeoServer-RS Equivalent | Notes |
| :--- | :--- | :--- |
| `data_dir/` scattered XStream XML files | SQLite WAL (`.geoserver.db`) or PostgreSQL catalog + YAML/JSON GitOps snapshots | Eliminates startup XML scan and global config lock. |
| `Workspace` + `Namespace` (separate XMLs) | Unified `Workspace` (`name`, `namespace_uri`, `is_default`, `isolated`) | Strict 1:1 binding. |
| `DataStore` / `CoverageStore` / `WMSStore` / `WMTSStore` | Unified `Store` with typed `kind` (`POSTGIS`, `GPKG`, `SHP`, `COG`, `PMTILES`, `WMS`, `WMTS`, `WFS`, `MOSAIC`) | Connection secrets encrypted with AES-256-GCM. |
| `FeatureType` / `Coverage` | Unified `Resource` (`VECTOR`, `RASTER`, `TILE`) | Supports `schema_override`, `dimensions`, `sql_view`. |
| `Layer` & `LayerGroup` | `Layer` & `LayerGroup` (`SINGLE`, `OPAQUE`, `NAMED`, `CONTAINER`, `EO`) | 100% conceptual parity. |
| `SLD` / `MBStyle` / `CSS` / `YSLD` | Unified `StyleIR` (SLD 1.0/SE 1.1 & MapLibre JSON native; CSS/YSLD best-effort import) | Emits detailed Conversion Report on import. |
| `GeoWebCache` (`gwc-gs.xml`, `gwc-layers/`) | Built-in `gs-tilecache` (L1 `moka` + L2 local/MBTiles/S3, 3×3 metatiles) | No separate GWC configuration tree required. |
| `layers.properties` / `GeoFence` | Built-in kernel `AclEngine` (`acl_rules` table) | Row CQL2, column allowlist, and polygon fences enforced across all protocols. |
| `control-flow.properties` | `[qos]` section in `geoserver.toml` | Independent Tower concurrency pools per workload class. |
| FreeMarker (`.ftl`) GetFeatureInfo templates | `MiniJinja` templates | Best-effort automated conversion during migration. |

---

## 3. Automated `data_dir` Migration Workflow (`gs-migrator`)

GeoServer-RS includes a clean-room format converter (`crates/gs-migrator`) that reads legacy `data_dir` files strictly from publicly documented on-disk XML/properties formats (`LIC-17`).

### Step 1: Run a Dry-Run Audit
Always execute `--dry-run` first to inspect warnings, unsupported extensions, path mappings, and conversion diagnostics before modifying a target catalog:

```bash
geoserver-rs migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --config /etc/geoserver/geoserver.toml \
  --path-map "/old/gis=/srv/gis-data" \
  --dry-run \
  --report ./migration-report.json
```

### Step 2: Decrypting Legacy Store Credentials & Users (`MIG-04`, `MIG-05`)
- **Encrypted Store Passwords**: Legacy GeoServer encrypts DataStore passwords in `datastore.xml` using its JCEKS keystore (`security/geoserver.jceks`) and master password (`security/masterpw.info`). Supply `--legacy-master-password-file /path/to/masterpw` (never pass secrets in shell history) so `gs-migrator` can decrypt legacy connection strings and immediately re-encrypt them with your GeoServer-RS AES-256-GCM `GS_MASTER_KEY`.
- **Legacy User Password Hashes**: Legacy `users.xml` supports `digest1`, `pbe`, and `crypt` hashes. `gs-migrator` imports them tagged as *legacy hashes*; upon each user's first successful login to GeoServer-RS, their password is transparently upgraded to **Argon2id**. (You can alternatively enforce a mandatory password reset for all migrated accounts.)

### Step 3: Execute Migration

```bash
geoserver-rs migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --config /etc/geoserver/geoserver.toml \
  --path-map "/old/gis=/srv/gis-data" \
  --legacy-master-password-file /run/secrets/legacy_masterpw \
  --report ./migration-report.json
```

### Step 4: Review the Migration Report (`MIG-13`) & Visual Diff (`MIG-16`)
Inspect `migration-report.json` for:
- **Styles**: Any CSS/YSLD styles or SLD vendor options converted with approximation (see [STYLE_COMPATIBILITY.md](./STYLE_COMPATIBILITY.md)).
- **FreeMarker Templates**: `.ftl` GetFeatureInfo templates converted to `MiniJinja`; complex Java-object method calls in `.ftl` must be manually ported.
- **SQL Views**: Migrated `viewparams` regex validators are strictly enforced; any legacy SQL View missing a validation regex is flagged for administrator review (`SEC-10`).
- **ImageMosaic**: Granule index tables and `indexer.properties` / `timeregex.properties` are mapped to GeoServer-RS mosaic stores; verify time/elevation dimension queries.
- **Visual Parity Check**: Run comparative WMS `GetMap` requests against both servers and compare SSIM/pixel differences before cutting over DNS or load balancers.

---

## 4. Legacy `/geoserver/rest/*` → GeoServer-RS `/api/v1/*` Mapping Table (`LIC-18`)

All `/api/v1/*` endpoints speak JSON (`application/json`) natively, require authentication (Bearer JWT, API Key, or Basic — never unauthenticated), use standard RFC 7807 `application/problem+json` error payloads, and support `ETag` / `If-Match` optimistic concurrency.

### 4.1 Catalog Entities

| Legacy Java GeoServer Endpoint (`/geoserver/rest/...`) | GeoServer-RS Endpoint (`/api/v1/...`) | Key Behavioral Differences |
| :--- | :--- | :--- |
| `GET/POST /rest/workspaces` | `GET/POST /api/v1/workspaces` | Workspace and Namespace are created atomically in one object (`namespace_uri` field). |
| `GET/PUT/DELETE /rest/workspaces/{ws}` | `GET/PATCH/DELETE /api/v1/workspaces/{ws}` | `DELETE` supports `?cascade=true` and `?dry_run=true` (returns impact report). |
| `GET/POST /rest/namespaces` | *(Merged into `/api/v1/workspaces`)* | No separate namespace CRUD needed. |
| `GET/POST /rest/workspaces/{ws}/datastores` | `GET/POST /api/v1/workspaces/{ws}/stores` | Unified endpoint for vector, raster, tile, mosaic, and remote stores (`kind` discriminator). |
| `GET/POST /rest/workspaces/{ws}/coveragestores` | `GET/POST /api/v1/workspaces/{ws}/stores` | Set `kind` to `COG`, `MOSAIC`, `PMTILES`, `MBTILES`, or `GDAL`. |
| `PUT /rest/workspaces/{ws}/datastores/{ds}/file.{ext}` | `POST /api/v1/imports/uploads` (resumable chunks) + `POST /api/v1/imports/{id}/commit` | Supports resumable multi-GB uploads, SHA-256 checksums, zip-bomb checks, and wizard publishing. |
| `GET/POST /rest/workspaces/{ws}/datastores/{ds}/featuretypes` | `GET/POST /api/v1/workspaces/{ws}/stores/{store}/resources` or `POST /api/v1/workspaces/{ws}/layers/publish` | `publish` creates Resource + Layer in one atomic step; `publish/batch` publishes multiple tables in a single catalog transaction. |
| `GET/POST /rest/workspaces/{ws}/coveragestores/{cs}/coverages` | `GET/POST /api/v1/workspaces/{ws}/stores/{store}/resources` | Unified resource model. |
| `GET/PUT/DELETE /rest/layers/{ws}:{name}` | `GET/PATCH/DELETE /api/v1/workspaces/{ws}/layers/{name}` | Explicit workspace path segment avoids colon URL-encoding issues. |
| `GET/POST /rest/layergroups` & `/workspaces/{ws}/layergroups` | `GET/POST /api/v1/layergroups` & `/api/v1/workspaces/{ws}/layergroups` | Validates cycle-free nesting on write. |
| `GET/POST/PUT /rest/styles` & `/workspaces/{ws}/styles` | `GET/POST/PUT /api/v1/styles` & `/api/v1/workspaces/{ws}/styles` | Supports `source_format: "SLD_10" \| "SLD_11" \| "MAPLIBRE_JSON"`; adds `/validate`, `/convert`, `/preview`, and `/versions`. |
| `GET/PUT /rest/resource/{path}` | `GET/PUT/DELETE /api/v1/resources/{path}` | Backed by unified `object_store` with path-traversal protection. |

### 4.2 Services, Security, Tile Cache & System Operations

| Legacy Java GeoServer Endpoint | GeoServer-RS Endpoint | Notes |
| :--- | :--- | :--- |
| `GET/PUT /rest/services/{wms\|wfs\|wcs\|wmts}/settings` | `GET/PUT /api/v1/services/{service}` & `/api/v1/workspaces/{ws}/services/{service}` | Includes `ogcapi` service settings. |
| `GET/PUT /rest/settings` | `GET/PUT /api/v1/settings` | Global contact, precision, and runtime settings. |
| `GET/POST /rest/security/usergroup/users` | `GET/POST /api/v1/security/users` | Local Argon2id users, roles, groups, and scoped API keys (`/api/v1/security/api-keys`). |
| `GET/PUT /rest/security/acl/layers` & GeoFence REST | `GET/POST/PUT/DELETE /api/v1/security/acl/rules` + `POST /api/v1/security/acl/evaluate` | Priority-ordered unified rules (row CQL2, fields, WKB spatial fences) with live simulation tester. |
| `GET/POST /gwc/rest/layers/{name}` | `GET/PUT /api/v1/tilecache/layers/{ws}/{layer}` | GridSets managed via `/api/v1/tilecache/gridsets`. |
| `POST /gwc/rest/seed/{layer}.json` | `POST /api/v1/tilecache/jobs/seed` & `/api/v1/tilecache/jobs/truncate` | Tracked via unified `/api/v1/tasks/{taskId}` progress & cancellation API. |
| `POST /rest/reload` & `POST /rest/reset` | `POST /api/v1/system/reload` & `POST /api/v1/system/reset-pools` | Rarely needed thanks to transactional catalog + `LISTEN/NOTIFY` sync. |
| `GET /rest/about/version` & `/rest/about/status` | `GET /api/v1/system/info` & `GET /api/v1/system/modules` | Reports git SHA, enabled Cargo features, and health diagnostics. |
| *(No legacy equivalent)* | `POST /api/v1/snapshots/export` & `/import` | Declarative GitOps YAML/JSON catalog export/import with `${ENV}` secret placeholders. |
| *(No legacy equivalent)* | `POST /api/v1/sync/diff` & `/commit` | Desktop-to-remote differential publish & offline sync bundles. |
| *(No legacy equivalent)* | `GET /api/v1/observability/live-stream` | Server-Sent Events (SSE) live request waterfall & catalog change feed. |

### Updating Automation Tooling (Ansible / Terraform / Python)
- Replace `geoserver-rest` Python wrappers or Terraform providers targeting `/geoserver/rest/*` with generated OpenAPI 3.1 clients from `/api/v1/openapi.json` (or declarative GitOps YAML snapshots applied via `geoserver-rs config import --file snapshot.yaml`).

---

## 5. Impact & Alternatives for Excluded Protocols (`D-14`)

| Excluded Feature | Who Is Affected? | Migration Path / Workaround |
| :--- | :--- | :--- |
| **CSW 2.0.2** | Organizations harvesting GeoServer directly into GeoNetwork or INSPIRE discovery portals via CSW. | Export ISO 19115 metadata links via `layer.metadata_links` and consume OGC API `/collections` JSON metadata; run a dedicated lightweight catalog (e.g., pycsw or GeoNetwork standalone) pointing to GeoServer-RS WMS/WFS/OGC API URLs. |
| **WPS 1.0 / 2.0 (XML)** | Legacy QGIS WPS plugins, custom XML-WPS orchestration scripts, or SLD stylesheets invoking `gs:*` WPS processes as rendering transformations. | 1. **Standalone geoprocessing**: Migrate clients to **OGC API - Processes** (`/geoserver/ogc/processes/v1`).<br>2. **SLD rendering transformations**: Built-in `gs-render` natively supports common transformations (`heatmap`, `point_cluster`, `contour`, `raster_to_polygon`, `vector_field`, `grid_thinning`) declared in SLD without needing XML-WPS. |
| **WCS 1.0.0 / 1.1.x** | Legacy desktop GIS or bespoke scripts hardcoded to WCS 1.0/1.1 KVP/XML syntax. | Upgrade clients to **WCS 2.0.1** (supported by GDAL, QGIS 3+, ArcGIS Pro, OWSLib) or **OGC API - Coverages** (`/geoserver/ogc/coverages/v1`). |
| **WFS-T on Shapefile / GeoJSON** | Workflows attempting transactional writes against flat files. | WFS-T is restricted to ACID transactional backends (**PostGIS** and **GeoPackage**). Migrate editable Shapefiles into GeoPackage or PostGIS prior to enabling WFS-T. |
