# GeoServer-RS Security Hardening Guide

> **Decision**: `D-09` (Dual-Mode Authentication, Built-in Streaming Spatial ACL, Zero Default Weak Credentials)
> **Review References**: [SPEC_REVIEW.md](./SPEC_REVIEW.md) `B3`, `R10`, `R14`, `R16`
> **Backlog Coverage**: `AUTH-01`–`AUTH-16`, `ACL-01`–`ACL-15`, `SEC-01`–`SEC-15`, `QOS-01`–`QOS-09`, `AUD-01`–`AUD-05`, `DOC-08`

---

## 1. Dual-Mode Authentication Architecture

### 1.1 Desktop Local Mode (`DesktopLocal` — Review `B3`)
Binding only to `127.0.0.1` is **not sufficient** to protect a local workstation: any untrusted website open in a browser on the same machine can attempt Cross-Site Request Forgery (CSRF) or **DNS Rebinding** against `http://127.0.0.1:<port>/api/v1/*`.

GeoServer-RS enforces strict desktop isolation:
1. **Mandatory Session Token for Admin APIs**: At startup, the Tauri desktop shell generates a cryptographically random 256-bit session token and passes it to the `gs-server` child process exclusively over **`stdin`** (never via CLI flags or environment variables visible in `ps`/Task Manager), and hands it to the WebView over **Tauri IPC** (never in query strings).
2. **Host & Origin Validation**:
   - **All endpoints** (including read-only OGC endpoints) validate the `Host` header against `127.0.0.1:<port>` / `localhost:<port>` to block DNS rebinding (`SEC-02`).
   - **Management endpoints (`/api/v1/*`)** additionally validate the `Origin` / `Referer` header (permitting only Tauri custom protocol origins or explicit loopback) and **never emit CORS allow headers** (`SEC-01`, `SEC-03`).
3. **Zero-Copy Path Whitelist**: Even with a valid session token, local file path registration (`IMP-01`) checks canonicalized paths against configured `allowed_local_paths` and forbids symlink/path traversal outside allowed roots.
4. **LAN Sharing Safeguard (`DSK-11`)**: Switching the desktop engine from `127.0.0.1` to `0.0.0.0` (LAN sharing) automatically disables loopback convenience and **forces full account authentication** (and recommends enabling built-in TLS).

### 1.2 Headless Server Mode (`ServerHeadless`)
- **Zero Default Passwords (`AUTH-03`)**: GeoServer-RS **never** ships with a static default password (such as `admin/geoserver`). On first boot, it generates a high-entropy random administrator password, hashes it with **Argon2id**, and prints it once to startup logs (or accepts an explicit bootstrap secret file via automation). Rotate or disable the local bootstrap account after provisioning OIDC/SSO.
- **Configurable Authentication Chain (`[security].auth_chain`)**:
  - **JWT Bearer** (`RS256`/`ES256`/`HS256`, short-lived access tokens + refresh rotation + revocation list)
  - **OIDC / OAuth2 (Authorization Code + PKCE)** with JWKS caching and claim-to-role mapping (`Keycloak`, `Authentik`, `Entra ID`, `Okta`)
  - **API Keys** (`X-API-Key` header, scoped permissions, expiration dates, last-used tracking)
  - **HTTP Basic** (over HTTPS only; rate-limited against brute force)
  - **Trusted Proxy Header Auth** (strictly ignored unless the TCP peer IP matches `[server].trusted_proxies`)
- **Legacy `?authkey=` Safeguard (`R14`, `SEC-11`)**:
  - Disabled globally by default (`allow_url_authkey = false`).
  - If enabled for legacy desktop GIS clients that cannot send custom headers, API keys can still individually prohibit URL transport, and the logging middleware **redacts** `authkey`, `Authorization`, `X-API-Key`, and password fields from all access logs, error logs, and SSE live streams.

---

## 2. Cryptographic Key Management & Secrets at Rest (`KRN-14`–`KRN-16`)

1. **Master Key (`GS_MASTER_KEY` / `GS_MASTER_KEY_FILE`)**:
   - Store connection credentials (PostGIS passwords, S3 secret keys, cascaded remote WMS/WFS credentials) are encrypted at rest using **AES-256-GCM** with unique nonces per record.
   - Store the master key in a Kubernetes Secret mounted as a `0400`/`0600` file, an OS keychain (desktop), or a dedicated KMS-backed secret injector — **never** hardcode it in `geoserver.toml` or Git repositories.
   - All in-memory credentials use `Secret<T>` wrappers with redacted `Debug`/`Display` implementations and `zeroize` on drop.
   - API responses treat secret fields as **write-only** (`SEC-12`): once stored, passwords/keys are never returned in `GET /api/v1/stores/*`.
2. **Key Rotation (`KRN-15`)**:
   - Rotate keys safely via CLI during maintenance windows (`geoserver-rs crypto rotate-master-key --old-key-file ... --new-key-file ...`), atomically re-encrypting all `stores.conn_encrypted` rows inside a single database transaction.
3. **GitOps Snapshots (`PER-13`)**:
   - `geoserver-rs config export` replaces every secret with `${ENV_VAR}` placeholders so exported YAML/JSON snapshots are safe for version control.

---

## 3. Built-in Streaming Spatial ACL (`gs-security` — `ACL-01`–`ACL-15`)

Unlike architectures requiring an external policy plugin, GeoServer-RS compiles priority-ordered ACL rules into an immutable `CompiledAclIndex` attached to every `CatalogSnapshot` and applies them directly inside the query and raster read plan rewriter:

| Enforcement Layer | Mechanism | Applies Across |
| :--- | :--- | :--- |
| **Catalog Visibility (`CatalogMode`)** | `HIDE` (404 + omitted from Capabilities), `MIXED` (hidden in Capabilities, 401/403 on direct fetch), `CHALLENGE` (401/403). | WMS, WFS, WCS, WMTS, MVT, OGC API, Admin |
| **Row-Level Filter** | Injects rule CQL2 expression (`user_filter AND acl_cql2`) pushed down to PostGIS/SQLite SQL with bound parameters or evaluated in memory. | All vector queries, WMS GetMap, GetFeatureInfo, WFS, WFS-T, MVT, OGC API Features |
| **Column Allowlist** | Strips unauthorized attributes from `DescribeFeatureType` XSD, `GetFeature`, `GetFeatureInfo`, OGC API `queryables`, and MVT properties. | All vector & metadata responses |
| **Spatial Fence (`AllowedArea`)** | Intersects request BBOX with the authorized polygon; clips vector geometries cleanly via `i_overlay`; masks unauthorized raster pixels to transparent Alpha / NoData. | Vector + Raster + WFS-T write boundary checks |
| **Tile Cache Isolation (`TILE-18`)** | Layers subject to role-varying CQL2/column/spatial ACLs automatically key cache entries by compiled ACL policy hash (`isolate_by_role`) or bypass shared L2 cache (`bypass`) to prevent cross-tenant tile leakage. | WMTS, XYZ, TMS, OGC API Tiles, WMS `tiled=true` |

**Hardening Recommendations**:
- Set `default_acl_policy = "deny"` and `default_catalog_mode = "HIDE"` for confidential/multi-tenant deployments.
- Test complex rule stacks before deployment via `POST /api/v1/security/acl/evaluate`.
- Restrict WFS-T write operations explicitly to dedicated editor roles with `AllowedArea` jurisdictional polygons (`WFST-09`).

---

## 4. Parser, Injection & SSRF Defenses (`SEC-05`–`SEC-10`)

| Attack Surface | Hardening Control in GeoServer-RS |
| :--- | :--- |
| **XML XXE & Billion Laughs** | `quick-xml` streaming pull parser has **no external entity resolution**. Requests exceeding `max_xml_bytes` (default 10 MiB) or `max_xml_depth` (default 64) are immediately rejected with `413` / `400`. |
| **SSRF (Cascaded Stores / Remote SLD / External Icons)** | Every outbound HTTP request passes through `OutboundUrlGuard`, which resolves DNS before connecting, blocks loopback (`127.0.0.0/8`, `::1`), RFC 1918 private ranges, cloud metadata endpoints (`169.254.169.254`, `fd00:ec2::254`), and IPv4-mapped IPv6 bypasses, and **re-validates every HTTP 3xx redirect hop**. Only explicit admin-approved entries in `[security.ssrf].allowed_hosts` can bypass private-network blocks. |
| **SQL Injection (CQL2 & SQL Views)** | CQL2-to-SQL compiler emits exclusively bound parameters (`$1`, `?`) and validated column identifiers. SQL View `viewparams` (`R16`) require an explicit validation regex and default value per parameter and are strictly bound — raw SQL interpolation is disallowed. |
| **Zip Bombs & Path Traversal** | Resumable upload & zip unpacker enforce `max_upload_file_bytes`, `max_zip_uncompressed_bytes`, `max_zip_entries`, and reject any archive entry containing `..`, absolute paths, or symlinks. |
| **CQL2 / Filter Expression DoS** | Parser enforces `max_filter_depth` (default 32) and `max_filter_nodes` (default 512) before evaluation or SQL compilation. |
| **Reverse Proxy Spoofing** | `Forwarded` / `X-Forwarded-For` / `X-Forwarded-Proto` headers are **ignored** unless the direct peer socket IP belongs to `[server].trusted_proxies`. |

---

## 5. Transport Security, Headers & Resource Governance (`QoS`)

1. **TLS Configuration**:
   - Terminate TLS 1.2/1.3 at Nginx/Caddy/Ingress or enable native `[server.tls]` (`rustls` + `ring`, strong AEAD cipher suites, live cert reload).
   - Enable `enable_hsts = true` once HTTPS is confirmed end-to-end.
2. **Security Response Headers (`SEC-04`)**:
   - `Content-Security-Policy`: Strict self-only policy (`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'`) — naturally enforced by our zero-CDN offline architecture.
   - `X-Content-Type-Options: nosniff`
   - `Referrer-Policy: no-referrer`
   - `X-Frame-Options: DENY` (for Studio UI & `/api/v1/*`)
3. **QoS Isolation (`[qos]`)**:
   - Keep `tile_hit`, `render`, `wfs_export`, `wcs_download`, `ogc_process`, and `admin` semaphores bounded so a burst of heavy WCS/WFS exports cannot starve map tiles or lock administrators out of `/api/v1/*`.
   - Combine `[qos.rate_limit]` with `global_memory_budget_bytes` and per-request WMS `max_rendering_time_secs` + `max_rendering_memory_bytes`.
   - Cooperative client-disconnect cancellation (`DropGuard` -> `CancellationToken`) immediately halts abandoned render jobs when clients disconnect.

---

## 6. Infrastructure & Runtime Hardening Checklist

- [ ] **Run as non-root**: Default Docker images run as UID `65532` (Distroless) or `10001` (GDAL variant); systemd unit runs as unprivileged `geoserver` user.
- [ ] **Read-only root filesystem**: Keep `readOnlyRootFilesystem: true` (K8s) / `read_only: true` (Compose), mounting only `/var/lib/geoserver` and `/tmp` writable.
- [ ] **Drop Linux capabilities**: Drop `ALL` capabilities (`cap_drop: [ALL]`), enable `no-new-privileges`, and apply systemd sandboxing (`ProtectSystem=strict`, `PrivateTmp=yes`, `MemoryDenyWriteExecute=yes`, `SystemCallFilter=@system-service`).
- [ ] **Restrict `/metrics` and `/api/v1/*`**: Expose `/metrics` only to internal Prometheus scrapers (block at external Nginx/Ingress); optionally restrict `/api/v1/*` to management VPN/CIDRs.
- [ ] **Enable Audit Logging (`[audit]`)**: Retain administrative mutation logs, login successes/failures, and sampled ACL denials (`retention_days >= 90`) and forward JSON logs to your SIEM.
- [ ] **Disable Verbose Exceptions**: Ensure `services.verbose_exceptions = false` in production so stack/internal store errors are never disclosed in OGC XML exceptions.
- [ ] **PostgreSQL TLS & Least Privilege**: Connect to PostgreSQL with `?sslmode=verify-full` and separate read-only database roles for GIS data stores vs. the catalog schema owner.
- [ ] **Verify Supply Chain**: Verify release `SHA256SUMS.txt` digests and review published CycloneDX SBOMs before deploying upgrades.
