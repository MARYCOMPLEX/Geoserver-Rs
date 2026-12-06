# Protokol Standar OGC dan Konsol Uji Interaktif

GeoServer-RS mengimplementasikan secara serempak **OGC Web Services (OWS)** klasik dan rangkaian **OGC API** generasi baru berbasis REST/JSON, lengkap dengan **Konsol Uji Protokol OGC (OGC Demo Builder)** visual terintegrasi agar Anda dapat memverifikasi keluaran peta maupun respons data setiap titik akhir secara langsung tanpa perlu membuka Postman atau menyusun URL secara manual.

---

## Konsol Uji Protokol Daring (`/demo`)

![Tangkapan layar konsol uji protokol OGC](/images/id/18-ogc-demo.webp)

### Kapabilitas Inti Konsol Uji

- **Templat Permintaan Seluruh Protokol Sekali Klik**: Menyediakan pembuat permintaan siap pakai untuk WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`, WFS `GetFeature` (GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP), WMTS `GetTile`, WCS `GetCoverage`, serta OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes`.
- **Sinkronisasi Otomatis Lapisan Peta dan Parameter**: Memilih lapisan peta terbit mana pun otomatis mengisi kotak pembatas (`BBOX`) asli, sistem referensi koordinat (`CRS`), serta gaya yang tersedia, termasuk menangani detail spesifikasi seperti **urutan sumbu lintang-terlebih-dahulu pada WMS 1.3.0 `EPSG:4326`**.
- **Tampilan Respons Mode Ganda Waktu Nyata**:
  - Respons gambar (PNG / JPEG / WebP / SVG) ditampilkan langsung secara visual beserta statistik waktu rendering milidetik dan ukuran muatan;
  - Respons teks dan terstruktur (XML / GeoJSON / JSON) ditampilkan dengan penyorotan sintaks pada Monaco Editor bawaan, dilengkapi tombol salin perintah `curl` atau URL permintaan lengkap.

---

## Ringkasan Cakupan Lengkap Protokol OGC

| Keluarga Protokol | Versi / Spesifikasi | Titik Akhir Utama | Kapabilitas Kunci |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic` / `DescribeLayer`; mendukung `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV`, dan beragam format keluaran (PNG/PNG8/JPEG/WebP/SVG/PDF) |
| **WFS & WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Kueri fitur berbasis aliran ujung-ke-ujung (tanpa penyangga memori penuh), paginasi, Stored Queries, penyuntingan transaksi atomik WFS-T (PostGIS / GeoPackage), dan pembatalan cache otomatis |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP dan RESTful, Metatile 3x3, ubin vektor MVT, serta ETag / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` / `DescribeCoverage` / `GetCoverage`; mendukung pemotongan spasial/temporal, reproyeksi, resampling, dan pemilihan subset saluran (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | JSON / GeoJSON / OpenAPI 3.1 asli beserta tampilan penjelajahan HTML luring, mendukung pemfilteran CQL2 |

> Untuk daftar dukungan per parameter secara terperinci serta aturan perutean layanan virtual, lihat [Matriks Dukungan Protokol OGC (EN)](/PROTOCOL_MATRIX).
