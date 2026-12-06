# Manajemen Katalog Spasial (Ruang Kerja, Sumber Data, Lapisan Peta, Grup Lapisan, dan Sumber Daya)

GeoServer-RS menerapkan model katalog spasial empat tingkat yang teruji di industri GIS, yaitu **Ruang Kerja (Workspace) -> Sumber Data (Store) -> Lapisan Peta (Layer) -> Grup Lapisan (LayerGroup)**. Seluruh metadata disimpan secara persisten dalam **SQLite WAL** (instans tunggal / desktop) atau **PostgreSQL** (klaster ketersediaan tinggi), sementara jalur baca memanfaatkan `ArcSwap<CatalogSnapshot>` untuk **pembacaan cuplikan konkuren tanpa kunci dalam skala nanodetik**.

---

## 1. Manajemen Ruang Kerja (`/workspaces`)

![Tangkapan layar manajemen ruang kerja](/images/id/08-workspaces.webp)

- **Pengikatan Namespace Terpadu**: Setiap ruang kerja terikat secara ketat pada `namespace_uri` unik dan secara otomatis memetakan titik akhir layanan virtual khusus ruang kerja (misalnya `/geoserver/{workspace}/wms` dan `/geoserver/{workspace}/wfs`).
- **Ruang Kerja Bawaan dan Terisolasi (`isolated`)**: Ruang kerja bawaan memungkinkan permintaan OGC menghilangkan awalan nama ruang kerja; apabila mode terisolasi diaktifkan, sumber dayanya hanya terlihat melalui titik akhir layanan virtual ruang kerja tersebut, sangat sesuai untuk isolasi multi-penyewa (*multi-tenant*).

---

## 2. Manajemen Sumber Data (`/stores`)

![Tangkapan layar manajemen sumber data](/images/id/09-stores.webp)

- **Abstraksi Penyimpanan Multi-Modal Terpadu**: Kelola dalam satu daftar terpusat seluruh sumber data vektor, raster, mozaik citra, paket pra-ubin, dan layanan OGC berjenjang jarak jauh (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles, serta Cascading WMS/WMTS/WFS).
- **Uji Koneksi dan Pemindaian In-Place**: Mendukung uji konektivitas satu klik, pencacahan otomatis daftar tabel atau lapisan asli pada sumber data, serta penerbitan massal sekaligus (`batch-publish`).
- **Perlindungan Enkripsi Kredensial**: Seluruh kata sandi basis data dan kunci rahasia layanan eksternal dienkripsi menggunakan **AES-256-GCM** di penyimpanan, dengan respons API yang disensor secara ketat agar tidak pernah dikirim kembali dalam teks biasa ke frontend.

---

## 3. Manajemen Lapisan Peta (`/layers`)

![Tangkapan layar manajemen lapisan peta](/images/id/10-layers.webp)

- **Pencarian Katalog Menyeluruh dan Filter Multi-Dimensi**: Saring daftar secara cepat berdasarkan ruang kerja, sumber data, tipe lapisan (vektor / raster / ubin), dan status aktif, dengan tampilan jelas untuk nama terkualifikasi (`ws:layer`), sistem koordinat (`CRS`), gaya bawaan, dan status batas spasial.
- **Konfigurasi Publikasi Terperinci**: Buka halaman rincian untuk mengatur strategi reproyeksi CRS, penghitungan ulang kotak pembatas asli dan lintang-bujur satu klik (`compute-bounds`), dimensi waktu dan elevasi (`TIME`/`ELEVATION`), penyaringan kolom atribut, serta validasi regex parameter SQL View.
- **Pratinjau Terintegrasi Satu Klik**: Setiap baris lapisan menyediakan pintasan langsung menuju **Studio Peta** dan **Studio Gaya**.

---

## 4. Manajemen Grup Lapisan (`/layer-groups`)

![Tangkapan layar manajemen grup lapisan](/images/id/11-layer-groups.webp)

- **Orkestrasi Peta Dasar Komposit**: Susun beberapa lapisan vektor, raster, maupun sub-grup lapisan sesuai urutan rendering tertentu agar diterbitkan sebagai satu lapisan logis terpadu.
- **Dukungan Penuh 5 Mode OGC LayerGroup**: Mendukung `SINGLE` (lapisan gabungan tunggal), `OPAQUE` (wadah buram), `NAMED` (pohon dapat diperluas), `CONTAINER` (wadah katalog murni), dan `EO` (pengamatan bumi), lengkap dengan pratinjau peta gabungan waktu nyata serta pembuatan legenda komposit.

---

## 5. Pustaka Simbol Ikon dan Font Luring (`/resources`)

![Tangkapan layar pustaka simbol ikon dan font luring](/images/id/12-resources.webp)

- **Pengelolaan Terpusat Aset Kartografi Luring**: Kelola ikon simbol titik SVG/PNG, berkas font kustom `.ttf`/`.otf`, dan templat MiniJinja untuk `GetFeatureInfo` di satu tempat.
- **Jaminan Luring Bebas Karakter Rusak**: Mesin secara otomatis menggabungkan font terkelola dengan font cadangan sumber terbuka bawaan ke dalam mesin tata letak `cosmic-text`, serta menyajikan titik akhir luring `/fonts/{fontstack}/{range}.pbf` dan `/sprites/{style}` secara lokal.
