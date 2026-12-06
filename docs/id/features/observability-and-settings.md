# Pengaturan Layanan, Observabilitas, dan Autentikasi Masuk

Selain orkestrasi data spasial dan kartografi, GeoServer-RS Studio menghadirkan konsol kontrol operasional siap produksi yang mencakup tata kelola parameter per protokol, observabilitas status runtime, diagnostik mandiri luring, serta autentikasi multi-instans.

---

## 1. Pengaktifan Global dan Parameter Layanan OGC (`/services`)

![Tangkapan layar pengaturan layanan OGC](/images/id/21-services.webp)

- **Tata Kelola Terperinci Per Protokol**: Aktifkan atau nonaktifkan secara independen **WMS / WFS / WMTS / WCS / OGC API** (saat dinonaktifkan, titik akhir protokol terkait langsung mengembalikan `404 / ServiceDisabled` guna memperkecil permukaan serangan).
- **Kuota dan Metadata Tingkat Layanan**: Konfigurasikan judul publik, abstrak, dimensi piksel maksimum per permintaan rendering, batas maksimum fitur per halaman WFS, anti-aliasing bawaan, dan kebijakan cache per protokol, termasuk dukungan penimpaan konfigurasi khusus per ruang kerja.

---

## 2. Pengaturan Sistem Global (`/settings`)

![Tangkapan layar pengaturan sistem global](/images/id/22-settings.webp)

- **Konfigurasi Situs dan Operasional**: Kelola secara terpusat URL dasar proksi eksternal (`proxy_base_url`), set karakter, presisi angka desimal, informasi kontak, serta kuota QoS konkurensi bawaan.
- **Fitur Khusus Stasiun Kerja Desktop**: Pada mode `gs-desktop`, Anda dapat mengelola beberapa profil proyek `data_dir` lokal, mengaktifkan opsi tetap berjalan di baki sistem (*system tray*) saat jendela ditutup, serta mengaktifkan **berbagi LAN yang aman** dengan perlindungan autentikasi wajib.

---

## 3. Pemantauan Runtime dan Observabilitas (`/observability`)

![Tangkapan layar pemantauan dan diagnostik runtime](/images/id/23-observability.webp)

- **Dasbor Metrik Inti Waktu Nyata**: Mengumpulkan dan memvisualisasikan secara otomatis QPS permintaan, latensi respons P50/P95/P99, jumlah koneksi konkuren aktif, tingkat anggaran memori, nomor revisi cuplikan katalog (`rev`), serta kesehatan *connection pool* basis data.
- **Titik Akhir Prometheus Bawaan**: `/metrics` mengekspos metrik teks standar Prometheus secara langsung agar mudah dihubungkan ke dasbor Grafana, sedangkan `/healthz` dan `/readyz` siap pakai untuk probe Kubernetes.
- **Penyesuaian Dinamis Level Log Tanpa Mulai Ulang**: Ubah ekspresi filter `tracing` langsung melalui antarmuka (misalnya sementara beralih dari `info` ke `gs_render=debug,info`) untuk menelusuri persoalan rendering kompleks atau kueri SQL secara langsung tanpa menghentikan layanan.

---

## 4. Tentang dan Inventaris Modul (`/about`)

![Tangkapan layar halaman Tentang GeoServer-RS](/images/id/24-about.webp)

- Menampilkan secara transparan versi mesin aktif, bendera fitur kompilasi, status registri modul inti Rust murni yang termuat (sehat / terdegradasi / nonaktif), deklarasi lisensi ganda sumber terbuka (`Apache-2.0 OR MIT`), serta pernyataan implementasi ruang bersih independen.

---

## 5. Halaman Masuk Autentikasi Mode Ganda (`/login`)

![Tangkapan layar halaman masuk autentikasi](/images/id/25-login.webp)

- Untuk akses ke server headless maupun klaster produksi jarak jauh, mendukung masuk menggunakan **nama pengguna dan kata sandi (Argon2id + JWT)** serta **API Key**. Sementara itu, saat stasiun kerja desktop mengakses mesin lokal terintegrasi, cangkang Tauri melakukan jabat tangan otomatis tanpa perlu mengetik kata sandi menggunakan token sesi aman via `stdin`.
