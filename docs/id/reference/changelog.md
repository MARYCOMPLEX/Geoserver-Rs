# Catatan Rilis

Halaman ini mendokumentasikan penambahan fitur utama, peningkatan arsitektur, serta pembaruan keamanan pada setiap rilis resmi GeoServer-RS sesuai standar [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

---

## `v0.1.0` — 2026-12-06 (Rilis Pratinjau Publik Sumber Terbuka Pertama)

### Mesin Geospasial Inti (`gs-server` dan 16 Crate)
- **Kernel Spasial Rust Murni**: Menuntaskan implementasi penuh tumpukan ruang kerja (`gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api`, `gs-migrator`) tanpa JVM dan tanpa dependensi pustaka dinamis eksternal secara bawaan.
- **Tumpukan Protokol OGC Lengkap**: Mendukung WMS 1.1.1/1.3.0, WFS 1.1/2.0 (termasuk penyuntingan transaksional WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1, serta OGC API modern (Features, Tiles, Maps, Styles, Coverages, dan Processes).
- **Cache Ubin Bawaan dan Katalog Tanpa Kunci**: Menghadirkan `gs-tilecache` (cache memori L1 `moka`, penyimpanan L2 disk/MBTiles/S3, penggabungan singleflight Metatile 3x3, dan pembatalan cache otomatis WFS-T) serta pembacaan katalog tanpa kunci berbasis `ArcSwap<CatalogSnapshot>`.
- **Keamanan dan Kontrol Akses Spasial (Spatial ACL)**: Mengimplementasikan hash kata sandi Argon2id, rantai autentikasi JWT / API Key / Basic / OIDC, kontrol akses spasial berbasis aliran (filter CQL2 tingkat baris + daftar izin kolom + pemotongan poligon `i_overlay`), dan log audit menyeluruh.
- **Verifikasi Migrasi Versi Lama**: Teruji menyeluruh terhadap dataset referensi `data/release` GeoServer Java mencakup ruang kerja, sumber data vektor/raster, grup lapisan, gaya SLD, serta fidelitas rendering OGC.

### Stasiun Kerja Desktop Mode Ganda dan Antarmuka Studio 2.0 (`gs-desktop` & `ui/`)
- **Cangkang Desktop Asli Tauri v2**: Mengawasi subproses independen `gs-server --child` dengan jabat tangan token sesi aman via `stdin`, registrasi berkas lokal tanpa salin, integrasi baki sistem, pemulihan fokus jendela instans tunggal, dan berbagi LAN terautentikasi.
- **Antarmuka Studio 2.0 Modern**: Merancang 22 tampilan modul inti dengan tema ganda **Obsidian Dark** dan **WCAG AA Daylight**, dasbor panduan 3 langkah, bilah navigasi samping terkelompok selebar 236 px, palet perintah global (`Ctrl + K`), serta laci diagnostik waktu nyata.
- **Font Variabel Sumber Terbuka 100% Luring**: Mengemas secara lokal `Inter Variable` (mendukung `opsz` ukuran optik), `Noto Sans SC Variable`, dan `JetBrains Mono Variable` (seluruhnya berlisensi SIL OFL 1.1) yang lolos audit nol tautan eksternal pada CI.
- **Penanganan Galat Tahan Gangguan**: Menyaring respons mentah HTML non-JSON dari gateway serta melakukan deduplikasi notifikasi Toast berdasarkan kelas galat guna mencegah badai notifikasi saat backend luring atau dimulai ulang.

### Dokumentasi dan Infrastruktur Sumber Terbuka
- Menambahkan situs dokumentasi statis resmi berbasis **VitePress** (`docs/`) beserta alur kerja penerapan otomatis **GitHub Pages** (`.github/workflows/docs.yml`), lengkap dengan 25 tangkapan layar asli dan dokumentasi teknis multibahasa.
