# Air-Gapped & 100% Offline Deployment Guide

> **Decision**: `D-10` (Self-Contained Single Binary, Native Services, Distroless Containers, 100% Offline Intranet Ready)
> **Review References**: [SPEC_REVIEW.md](./SPEC_REVIEW.md) `B2`, `B4`
> **Backlog Coverage**: `OFF-01`–`OFF-12`, `SRV-01`–`SRV-16`, `DSK-17`–`DSK-19`, `PKG-01`–`PKG-07`, `DOC-09`

---

## 1. Zero-Internet Runtime Guarantees

GeoServer-RS is engineered from day one for **air-gapped government, defense, industrial, and enterprise intranet networks** where outbound internet connectivity is completely blocked:

1. **No External Runtime Dynamic Libraries (Default Build)**:
   - Default builds do **not** require installing GDAL, PROJ, GEOS, Java/JVM, Tomcat, or OpenSSL shared libraries on the target host.
   - All native code required by the default feature set (such as SQLite via `libsqlite3-sys` and cryptographic primitives via `ring`) is **statically linked** inside the single `gs-server` binary.
2. **Zero External CDN / Network Calls**:
   - The React 19 + Tailwind + shadcn/ui Studio frontend, **MapLibre GL JS** (including WebWorker), **Monaco Editor** (including XML/JSON/SQL language workers), and the **Scalar OpenAPI** viewer are compiled into `ui/dist` and embedded directly inside `gs-server` via `rust-embed` (with pre-compressed Brotli/Gzip + ETag).
   - CI enforces `node ui/scripts/check-offline.mjs` on every build: any embedded external `http://` or `https://` asset URL fails the build.
3. **Self-Contained Geospatial Assets**:
   - **EPSG Registry**: Compiled & embedded covering `EPSG:4326`, `CRS:84`, `EPSG:3857`, full **CGCS2000** (`4490`–`4554`), Beijing54, Xian80, NAD83, ETRS89, and global UTM North/South zones. Extensible via `<data_dir>/user_projections/epsg.wkt` and NTv2 grids.
   - **Fallback Fonts & Icons**: Embedded compact Latin + common CJK fallback font subset and MIT/CC0 cartographic SVG symbol set; automatically merges host system fonts and `<data_dir>/fonts/` overrides so minimal Distroless Linux containers render Chinese and Latin labels without missing-glyph tofu boxes.
   - **MapLibre Glyphs & Sprites**: Served locally from `/fonts/{fontstack}/{range}.pbf` (Latin PBF) and `/sprites/{style}`. CJK labels in MapLibre use `localIdeographFontFamily` so browsers render crisp local OS ideographs without shipping massive CJK glyph PBF archives.
   - **Offline Reference Basemap**: Embedded compact world/China outline dataset so newly published layers immediately have spatial context offline.
4. **Built-in HTTPS (`rustls`)**:
   - Intranet servers without an external Nginx/Caddy front end can enable `[server.tls]` directly inside `geoserver.toml` with live certificate hot-reload.

---

## 2. Building Offline or Behind Regional Mirrors (China Mirror Support)

### 2.1 Cargo & npm Mirror Configuration
When building inside networks using regional mirrors (e.g., China mirrors without proxy traffic):

- **Rust (`.cargo/config.toml`)**:
  ```toml
  [source.crates-io]
  replace-with = "rsproxy-sparse"

  [source.rsproxy-sparse]
  registry = "sparse+https://rsproxy.cn/index/"
  ```
- **Frontend (`ui/.npmrc`)**:
  ```ini
  registry=https://registry.npmmirror.com
  ```

### 2.2 Fully Offline Source Bundle (`cargo vendor` + `pnpm store`)
To compile inside a completely disconnected enclave:
1. On a connected staging machine:
   ```bash
   # Vendor Rust dependencies
   cargo vendor vendor/

   # Pre-populate pnpm offline store
   cd ui && pnpm fetch
   ```
2. Transfer the repository + `vendor/` + `pnpm-store/` into the air-gapped network.
3. Build with `--offline`:
   ```bash
   cd ui && pnpm install --offline && pnpm run build && node scripts/check-offline.mjs
   cd .. && cargo build --release --offline --bin gs-server
   ```

---

## 3. Deploying Native Single Binary & System Services

### 3.1 Linux (`systemd`)
1. Copy the release archive (`geoserver-rs-linux-x86_64-musl.tar.gz` or `aarch64`) to the offline host and extract:
   ```bash
   sudo install -m 0755 gs-server /usr/local/bin/gs-server
   sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
   sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
   ```
2. Generate a 32-byte AES-256-GCM master key (never commit this key):
   ```bash
   openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
   sudo chmod 0600 /etc/geoserver/master.key
   ```
3. Validate configuration:
   ```bash
   gs-server config validate --config /etc/geoserver/geoserver.toml
   ```
4. Register and start the hardened systemd service using either the built-in CLI (`gs-server service install`) or the hardened unit template in `deploy/proxy/systemd/geoserver-rs.service`:
   ```bash
   sudo useradd --system --home /var/lib/geoserver --shell /usr/sbin/nologin geoserver
   sudo chown -R geoserver:geoserver /var/lib/geoserver /var/log/geoserver /etc/geoserver/master.key
   sudo cp deploy/proxy/systemd/geoserver-rs.service /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now geoserver-rs
   ```
5. Retrieve the auto-generated initial admin password from the first-run journal log:
   ```bash
   sudo journalctl -u geoserver-rs --no-pager | grep -i "initial admin"
   ```

### 3.2 Windows Server (Windows Service)
1. Extract `geoserver-rs-windows-x86_64.zip` to `C:\Program Files\GeoServer-RS\`.
2. Place your edited `geoserver.toml` in `C:\ProgramData\GeoServer-RS\geoserver.toml`.
3. Install and start the native Windows Service from an elevated PowerShell prompt:
   ```powershell
   & "C:\Program Files\GeoServer-RS\gs-server.exe" config validate --config "C:\ProgramData\GeoServer-RS\geoserver.toml"
   & "C:\Program Files\GeoServer-RS\gs-server.exe" service install --config "C:\ProgramData\GeoServer-RS\geoserver.toml"
   & "C:\Program Files\GeoServer-RS\gs-server.exe" service start
   ```

> **Warning (SQLite on Network Storage — Review `R10`)**: Never place a SQLite WAL database on NFS, SMB/CIFS, or CephFS mounts. GeoServer-RS detects network filesystems at startup (`reject_network_fs = true`) and refuses to risk catalog corruption. Use local SSD/NVMe for single-node SQLite, or **PostgreSQL** for multi-node HA clusters.

---

## 4. Offline Container & Kubernetes (Helm) Deployment (`SRV-14`)

### 4.1 Exporting & Importing Container Images for Air-Gapped Registries
On a build host with mirror/internet access:
```bash
# Build default distroless image (with optional China mirror build args)
docker build \
  -f deploy/docker/Dockerfile \
  --build-arg NPM_REGISTRY=https://registry.npmmirror.com \
  --build-arg CARGO_MIRROR=sparse+https://rsproxy.cn/index/ \
  -t geoserver-rs:0.1.0 .

# Save multi-image offline bundle (server + PostGIS + MinIO + Nginx + Prometheus if clustering)
docker save -o geoserver-rs-offline-images.tar \
  geoserver-rs:0.1.0 \
  postgis/postgis:16-3.4 \
  minio/minio:RELEASE.2025-01-20T14-49-07Z \
  nginx:1.27-alpine \
  prom/prometheus:v3.1.0
```

Transfer `geoserver-rs-offline-images.tar` across the air-gap, then load and push to your internal Harbor/registry:
```bash
docker load -i geoserver-rs-offline-images.tar
docker tag geoserver-rs:0.1.0 registry.intranet.local/gis/geoserver-rs:0.1.0
docker push registry.intranet.local/gis/geoserver-rs:0.1.0
```

### 4.2 Deploying the Helm Chart Offline
Package the chart directory (`helm package deploy/helm/geoserver-rs`), transfer the `.tgz`, and install pointing at your internal registry:
```bash
helm upgrade --install geoserver-rs ./geoserver-rs-0.1.0.tgz \
  --namespace gis --create-namespace \
  --set image.repository=registry.intranet.local/gis/geoserver-rs \
  --set image.tag=0.1.0 \
  --set image.pullPolicy=IfNotPresent \
  --set catalog.backend=postgres \
  --set security.existingSecret=geoserver-secrets
```

---

## 5. Offline Tauri v2 Desktop Workstation (`DSK-17`–`DSK-19`, Review `B4`)

Desktop workstations in air-gapped environments require special packaging care so neither installation nor runtime tries to contact the public internet:

| Platform | Air-Gapped Packaging Strategy | Operational Notes |
| :--- | :--- | :--- |
| **Windows (x64 / ARM64)** | Bundle with Tauri WebView2 **`offlineInstaller`** (~+127 MB) or **`fixedRuntime`** (~+180 MB). **Never** use default `downloadBootstrapper` (requires internet on Win10 LTSC / stripped servers). | `fixedRuntime` freezes the browser engine version; track Chromium security updates when rebuilding offline releases. |
| **Linux (x64 / ARM64)** | Prefer **AppImage** (bundles required runtime libraries) for heterogeneous offline distros; for `.deb`/`.rpm`, ensure `libwebkit2gtk-4.1-0` is available in the internal apt/yum mirror. | Sidecar `gs-server` binary is bundled inside the package (`externalBin`). |
| **macOS (Universal)** | Signed `.dmg` bundling universal `x86_64` + `aarch64` shell and sidecar engine. | Uses native WKWebView (no external runtime download). |
| **No-GPU VMs / RDP / VDI** | WebGL automatically degrades on headless/VDI machines. Studio detects software WebGL and automatically switches the map canvas to **authoritative server-side WMS raster preview** (`UIX-08`). | Keeps desktop smooth even over low-bandwidth RDP/Citrix links. |
| **Offline Desktop Updates** | Import signed `.tar.gz`/`.zip` offline update bundles inside Studio Settings (`DSK-17`) verified against the embedded release public key. | Zero updater beacon requests when online updater URL is disabled. |

---

## 6. Air-Gap Content Sneaker-Net: Offline Workspace Sync Bundles (`SYNC-13`)

When an analyst prepares layers, styles, and ACLs on a disconnected desktop workstation and needs to promote them across a physical air-gap to a production intranet cluster:

1. In Desktop Studio (or CLI), export a self-contained **Offline Sync Bundle** (`.gssync.zip` containing catalog diff manifest, `StyleIR`/SLD/icons, and optional referenced data files with SHA-256 manifest):
   ```bash
   geoserver-rs config export --workspace hydro --with-assets --output hydro-release-2026.gssync.zip
   ```
2. Carry the bundle across the air-gap via approved media/file transfer gate.
3. On the target production server, dry-run and atomically apply:
   ```bash
   geoserver-rs config import --input hydro-release-2026.gssync.zip --dry-run
   geoserver-rs config import --input hydro-release-2026.gssync.zip --apply
   ```

---

## 7. Overriding Embedded Assets Locally (`OFF-12`)

Administrators can extend or override any built-in offline asset without rebuilding the binary by placing files in `<data_dir>`:
- **Custom Fonts**: Drop `.ttf`/`.otf`/`.ttc` files into `<data_dir>/fonts/` (e.g., licensed GB18030/cartographic fonts).
- **Custom Projections**: Add WKT/PROJ entries in `<data_dir>/user_projections/epsg.wkt` and NTv2 `.gsb` shift grids in `<data_dir>/user_projections/grids/`.
- **Custom Icons & Templates**: Place SVG symbols in `<data_dir>/resources/icons/` and custom `MiniJinja` GetFeatureInfo templates in `<data_dir>/resources/templates/`.
- **Custom Offline Basemap**: Replace `<data_dir>/resources/basemap.pmtiles` with a high-detail regional intranet basemap.
