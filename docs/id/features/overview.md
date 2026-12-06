# Ringkasan Demonstrasi Visual Fitur Lengkap

Bagian ini menampilkan seluruh 22 modul fungsional inti GeoServer-RS Studio melalui **25 tangkapan layar resolusi tinggi yang diambil langsung dari mesin geospasial Rust murni `gs-server`** (mencakup tema gelap dan terang). Seluruh ruang kerja, sumber data, 24 lapisan peta vektor dan raster, 4 grup lapisan komposit, 27 gaya SLD, serta 13 aturan kontrol akses spasial (ACL) yang terlihat berasal dari instans `gs-server` yang berjalan secara nyata, dengan **nol data simulasi dan nol permintaan CDN eksternal**.

---

## Peta Navigasi Modul

| Kategori | Halaman Utama | Sorotan Kapabilitas Inti | Panduan Rinci |
| :--- | :--- | :--- | :--- |
| **Ruang Kerja Utama** | Dasbor Beranda, Impor Data | Panduan mulai cepat 3 langkah, registrasi seret-dan-lepas tanpa salin, salin alamat OGC satu klik, tema terang dan gelap | [Lihat Rincian](/id/features/dashboard-and-import) |
| **Pemetaan dan Gaya** | Studio Peta, Studio Gaya | Penumpukan multi-lapisan peta waktu nyata, perbandingan geser, inspeksi fitur tingkat piksel, konversi dua arah SLD dan MapLibre, panduan klasifikasi warna | [Studio Peta](/id/features/map-studio) · [Studio Gaya](/id/features/style-studio) |
| **Katalog Spasial** | Ruang Kerja, Sumber Data, Lapisan Peta, Grup Lapisan, Ikon dan Font | Pengelolaan terpadu sumber vektor/raster/ubin, deteksi CRS otomatis, kalkulasi batas spasial, grup lapisan komposit, simbol dan font luring | [Lihat Rincian](/id/features/catalog-management) |
| **Cache Ubin dan Operasi** | Cache Ubin, Tugas Latar Belakang | Cache multi-tingkat L1/L2, Metatile 3x3, pengelolaan GridSet, pra-generasi (Seed) dan pembersihan (Truncate) cache beserta log progres waktu nyata | [Lihat Rincian](/id/features/tile-cache-and-tasks) |
| **Sinkronisasi dan Migrasi** | Sinkronisasi Klaster, Migrasi Versi Lama, Cuplikan Konfigurasi | Sinkronisasi inkremental Diff/Apply dari desktop lokal ke klaster jarak jauh, migrasi satu klik `data_dir` Java, cuplikan YAML GitOps | [Lihat Rincian](/id/features/cluster-sync-and-snapshots) |
| **Uji Protokol** | Konsol Uji Protokol OGC | Pembuat permintaan interaktif WMS / WFS / WCS / WMTS / OGC API dengan pratinjau rendering langsung serta respons GeoJSON/XML | [Lihat Rincian](/id/features/ogc-protocols) |
| **Tata Kelola Keamanan** | Kontrol Akses Spasial (ACL), Pusat Keamanan | Pengguna/peran/API Key RBAC, pemotongan pagar poligon dan filter CQL2 tingkat baris, simulator aturan, log audit | [Lihat Rincian](/id/features/security-and-acl) |
| **Pemantauan dan Pengaturan** | Layanan OGC, Pengaturan Sistem, Pemantauan dan Diagnostik, Tentang, Masuk | Pembatasan laju dan pengaktifan per protokol, metrik Prometheus, penyesuaian level log dinamis tanpa henti, autentikasi masuk mode ganda | [Lihat Rincian](/id/features/observability-and-settings) |

---

## Desain Tema Terang dan Gelap

GeoServer-RS Studio menyertakan dua sistem token desain lengkap, yaitu **Obsidian Dark (`#080C12`)** dan **WCAG AA Daylight (`#F3F5F8`)**, dikemas bersama font variabel sumber terbuka luring (`Inter Variable`, `Noto Sans SC Variable`, dan `JetBrains Mono Variable`), dengan peralihan tema satu klik tanpa kedipan pada bilah navigasi atas:

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/id/01-dashboard-dark.webp" alt="Dasbor beranda dalam mode gelap" />
    <div class="gs-shot-caption">Tema Obsidian Dark (nyaman untuk sesi kartografi jangka panjang)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/id/02-dashboard-light.webp" alt="Dasbor beranda dalam mode terang" />
    <div class="gs-shot-caption">Tema WCAG AA Daylight (keterbacaan tinggi di ruang kerja terang)</div>
  </div>
</div>

---

## Pintasan Interaksi Global

- **Palet Perintah Global (`Ctrl + K` / `Cmd + K`)**: Tekan pintasan ini di halaman mana saja untuk pencarian kabur (*fuzzy search*) terhadap seluruh lapisan peta, gaya, ruang kerja, serta halaman fungsional dan langsung berpindah ke tampilan tujuan.
- **Pemilih Instans Bilah Atas**: Pada mode desktop, Anda dapat berpindah seketika antara **mesin lokal terintegrasi** dan beberapa **instans `gs-server` pengujian/produksi jarak jauh**.
- **Bilah Status Waktu Nyata di Bawah**: Selalu menampilkan status koneksi mesin, nomor revisi katalog (`rev`), sistem koordinat/lintang-bujur/tingkat zoom peta saat ini, serta **Konsol Diagnostik Waktu Nyata** yang dapat dibuka dengan satu klik.
