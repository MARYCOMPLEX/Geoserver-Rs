# Sinkronisasi Klaster, Migrasi Versi Lama, dan Cuplikan Konfigurasi

Untuk mendukung seluruh siklus hidup operasional data geospasial perusahaan — mulai dari **migrasi sistem lama, penyusunan kartografi di desktop lokal, publikasi ke klaster produksi, hingga pemulihan bencana berbasis GitOps** — GeoServer-RS menyediakan tiga perangkat rekayasa operasional bawaan.

---

## 1. Sinkronisasi Klaster dan Instans Jarak Jauh (`/sync`)

![Tangkapan layar sinkronisasi klaster dan instans jarak jauh](/images/id/15-sync.webp)

- **Perbandingan Diff Deklaratif**: Setelah memilih instans `gs-server` jarak jauh dari desktop maupun node kendali utama, sistem menghitung selisih terstruktur (penambahan, perubahan, penghapusan, dan konflik) antara katalog lokal dan jarak jauh mencakup ruang kerja, sumber data, lapisan peta, grup lapisan, gaya, serta aturan kontrol akses spasial (ACL).
- **Perlindungan Konflik Penguncian Optimistik dan Dorong Atomik**: Memanfaatkan nomor revisi katalog dan `ETag` untuk mendeteksi perubahan konkuren di sisi server tujuan agar konfigurasi produksi tidak tertimpa secara tidak sengaja. Setelah daftar selisih dikonfirmasi, terapkan pembaruan inkremental satu klik (`Apply`) lengkap dengan pencatatan riwayat sinkronisasi untuk audit dan penelusuran.

---

## 2. Panduan Migrasi Satu Klik GeoServer Java (`/migration`)

![Tangkapan layar panduan migrasi GeoServer Java](/images/id/16-migration.webp)

- **Penguraian Otomatis `data_dir`**: Menguraikan direktori data GeoServer lama secara ruang bersih mencakup ruang kerja, namespace, sumber data vektor/raster, lapisan peta, grup lapisan, gaya SLD, aturan keamanan, dan konfigurasi GWC.
- **Alur Prapemeriksaan Mengutamakan Keamanan**:
  - Aktifkan **Mode Prapemeriksaan Dry-Run** terlebih dahulu untuk meninjau daftar entitas yang akan diimpor, aturan pemetaan ulang jalur (`OLD_PREFIX=NEW_PREFIX`), serta rincian diagnostik untuk setiap konversi perkiraan atau elemen yang tidak didukung.
  - Setelah diverifikasi, jalankan impor resmi satu klik tanpa menulis skrip migrasi manual.

---

## 3. Cuplikan Konfigurasi dan Pemulihan Versi GitOps (`/snapshots`)

![Tangkapan layar cuplikan konfigurasi dan pemulihan GitOps](/images/id/17-snapshots.webp)

- **Cuplikan Deklaratif yang Mudah Dibaca**: Ekspor seluruh katalog spasial aktif (ruang kerja, konfigurasi sumber data, lapisan peta, grup lapisan, gaya, dan pengaturan layanan) dalam satu klik menjadi **berkas cuplikan YAML / JSON** dengan pengurutan deterministik yang siap disimpan ke repositori Git untuk tinjauan kode dan pelacakan perubahan.
- **Penyensoran Rahasia dan Strategi Impor Fleksibel**: Ekspor cuplikan secara bawaan menghapus kata sandi teks biasa. Saat memulihkan atau memindahkan konfigurasi lintas lingkungan, tersedia pilihan strategi `Skip` (lewati yang sudah ada), `Overwrite` (timpa pembaruan), atau `Fail` (hentikan bila ada konflik), memungkinkan rekonstruksi penuh katalog layanan dalam hitungan detik untuk pemulihan bencana maupun kloning pusat data baru.
