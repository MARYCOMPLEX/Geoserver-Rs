# Mulai Cepat 5 Menit

Baik Anda ingin menjalankan **stasiun kerja GIS desktop** secara lokal di komputer pribadi maupun menerapkan **mesin server geospasial headless** pada server Linux atau Windows, Anda dapat menyelesaikan instalasi dan menerbitkan layanan peta standar OGC pertama dalam 5 menit.

---

## Opsi 1: Menjalankan Stasiun Kerja Desktop Asli (`gs-desktop`)

Ideal untuk kartografer, analis data geospasial, dan pengembang lokal. Cukup buka aplikasi untuk menjalankan serta mengawasi mesin spasial Rust murni `gs-server` secara otomatis di latar belakang, **tanpa perlu mengonfigurasi port maupun kata sandi secara manual**.

### Kompilasi dari Kode Sumber

Prasyarat:
- **Rust** `1.85+` (konfigurasi ruang kerja sudah disertakan pada `.cargo/config.toml`)
- **Node.js** `20+` dan **pnpm** `9+`

```bash
# 1. Klon repositori
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. Kompilasi aset frontend 100% luring dan jalankan audit nol tautan eksternal
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Kompilasi mesin server geospasial Rust murni
cargo build --release -p gs-server

# 4. Kompilasi stasiun kerja desktop asli Tauri v2
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Pengemasan Biner Sidecar Terintegrasi
> Saat mengompilasi `gs-desktop`, Tauri memeriksa berkas biner di `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`. Untuk kompilasi dan pengujian lokal, salin berkas biner `gs-server` hasil kompilasi ke jalur tersebut agar otomatis dikemas ke dalam aplikasi desktop.

Setelah aplikasi desktop berjalan, **Dasbor Beranda** langsung terbuka dengan alur 3 langkah untuk menerbitkan data lokal:

1. Klik **Impor Data**, lalu seret berkas `.shp`, `.gpkg`, `.tif`, `.geojson`, atau `.fgb` Anda (mode desktop mendukung **registrasi lokal tanpa salin**, sehingga citra bervolume besar dapat diterbitkan dalam milidetik).
2. Buka **Studio Peta** untuk memeriksa peta hasil rendering waktu nyata, mengatur urutan lapisan peta, menjalankan perbandingan geser, dan melakukan inspeksi atribut fitur.
3. Sesuaikan kartografi di **Studio Gaya** atau ekspor standar SLD / MapLibre JSON, lalu salin URL layanan **WMS / WFS / WMTS / OGC API** langsung dari beranda untuk dihubungkan ke QGIS, OpenLayers, atau MapLibre.

---

## Opsi 2: Menjalankan Server Headless Biner Tunggal (`gs-server`)

Ideal untuk server produksi, kontainer Docker, klaster intranet, dan alur kerja CI/CD otomatis.

```bash
# Jalankan mesin lengkap berisi Web Studio luring dan titik akhir layanan OGC
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

Pada pemulaian pertama, mesin secara otomatis menginisialisasi direktori `data_dir` (basis data katalog SQLite WAL dan kunci utama AES-256-GCM) serta mencetak kata sandi administrator acak sekali pakai pada `stderr`:

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <kata sandi acak kuat sekali pakai>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Setelah layanan aktif, Anda dapat mengakses titik akhir berikut:

| Alamat Akses | Keterangan |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Konsol manajemen dan kartografi web **GeoServer-RS Studio** luring bawaan |
| `http://127.0.0.1:8080/api/v1/docs` | Dokumentasi antarmuka interaktif **OpenAPI 3.1 (Scalar)** luring |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | Dokumen kapabilitas OGC WMS |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | Titik masuk OGC API Features modern |
| `http://127.0.0.1:8080/healthz` & `/metrics` | Pemeriksaan kesehatan (health probe) dan metrik pemantauan Prometheus |

---

## Opsi 3: Penerapan Sekali Klik dengan Docker

Repositori menyediakan Dockerfile multi-tahap siap produksi beserta templat orkestrasi Compose di direktori `deploy/docker/`:

```bash
cd deploy/docker
docker compose up -d
```

Untuk lingkungan produksi berskala multi-replika tanpa status (*stateless*), disarankan menggunakan katalog PostgreSQL beserta Helm Chart (`deploy/helm/`) pada klaster Kubernetes. Rincian lengkap tersedia pada [Penerapan Produksi dan Luring](/id/reference/deployment).

---

## Uji Cepat Menggunakan Data Sampel Bawaan

Direktori `assets/sample_data/` dan `assets/sample_styles/` telah menyertakan kumpulan data sampel ruang bersih 100% sumber terbuka untuk pengujian instan:

- **Data Vektor**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Data Raster**: `sample_dem.tif` (DEM elevasi saluran tunggal), `sample_rgb.tif` (citra penginderaan jauh tiga saluran RGB)
- **Gaya Kartografi**: Contoh berkas gaya SLD 1.0, SE 1.1, dan MapLibre v8 JSON

Seret salah satu berkas tersebut ke halaman **Impor dan Terbitkan Data**, dan pratinjau rendering lapisan peta akan langsung tampil di Studio Peta dalam hitungan detik.
