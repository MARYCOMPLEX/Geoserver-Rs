# `gs-store-gdal` — Optional GDAL/OGR Extension for GeoServer-RS

Clean-room dual-mode GDAL/OGR adapter crate (`Apache-2.0 OR MIT`, `GDAL-01`..`GDAL-08`).

## Dual-Mode Build Model (`D-03`, `B2`, `GDAL-01`)

- **Default build (`gdal-ext` feature OFF)**:
  - Zero C/C++ GDAL, PROJ, or GEOS dynamic library dependencies.
  - Exposes capability probing (`is_gdal_available() -> false`), `GdalRuntimeConfig`,
    JSON Schema 2020-12 store parameter descriptors, worker-process IPC wire types
    (`GdalWorkerRequest` / `GdalWorkerResponse`), and structured `GsError::UnsupportedOperation`
    diagnostics pointing operators to `--features gdal-ext`.
- **Extension build (`--features gdal-ext`)**:
  - Enables `ThreadLocalDatasetPool` (per-thread `!Send`/`!Sync` dataset affinity + Tokio
    blocking offload + `catch_unwind` panic isolation per `R9`/`R12`), `GdalCoverageReader`
    (`CoverageReader`), `OgrVectorStore` (`VectorStore`), `GdalDriverEnumerator`, and live
    `StoreFactory` registration (`gdal_raster`, `ogr_vector`).

```powershell
# Default build (zero external GDAL/PROJ/GEOS dynamic libraries)
cargo build -p gs-server

# Extension build enabling GDAL/OGR adapter architecture
cargo build -p gs-server --features gdal-ext
```

## Thread Safety & Process Isolation (`R9`, `R12`, `GDAL-04`, `GDAL-05`)

1. **Per-thread Dataset Affinity (`R9`)**: `GdalDataset` is intentionally `!Send + !Sync`.
   `ThreadLocalDatasetPool` opens and caches dataset handles exclusively in thread-local
   storage on Tokio's blocking thread pool with bounded LRU capacity (`max_datasets_per_thread`),
   idle TTL eviction (`dataset_idle_ttl_secs`), and cross-thread invalidation (`POOL-10`).
2. **Process Isolation (`R12`, `GDAL-05`)**:
   - `RuntimeMode::DesktopLocal` defaults to `GdalExecutionMode::InProcess` because `gs-server`
     already runs as an isolated sidecar child process supervised by the desktop shell.
   - `RuntimeMode::ServerHeadless` defaults to `GdalExecutionMode::WorkerProcess`, routing
     requests across framed JSON / NDJSON IPC (`GdalWorkerRequest` / `GdalWorkerResponse`) so a
     native driver fault or memory spike cannot crash the main HTTP/OGC server.

## Packaging Variants (`GDAL-08`)

- **Standard Windows/Linux binaries**: compiled without `gdal-ext`; zero external dynamic libraries.
- **Windows GDAL variant**: bundle GDAL 3.x DLLs + `GDAL_DATA` / `PROJ_LIB` alongside `gs-server`
  built with `--features gdal-ext`.
- **Linux container variant**: base on an OSGeo/Debian image with `libgdal` installed and run
  `gs-server` built with `--features gdal-ext` in `execution_mode = "worker_process"`.
