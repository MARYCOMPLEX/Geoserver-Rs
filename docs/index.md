---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Pure-Rust Spatial Server and Dual-Mode GIS Workstation"
  tagline: "Zero JVM. Zero external shared libraries. 100% offline-ready. Full OGC WMS, WFS, WMTS, WCS, and OGC API coverage with an integrated light/dark Studio interface."
  image:
    src: /logo.svg
    alt: GeoServer-RS Logo
  actions:
    - theme: brand
      text: Quick Start
      link: /guide/quick-start
    - theme: alt
      text: Feature Tour (25 Screenshots)
      link: /features/overview
    - theme: alt
      text: Architecture and Protocol Matrix
      link: /reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Pure-Rust Spatial Engine
    details: Built from the ground up on Tokio, Axum, tiny-skia, cosmic-text, geo, i_overlay, and proj4rs. Starts in milliseconds without JVM heap overhead or GC pauses, handling concurrent map rendering and streaming feature delivery in a single process.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: Desktop Workstation and Cluster Server
    details: One core engine powers both the Tauri v2 native desktop workstation (zero-copy local registration, drag-and-drop import, supervised sidecar server) and the headless single-binary server or horizontally scaled Kubernetes cluster, with incremental local-to-remote sync.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: Air-Gapped and Offline-Ready
    details: The Studio UI, MapLibre GL JS, Monaco Editor, open-source variable fonts, embedded EPSG coordinate reference registry (including CGCS2000), default symbol library, and reference basemap are compiled into a single binary and verified by CI to make zero external network requests.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Classic OWS and Modern OGC APIs
    details: Implements WMS 1.1.1/1.3.0, WFS 1.1/2.0 (including WFS-T transactions), WMTS 1.0/XYZ/TMS/TileJSON, and WCS 2.0.1 alongside OGC API Features, Tiles, Maps, Styles, Coverages, and Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Bidirectional SLD and MapLibre Style Studio
    details: Centered on a unified StyleIR, enabling bidirectional conversion between SLD 1.0 / SE 1.1 and MapLibre v8 JSON with per-rule diagnostic reports, a visual classification wizard, authoritative server preview, swipe comparison, and version rollback.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Kernel-Level Spatial ACL and Zero-Trust Security
    details: Native RBAC, JWT / API Key / OIDC authentication, and a streaming spatial access control matrix supporting per-role row-level CQL2 predicates, attribute column allowlists, and polygon fence clipping across every OGC endpoint with full audit logging.
---

<div class="gs-hero-showcase">
  <img src="/images/en/01-dashboard-dark.webp" alt="GeoServer-RS Studio home dashboard in Obsidian Dark theme" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">Modular pure-Rust spatial engine</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Single-binary, 100% offline deployment</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 Modules</div>
      <div class="gs-metric-label">Light and dark Studio workspace</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Clean-room dual open-source license</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/en/04-map-studio-dark.webp" alt="Interactive Map Studio showing multi-layer overlay and GIS HUD" />
      <div class="gs-shot-caption">Map Studio: multi-layer stacking, scale HUD, feature inspection, and swipe comparison</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/en/06-style-studio-dark.webp" alt="Style Studio showing Monaco Editor and live server rendering preview" />
      <div class="gs-shot-caption">Style Studio: offline Monaco Editor, SLD and MapLibre conversion, and live server preview</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/en/02-dashboard-light.webp" alt="GeoServer-RS Studio home dashboard in WCAG AA Daylight light theme" />
      <div class="gs-shot-caption">WCAG AA Daylight theme: instant light/dark switching with bundled open-source variable fonts</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/en/19-acl-studio.webp" alt="Spatial ACL matrix and rule evaluation simulator" />
      <div class="gs-shot-caption">Spatial ACL: row-level CQL2 filters, column allowlists, polygon clipping, and rule simulator</div>
    </div>
  </div>
</div>
