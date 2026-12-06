# Security Policy

## 1. Supported Versions

GeoServer-RS maintains security fixes for the latest minor release series and the `main` development branch.

| Version | Security Support Status |
| :--- | :--- |
| `main` (pre-1.0 development) | Actively maintained |
| Latest `0.x` release | Supported with security patches |
| Older releases | Unsupported — upgrade to the latest release |

---

## 2. Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues, discussions, or pull requests.**

To report a suspected vulnerability privately:
1. Use **[GitHub Private Vulnerability Reporting](https://github.com/MARYCOMPLEX/Geoserver-Rs/security/advisories/new)** (Security tab -> *Report a vulnerability*) in the `MARYCOMPLEX/Geoserver-Rs` repository.
2. If private reporting is unavailable, contact the repository maintainers via the security contact listed in the `MARYCOMPLEX/Geoserver-Rs` repository metadata with the subject `[SECURITY] GeoServer-RS: <brief summary>`.

### What to Include
Please provide enough detail for maintainers to reproduce and triage the issue promptly:
- Affected component or crate (e.g., `gs-ows`, `gs-security`, `gs-admin-api`, `apps/gs-desktop`, `ui/`).
- GeoServer-RS version, commit SHA, operating system, and enabled Cargo features (e.g., default vs `gdal-ext`).
- Deployment mode (`DesktopLocal` vs `ServerHeadless`, SQLite vs PostgreSQL, standalone vs reverse proxy).
- Step-by-step reproduction instructions, minimal request payload, or proof of concept.
- Potential security impact and any suggested remediation.

---

## 3. Disclosure Timeline & SLA

We follow coordinated vulnerability disclosure:

| Milestone | Target SLA |
| :--- | :--- |
| Initial acknowledgement of report | Within **72 hours** |
| Severity triage (CVSS v3.1) & reproduction confirmation | Within **7 days** |
| Remediation development & private verification with reporter | **14–30 days** (Critical/High prioritized) |
| Coordinated public advisory & CVE assignment (via GitHub Security Advisories) | Upon patch release, or up to **90 days** after initial report |

Reporters who follow responsible disclosure will be credited in the security advisory unless they prefer to remain anonymous.

---

## 4. Security Architecture & Threat Scope

GeoServer-RS is designed with defense-in-depth against historically prevalent geospatial server attack classes (see [docs/SECURITY_HARDENING.md](docs/SECURITY_HARDENING.md) for deployment controls):

### High-Priority Security Invariants (In Scope)
- **Authentication & Session Security**: Bypass of mandatory admin authentication in `ServerHeadless` or `DesktopLocal` modes, session token leakage (CLI arguments, URLs, logs), JWT/OIDC verification flaws, or brute-force lockout bypass.
- **Localhost / Desktop CSRF & DNS Rebinding**: Unauthorized cross-origin or DNS-rebinding access to the local `gs-server` child process (`Host` / `Origin` header validation bypasses).
- **Spatial ACL & Authorization Bypass**: Any protocol path (WMS, WFS, WFS-T, WCS, WMTS, MVT, OGC API, GetFeatureInfo, GetLegendGraphic, TileCache) leaking features, columns, or pixels outside configured row-level CQL2 filters, column whitelists, or `AllowedArea` spatial fences.
- **Injection & Parser Safety**:
  - XML External Entity (XXE), entity expansion ("billion laughs"), or unbounded depth/size DoS in `quick-xml` handlers (OWS, SLD, GML, WFS-T, FES).
  - SQL injection in CQL2-to-SQL compilation or parameterized SQL View layers (`viewparams`).
  - Path traversal (`..`) or zip-bomb exhaustion during file upload, resource access, or local path registration outside configured directory whitelists.
- **SSRF (Server-Side Request Forgery)**: Bypass of `OutboundUrlGuard` (including HTTP redirect hops, IPv4-mapped IPv6 addresses, DNS rebinding) in cascading WMS/WMTS/WFS stores, remote SLD URLs, or external style graphics.
- **Secrets at Rest & in Logs**: Plaintext exposure of store credentials, master keys, bearer tokens, or URL `authkey` parameters in database tables, snapshots, API responses, or log files.
- **Air-Gap Integrity**: Unexpected outbound network calls or external CDN asset loading from the bundled UI or server HTML templates.

### Out of Scope
- Vulnerabilities requiring physical access to an unlocked host running `DesktopLocal` under the same OS user account (outside sandboxed browser origins).
- Denial of service caused by deliberately disabling resource limits (`max_memory_bytes`, `max_render_pixels`, rate limits) in server configuration.
- Vulnerabilities in third-party upstream C/C++ libraries when the optional `gdal-ext` feature is enabled with an unpatched system GDAL installation (though we still appreciate reports affecting our FFI wrapper in `crates/gs-store-gdal`).

---

## 5. Dependency & Supply-Chain Security

- Automated Rust advisory checks run on every PR via `cargo-deny` (`deny.toml`).
- Release builds publish CycloneDX SBOM files and `SHA256SUMS.txt` digests.
- Container images run as non-root users with read-only root filesystems by default.
