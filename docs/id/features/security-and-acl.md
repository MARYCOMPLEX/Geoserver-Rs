# Pusat Keamanan dan Kontrol Akses Spasial (Spatial ACL)

Pada platform data geospasial pemerintahan maupun korporasi, sekadar membatasi apakah seorang pengguna boleh mengakses sebuah lapisan peta tidaklah memadai. Sering kali dibutuhkan kebijakan presisi seperti **"petugas wilayah hanya dapat melihat fitur di dalam poligon yurisdiksinya serta tidak boleh mengakses kolom atribut sensitif"**. GeoServer-RS membangun **autentikasi RBAC** dan **mesin kontrol akses spasial berbasis aliran (`gs-security`)** langsung di lapisan kernel, mencegat dan menerapkan kebijakan secara konsisten di seluruh protokol OGC.

---

## 1. Matriks Kontrol Akses Spasial dan Simulator Aturan (`/acl`)

![Tangkapan layar matriks kontrol akses spasial ACL](/images/id/19-acl-studio.webp)

### Kontrol Akses Spasial Empat Dimensi yang Presisi

1. **Pencocokan Subjek dan Sumber Daya**: Definisikan aturan berprioritas berdasarkan peran (*Role*), ruang kerja (*Workspace*), lapisan peta (*Layer*), protokol (WMS / WFS / WMTS / WCS / OGC API), dan aksi (`Read` / `Write` / `Admin`), lengkap dengan pengaturan urutan prioritas melalui seret-dan-lepas.
2. **Filter CQL2 Tingkat Baris**: Sematkan ekspresi CQL2 standar pada aturan (contohnya `region_code = '3301' AND status = 'PUBLIC'`), yang disuntikkan secara paksa oleh mesin saat mengeksekusi kueri basis data maupun pemindaian aliran berkas.
3. **Daftar Izin Kolom Atribut (Column Allowlist)**: Pilih secara eksplisit kolom atribut yang diizinkan untuk ditampilkan; kolom sensitif (misalnya nomor identitas atau kode internal) dipangkas secara menyeluruh pada tahap `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo`, hingga pengkodean ubin MVT.
4. **Pemotongan Pagar Spasial Poligon (Spatial Fence Clipping)**: Tentukan poligon wilayah izin akses dalam format WKT atau GeoJSON. Fitur vektor yang melintasi batas pagar dipotong secara otomatis sebelum keluaran menggunakan `i_overlay` Rust murni, sementara keluaran peta dan raster hanya merender area di dalam pagar spasial.
5. **Simulator Evaluasi Aturan Bawaan (ACL Test Simulator)**: Masukkan kombinasi "peran pengguna + lapisan target + operasi protokol + titik koordinat uji" untuk menghitung seketika aturan mana yang cocok, keputusan akhir (`ALLOW` / `DENY`), filter CQL2 yang berlaku, serta daftar kolom atribut yang terlihat guna mencegah kesalahan konfigurasi.

---

## 2. Pusat Keamanan: Pengguna, Peran, API Key, dan Log Audit (`/security`)

![Tangkapan layar pusat keamanan](/images/id/20-security.webp)

- **Manajemen Pengguna dan Peran**: Seluruh kata sandi akun lokal di-hash menggunakan **Argon2id** yang tahan terhadap serangan brute-force GPU; mendukung pewarisan peran dan penetapan izin terperinci.
- **Rantai Autentikasi Multi-Protokol**: Mendukung secara bersamaan **JWT Bearer Token**, **HTTP Basic**, **Scoped API Key** (dengan cakupan hak akses, masa kedaluwarsa, dan pencabutan satu klik), serta integrasi *Single Sign-On* eksternal **OIDC / OAuth2**.
- **Log Audit Keamanan Menyeluruh**: Setiap perubahan pada bidang kontrol manajemen maupun operasi sensitif mencatat aktor, IP sumber, `request_id`, objek terdampak, dan stempel waktu, dengan dukungan pencarian tersaring dan ekspor (`/api/v1/audit/export`).
- **Pertahanan Berlapis Aktif Secara Bawaan**: Menyertakan proteksi SSRF untuk URL keluar (mencegah SLD jarak jauh atau layanan berjenjang memindai rentang jaringan internal), perlindungan Host/Origin, serta larangan pengiriman token melalui parameter kueri URL (mematuhi standar autentikasi berbasis Header). Rincian lebih lanjut tersedia di [Panduan Penguatan Keamanan (EN)](/SECURITY_HARDENING).
