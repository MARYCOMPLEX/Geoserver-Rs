# Tile Cache and Background Tasks

GeoServer-RS includes an integrated pure-Rust tile caching engine (**`gs-tilecache`**), providing high-throughput tile acceleration and asynchronous job execution without deploying an external GeoWebCache or Redis service.

---

## 1. Tile Cache Management (`/tile-cache`)

![Tile Cache management view showing hit statistics, GridSets, and per-layer cache policies](/images/en/13-tile-cache.webp)

### Key Capabilities

- **Two-tier L1 + L2 caching architecture**:
  - **L1 in-memory hot cache**: Powered by `moka` (concurrent LRU/TinyLFU) for sub-millisecond responses on frequently accessed tiles.
  - **L2 persistent storage**: Supports local filesystem directories, MBTiles archives, and S3/MinIO-compatible object storage via `object_store`.
- **3×3 Metatile rendering with Singleflight coalescing**:
  - Cache misses render a 3×3 metatile before slicing individual tiles, preventing clipped labels across tile boundaries while coalescing concurrent identical requests to eliminate thundering-herd CPU spikes.
- **Built-in GridSets**:
  - Includes `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`), and `CGCS2000` (`EPSG:4490`) out of the box, with support for custom GridSet definitions.
- **Per-layer policies and automated invalidation**:
  - Configure cached formats (PNG, JPEG, WebP, MVT vector tiles), zoom ranges, and parameter filters per layer, and trigger **Seed** (pre-warming) or **Truncate** (bounded or full eviction) operations directly from the UI.
  - **WFS-T** feature inserts, updates, and deletes automatically invalidate affected tile bounds upon transaction commit.

---

## 2. Background Tasks Center (`/tasks`)

![Background Tasks view displaying active and completed seed, truncate, import, and migration jobs](/images/en/14-tasks.webp)

- **Unified asynchronous job tracking**: Displays all tile seeding, tile truncation, bulk import, legacy migration, and snapshot restore tasks in a single queue.
- **Real-time SSE progress and cooperative cancellation**: Streams completion percentage, processed tile counts, elapsed duration, and structured logs over Server-Sent Events (SSE). Running jobs can be cleanly aborted at any time via `CancellationToken` without leaking worker resources.
