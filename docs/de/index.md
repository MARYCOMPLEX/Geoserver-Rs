---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Open-Source-Geodatenserver in reinem Rust · Dual-Mode-GIS-Workstation"
  tagline: "Ohne JVM · Ohne externe dynamische Bibliotheken · 100 % offlinefähig · Kompatibel mit OGC WMS / WFS / WMTS / WCS und modernen OGC APIs · Integriertes Studio im Hell- und Dunkelmodus"
  image:
    src: /logo.svg
    alt: GeoServer-RS Logo
  actions:
    - theme: brand
      text: Schnellstart in 5 Minuten
      link: /de/guide/quick-start
    - theme: alt
      text: Funktionsübersicht mit Live-Screenshots (25 Abbildungen)
      link: /de/features/overview
    - theme: alt
      text: Systemarchitektur & Protokollmatrix
      link: /de/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Hochleistungs-Geodatenkern in reinem Rust
    details: Vollständig neu aufgebaut auf Tokio + Axum, tiny-skia, cosmic-text, geo, i_overlay und proj4rs. Kaltstart im Millisekundenbereich, ohne JVM-Speicherüberhang oder GC-Pausen – ein einzelner Prozess bewältigt hochparalleles Kartenrendering und das Streaming von Geodaten.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: "Dual-Mode: Desktop-Workstation & Cluster-Server"
    details: Eine einzige Engine betreibt sowohl die native Tauri-v2-Desktop-Workstation (lokale Zero-Copy-Veröffentlichung, Drag-and-Drop-Import, eingebettete Sidecar-Engine) als auch den Headless-Einzelbinär-Server bzw. horizontal skalierbare Kubernetes-Cluster – inklusive inkrementeller Ein-Klick-Synchronisierung vom lokalen Entwurf in die Produktion.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100 % einsatzbereit für Offline- und Intranet-Umgebungen
    details: Frontend-Studio, MapLibre GL, Monaco-Editor, variable Open-Source-Offline-Schriften, die EPSG-Koordinatenreferenzsystem-Datenbank (einschließlich CGCS2000), Basissymbolbibliotheken und Referenzgrundkarten sind vollständig in der einzelnen Binärdatei eingebettet – per CI-Audit auf null externe Links geprüft, sofort nutzbar in abgeschotteten Behörden- und Unternehmensnetzen.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Vollständiger klassischer und moderner OGC-Protokollstack
    details: Umfassende Unterstützung für WMS 1.1.1/1.3.0, WFS 1.1/2.0 (einschließlich transaktionalem WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 sowie die modernen Standards OGC API Features, Tiles, Maps, Styles, Coverages und Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Bidirektionales SLD- und MapLibre-Stil-Studio
    details: Auf Basis einer einheitlichen StyleIR unterstützt das Studio die bidirektionale Konvertierung zwischen SLD 1.0 / SE 1.1 und MapLibre v8 JSON inklusive detailliertem Diagnosebericht. Integriert sind ein Assistent für abgestufte Klassifikation, autoritative Echtzeit-Servervorschau, Wischvergleich und Ein-Klick-Rollback von Stilversionen.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Räumliche Zugriffskontrolle (Spatial ACL) im Kern & Zero-Trust
    details: Nativ integrierte RBAC-Verwaltung, Authentifizierung über JWT / API Key / OIDC sowie eine streambasierte räumliche Berechtigungsmatrix. Ermöglicht rollenbasierte Zeilenfilterung via CQL2, Attributfeld-Positivlisten und polygonale Geofence-Beschneidung einheitlich über alle OGC-Protokolle hinweg mit lückenlosem Audit-Trail.
---

<div class="gs-hero-showcase">
  <img src="/images/de/01-dashboard-dark.webp" alt="Live-Screenshot der GeoServer-RS Studio-Startseite im Dunkelmodus" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">Modulare Geodaten-Engine in reinem Rust</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Einzelbinär-Deployment · 100 % offline</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 Funktionsmodule</div>
      <div class="gs-metric-label">Modernes Studio-UI im Hell- &amp; Dunkelmodus</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Wirtschaftsfreundliche Clean-Room-Doppellizenz</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/de/04-map-studio-dark.webp" alt="Live-Screenshot des interaktiven Karten-Studios" />
      <div class="gs-shot-caption">Interaktives Karten-Studio: Multi-Layer-Überlagerung, Maßstabs-HUD, Live-Abfrage und Wischvergleich</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/de/06-style-studio-dark.webp" alt="Live-Screenshot des Stil-Studios" />
      <div class="gs-shot-caption">Stil-Studio: Monaco-Editor, bidirektionale SLD/MapLibre-Konvertierung und Echtzeit-Vorschau</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/de/02-dashboard-light.webp" alt="Live-Screenshot des hellen Tagesmodus" />
      <div class="gs-shot-caption">Helles WCAG-AA-Theme: Nahtloser Wechsel zwischen Hell- und Dunkelmodus mit variablen Offline-Schriften</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/de/19-acl-studio.webp" alt="Live-Screenshot der räumlichen ACL-Berechtigungsmatrix" />
      <div class="gs-shot-caption">Räumliche Zugriffskontrolle (ACL): CQL2-Zeilenfilterung, Feld-Positivlisten und Regelsimulator</div>
    </div>
  </div>
</div>
