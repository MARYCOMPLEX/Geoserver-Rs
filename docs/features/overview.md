# Feature Overview

This section documents all 22 core modules of **GeoServer-RS Studio** across **25 live screenshots captured against a running pure-Rust `gs-server` instance** in both dark and light themes. Every workspace, store, 24 vector/raster layers, 4 composite layer groups, 27 SLD styles, and 13 Spatial ACL rules shown in these screenshots are served directly by `gs-server` with zero mock data and zero external CDN requests.

---

## Module Navigation Map

| Category | Views | Core Capabilities | Documentation |
| :--- | :--- | :--- | :--- |
| **Workbench** | Home Dashboard, Data Import | Three-step onboarding workflow, zero-copy drag-and-drop registration, one-click OGC endpoint copy, light/dark themes | [Dashboard & Import](/features/dashboard-and-import) |
| **Mapping & Styling** | Map Studio, Style Studio | Multi-layer overlay, swipe comparison, pixel-level feature inspection, bidirectional SLD/MapLibre conversion, visual classification wizard | [Map Studio](/features/map-studio) · [Style Studio](/features/style-studio) |
| **Spatial Catalog** | Workspaces, Stores, Layers, Layer Groups, Icons & Fonts | Unified vector/raster/tile store management, automatic CRS detection, bounds calculation, composite layer groups, offline fonts and sprites | [Catalog Management](/features/catalog-management) |
| **Caching & Operations** | Tile Cache, Background Tasks | L1/L2 multi-tier cache, 3×3 metatile rendering, GridSet management, Seed/Truncate jobs with live SSE progress logs | [Tile Cache & Tasks](/features/tile-cache-and-tasks) |
| **Sync & Migration** | Cluster Sync, Legacy Migration, Config Snapshots | Local-to-remote Diff/Apply incremental sync, Java `data_dir` automated migration, GitOps YAML snapshots | [Cluster Sync & Snapshots](/features/cluster-sync-and-snapshots) |
| **Protocol Testing** | OGC Demo Builder | Interactive request builder for WMS, WFS, WCS, WMTS, and OGC APIs with inline map rendering and GeoJSON/XML inspection | [OGC Protocols](/features/ogc-protocols) |
| **Security & Governance** | Spatial ACL, Security Center | RBAC users/roles/API keys, polygon fence clipping, row-level CQL2 filters, ACL rule simulator, audit log export | [Security & Spatial ACL](/features/security-and-acl) |
| **Observability & Settings** | Services, Settings, Observability, About, Sign In | Per-protocol toggles and quotas, Prometheus metrics, runtime log-level tuning, dual-mode authentication | [Observability & Settings](/features/observability-and-settings) |

---

## Dual-Theme Design System

GeoServer-RS Studio ships with two complete design token palettes—**Obsidian Dark (`#080C12`)** and **WCAG AA Daylight (`#F3F5F8`)**—paired with bundled open-source variable typography (`Inter Variable`, `Noto Sans SC Variable`, and `JetBrains Mono Variable`). Themes toggle instantaneously from the top navigation bar without page reload:

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/en/01-dashboard-dark.webp" alt="GeoServer-RS Studio home dashboard in Obsidian Dark theme" />
    <div class="gs-shot-caption">Obsidian Dark theme for extended low-glare cartography sessions</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/en/02-dashboard-light.webp" alt="GeoServer-RS Studio home dashboard in WCAG AA Daylight theme" />
    <div class="gs-shot-caption">WCAG AA Daylight theme for high-legibility bright office environments</div>
  </div>
</div>

---

## Global Navigation Controls

- **Command Palette (`Ctrl + K` / `Cmd + K`)**: Open fuzzy search from any view to jump directly to layers, styles, workspaces, or administration pages.
- **Instance Switcher**: On desktop, switch seamlessly in the top bar between the **embedded local engine** and any number of **remote staging or production `gs-server` instances**.
- **Live Status Bar**: Permanently displays engine connectivity, current catalog revision (`rev`), active map CRS, cursor coordinates, zoom level, and a toggleable **live diagnostic console**.
