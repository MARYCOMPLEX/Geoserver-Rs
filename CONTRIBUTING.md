# Contributing to GeoServer-RS

Thank you for your interest in contributing to **GeoServer-RS**, a clean-room Rust reconstruction of an OGC-compliant geospatial server and desktop GIS workstation.

GeoServer-RS is an independent open-source project dual-licensed under **Apache-2.0 OR MIT**. It is **not affiliated with, endorsed by, or derived from** the official OSGeo GeoServer project; compatibility is strictly at the level of open OGC standards, conceptual domain models, and documented data interchange formats.

---

## 1. Mandatory Clean-Room Engineering Pledge (Decision D-11)

Before contributing any code, documentation, styles, templates, schemas, or test fixtures, you **must** read and strictly follow [docs/CLEAN_ROOM_POLICY.md](docs/CLEAN_ROOM_POLICY.md).

In summary:
- **Permitted sources**: Published OGC specifications and XSD schemas, official OGC CITE test suites, RFC/IETF standards, public documentation, and black-box observation of standard HTTP/OGC protocol responses.
- **Strictly prohibited**: Reading, copying, translating, or deriving implementations from the GPL-2.0 Java GeoServer source code, GeoTools Java source code, or GeoWebCache Java source code. Do **not** copy legacy default styles (SLD/CSS), FreeMarker templates, UI copy, i18n bundles, test datasets, or build/CITE scripts.
- **Interoperability exception**: Format readers in `crates/gs-migrator` (e.g., reading legacy `data_dir` XML, SLD, or documented keystore formats) must be implemented strictly from documented data formats and black-box file structure, with explicit format provenance comments in code.
- **Standard provenance**: Every crate and protocol handler must document the OGC/IETF specification clauses it implements.

Every Pull Request requires checking the **Clean-Room Attestation** in [.github/PULL_REQUEST_TEMPLATE.md](.github/PULL_REQUEST_TEMPLATE.md).

---

## 2. Licensing & Developer Certificate of Origin (DCO)

### Dual License (`Apache-2.0 OR MIT`)
Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in GeoServer-RS shall be dual-licensed under the **Apache License, Version 2.0** (`LICENSE-APACHE`) and the **MIT License** (`LICENSE-MIT`), at the user's option, without any additional terms or conditions.

### DCO Sign-off
All commits must include a `Signed-off-by` trailer certifying the [Developer Certificate of Origin (DCO 1.1)](https://developercertificate.org/):

```bash
git commit -s -m "feat(gs-ows): implement WMS 1.3.0 axis-order handling"
```

This appends:

```text
Signed-off-by: Your Name <your.email@example.com>
```

---

## 3. Development Environment & Workspace Rules

### Prerequisites
- **Rust**: Toolchain pinned in `rust-toolchain.toml` (`rustfmt` and `clippy` components enabled).
- **Node.js & pnpm**: Node.js 22+ and `pnpm` 9+ for `ui/`.
- **Optional tools**: `cargo-deny`, `cargo-nextest`, Docker / Docker Compose (for PostGIS, MinIO, and OGC CITE testing), Helm v3 (for chart validation).

### Repository Boundaries
- `crates/*`: Core Rust libraries (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) §3.2 for the strict crate DAG; never introduce circular or upward dependencies).
- `apps/gs-server`: Unified headless server and CLI binary (also bundled as the Tauri sidecar engine).
- `apps/gs-desktop`: Tauri v2 native desktop shell (UI + child-process supervisor only).
- `ui/`: Shared React 19 + TypeScript + Vite + Tailwind + MapLibre GL + Monaco workspace.
- `assets/`: Clean-room offline assets (EPSG registry, SVG icons, sample datasets, font metadata).
- `deploy/`: Dockerfiles, Compose stacks, Helm chart, Nginx/Caddy/systemd templates.
- `docs/`: Architecture specs, policies, protocol/style matrices, operational guides.

### Key Architectural Invariants
1. **No `ThreadLocal` request state**: Thread `Arc<RequestContext>` explicitly through all async calls.
2. **No `unsafe` code by default**: Workspace lints deny `unsafe_code`; any crate requiring FFI (e.g., `gs-store-gdal`, OS process-lifecycle bindings in `apps/gs-desktop`) must isolate and justify `unsafe` blocks with `// SAFETY:` comments.
3. **Single `libsqlite3-sys` version**: `libsqlite3-sys` declares `links = "sqlite3"`. Never introduce a second SQLite crate version; verify with `cargo deny check bans` and `cargo tree -i libsqlite3-sys`.
4. **No runtime dynamic library dependencies in default builds**: Default features must remain statically self-contained (native C components such as SQLite and `ring` are statically linked). Optional GDAL/PROJ bindings belong strictly behind the `gdal-ext` feature in `crates/gs-store-gdal`.
5. **100% Air-Gapped / Offline UI**: Never embed external `http://` or `https://` CDN scripts, stylesheets, fonts, or MapLibre glyph/tile URLs into `ui/` or server HTML templates. Always pass `node ui/scripts/check-offline.mjs`.
6. **Security by Default**: Never add default weak credentials, disable Host/Origin checks on `/api/v1/*`, bypass `OutboundUrlGuard` for outbound requests, or interpolate raw strings into SQL queries.
7. **Cooperative Cancellation**: Long-running CPU tasks on Rayon must check `ctx.cancel_token.is_cancelled()` between layers, feature batches, and raster strips.

---

## 4. Commit Message Convention

We use [Conventional Commits](https://www.conventionalcommits.org/):

```text
<type>(<scope>): <short imperative summary>
```

Common types: `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `security`.
Reference backlog IDs from [docs/MASTER_BACKLOG.md](docs/MASTER_BACKLOG.md) when applicable (e.g., `Refs: WMS-05, CRS-04`).

---

## 5. Pre-Submission Checklist

Before opening a Pull Request, run the following checks locally:

```bash
# Rust formatting, linting, dependency policy, and tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
cargo test --workspace

# Frontend typecheck, production build, and air-gap URL scan (if ui/ changed)
cd ui
pnpm run typecheck
pnpm run build
node scripts/check-offline.mjs
```

If you modify deployment manifests or Helm charts:

```bash
helm lint deploy/helm/geoserver-rs
```

---

## 6. Getting Help

- Review [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/MASTER_BACKLOG.md](docs/MASTER_BACKLOG.md) before designing large changes.
- Open a GitHub [Discussion](https://github.com/MARYCOMPLEX/Geoserver-Rs/discussions) or [Issue](https://github.com/MARYCOMPLEX/Geoserver-Rs/issues) in `MARYCOMPLEX/Geoserver-Rs` for architectural proposals before submitting large multi-crate pull requests.
- Report security issues privately according to [SECURITY.md](SECURITY.md) — **never** in a public issue or pull request.
