# Production and Offline Deployment

GeoServer-RS supports three primary deployment topologies out of the box: **air-gapped enterprise intranets, standalone Linux/Windows servers, and stateless multi-replica Kubernetes clusters**.

---

## 1. Standalone Linux (`systemd`) Offline Deployment

1. Copy the statically compiled `gs-server` binary and `geoserver.example.toml` onto the offline host (no JDK, GDAL, PROJ, or external OpenSSL packages required):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Generate a 32-byte AES-256-GCM master key for encrypting store credentials at rest (back up securely and never commit to version control):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Validate the configuration and register the system service:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker and Kubernetes Cluster Deployment

Deployment manifests are maintained under `deploy/`:

- **Docker / Compose (`deploy/docker/`)**: Multi-stage Dockerfiles producing minimal container images suitable for exporting and loading inside offline registries.
- **Helm Chart (`deploy/helm/`)**: Preconfigured `/healthz` (liveness), `/readyz` (readiness), `/metrics` (Prometheus `ServiceMonitor`), and Horizontal Pod Autoscaler (HPA) templates.
- **Reverse Proxy Templates (`deploy/proxy/`)**: Hardened Nginx, Caddy, and `systemd` unit configurations preserving `X-Forwarded-Proto`, `X-Forwarded-Host`, and unbuffered SSE streams.

### Recommended Multi-Replica Stateless Topology

When scaling to two or more `gs-server` replicas:
1. **Shared catalog database**: Back the cluster with **PostgreSQL** instead of local SQLite (`gs-server db migrate-to-postgres` migrates an existing SQLite catalog directly to PostgreSQL). Catalog writes propagate across all replicas within milliseconds via PostgreSQL `LISTEN/NOTIFY`, refreshing each node's lock-free `ArcSwap<CatalogSnapshot>`.
2. **Shared L2 tile cache**: Point the L2 cache backend to shared S3 / MinIO object storage (`object_store`) or a shared high-throughput volume to prevent redundant rendering across replicas.
3. **Shared master key**: Provide the same `GS_MASTER_KEY` across all replicas so every node can decrypt stored datasource credentials consistently.

---

## 3. Air-Gapped Source Build

When security policy requires compiling from source inside a network-isolated environment, vendor all Rust and frontend dependencies on a connected build host first:

```bash
# On an internet-connected staging host: vendor Rust and frontend caches
cargo vendor vendor/
pnpm --dir ui fetch

# Transfer the repository, vendor/, and pnpm-store/ into the air-gapped enclave
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

For internal PKI certificates, systemd sandboxing profiles, and offline artifact verification checklists, refer to the [Offline Deployment Specification](/OFFLINE_DEPLOYMENT).
