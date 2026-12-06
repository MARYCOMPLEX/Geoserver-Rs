---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Server Geospaziale Open Source in Rust Puro · Workstation GIS a Doppia Modalità"
  tagline: "Zero JVM · Zero librerie dinamiche esterne · 100% operativo offline · Compatibile con OGC WMS / WFS / WMTS / WCS e OGC API moderne · Studio integrato con doppio tema chiaro/scuro"
  image:
    src: /logo.svg
    alt: Logo GeoServer-RS
  actions:
    - theme: brand
      text: Guida rapida in 5 minuti
      link: /it/guide/quick-start
    - theme: alt
      text: Panoramica delle funzionalità (25 schermate)
      link: /it/features/overview
    - theme: alt
      text: Architettura e matrice dei protocolli
      link: /it/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Motore Geospaziale ad Alte Prestazioni in Rust Puro
    details: Progettato da zero su Tokio + Axum, tiny-skia, cosmic-text, geo, i_overlay e proj4rs. Avvio a freddo in pochi millisecondi, senza sovraccarico di memoria JVM né pause del garbage collector, capace di gestire in un singolo processo rendering cartografico ad alta concorrenza e distribuzione in streaming di elementi vettoriali.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: Workstation Desktop e Server Cluster a Doppia Modalità
    details: Un unico motore alimenta sia la workstation desktop nativa Tauri v2 (pubblicazione locale zero-copy, importazione drag-and-drop, motore sidecar integrato) sia il server headless a singolo binario o il cluster Kubernetes a scalabilità orizzontale, con sincronizzazione incrementale in un clic verso il cluster di produzione remoto.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: Pronto al 100% per Reti Isolate e Ambienti Offline
    details: Studio web, MapLibre GL, editor Monaco, font variabili open source offline, registro EPSG incorporato (incluso CGCS2000), libreria di simboli predefinita e mappa di base di riferimento sono integrati in un unico binario verificato in CI a zero richieste esterne, ideale per reti governative, aziendali e air-gapped.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Stack Completo di Protocolli OGC Classici e Moderni
    details: Copertura completa di WMS 1.1.1/1.3.0, WFS 1.1/2.0 (inclusa modifica transazionale WFS-T), WMTS 1.0/XYZ/TMS/TileJSON e WCS 2.0.1, affiancati dalle moderne specifiche OGC API Features, Tiles, Maps, Styles, Coverages e Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Studio degli Stili Bidirezionale SLD e MapLibre
    details: Basato sul nucleo unificato StyleIR, supporta la conversione bidirezionale tra SLD 1.0 / SE 1.1 e MapLibre v8 JSON con report diagnostico puntuale per regola, procedura guidata di classificazione cromatica, anteprima autorevole lato server in tempo reale, confronto a tendina e ripristino immediato delle versioni.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Controllo di Accesso Spaziale nel Kernel e Sicurezza Zero-Trust
    details: RBAC nativo, autenticazione JWT / API Key / OIDC e matrice di controllo di accesso spaziale in streaming, con filtri CQL2 a livello di riga, allowlist degli attributi e ritaglio tramite recinzioni spaziali poligonali per singolo ruolo, applicati uniformemente a tutti i protocolli OGC con audit completo.
---

<div class="gs-hero-showcase">
  <img src="/images/it/01-dashboard-dark.webp" alt="Schermata reale della Dashboard iniziale di GeoServer-RS Studio in modalità scura" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">Motore geospaziale modulare in Rust puro</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Distribuzione a singolo file · 100% offline</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 Moduli</div>
      <div class="gs-metric-label">Interfaccia Studio moderna con doppio tema</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Doppia licenza open source clean-room</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/it/04-map-studio-dark.webp" alt="Schermata reale dello Studio Cartografico interattivo" />
      <div class="gs-shot-caption">Studio Cartografico: sovrapposizione multi-layer, HUD di scala, ispezione in tempo reale e confronto a tendina</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/it/06-style-studio-dark.webp" alt="Schermata reale dello Studio degli Stili" />
      <div class="gs-shot-caption">Studio degli Stili: editor Monaco offline, conversione bidirezionale SLD / MapLibre e anteprima in tempo reale</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/it/02-dashboard-light.webp" alt="Schermata reale della modalità chiara diurna" />
      <div class="gs-shot-caption">Tema chiaro WCAG AA: passaggio immediato tra tema chiaro e scuro con font variabili open source offline</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/it/19-acl-studio.webp" alt="Schermata reale della matrice di controllo di accesso spaziale ACL" />
      <div class="gs-shot-caption">Controllo di accesso spaziale ACL: filtri CQL2 a livello di riga, allowlist degli attributi e simulatore di regole</div>
    </div>
  </div>
</div>
