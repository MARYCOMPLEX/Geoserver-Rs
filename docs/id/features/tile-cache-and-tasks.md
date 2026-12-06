# Cache Ubin dan Pusat Tugas Latar Belakang

GeoServer-RS dilengkapi mesin cache ubin Rust murni berkinerja tinggi **`gs-tilecache`** bawaan, sehingga Anda memperoleh akselerasi distribusi ubin peta berthroughput tinggi serta tata kelola tugas asinkron tanpa perlu mengelola klaster GeoWebCache atau Redis terpisah.

---

## 1. Manajemen Cache Ubin (`/tile-cache`)

![Tangkapan layar manajemen cache ubin](/images/id/13-tile-cache.webp)

### Fitur Utama

- **Arsitektur Cache Dua Tingkat L1 + L2**:
  - **Cache Memori Panas L1**: Dibangun di atas cache konkuren tinggi LRU/TinyLFU berbasis `moka` untuk merespons permintaan ubin populer dalam hitungan mikrodetik.
  - **Penyimpanan Persisten L2**: Mendukung direktori disk lokal, berkas MBTiles, serta penyimpanan objek kompatibel S3/MinIO melalui `object_store`.
- **Penggabungan Metatile 3x3 + Perlindungan Singleflight Anti-Lonjakan**:
  - Saat terjadi *cache miss* pertama kali, sistem merender area sebagai ubin super 3x3 lalu memotongnya secara serempak. Pendekatan ini menghilangkan pemotongan label lintas batas ubin sekaligus mencegah lonjakan permintaan bersamaan pada area yang sama membebani CPU secara berulang.
- **Set Matriks Ubin (GridSets) Bawaan**:
  - Secara bawaan menyertakan `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`), dan standar `CGCS2000` (`EPSG:4490`), serta mendukung definisi GridSet kustom.
- **Konfigurasi Per Lapisan Peta dan Pra-Generasi / Pembersihan Satu Klik**:
  - Atur secara terpisah per lapisan peta untuk format cache (PNG / JPEG / WebP / ubin vektor MVT), rentang tingkat zoom, dan filter parameter, serta jalankan tugas **Seed (pra-generasi cache)** atau **Truncate (pembersihan area tertentu maupun menyeluruh)** dengan satu klik.
  - Ketika transaksi penyuntingan fitur **WFS-T** menambahkan, mengubah, atau menghapus geometri, mesin secara otomatis membatalkan validitas ubin secara presisi pada kotak pembatas geometri yang terdampak.

---

## 2. Pusat Tugas Latar Belakang (`/tasks`)

![Tangkapan layar pusat tugas latar belakang](/images/id/14-tasks.webp)

- **Pemantauan Tugas Asinkron Terpadu**: Memusatkan seluruh tugas pra-generasi cache (Seed), pembersihan cache (Truncate), impor data massal, migrasi versi lama, dan pemulihan cuplikan konfigurasi dalam satu tampilan.
- **Pelacakan Progres dan Log Waktu Nyata**: Mengalirkan persentase kemajuan, jumlah ubin selesai, durasi eksekusi, serta log terstruktur secara langsung melalui SSE (*Server-Sent Events*). Tugas berdurasi panjang dapat dibatalkan secara aman dengan satu klik menggunakan pembatalan kooperatif berbasis `CancellationToken` tanpa kebocoran sumber daya sistem.
