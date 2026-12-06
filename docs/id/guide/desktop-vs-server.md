# Arsitektur Mode Ganda: Stasiun Kerja Desktop vs Server

Salah satu keunggulan rekayasa utama GeoServer-RS adalah prinsip **"satu mesin geospasial Rust murni, dua mode operasi yang saling melengkapi"**. Baik saat menyusun kartografi secara lokal di laptop maupun saat mengoperasikan klaster berkesinambungan tinggi di pusat data, kode komputasi geometri, kompilasi gaya, rendering peta, kontrol akses spasial, serta penguraian protokol OGC **100% identik**, menghilangkan masalah klasik perbedaan hasil rendering antara lingkungan lokal dan server produksi.

---

## Perbandingan Arsitektur Mode Ganda

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                     GeoServer-RS Studio (React 19 UI)                      │
│     Antarmuka tema terang & gelap identik · 100% luring · Font variabel    │
└───────────────────┬────────────────────────────────────┬───────────────────┘
                    │ Tauri IPC + 127.0.0.1 Efemeral     │ HTTP/HTTPS Same-Origin
                    ▼                                    ▼
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│  Mode A: Stasiun Kerja Desktop     │   │    Mode B: Server / Klaster        │
│  gs-desktop (Cangkang Tauri v2)    │   │    gs-server (Biner Tunggal)       │
├────────────────────────────────────┤   ├────────────────────────────────────┤
│ • Mengawasi gs-server --child      │   │ • Berjalan di Linux/Windows/K8s    │
│ • Token CSPRNG dikirim via stdin   │   │ • Katalog SQLite WAL / PostgreSQL  │
│ • Registrasi lokal tanpa salin     │   │ • Sinkronisasi klaster LISTEN/NOT. │
│ • Ikon baki & berbagi LAN aman     │   │ • Layanan systemd / Windows asli   │
│ • Ekspor proyek QGIS (.qgs)        │   │ • HTTPS rustls & metrik Prometheus │
└───────────────────┬────────────────┘   └───────────────────▲────────────────┘
                    │                                        │
                    └──── Protokol Sinkronisasi (/api/v1/sync/*) ──┘
                           Pratinjau Diff · Deteksi Konflik · Dorong Inkremental
```

---

## Skenario Penggunaan dan Rekomendasi Pemilihan

| Dimensi | Stasiun Kerja Desktop Asli (`gs-desktop`) | Server / Klaster (`gs-server`) |
| :--- | :--- | :--- |
| **Pengguna Tipikal** | Kartografer GIS, analis spasial dan penginderaan jauh, pengembang integrasi frontend/backend | Insinyur operasi (DevOps/SRE), arsitek platform GIS, tim infrastruktur peta perusahaan |
| **Metode Jalankan** | Klik ganda berkas eksekusi; otomatis mengawasi subproses `gs-server` | CLI, `systemd`, Windows Service, Docker, atau Kubernetes Helm |
| **Impor Data** | Pemilih berkas asli sistem operasi dan **registrasi jalur lokal tanpa salin (zero-copy)** | Unggah bertahap (*resumable chunked upload*) lewat browser, mount direktori server, koneksi langsung PostGIS |
| **Kebijakan Keamanan Bawaan** | Mengikat `127.0.0.1` pada port acak + token sementara via `stdin`; mengaktifkan berbagi LAN otomatis mewajibkan autentikasi | Autentikasi wajib secara bawaan (JWT / API Key / Basic / OIDC), mendukung pemuatan ulang sertifikat TLS tanpa henti |
| **Perlindungan Kegagalan dan Mode Aman** | Mulai ulang *exponential backoff* dan pemutus sirkuit bawaan, mendukung peralihan satu klik ke **Mode Aman Hanya-Baca** untuk diagnostik | Mendukung isolasi kotak pasir `systemd` serta probe Liveness/Readiness Kubernetes |
| **Manajemen Multi-Instans** | Pemilih instans di bilah atas dapat berpindah seketika antara **mesin lokal** dan beberapa **klaster pengujian/produksi jarak jauh** | Instans tunggal atau klaster multi-replika tanpa status di belakang penyeimbang beban |

---

## Alur Kerja Kolaborasi Tim yang Direkomendasikan: Kartografi Lokal hingga Rilis Klaster

1. **Iterasi Cepat Lokal Tanpa Salin**: Di komputer pribadi, gunakan `gs-desktop` untuk mendaftarkan berkas Shapefile, GeoPackage, dan GeoTIFF berukuran besar secara langsung dari disk lokal. Sesuaikan gaya SLD atau MapLibre di **Studio Gaya** secara langsung dan verifikasi hasil rendering otoritatif server melalui fitur perbandingan geser.
2. **Tambahkan Koneksi Klaster Jarak Jauh**: Pada menu tarik-turun instans di bilah atas atau halaman **Sinkronisasi Klaster**, tambahkan alamat serta kredensial `gs-server` lingkungan pengujian maupun produksi (pada mode desktop, kredensial disimpan terenkripsi dalam *Keyring* asli sistem operasi).
3. **Pratinjau Selisih dan Penerapan Inkremental**: Jalankan perbandingan `Diff` di halaman **Sinkronisasi Klaster** untuk meninjau daftar ruang kerja, lapisan peta, dan gaya yang akan ditambah, diubah, atau dihapus. Setelah memastikan tidak ada konflik, klik `Apply` untuk menerbitkan perubahan secara atomik ke klaster produksi.
4. **Pengarsipan Cuplikan dan Pemulihan Cepat**: Ekspor cuplikan konfigurasi deklaratif YAML/JSON di halaman **Cuplikan Konfigurasi** lalu simpan ke repositori Git guna mendukung audit GitOps dan pemulihan konfigurasi katalog dalam hitungan detik.
