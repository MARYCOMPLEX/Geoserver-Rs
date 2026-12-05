# GeoServer-RS Quality Assurance, OGC CITE & Performance Benchmarks

> **License**: Dual `Apache-2.0 OR MIT` (Clean-Room Decision **D-11**, see `docs/ARCHITECTURE.md` §10–§11).  
> Every test script, synthetic CITE dataset, E2E check, and load benchmark in `tests/` and `benches/` is authored from scratch against public OGC standards without reusing any Java GeoServer test scripts or fixtures.

---

## Directory Layout

```text
tests/
├── README.md                          # This guide
├── cite/                              # OGC TeamEngine CITE Conformance Harness (QA-06, QA-07)
│   ├── docker-compose.cite.yml        # GeoServer-RS (CITE strict) + 8 official ogccite/ets-* images
│   ├── cite_dataset_loader.py         # Clean-room synthetic GeoPackage/GeoJSON/GeoTIFF + /api/v1 loader
│   ├── run-cite.ps1                   # Windows / PowerShell CITE runner + EARL XML parser
│   └── run-cite.sh                    # Linux / macOS / CI POSIX Bash CITE runner
└── e2e/                               # Live Binary End-to-End Verification Suite (QA-05, QA-09, QA-19)
    ├── verify_e2e.py                  # Zero-dependency Python E2E verifier (all protocols + ACL + --child)
    └── verify_e2e.ps1                 # PowerShell wrapper (clears proxy env vars + optional cargo build)

benches/                               # Load Testing & Performance Benchmarks (PERF-02, PERF-04, PERF-05)
├── bench_tiles.js                     # k6 warm L1 PNG/MVT QPS, P99, ETag 304 & Singleflight stampede
├── bench_wms_wfs.js                   # k6 WMS 1.3.0 / WFS 2.0.0 / WCS 2.0.1 + client disconnect cancel
├── bench_http_fallback.py             # Offline stdlib engine (10k batch insert, Singleflight, tile load)
└── run_benchmarks.ps1                 # Full KPI runner (cold-start, idle RSS, 10k layers, QPS, Singleflight)
```

---

## 1. Automated Live End-to-End Verification (`tests/e2e/`)

`verify_e2e.py` uses **only the Python 3.10+ standard library** (no `pip install` needed), boots a real compiled `gs-server` binary against an isolated temporary data directory, copies `assets/sample_data/*` into that temp directory so the git working tree is never mutated, and executes 10 live verification suites:

| Suite | Coverage | Key Invariants Verified |
| :--- | :--- | :--- |
| `core` | `/healthz`, `/readyz`, `/metrics`, `/`, `/api/v1/openapi.json` | Embedded Web UI HTML has **zero** external `http(s)://` CDN URLs (`OFF-11`); valid OpenAPI 3.1 JSON |
| `security` | Auth, Host & Origin hardening (**B3**, `SEC-01..03`) | Unauthenticated `/api/v1/workspaces` returns `401`; spoofed `Host` rejected; cross-origin `Origin` rejected with no wildcard CORS on `/api/v1/*`; valid login + Bearer JWT |
| `catalog` | `/api/v1/{workspaces,stores,layers,styles}` | Imports `GEOJSON`, `SHP`, `GPKG`, `COG`, SLD 1.0 & MapLibre styles; verifies lossy `StyleIR` conversion report (**B5**) |
| `wms` | WMS `1.1.1` & `1.3.0` + virtual services | `GetCapabilities`, `GetMap` PNG magic bytes & non-blank pixels via stdlib PNG decoder, **1.3.0 `EPSG:4326` Lat/Lon axis-order flip**, `GetFeatureInfo` JSON & HTML, `GetLegendGraphic` |
| `wfs` | WFS `1.1.0` & `2.0.0` + **WFS-T** | `GetCapabilities`, `DescribeFeatureType` XSD, `GetFeature` (GeoJSON, GML, CSV, `CQL_FILTER`), atomic **Insert -> Update -> Delete** on writable GeoPackage |
| `tiles` | WMTS `1.0.0`, XYZ, TileJSON `3.0`, MVT `.pbf` | Valid PNG & Protobuf vector tiles, **L1 cache hit header** on repeat fetch, `ETag` / `If-None-Match` `304 Not Modified` |
| `wcs` | WCS `2.0.1` | `GetCapabilities`, `DescribeCoverage`, `GetCoverage` spatial `SUBSET` returning valid GeoTIFF magic bytes (`II*\x00` / `MM\x00*`) |
| `ogcapi` | OGC API Six-Pack (`/geoserver/ogc/{api}/v1`) | Features (incl. offline `?f=html`), Tiles, Maps (PNG), Styles, Coverages (GeoTIFF), Processes (**sync `buffer`** + **async `clip`** job polling & results) |
| `acl` | GeoFence Spatial ACL (`ACL-07..15`) | Single ACL rule combining **row CQL2 filter** + **column whitelist** + **polygon fence** verified across both **WFS** and **WMS** |
| `child` | Desktop sidecar mode (`serve --child`, **D-13**, `SRV-16`) | 256-bit session token delivered strictly via **stdin**, stdout ready JSON `{port, version, pid}`, authenticated `/api/v1/system/status`, clean exit on stdin EOF |

### Running E2E Tests

```powershell
# PowerShell (clears proxy env vars automatically)
.\tests\e2e\verify_e2e.ps1 -Build

# Or directly via Python against an already-built binary
python tests/e2e/verify_e2e.py --binary target/debug/gs-server.exe --json-report tests/e2e/e2e-report.json

# Run a subset of suites against a running server
python tests/e2e/verify_e2e.py --base-url http://127.0.0.1:8080 --suites core,wms,wfs,tiles

# Offline self-test of internal binary & HTML validators
python tests/e2e/verify_e2e.py --self-test
```

---

## 2. OGC CITE TeamEngine Conformance Harness (`tests/cite/`)

Covers all 8 target OGC CITE conformance suites (`QA-06`):
- `wms11` (`ogccite/ets-wms11`)
- `wms13` (`ogccite/ets-wms13`)
- `wfs11` (`ogccite/ets-wfs11`)
- `wfs20` (`ogccite/ets-wfs20`)
- `wmts10` (`ogccite/ets-wmts10`)
- `wcs20` (`ogccite/ets-wcs20`)
- `ogcapi-features10` (`ogccite/ets-ogcapi-features10`)
- `ogcapi-tiles10` (`ogccite/ets-ogcapi-tiles10`)

> Per Decision **D-14**, CSW 2.0.2, XML WPS 1.0/2.0, and WCS 1.0/1.1 are explicitly out of scope and excluded.

### Running CITE Conformance Suites

```powershell
# Windows / PowerShell: build image and run WMS 1.3.0 CITE suite
.\tests\cite\run-cite.ps1 -Suite wms13 -Build

# Run all 8 CITE suites sequentially and write EARL RDF/XML + JSON summary to tests/cite/reports/
.\tests\cite\run-cite.ps1 -Suite all
```

```bash
# Linux / macOS / CI
bash tests/cite/run-cite.sh --suite ogcapi-features10 --build
bash tests/cite/run-cite.sh --suite all
```

To generate and inspect the clean-room synthetic CITE fixtures offline without Docker:

```bash
python tests/cite/cite_dataset_loader.py --generate-only --output-dir ./tmp_cite_fixtures
```

---

## 3. Performance & Load Benchmarks (`benches/`)

Validates the architecture targets from `docs/ARCHITECTURE.md` §1.2 and `docs/MASTER_BACKLOG.md` (`PERF-02`, `PERF-04`, `PERF-05`):

| Benchmark | Architecture Target | Tooling |
| :--- | :--- | :--- |
| Cold-start latency (empty catalog) | `< 150 ms` | `benches/run_benchmarks.ps1` |
| Idle RSS memory | `< 40 MB` | `benches/run_benchmarks.ps1` |
| 10,000-layer batch REST publication (`PERF-05`) | Fast batched `imbl` RCU commit | `benches/bench_http_fallback.py batch-layers` |
| Warm L1 Tile QPS & P99 (PNG / MVT `.pbf`) | P99 `< 100 ms`, L1 Hit `> 80%` | `benches/bench_tiles.js` (`k6`) / `oha` / stdlib fallback |
| Singleflight coalescing ratio (`TILE-08`) | `50` concurrent VUs -> `1` metatile render | `benches/bench_tiles.js` & `bench_http_fallback.py singleflight` |
| WMS / WFS / WCS + Client-Disconnect Cancel (**B7**) | Zero thread starvation under abrupt drop | `benches/bench_wms_wfs.js` (`k6`) |

### Running Benchmarks

```powershell
# Full automated benchmark suite (release build recommended for accurate KPI numbers)
.\benches\run_benchmarks.ps1 -Build -Release

# Fast smoke benchmark (skip 10,000-layer insert, 3 cold-start runs)
.\benches\run_benchmarks.ps1 -ColdStartRuns 3 -Skip10kLayers

# Direct k6 execution against a running instance
k6 run -e GS_BASE_URL=http://127.0.0.1:8080 -e GS_LAYER=e2e:provinces benches/bench_tiles.js
k6 run -e GS_BASE_URL=http://127.0.0.1:8080 benches/bench_wms_wfs.js
```

---

## 4. Clean-Room & Trademark Compliance Note (`D-11`, `D-12`)

GeoServer-RS is an independent clean-room Rust implementation built strictly from OGC standards and public specifications. It is not affiliated with or endorsed by the official OSGeo GeoServer project; compatibility is strictly at the OGC service protocol and domain-concept level.
