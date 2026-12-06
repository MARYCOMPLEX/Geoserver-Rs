# Pengantar dan Keunggulan Utama

**GeoServer-RS** adalah server geospasial sumber terbuka generasi baru sekaligus stasiun kerja GIS desktop mode ganda yang dibangun dari awal menggunakan **bahasa pemrograman Rust murni melalui implementasi ruang bersih (clean-room)**. Dirancang untuk klaster cloud-native modern serta intranet pemerintahan dan perusahaan yang terisolasi dari internet, GeoServer-RS mengimplementasikan protokol layanan geospasial OGC klasik maupun spesifikasi OGC API modern secara komprehensif, dilengkapi antarmuka visual **GeoServer-RS Studio** yang modern, responsif, dan mendukung tema terang serta gelap.

> [!NOTE] Pernyataan Ruang Bersih dan Lisensi Sumber Terbuka
> GeoServer-RS ditulis secara independen mengikuti spesifikasi standar publik OGC dengan metodologi ruang bersih (*clean-room*), dan **tidak memiliki afiliasi, turunan, maupun penggunaan ulang kode** dengan proyek resmi OSGeo Java GeoServer (GPL-2.0). Proyek ini dirilis dengan lisensi ganda ramah komersial **Apache-2.0 OR MIT**. Rincian kepatuhan dapat dilihat di [Kebijakan Pengembangan Ruang Bersih](/CLEAN_ROOM_POLICY).

---

## Mengapa Memilih GeoServer-RS?

Server GIS berbasis Java tradisional kerap menghadapi kendala jangka panjang terkait konsumsi sumber daya, waktu mulai dingin (*cold start*), kompleksitas penerapan luring, konsistensi konfigurasi antar-node klaster, serta pengalaman interaksi desktop. GeoServer-RS merancang ulang fondasi arsitekturnya secara menyeluruh untuk menyelesaikan tantangan rekayasa tersebut:

| Dimensi Perbandingan | Server GIS Java Tradisional | GeoServer-RS (Rust Murni) |
| :--- | :--- | :--- |
| **Runtime dan Dependensi** | Memerlukan JDK, Tomcat, JAI, serta pustaka dinamis eksternal | **Kompilasi statis biner tunggal**; secara bawaan tanpa JVM dan tanpa pustaka dinamis GDAL/PROJ eksternal (ekstensi `gdal-ext` bersifat opsional) |
| **Kecepatan Mulai dan Memori** | Mulai dingin 10–30 detik; memori heap siaga 1–2 GB | **Mulai dingin dalam milidetik**; memori siaga hanya puluhan MB tanpa jeda pengumpulan sampah (GC) |
| **Penerapan Intranet Luring** | Sering memerlukan plugin tambahan serta tautan eksternal untuk font dan aset frontend | **100% dikemas luring** (antarmuka Studio, MapLibre, Monaco, font sumber terbuka, sistem koordinat EPSG, dan peta dasar), diverifikasi otomatis di CI dengan 0 URL eksternal |
| **Bentuk Produk** | Hanya konsol manajemen berbasis web | **Mode ganda Stasiun Kerja Desktop asli (`gs-desktop`) + Server Headless (`gs-server`)**; penataan gaya lokal dapat langsung disinkronkan ke klaster produksi |
| **Katalog dan Konkurensi** | Berkas XML tersebar di disk dengan penguncian konfigurasi global | **SQLite WAL / PostgreSQL** + pembacaan cuplikan atomik tanpa kunci `ArcSwap<CatalogSnapshot>`, mendukung sinkronisasi klaster waktu nyata via `LISTEN/NOTIFY` |
| **Pengalaman Rekayasa Gaya** | Penyuntingan SLD lewat formulir teks polos tradisional | Inti `StyleIR` terpadu dengan **panduan klasifikasi warna visual, konversi dua arah SLD dan MapLibre, laporan diagnostik, pratinjau otoritatif, dan pemulihan versi** |
| **Tata Kelola Keamanan Spasial** | Memerlukan pemasangan plugin GeoFence terpisah | **Kontrol Akses Spasial (Spatial ACL) bawaan tingkat kernel** dengan filter CQL2 tingkat baris, daftar izin kolom, dan pemotongan pagar poligon seragam di seluruh WMS/WFS/WMTS/WCS/OGC API |
| **Lisensi Sumber Terbuka** | GPL-2.0 (bersifat copyleft ketat) | **Lisensi ganda Apache-2.0 / MIT** (ramah integrasi komersial dan pengembangan lanjutan) |

---

## Ringkasan Tumpukan Teknologi Inti

- **Layanan Asinkron dan Bidang Kontrol**: `tokio`, `axum`, `tower`, `rustls` (pemuatan ulang sertifikat HTTPS tanpa henti), OpenAPI 3.1 beserta dokumentasi antarmuka Scalar luring.
- **Mesin Spasial Rust Murni**: `geo`, `i_overlay` (pemotongan poligon dan operasi boolean berkinerja tinggi), `rstar` (indeks spasial R-Tree serta penghindaran tabrakan label), dan `proj4rs` (transformasi proyeksi tertanam EPSG / CGCS2000).
- **Rendering Vektor dan Raster**: `tiny-skia` (rendering vektor anti-aliasing), `cosmic-text` (tata letak huruf multibahasa dan pelabelan sepanjang garis), serta pembaca asli untuk GeoTIFF/COG, Shapefile, GeoPackage, FlatGeobuf, GeoParquet, PostGIS, PMTiles, dan MBTiles.
- **Mesin Cache Ubin Bawaan (`gs-tilecache`)**: Penggabungan Metatile 3x3 dan perlindungan *Singleflight* anti-lonjakan, cache memori L1 berbasis `moka` serta cache L2 berbasis disk lokal / MBTiles / S3 (`object_store`), dan pembatalan cache otomatis setelah penulisan WFS-T.
- **Cangkang Desktop dan Frontend Studio**: Cangkang desktop asli Tauri v2 (mengawasi subproses `gs-server` independen) + React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Editor + font variabel sumber terbuka luring (`Inter Variable`, `Noto Sans SC Variable`, dan `JetBrains Mono Variable`).

---

## Bacaan Berikutnya

- Ingin menjalankan layanan dan menerbitkan lapisan peta pertama dalam 5 menit? Baca [Mulai Cepat 5 Menit](/id/guide/quick-start).
- Ingin melihat seluruh 22 modul inti melalui tangkapan layar asli? Buka [Panduan Visual Fitur Lengkap](/id/features/overview).
- Ingin memahami pemilihan dan kolaborasi antara mode desktop dan server? Pelajari [Arsitektur Mode Ganda: Desktop vs Server](/id/guide/desktop-vs-server).
- Berencana memigrasikan layanan dari GeoServer Java lama? Ikuti [Migrasi dari GeoServer Java](/id/guide/migration).
