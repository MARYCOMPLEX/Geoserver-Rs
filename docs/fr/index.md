---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Serveur géospatial open source en pur Rust · Station SIG bimodale"
  tagline: "Zéro JVM · Zéro bibliothèque dynamique externe · 100 % hors ligne · Compatible OGC WMS / WFS / WMTS / WCS et OGC API modernes · Studio moderne thèmes clair et sombre intégré"
  image:
    src: /logo.svg
    alt: Logo GeoServer-RS
  actions:
    - theme: brand
      text: Démarrage rapide en 5 minutes
      link: /fr/guide/quick-start
    - theme: alt
      text: Galerie fonctionnelle (25 captures)
      link: /fr/features/overview
    - theme: alt
      text: Architecture et matrice de protocoles
      link: /fr/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Noyau géospatial haute performance en pur Rust
    details: Conçu de zéro avec Tokio + Axum, tiny-skia, cosmic-text, geo, i_overlay et proj4rs. Démarrage à froid en quelques millisecondes, sans surcharge mémoire JVM ni pauses GC ; un seul processus soutient le rendu cartographique et la diffusion d'entités en flux à haute concurrence.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: Double mode poste de travail + serveur en cluster
    details: Un même moteur alimente à la fois le poste de travail bureautique natif Tauri v2 (publication locale zéro copie, importation par glisser-déposer, moteur sidecar intégré) et le serveur autonome binaire unique / cluster Kubernetes à mise à l'échelle horizontale, avec synchronisation incrémentale en un clic vers la production.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100 % prêt pour les réseaux isolés hors ligne
    details: L'interface Studio, MapLibre GL, l'éditeur Monaco, les polices variables open source, le registre EPSG (dont CGCS2000), la bibliothèque de symboles de base et les fonds cartographiques de référence sont entièrement embarqués dans un binaire unique, certifié zéro lien externe par CI pour les environnements sensibles ou déconnectés.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Pile complète OGC classique et moderne
    details: Prise en charge intégrale de WMS 1.1.1/1.3.0, WFS 1.1/2.0 (incluant l'édition transactionnelle WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1, ainsi que les normes OGC API Features, Tiles, Maps, Styles, Coverages et Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Studio de styles bidirectionnel SLD et MapLibre
    details: Articulé autour d'une représentation intermédiaire unifiée StyleIR, il assure la conversion bidirectionnelle entre SLD 1.0 / SE 1.1 et MapLibre v8 JSON avec rapport de diagnostic règle par règle, assistant de classification graduée, aperçu serveur faisant autorité, mode rideau et restauration de versions en un clic.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Contrôle d'accès spatial natif et sécurité zéro confiance
    details: "RBAC natif, authentification JWT / clé API / OIDC et matrice de contrôle d'accès spatial en flux : filtrage CQL2 au niveau des lignes, liste blanche de champs attributaires et découpage par polygone de clôture spatiale, appliqués uniformément à tous les protocoles OGC avec journalisation d'audit complète."
---

<div class="gs-hero-showcase">
  <img src="/images/fr/01-dashboard-dark.webp" alt="Capture d'écran de l'accueil GeoServer-RS Studio en thème sombre" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">Moteur géospatial modulaire en pur Rust</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Déploiement binaire unique · 100 % hors ligne</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 Modules</div>
      <div class="gs-metric-label">Interface Studio moderne thèmes clair et sombre</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Double licence open source en salle blanche</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/fr/04-map-studio-dark.webp" alt="Capture d'écran de l'atelier cartographique interactif" />
      <div class="gs-shot-caption">Atelier cartographique interactif : superposition multi-couches, HUD d'échelle, interrogation temps réel et mode rideau</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/fr/06-style-studio-dark.webp" alt="Capture d'écran de l'atelier de styles cartographiques" />
      <div class="gs-shot-caption">Atelier de styles : éditeur Monaco, conversion bidirectionnelle SLD et MapLibre et aperçu temps réel</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/fr/02-dashboard-light.webp" alt="Capture d'écran de l'interface en thème clair" />
      <div class="gs-shot-caption">Thème clair WCAG AA : bascule fluide clair/sombre et polices variables open source hors ligne</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/fr/19-acl-studio.webp" alt="Capture d'écran de la matrice de contrôle d'accès spatial ACL" />
      <div class="gs-shot-caption">Contrôle d'accès spatial ACL : filtrage CQL2 par ligne, liste blanche d'attributs et simulateur de règles</div>
    </div>
  </div>
</div>
