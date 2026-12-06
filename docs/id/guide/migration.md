# Migrasi dari GeoServer Java

GeoServer-RS mempertahankan keselarasan tinggi dengan GeoServer Java pada tingkat **konsep domain geospasial** (`Workspace`, `Store`, `Layer`, `LayerGroup`, `Style`) maupun **jalur titik akhir layanan OGC** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts`, serta layanan virtual per ruang kerja). Aplikasi klien eksisting seperti **QGIS, OpenLayers, MapLibre, Leaflet, Cesium, dan ArcGIS** umumnya dapat beralih secara mulus tanpa modifikasi kode.

Di samping itu, GeoServer-RS menyertakan mesin migrasi otomatis hasil implementasi ruang bersih `gs-migrator`, yang tersedia baik melalui antarmuka baris perintah (CLI) untuk migrasi massal maupun **Panduan Migrasi Versi Lama** grafis di Studio.

---

## Metodologi Migrasi Empat Tahap

### Tahap 1: Pemeriksaan Awal Hanya-Baca (Dry-Run)

Sangat disarankan menjalankan opsi `--dry-run` terlebih dahulu untuk menghasilkan laporan diagnostik migrasi terstruktur guna memverifikasi pemetaan jalur, konversi gaya, dan peringatan potensial tanpa memodifikasi data katalog tujuan:

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### Tahap 2: Pemetaan Jalur dan Migrasi Kredensial yang Aman

- **Penulisan Ulang Jalur Berkas**: Gunakan `--remap-path "awalan_lama=awalan_baru"` (dapat diulang beberapa kali) untuk menyesuaikan jalur berkas absolut di dalam `datastore.xml` dan `coveragestore.xml` lama secara otomatis.
- **Kata Sandi Sumber Data Terenkripsi**: Apabila `data_dir` lama mengenkripsi kata sandi basis data seperti PostGIS menggunakan keystore JCEKS, tentukan nama variabel lingkungan yang memuat kata sandi utama melalui `--master-password-env LEGACY_MASTER_PW` (menghindari kata sandi teks biasa terekam di riwayat terminal). Mesin migrasi akan mendekripsinya lalu segera mengenkripsi ulang dengan kunci utama **AES-256-GCM** milik GeoServer-RS sebelum disimpan ke katalog.
- **Peningkatan Hash Kata Sandi Pengguna Secara Mulus**: Hash kata sandi berformat lama ditandai sebagai hash historis saat diimpor, lalu otomatis ditingkatkan secara transparan ke **Argon2id** pada saat pengguna berhasil masuk pertama kali di GeoServer-RS.

### Tahap 3: Eksekusi Migrasi Resmi (CLI atau Panduan Visual Studio)

Eksekusi melalui CLI:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

Atau buka halaman **Migrasi Versi Lama** di Studio desktop/web, tentukan direktori sumber, atur aturan pemetaan jalur, lalu klik impor untuk memantau rincian jumlah ruang kerja, sumber data, lapisan peta, grup lapisan, dan gaya yang berhasil dimigrasikan secara langsung (lihat [Sinkronisasi Klaster, Cuplikan, dan Migrasi Versi Lama](/id/features/cluster-sync-and-snapshots)).

### Tahap 4: Verifikasi Rendering dan Pengalihan Trafik

1. Tinjau setiap status `EXACT`, `APPROXIMATED`, dan `UNSUPPORTED` dalam `migration-report.json` (misalnya rincian konversi gaya CSS/YSLD atau templat FreeMarker).
2. Buka **Studio Peta** untuk memeriksa lapisan peta dan grup lapisan utama satu per satu, termasuk sistem koordinat, kotak pembatas, label multibahasa, dan simbolisasi.
3. Setelah verifikasi tuntas, alihkan trafik pada reverse proxy atau DNS ke GeoServer-RS.

---

## Keputusan Arsitektur yang Disengaja (Harap Dievaluasi Sebelum Migrasi)

Demi menjaga basis kode tetap ringkas, bertipe ketat (*strongly typed*), dan berkeamanan tinggi, GeoServer-RS secara sadar tidak meniru kompatibilitas historis 1:1 pada dua area berikut:

1. **REST API Bidang Kontrol Manajemen**: Antarmuka XML lama `/geoserver/rest/*` tidak disimulasikan lagi; sebagai gantinya tersedia API manajemen JSON bertipe ketat berbasis **OpenAPI 3.1 pada `/api/v1/*`** yang mewajibkan autentikasi serta mendukung kontrol konkurensi optimistik `ETag` / `If-Match` dan format galat RFC 7807. Tabel pemetaan antarmuka lengkap tercantum pada [Panduan Rekayasa Migrasi Versi Lama (EN)](/MIGRATION_GUIDE).
2. **Protokol Lama yang Sudah Ditinggalkan**: Protokol usang **CSW 2.0.2**, **XML WPS 1.0/2.0**, dan **WCS 1.0/1.1** tidak lagi diimplementasikan. Disarankan beralih ke standar modern yang setara: **OGC API Processes** serta **WCS 2.0.1 / OGC API Coverages**.
