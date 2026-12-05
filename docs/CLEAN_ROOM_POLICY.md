# GeoServer-RS Clean-Room Engineering & Compliance Policy

> **Governance Decisions**: `D-11` (Clean-Room Implementation), `D-12` (Product Name & Trademark Notice)
> **Backlog Coverage**: `LIC-01`, `LIC-02`, `LIC-03`, `LIC-04`, `LIC-06`, `LIC-07`, `LIC-12`–`LIC-17`
> **Project License**: Dual-licensed under `Apache-2.0 OR MIT`

---

## 1. Purpose & Legal Principle

The Java-based GeoServer project is distributed under the **GNU General Public License v2.0 (GPL-2.0)**. Translating or copying GPL-2.0 source code into Rust would create a derivative work subject to copyleft obligations.

Under **Decision D-11**, **GeoServer-RS is an independent clean-room implementation** authored from scratch in Rust and TypeScript based exclusively on open specifications, published standards, and black-box protocol behavior. Consequently, GeoServer-RS is not a derivative work of Java GeoServer and is permissively dual-licensed under **Apache-2.0 OR MIT**.

> **Disclaimer**: This policy establishes binding engineering governance for repository contributors. It is not formal legal advice; organizations distributing commercial builds should consult qualified IP counsel.

---

## 2. Permitted vs. Prohibited Inputs

| Category | Permitted Sources | Strictly Prohibited Sources |
| :--- | :--- | :--- |
| **Protocols & Schemas** | Published OGC specifications (WMS, WFS, WMTS, WCS, OGC API family, SLD/SE, CQL2, FES, GML), official OGC XSDs, IETF RFCs (HTTP, RFC 7807, OAuth2/OIDC, JWT), MapLibre Style Spec v8, GeoParquet/FlatGeobuf/PMTiles/MBTiles/GeoPackage/COG specs | Reading, translating, porting, or paraphrasing Java GeoServer, GeoTools, or GeoWebCache source code |
| **Conformance & Testing** | Official OGC CITE TeamEngine Docker images and published conformance test suites; newly authored test fixtures and open public datasets (e.g., procedurally generated fixtures or CC0/Public Domain data) | Copying Java GeoServer test suites, test shapefiles/rasters, CITE orchestration scripts, or `data/release` fixtures |
| **Styles, Templates & UI** | Styles (SLD / MapLibre JSON), MiniJinja HTML templates, icons, UI layouts, and zh-CN/en-US i18n copy authored from scratch | Copying default SLD/CSS styles, FreeMarker (`.ftl`) templates, Wicket HTML/CSS, GeoSilk proprietary assets, or `.properties` UI translations from legacy GeoServer |
| **Architecture & Behavior** | High-level software engineering concepts (catalog RCU snapshots, metatiling, singleflight, spatial ACL rewrites) and **black-box HTTP observation** (sending requests to an endpoint and observing standard HTTP/OGC responses) | Copying class hierarchies, method signatures, internal XML serialization code, or proprietary implementation algorithms from legacy source trees |
| **Legacy Migration (`gs-migrator`)** | Parsing documented on-disk configuration formats (`data_dir` XML files, SLD XML, `layers.properties`, documented keystore structures) strictly for **data interoperability**, citing public format docs in source comments | Copying legacy XStream loaders, password encoder Java classes, or catalog migration code |

---

## 3. Crate-Level Specification Provenance Register (`LIC-13`)

Every crate in the workspace implements open standards and independently authored specifications. Maintainers keep this register up to date when adding modules:

| Crate / App | Authoritative Standards & Independent Specifications |
| :--- | :--- |
| `gs-kernel` | RFC 9562 (UUID v7), RFC 9457 / RFC 7807 (`problem+json`), NIST SP 800-38D (AES-GCM), [ARCHITECTURE.md](./ARCHITECTURE.md) §4.1 |
| `gs-geo` | OGC 06-103r4 (Simple Feature Access — WKB/WKT), RFC 7946 (GeoJSON), OGC 07-036 (GML 3.2.1), Mapbox Vector Tile Spec 2.1 |
| `gs-crs` | ISO 19111 / OGC 18-010r11 (WKT2), OGC 01-009 (WKT1), EPSG Geodetic Parameter Dataset definitions, GB/T 22021 (CGCS2000), OGC Axis Order Policy |
| `gs-cql2` | OGC 21-065r2 (Common Query Language — CQL2 Text & JSON), OGC 09-026r2 (Filter Encoding 2.0 / FES), OGC 04-095 (Filter 1.1) |
| `gs-catalog` | [ARCHITECTURE.md](./ARCHITECTURE.md) §4.2 & §5 (independent relational schema + `imbl`/`ArcSwap` RCU engine) |
| `gs-security` | RFC 7519 (JWT), RFC 6749 & OpenID Connect Core 1.0 + RFC 7636 (PKCE), RFC 9106 (Argon2id), OWASP ASVS, [SECURITY_HARDENING.md](./SECURITY_HARDENING.md) |
| `gs-store-api` | [ARCHITECTURE.md](./ARCHITECTURE.md) §4.3 (independent Rust trait contracts) |
| `gs-stores` | PostGIS SQL/MM, OGC 12-128r19 (GeoPackage 1.4), ESRI Shapefile Technical Description (1998), RFC 7946, FlatGeobuf Spec, GeoParquet 1.1, OGC 21-026 (COG), PMTiles v3, MBTiles 1.3 |
| `gs-store-gdal` | Public GDAL/OGR C API (`gdal` crate, optional `gdal-ext` feature) |
| `gs-style` | OGC 02-070 (SLD 1.0), OGC 05-077r4 (SLD 1.1) & OGC 05-078r4 (SE 1.1), MapLibre Style Specification v8, [STYLE_COMPATIBILITY.md](./STYLE_COMPATIBILITY.md) |
| `gs-render` | OGC 06-042 (WMS 1.3.0 rendering & 0.28 mm pixel rule), Mapbox Vector Tile 2.1, PNG/JPEG/WebP/GeoTIFF specs |
| `gs-tilecache` | OGC 17-083r4 (Two Dimensional Tile Matrix Set), TileJSON 3.0, OSGeo TMS 1.0, Tianditu CGCS2000 tile grid specification |
| `gs-ows` | OGC 06-121r9 (OWS Common 2.0), OGC 01-068r3 (WMS 1.1.1), OGC 06-042 (WMS 1.3.0), OGC 04-094 (WFS 1.1.0), OGC 09-025r2 (WFS 2.0.2), OGC 07-057r7 (WMTS 1.0.0), OGC 09-110r4 (WCS 2.0.1) |
| `gs-ogcapi` | OGC 17-069r4 (Features), OGC 20-057 (Tiles), OGC 20-058 (Maps), OGC 20-009 (Styles), OGC 19-087 (Coverages), OGC 18-062r2 (Processes), OpenAPI 3.1.0 |
| `gs-admin-api` | OpenAPI 3.1.0, RFC 9110 (HTTP Semantics, ETag/If-Match), WHATWG Server-Sent Events, [ARCHITECTURE.md](./ARCHITECTURE.md) §7 & §9.2 |
| `gs-migrator` | Publicly documented legacy GeoServer `data_dir` XML/properties format interoperability (read-only converter, zero copied Java code) |
| `apps/gs-server` | Independent CLI, systemd / Windows Service lifecycle, child-process IPC protocol ([ARCHITECTURE.md](./ARCHITECTURE.md) §2.3) |
| `apps/gs-desktop` & `ui/` | Tauri v2 capability model, React 19 + MapLibre GL JS + Monaco Editor offline studio |

---

## 4. Dependency & Embedded Asset Hygiene (`LIC-04`–`LIC-07`)

1. **Automated License Enforcement (`deny.toml`)**:
   - Every PR runs `cargo deny check licenses`.
   - Only permissive licenses compatible with `Apache-2.0 OR MIT` (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `BSL-1.0`, `CC0-1.0`, `Unlicense`, `Unicode-3.0`, `MPL-2.0`) are permitted.
   - All GPL, AGPL, and LGPL crates are **automatically rejected** by CI.
2. **Static Native Components Disclosure (`REPO-24`)**:
   - Default builds produce a single self-contained binary with **no external runtime shared-library dependencies** (no GDAL/PROJ/GEOS required).
   - Static C/assembly dependencies (`libsqlite3-sys` Public Domain, `ring` ISC/OpenSSL) are explicitly documented in `NOTICE`.
3. **Embedded Offline Assets (`assets/THIRD_PARTY_ASSETS.md`)**:
   - Every bundled asset (EPSG definitions, fonts, icons, sample GeoJSON/rasters, PMTiles basemap) must have its license verified and logged in `assets/THIRD_PARTY_ASSETS.md` and summarized in root `NOTICE`.
4. **Release Artifacts**:
   - Every server tarball/zip, desktop installer, and container image MUST bundle `LICENSE-APACHE`, `LICENSE-MIT`, and `NOTICE`, plus a published CycloneDX SBOM.

---

## 5. Trademark Policy & Non-Affiliation (`D-12`, `LIC-16`)

- The project uses the name **GeoServer-RS**.
- "GeoServer" and "OSGeo" are trademarks/project names associated with the Open Source Geospatial Foundation (OSGeo).
- Before any public 1.0 release, maintainers will verify compliance with OSGeo trademark guidelines and coordinate with OSGeo if required.
- All official documentation, README files, `NOTICE`, and the application *About* screen MUST prominently state:
  > *"GeoServer-RS is an independent clean-room Rust project and is not affiliated with, sponsored by, or endorsed by OSGeo or the official GeoServer project."*

---

## 6. Contributor Enforcement Workflow (`LIC-15`)

1. **Pull Request Attestation**: Every PR must explicitly check the Clean-Room Attestation box in [.github/PULL_REQUEST_TEMPLATE.md](../.github/PULL_REQUEST_TEMPLATE.md).
2. **Code Review Gate**: Reviewers must reject any PR containing suspicious Java-to-Rust idioms copied verbatim from GPL sources, unrecognized copyright headers, unattributed assets, or copied third-party scripts.
3. **Contamination Remediation**: If non-clean-room material is ever discovered in the repository, maintainers will immediately revert and purge the affected commit history, document the specification requirements cleanly, and re-implement the feature from scratch via an unexposed contributor.
