## Summary

<!-- Describe what this PR changes and why. -->

- **Backlog ID(s)**: <!-- e.g., `KRN-01`, `WMS-05`, `SRV-12` (see `docs/MASTER_BACKLOG.md`) -->
- **Related Issue(s)**: <!-- Closes #123 -->

## Change Type

- [ ] Feature (`feat`)
- [ ] Bug fix (`fix`)
- [ ] Security hardening (`security`)
- [ ] Performance / Architecture refactor (`perf` / `refactor`)
- [ ] Documentation / Governance (`docs`)
- [ ] Deployment / CI / DevOps (`deploy` / `ci`)

## Mandatory Clean-Room & Licensing Attestation (Decision D-11 / LIC-15)

> **All checkboxes in this section are mandatory before merge.** See [docs/CLEAN_ROOM_POLICY.md](docs/CLEAN_ROOM_POLICY.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

- [ ] **Clean-Room Implementation**: I certify that this contribution was authored independently from published OGC/IETF standards, public documentation, or black-box protocol observation, and **does NOT copy, translate, or derive from** GPL-2.0 Java GeoServer, GeoTools, or GeoWebCache source code, default styles, FreeMarker templates, UI copy, translations, test fixtures, or CITE scripts.
- [ ] **Standards Provenance**: Any new protocol handler or format reader documents the open standard / specification clause it implements (and any `gs-migrator` format reader cites public data format documentation).
- [ ] **Dual License & DCO**: I agree to contribute this work under the project's dual license (**Apache-2.0 OR MIT**) and have signed off all commits (`git commit -s`).

## Verification & Quality Checklist

- [ ] `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` pass (if Rust changed)
- [ ] `cargo test --workspace` passes with new unit/integration tests covering this change
- [ ] `cargo deny check` passes and `libsqlite3-sys` remains a single version across the dependency graph
- [ ] `ui/` passes `pnpm run typecheck`, `pnpm run build`, and `node scripts/check-offline.mjs` (zero external CDN URLs) (if frontend changed)
- [ ] No default credentials, bypasses of `OutboundUrlGuard`/Host/Origin checks, or raw SQL string interpolation introduced
- [ ] Documentation updated (`docs/`, `geoserver.example.toml`, or `NOTICE`) where applicable
