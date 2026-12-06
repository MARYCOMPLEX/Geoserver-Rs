# Referensi Cepat Perintah CLI dan API `/api/v1`

Biner tunggal `gs-server` menyertakan perangkat baris perintah (CLI) yang lengkap untuk menjalankan layanan, mendaftarkan layanan sistem operasi, mengelola cuplikan konfigurasi, migrasi versi lama, pemeliharaan basis data, pengaturan ulang akun administrator, pra-generasi cache ubin, serta kueri definisi sistem koordinat EPSG luring.

---

## 1. Referensi Cepat Subperintah CLI

| Perintah | Keterangan | Contoh Penggunaan |
| :--- | :--- | :--- |
| `serve` | Menjalankan server geospasial HTTP/HTTPS beserta Web Studio bawaan | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Memasang, menjalankan, menghentikan, atau mencopot layanan Windows Service atau Linux systemd | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Memvalidasi `geoserver.toml` atau mengimpor/mengekspor cuplikan katalog YAML/JSON | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Melakukan migrasi otomatis dari direktori `data_dir` GeoServer Java | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Migrasi skema basis data, pemeriksaan integritas, pencadangan daring, dan migrasi SQLite ke PostgreSQL | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Mengatur ulang atau membuat akun administrator lokal (hash Argon2id) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Memicu pra-generasi (Seed) atau pembersihan (Truncate) piramida cache ubin dari baris perintah | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Memeriksa definisi sistem koordinat EPSG luring bawaan (WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | Menampilkan nomor versi, metadata kompilasi, fitur Cargo aktif, dan daftar modul | `gs-server version` |

### Parameter Umum dan Variabel Lingkungan untuk `serve`

| Parameter CLI | Variabel Lingkungan | Nilai Bawaan / Keterangan |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Menentukan jalur berkas konfigurasi `geoserver.toml` (parameter global) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Menentukan direktori akar untuk katalog, SQLite, log, dan cache ubin |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Alamat pengikatan jaringan (misalnya `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Menimpa nomor port layanan |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Jalur sertifikat dan kunci privat HTTPS `rustls` bawaan (mendukung pemuatan ulang dinamis) |
| `--safe-mode` | — | Memulai dalam mode aman hanya-baca dengan ekstensi opsional dinonaktifkan untuk pemecahan masalah |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Mengatur tingkat filter log dan format keluaran `text` atau `json` |

---

## 2. Ringkasan Bidang Kontrol Manajemen `/api/v1/*`

Seluruh titik akhir API manajemen mematuhi kontrak terpadu berikut:
- **Autentikasi Wajib**: Mendukung `Authorization: Bearer <JWT>`, `X-API-Key: <key>`, atau HTTP Basic (pengiriman token melalui parameter kueri URL dilarang keras).
- **OpenAPI 3.1 Bertipe Ketat**: Setelah server aktif, spesifikasi tersedia pada `/api/v1/openapi.json` dan dokumentasi interaktif Scalar luring dapat dibuka di `/api/v1/docs`.
- **Format Galat Standar dan Kontrol Konkurensi**: Respons galat mengikuti RFC 7807 `application/problem+json` lengkap dengan `request_id`; titik akhir penulisan mendukung penguncian optimistik `ETag` / `If-Match` serta kunci idempotensi `Idempotency-Key`.

### Kelompok Titik Akhir Utama

| Kelompok | Jalur Utama | Fungsi |
| :--- | :--- | :--- |
| **Autentikasi Sesi** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Masuk untuk menerbitkan JWT, memeriksa subjek aktif dan perannya |
| **Sistem & Pemantauan** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Status kesehatan, ringkasan metrik, level log dinamis, muat ulang katalog |
| **Katalog Spasial** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | CRUD penuh, uji koneksi, pencacahan lapisan asli, publikasi massal, kalkulasi kotak pembatas |
| **Mesin Gaya** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | Validasi SLD/MapLibre, laporan konversi dua arah, pratinjau langsung, dan pemulihan versi |
| **Impor Data** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Registrasi lokal tanpa salin di desktop dan unggah bertahap di web |
| **Cache Ubin & Tugas** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Statistik cache, GridSet, pengiriman tugas Seed/Truncate, dan pembatalan tugas |
| **Klaster & Cuplikan** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Perbandingan dan penerapan selisih klaster jarak jauh, ekspor/impor cuplikan YAML, migrasi versi lama |
| **Keamanan & ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | Manajemen RBAC, penyusunan serta simulasi aturan kontrol akses spasial (ACL), log audit |
| **Aliran Acara Waktu Nyata** | `GET /api/v1/events/catalog` | Dorong SSE untuk pembaruan nomor revisi katalog dan progres tugas latar belakang |
