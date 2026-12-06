# Arsitektur Rust Murni dan Lapisan Crate

GeoServer-RS dirancang sebagai **Cargo Workspace multi-crate** yang terstruktur dengan kohesi tinggi dan kopling rendah, terdiri atas 16 crate pustaka inti serta 2 aplikasi biner yang dapat dieksekusi. Kompilasi bawaan **tidak bergantung pada JVM maupun pustaka dinamis GIS C/C++ eksternal**, sementara ekstensi khusus seperti `gdal-ext` dapat diaktifkan sesuai kebutuhan melalui *Feature Flag*.

---

## Ringkasan Arsitektur Sistem

```text
┌────────────────────────────────────────────────────────────────────────────┐
│               Lapisan Akses Klien (Klien OGC & Studio UI)                  │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                ▼                                          ▼
┌────────────────────────────────────────────────────────────────────────────┐
│              apps/gs-server (Axum + Tokio + rustls + rust-embed)           │
│         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        │
├───────────────────────────┬──────────────────────────┬─────────────────────┤
│        crates/gs-ows      │     crates/gs-ogcapi     │  crates/gs-admin-api│
│  WMS · WFS/T · WMTS · WCS │ Features/Tiles/Maps/Proc │ CRUD · Sync · Upload│
├───────────────────────────┴──────────────────────────┴─────────────────────┤
│  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    │
│  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   │
│  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-store-api --> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (opsional --features gdal-ext)│
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (impor data_dir) │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Tabel Tanggung Jawab Crate Inti

| Crate / Aplikasi | Lapisan | Tanggung Jawab Inti |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Infrastruktur | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, token pembatalan `DropGuard`, `GsError` terpadu (HTTP / OGC / RFC 7807), UUID v7, pembungkusan kunci AES-256-GCM, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Geometri Spasial | Model geometri terpadu, enkoder/dekoder WKB/EWKB/WKT/GeoJSON/GML, pemotongan poligon dan operasi boolean `i_overlay`, penyederhanaan geometri, penyangga (*buffering*), indeks spasial R-Tree |
| `crates/gs-crs` | Referensi Koordinat | Registri EPSG luring tertanam (termasuk rangkaian lengkap CGCS2000 `4490–4554`), penguraian WKT1/WKT2, transformasi koordinat `proj4rs`, kepatuhan urutan sumbu OGC, reproyeksi kotak pembatas |
| `crates/gs-cql2` | Ekspresi Filter | Filter AST terpadu yang mendukung penguraian CQL, ECQL, CQL2-Text, CQL2-JSON, dan OGC Filter XML, evaluasi dalam memori, serta kompilasi pushdown SQL berparameter |
| `crates/gs-catalog` | Katalog & Persistensi | Model domain `Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup`, dan `Style`; cuplikan tanpa kunci `ArcSwap<CatalogSnapshot>`; repositori SQLite WAL / PostgreSQL; cuplikan YAML |
| `crates/gs-security` | Keamanan & Spatial ACL | Rantai autentikasi JWT / API Key / Basic / OIDC / sesi desktop, RBAC, Spatial ACL berbasis aliran (filter CQL2 tingkat baris + daftar izin kolom + pemotongan poligon), proteksi SSRF dan Host/Origin |
| `crates/gs-store-api` | Abstraksi Penyimpanan | Trait inti: `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, dan `FeatureBatch` |
| `crates/gs-stores` | Sumber Data Rust Murni | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, dan Cascading OWS |
| `crates/gs-store-gdal` | Ekstensi Opsional | Jembatan driver GDAL/OGR opsional melalui `--features gdal-ext` untuk format raster/vektor lama yang jarang digunakan |
| `crates/gs-style` | Kompilasi Gaya | `StyleIR` terpadu, kompiler dua arah SLD 1.0 / SE 1.1 dan MapLibre v8 JSON, laporan diagnostik konversi terstruktur, konversi penyebut skala OGC ke tingkat zoom |
| `crates/gs-render` | Mesin Rendering | `VectorRenderPipeline` (`tiny-skia`, `cosmic-text`, penghindaran tabrakan `rstar`), `DirectRasterPipeline`, pelabelan mengikuti kurva garis, enkoder MVT/PNG/JPEG/WebP/SVG/PDF, dan rendering legenda |
| `crates/gs-tilecache` | Cache Ubin Bawaan | Perhitungan grid GridSet, penggabungan singleflight Metatile 3x3, cache memori L1 `moka` + penyimpanan L2 disk/MBTiles/S3, pembatalan pasca-tulis WFS-T, dan mesin pra-generasi |
| `crates/gs-ows` | Protokol OGC Klasik | Dispatcher OWS terpadu, perutean lingkup layanan virtual, WMS 1.1.1/1.3.0, WFS 1.1/2.0 (+ WFS-T), WMTS 1.0/XYZ/TMS, dan WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API Modern | OGC API Features, Tiles, Maps, Styles, Coverages, dan Processes beserta OpenAPI 3.1 dan tampilan HTML luring |
| `crates/gs-admin-api` | Bidang Kontrol Manajemen | REST API bertipe ketat `/api/v1/*`, registrasi lokal tanpa salin, unggah bertahap dapat dilanjutkan, protokol sinkronisasi klaster inkremental, dan aliran acara SSE |
| `crates/gs-migrator` | Mesin Migrasi | Pengurai ruang bersih untuk `data_dir` GeoServer Java lama (XML, SLD, JCEKS, dan aturan keamanan) beserta pembuatan laporan diagnostik migrasi |
| `apps/gs-server` | Biner Server | CLI biner tunggal dan server HTTP/HTTPS (menyematkan paket luring `ui/dist`) |
| `apps/gs-desktop` | Stasiun Kerja Desktop | Cangkang desktop asli Tauri v2 yang mengawasi `gs-server --child`, menyediakan baki sistem, seret-dan-lepas tanpa salin, penyimpanan Keyring OS, dan ekspor proyek QGIS |

---

## Bacaan Lanjutan

Untuk perincian teknis mengenai akuntansi anggaran memori, penguncian singleflight, skema tabel basis data, dan model konkurensi internal, silakan baca dokumen spesifikasi lengkap berbahasa Inggris: [Spesifikasi Arsitektur Sistem (ARCHITECTURE.md)](/ARCHITECTURE).
