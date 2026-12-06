# Quick Start

GeoServer-RS can be deployed either as a **native desktop GIS workstation** for local authoring or as a **headless spatial server** on Linux, Windows, or Kubernetes. Both modes allow publishing standard OGC services within minutes.

---

## Option 1: Native Desktop Workstation (`gs-desktop`)

Recommended for cartographers, GIS analysts, and local development. Launching `gs-desktop` starts and supervises an embedded pure-Rust `gs-server` engine over localhost with automatic ephemeral authentication—no manual port or credential setup is required.

### Building from Source

Prerequisites:
- **Rust** `1.85+` (workspace settings are preconfigured in `.cargo/config.toml`)
- **Node.js** `20+` and **pnpm** `9+`

```bash
# 1. Clone the repository
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. Build 100% offline frontend assets and verify zero external links
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Build the pure-Rust spatial server binary
cargo build --release -p gs-server

# 4. Build the Tauri v2 native desktop workstation
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Bundling the Embedded Sidecar Binary
> During `gs-desktop` builds, Tauri resolves the sidecar binary at `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`. Copy the compiled `gs-server` executable to that path before building `gs-desktop` so it is embedded inside the desktop package.

When `gs-desktop` opens, the **Home Dashboard** presents a three-step publishing workflow:

1. Select **Import Data** and drag in `.shp`, `.gpkg`, `.tif`, `.geojson`, or `.fgb` files. On desktop, **zero-copy local registration** publishes large datasets in milliseconds without duplicating files on disk.
2. Open **Map Studio** to inspect rendered layers, adjust stacking order, run swipe comparisons, and query feature attributes.
3. Refine cartography in **Style Studio** (exporting SLD or MapLibre JSON as needed) and copy standard **WMS / WFS / WMTS / OGC API** endpoint URLs directly from the dashboard into QGIS, OpenLayers, or MapLibre.

---

## Option 2: Headless Single-Binary Server (`gs-server`)

Recommended for bare-metal servers, virtual machines, containers, intranet deployments, and CI/CD pipelines.

```bash
# Start the server with embedded Web Studio and OGC endpoints
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

On first boot, `gs-server` initializes `data_dir` (creating the SQLite WAL catalog database and an AES-256-GCM master key) and prints a one-time randomly generated administrator password to `stderr`:

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <one-time strong random password>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Once running, the following endpoints are available:

| Endpoint | Description |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Bundled offline **GeoServer-RS Studio** management and cartography console |
| `http://127.0.0.1:8080/api/v1/docs` | Offline interactive **OpenAPI 3.1 (Scalar)** API reference |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | OGC WMS capabilities document |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | OGC API Features landing page |
| `http://127.0.0.1:8080/healthz` and `/metrics` | Health probe and Prometheus metrics |

---

## Option 3: Docker Compose

Production-ready multi-stage Dockerfiles and Compose manifests are provided under `deploy/docker/`:

```bash
cd deploy/docker
docker compose up -d
```

For multi-replica stateless deployments backed by PostgreSQL and Kubernetes Helm charts (`deploy/helm/`), refer to [Production and Offline Deployment](/reference/deployment).

---

## Bundled Sample Datasets

The repository includes clean-room open-source sample data under `assets/sample_data/` and sample styles under `assets/sample_styles/`:

- **Vector data**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Raster data**: `sample_dem.tif` (single-band elevation DEM), `sample_rgb.tif` (three-band RGB imagery)
- **Styles**: SLD 1.0, SE 1.1, and MapLibre v8 JSON examples

Drag any of these files into the **Import & Publish** view to register a store and preview the published layer in Map Studio immediately.
