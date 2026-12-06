# Services, Settings, Observability, and Authentication

Beyond catalog authoring and cartography, GeoServer-RS Studio provides production operational controls covering per-protocol governance, runtime telemetry, diagnostic inspection, and multi-instance authentication.

---

## 1. OGC Service Controls and Quotas (`/services`)

![OGC Services view showing per-protocol enable switches, metadata, and rendering quotas](/images/en/21-services.webp)

- **Per-protocol toggles**: Independently enable or disable **WMS, WFS, WMTS, WCS, and OGC API** endpoints. Disabled protocols immediately return `404` / `ServiceDisabled` to minimize exposed surface area.
- **Service quotas and metadata**: Configure service titles, abstracts, maximum WMS image dimensions, WFS maximum features per page, default anti-aliasing, and cache headers globally or overridden per workspace.

---

## 2. System Settings (`/settings`)

![System Settings view for proxy base URL, QoS concurrency limits, and desktop workspace options](/images/en/22-settings.webp)

- **Site and operational parameters**: Configure external reverse-proxy URL (`proxy_base_url`), character encoding, coordinate decimal precision, contact metadata, and global QoS concurrency budgets.
- **Desktop workstation preferences**: In `gs-desktop`, manage multiple local `data_dir` profiles, configure close-to-tray background persistence, and toggle authenticated **LAN Sharing**.

---

## 3. Observability and Live Diagnostics (`/observability`)

![Observability dashboard presenting request throughput, latency percentiles, memory budget, and live log controls](/images/en/23-observability.webp)

- **Live runtime metrics**: Visualizes request throughput (QPS), P50/P95/P99 latency distributions, active concurrency, memory budget utilization, current catalog snapshot revision (`rev`), and database connection pool health.
- **Native Prometheus and Kubernetes probes**: Exposes standard Prometheus text metrics at `/metrics` for Grafana dashboards, along with `/healthz` and `/readyz` endpoints for Kubernetes liveness and readiness checks.
- **Zero-restart log-level adjustment**: Update active `tracing` filter directives dynamically (for example, switching from `info` to `gs_render=debug,info`) from the console without restarting the server.

---

## 4. About and Module Registry (`/about`)

![About view listing engine version, compiled Cargo features, loaded modules, and license details](/images/en/24-about.webp)

- Displays the running engine version, compiled Cargo feature flags, per-module runtime status (`healthy`, `degraded`, `disabled`), dual open-source license notice (`Apache-2.0 OR MIT`), and clean-room implementation statement.

---

## 5. Dual-Mode Authentication Sign In (`/login`)

![Studio sign-in page supporting username/password JWT login and API Key authentication](/images/en/25-login.webp)

- For headless servers and remote cluster connections, supports **Username / Password (Argon2id + JWT)** and **API Key** authentication. When connecting from `gs-desktop` to its supervised local engine, the Tauri shell authenticates automatically using the ephemeral session token passed over `stdin`.
