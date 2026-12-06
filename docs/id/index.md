---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Server Geospasial Rust Murni dan Stasiun Kerja GIS Mode Ganda"
  tagline: "Tanpa JVM. Tanpa pustaka dinamis eksternal. 100% siap luring (offline). Mendukung OGC WMS, WFS, WMTS, WCS, serta OGC API modern dengan antarmuka Studio bertema terang dan gelap terintegrasi."
  image:
    src: /logo.svg
    alt: Logo GeoServer-RS
  actions:
    - theme: brand
      text: Mulai Cepat 5 Menit
      link: /id/guide/quick-start
    - theme: alt
      text: Panduan Visual Fitur Lengkap (25 Tangkapan Layar)
      link: /id/features/overview
    - theme: alt
      text: Arsitektur Sistem dan Matriks Protokol
      link: /id/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Mesin Spasial Rust Murni Berperforma Tinggi
    details: Dibangun dari nol menggunakan Tokio, Axum, tiny-skia, cosmic-text, geo, i_overlay, dan proj4rs. Mulai dingin dalam hitungan milidetik tanpa pembengkakan memori JVM maupun jeda GC, mampu menangani rendering peta konkuren tinggi dan distribusi aliran fitur dalam satu proses tunggal.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: Mode Ganda Stasiun Kerja Desktop dan Server Klaster
    details: Satu mesin inti menggerakkan stasiun kerja desktop asli Tauri v2 (registrasi lokal tanpa salin, impor seret-dan-lepas, mesin sidecar terkelola) serta server biner tunggal headless maupun klaster Kubernetes berskala horizontal, lengkap dengan sinkronisasi inkremental satu klik dari lokal ke klaster produksi jarak jauh.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100% Siap Luring dan Intranet Terisolasi
    details: Antarmuka Studio, MapLibre GL JS, Monaco Editor, font variabel sumber terbuka, registri sistem koordinat EPSG (termasuk CGCS2000), pustaka simbol dasar, dan peta dasar referensi seluruhnya dikemas dalam satu biner tunggal serta lolos audit nol tautan eksternal pada CI, siap pakai untuk lingkungan pemerintahan dan jaringan terisolasi.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Tumpukan Protokol OGC Klasik dan Modern Lengkap
    details: Mencakup secara menyeluruh WMS 1.1.1/1.3.0, WFS 1.1/2.0 (termasuk penyuntingan transaksional WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, dan WCS 2.0.1, bersama OGC API Features, Tiles, Maps, Styles, Coverages, serta Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Studio Gaya Dua Arah SLD dan MapLibre
    details: Berpusat pada StyleIR terpadu untuk konversi dua arah antara SLD 1.0 / SE 1.1 dan MapLibre v8 JSON beserta laporan diagnostik per aturan; dilengkapi panduan klasifikasi warna visual, pratinjau rendering otoritatif sisi server secara langsung, perbandingan geser, dan pemulihan versi gaya satu klik.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Kontrol Akses Spasial Tingkat Kernel dan Keamanan Zero-Trust
    details: Dilengkapi RBAC bawaan, autentikasi JWT / API Key / OIDC, dan matriks kontrol akses spasial berbasis aliran yang mendukung filter CQL2 tingkat baris, daftar izin kolom atribut, serta pemotongan pagar poligon per peran, berlaku seragam di seluruh protokol OGC dengan jejak audit menyeluruh.
---

<div class="gs-hero-showcase">
  <img src="/images/id/01-dashboard-dark.webp" alt="Tangkapan layar dasbor beranda GeoServer-RS Studio dalam mode gelap" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">Mesin spasial modular Rust murni</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Penerapan biner tunggal, 100% luring</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 Modul</div>
      <div class="gs-metric-label">Antarmuka Studio modern tema terang dan gelap</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Lisensi ganda sumber terbuka ruang bersih ramah komersial</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/id/04-map-studio-dark.webp" alt="Tangkapan layar Studio Peta interaktif" />
      <div class="gs-shot-caption">Studio Peta: penumpukan multi-lapisan peta, HUD skala, inspeksi fitur langsung, dan perbandingan geser</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/id/06-style-studio-dark.webp" alt="Tangkapan layar Studio Gaya kartografi" />
      <div class="gs-shot-caption">Studio Gaya: Monaco Editor luring, konversi dua arah SLD dan MapLibre, serta pratinjau langsung sisi server</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/id/02-dashboard-light.webp" alt="Tangkapan layar mode terang siang hari WCAG AA" />
      <div class="gs-shot-caption">Tema Terang WCAG AA: peralihan tema terang/gelap instan dengan font variabel sumber terbuka luring</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/id/19-acl-studio.webp" alt="Tangkapan layar matriks kontrol akses spasial ACL" />
      <div class="gs-shot-caption">Kontrol Akses Spasial (ACL): filter CQL2 tingkat baris, daftar izin kolom, dan simulator aturan</div>
    </div>
  </div>
</div>
