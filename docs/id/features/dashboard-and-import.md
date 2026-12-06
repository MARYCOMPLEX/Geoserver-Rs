# Dasbor Beranda dan Impor Data Satu Klik

GeoServer-RS Studio dirancang ulang secara menyeluruh untuk menurunkan hambatan awal pengguna server geospasial. Menu formulir berlapis yang rumit pada antarmuka GIS tradisional digantikan oleh **dasbor panduan 3 langkah: Impor Data, Jelajahi dan Tata Gaya, lalu Terbitkan Layanan Standar**.

---

## 1. Dasbor Beranda (Tema Gelap dan Terang)

### Tangkapan Layar Tema Gelap

![Dasbor beranda GeoServer-RS Studio mode gelap](/images/id/01-dashboard-dark.webp)

### Tangkapan Layar Tema Terang

![Dasbor beranda GeoServer-RS Studio mode terang](/images/id/02-dashboard-light.webp)

### Penjelasan Zona Fungsional Antarmuka

1. **Navigasi Kiri Terstruktur (Lebar Tetap 236px)**:
   - **Ruang Kerja Utama**: Dasbor Beranda, Impor dan Terbitkan Data, Studio Peta, Studio Gaya
   - **Data Spasial**: Ruang Kerja, Sumber Data, Lapisan Peta, Grup Lapisan, Ikon dan Font
   - **Layanan dan Operasi**: Cache Ubin, Tugas Latar Belakang, Sinkronisasi Klaster, Migrasi Versi Lama, Cuplikan Konfigurasi, Uji Protokol
   - **Tata Kelola Sistem**: Kontrol Akses Spasial, Pengguna dan Kunci, Layanan dan Pengaturan, Pemantauan dan Tentang
2. **Kartu Mulai Cepat 3 Langkah di Bagian Atas**:
   - **Langkah 1 (Impor Data Peta Lokal)**: Akses langsung ke panduan impor seret-dan-lepas atau registrasi tanpa salin; berkas juga dapat langsung diseret ke area kartu untuk memulai impor.
   - **Langkah 2 (Jelajahi Peta dan Tata Gaya)**: Masuk satu klik ke Studio Peta interaktif atau Studio Gaya kartografi.
   - **Langkah 3 (Publikasi dan Distribusi Eksternal)**: Pintasan cepat ke Konsol Uji Protokol OGC dan Sinkronisasi Klaster.
3. **KPI Status Operasi Inti (Empat Kartu Simetris)**: Merangkum secara waktu nyata jumlah ruang kerja dan sumber data, jumlah lapisan peta terbit beserta revisi katalog (`rev`), total pustaka gaya peta, serta rasio kecocokan dan kapasitas cache ubin bawaan.
4. **Lapisan Peta Saya dan Alamat Layanan Peta Standar (Dua Kolom Simetris 50/50)**:
   - Kolom kiri menampilkan daftar lapisan peta aktif terbaru; klik item mana pun untuk langsung membukanya di Studio Peta.
   - Kolom kanan menyediakan alamat titik akhir standar **WMS 1.3.0 / WFS 2.0.0 / WMTS 1.0.0 / OGC API Features** beserta tombol salin satu klik yang siap ditempel ke QGIS, OpenLayers, MapLibre, maupun Leaflet.

---

## 2. Impor Data Satu Klik dan Registrasi Lokal Tanpa Salin (`/import`)

![Tangkapan layar panduan impor data satu klik](/images/id/03-import-wizard.webp)

### Format Data yang Didukung (Rust Murni Bawaan, Tanpa GDAL)

| Kategori | Format yang Didukung | Keterangan Utama |
| :--- | :--- | :--- |
| **Berkas Vektor** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Mendeteksi otomatis skema tabel atribut, tipe geometri, dan sistem referensi spasial (termasuk deteksi penyandian karakter `.prj` / `.cpg`) |
| **Citra Raster** | GeoTIFF / COG (`.tif`/`.tiff`), direktori mozaik ImageMosaic | Mendukung RGB multi-saluran, DEM elevasi saluran tunggal, piramida ikhtisar (*overviews*), dan saluran transparansi NoData |
| **Paket Pra-Ubin** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Penerusan langsung ubin vektor maupun raster tanpa rendering ulang |
| **Basis Data Spasial** | PostgreSQL / PostGIS | Dikonfigurasi langsung pada halaman Sumber Data; mendukung kueri aliran tabel besar dan penulisan transaksional WFS-T |

### Mekanisme Impor Mode Ganda: Desktop vs Browser

- **Stasiun Kerja Desktop (`gs-desktop`) — Registrasi Lokal Tanpa Salin (Zero-Copy)**: Saat menyeret atau memilih berkas GeoTIFF atau GeoPackage lokal berukuran gigabita, Tauri meneruskan jalur berkas asli secara langsung ke mesin untuk registrasi instan **tanpa menyalin berkas maupun menggandakan pemakaian ruang disk**, sehingga publikasi selesai dalam hitungan detik.
- **Mode Browser Web — Unggah Bertahap Dapat Dilanjutkan**: Menggunakan unggahan terpecah (*chunked upload*) pada `/api/v1/import/uploads` dengan verifikasi SHA-256, mengekstrak arsip ZIP Shapefile secara otomatis, lalu membuat sumber data, menghitung kotak pembatas, dan menerbitkan lapisan peta dalam satu langkah.
