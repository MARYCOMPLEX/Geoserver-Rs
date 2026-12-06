# Migrating from Legacy Java GeoServer

GeoServer-RS aligns closely with legacy Java GeoServer in both its **spatial catalog hierarchy** (`Workspace` / `Store` / `Layer` / `LayerGroup` / `Style`) and its **OGC service endpoints** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts`, and per-workspace virtual services). Existing **QGIS, OpenLayers, MapLibre, Leaflet, Cesium, and ArcGIS** clients typically transition without application code changes.

The built-in clean-room migration engine (`gs-migrator`) supports both batch CLI execution and the interactive **Legacy Migration** wizard in Studio.

---

## Four-Step Migration Procedure

### Step 1: Read-Only Dry-Run Audit

Run `--dry-run` first to generate a structured diagnostic report detailing path remappings, style conversions, and compatibility warnings without modifying the target data directory:

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### Step 2: Path Remapping and Credential Migration

- **Filesystem path rewriting**: Pass `--remap-path "OLD_PREFIX=NEW_PREFIX"` (repeatable) to rewrite legacy absolute file paths in `datastore.xml` and `coveragestore.xml`.
- **Encrypted store credentials**: If the legacy `data_dir` encrypts PostGIS or store passwords with a JCEKS keystore, pass `--master-password-env LEGACY_MASTER_PW` referencing the environment variable holding the master password (avoiding plaintext secrets in shell history). The migrator decrypts each secret in memory and re-encrypts it immediately under the GeoServer-RS **AES-256-GCM** master key.
- **Transparent password hash upgrades**: Imported legacy user password hashes are flagged and automatically re-hashed with **Argon2id** upon each user's next successful sign-in.

### Step 3: Execute Migration (CLI or Studio Wizard)

CLI execution:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

Alternatively, open **Legacy Migration** in Studio, specify the source directory path and path remapping rules, and execute the import while monitoring workspace, store, layer, layer group, and style totals in real time (see [Cluster Sync, Snapshots, and Migration](/features/cluster-sync-and-snapshots)).

### Step 4: Visual Verification and Traffic Cutover

1. Inspect `migration-report.json` and review every `EXACT`, `APPROXIMATED`, and `UNSUPPORTED` entry (for example, CSS/YSLD style conversions or FreeMarker template notices).
2. Preview critical layers and layer groups in **Map Studio** to verify coordinate reference systems, bounding boxes, CJK/multilingual labeling, and symbology.
3. Cut over reverse-proxy routing or DNS traffic to GeoServer-RS once verification passes.

---

## Intentional Architectural Divergences

To maintain strong typing, smaller attack surface, and clean maintainability, GeoServer-RS intentionally diverges from legacy Java GeoServer in two areas:

1. **Management REST API**: Rather than emulating the legacy XML `/geoserver/rest/*` endpoints, GeoServer-RS provides a strongly typed **OpenAPI 3.1 JSON API at `/api/v1/*`** with mandatory authentication, `ETag` / `If-Match` optimistic concurrency control, and RFC 7807 error payloads. See the full endpoint mapping in the [Migration Engineering Guide](/MIGRATION_GUIDE).
2. **Deprecated legacy protocols**: **CSW 2.0.2**, **XML WPS 1.0/2.0**, and **WCS 1.0/1.1** are not implemented. Use their modern replacements: **OGC API Processes** and **WCS 2.0.1 / OGC API Coverages**.
