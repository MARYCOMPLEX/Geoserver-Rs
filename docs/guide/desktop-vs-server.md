# Desktop Workstation vs. Server Architecture

GeoServer-RS is built around a **single pure-Rust spatial engine serving two complementary runtime modes**. Whether authoring maps on a local workstation or serving production traffic from a high-availability cluster, geometry processing, style compilation, cartographic rendering, Spatial ACL enforcement, and OGC protocol handling execute the **exact same codebase**. This eliminates rendering divergence between local map authoring and production publishing.

---

## Dual-Mode Topology

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                     GeoServer-RS Studio (React 19 UI)                      │
│     Unified Light & Dark UI · 100% Offline Bundle · Open Variable Fonts    │
└───────────────────┬────────────────────────────────────┬───────────────────┘
                    │ Tauri IPC + 127.0.0.1 Ephemeral    │ Same-Origin HTTP/HTTPS
                    ▼                                    ▼
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│ Mode A: Native Desktop Workstation │   │ Mode B: Headless Server / Cluster  │
│ gs-desktop (Tauri v2 Shell)        │   │ gs-server (Single Binary)          │
├────────────────────────────────────┤   ├────────────────────────────────────┤
│ • Supervises gs-server --child     │   │ • Runs on Linux, Windows, or K8s   │
│ • CSPRNG session token via stdin   │   │ • SQLite WAL or PostgreSQL catalog │
│ • Zero-copy local registration     │   │ • LISTEN/NOTIFY cluster snapshot   │
│ • System tray & secured LAN share  │   │ • Native systemd / Windows service │
│ • One-click QGIS (.qgs) export     │   │ • Embedded rustls TLS & Prometheus │
└───────────────────┬────────────────┘   └───────────────────▲────────────────┘
                    │                                        │
                    └────── Cluster Sync (/api/v1/sync/*) ───┘
                         Diff Preview · Conflict Check · Atomic Apply
```

---

## Mode Selection Matrix

| Dimension | Native Desktop Workstation (`gs-desktop`) | Headless Server / Cluster (`gs-server`) |
| :--- | :--- | :--- |
| **Primary users** | Cartographers, geospatial analysts, frontend/backend developers | Operations engineers, GIS platform architects, enterprise map services |
| **Startup model** | Native executable launching a supervised `gs-server` child process | CLI, `systemd`, Windows Service, Docker, or Helm |
| **Data ingestion** | OS native file picker with **zero-copy local path registration** | Chunked resumable browser upload, server directory mounts, direct PostGIS connections |
| **Default security posture** | Binds `127.0.0.1` on an ephemeral port with a `stdin`-delivered token; enforces authentication when LAN sharing is enabled | Mandatory authentication (JWT / API Key / Basic / OIDC) and hot-reloading TLS certificates |
| **Fault isolation and recovery** | Exponential-backoff child restart, circuit breaker, and one-click Read-Only Safe Mode | `systemd` sandboxing and Kubernetes Liveness/Readiness probes |
| **Multi-instance control** | Top bar instance switcher toggles between the **local engine** and any number of **remote staging/production clusters** | Single node or stateless multi-replica cluster behind a load balancer |

---

## Recommended Team Workflow: Author Locally, Publish Incrementally

1. **Zero-copy local iteration**: Open `gs-desktop` and mount large local Shapefile, GeoPackage, or GeoTIFF datasets directly from disk. Author SLD or MapLibre styles in **Style Studio** and verify authoritative output with split-screen swipe comparison.
2. **Connect to a remote cluster**: Register staging or production `gs-server` endpoints and credentials in the top instance switcher or the **Cluster Sync** view. On desktop, credentials are stored in the operating system keyring.
3. **Preview diffs and apply atomically**: Run a `Diff` check in **Cluster Sync** to inspect additions, updates, removals, and concurrent-edit conflicts across workspaces, layers, styles, and ACL rules, then execute an atomic `Apply`.
4. **Archive snapshots for GitOps**: Export deterministic YAML/JSON snapshots from **Config Snapshots** into Git for code review, audit history, and fast rollback.
