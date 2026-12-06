# Studio Peta Interaktif

**Studio Peta (Map Studio)** adalah kanvas interaktif terpadu untuk verifikasi kartografi harian, pemeriksaan penumpukan multi-lapisan peta, dan kueri atribut fitur. Fondasinya menggabungkan **MapLibre GL JS** yang dikemas luring secara lokal dengan ubin **WMS / MVT** waktu nyata dari mesin rendering Rust murni `gs-render`, mendukung akselerasi perangkat keras GPU sekaligus mekanisme cadangan otomatis ke rendering otoritatif sisi server pada lingkungan tanpa GPU.

---

## Tangkapan Layar Antarmuka (Tema Gelap dan Terang)

### Tangkapan Layar Tema Gelap

![Studio Peta interaktif tema gelap](/images/id/04-map-studio-dark.webp)

### Tangkapan Layar Tema Terang

![Studio Peta interaktif tema terang](/images/id/05-map-studio-light.webp)

---

## Sorotan Fitur Utama

1. **Penumpukan Multi-Lapisan Peta dan Kontrol Visibilitas Waktu Nyata**:
   - Pohon lapisan di panel kiri memungkinkan Anda mencentang lapisan vektor, lapisan raster, maupun grup lapisan yang telah diterbitkan, mengubah urutan tumpukan secara dinamis, mengatur bilah transparansi serta gaya terikat, dan memfokuskan peta ke batas lapisan target dalam satu klik (*Zoom to Layer*).
2. **Perbandingan Geser: Pratinjau Klien vs Rendering Otoritatif Server (Swipe)**:
   - Aktifkan mode layar terbelah dengan satu klik untuk menyeret garis pembanding kiri-kanan antara dua versi gaya berbeda pada lapisan yang sama, atau antara ubin vektor WebGL dan rendering raster WMS otoritatif `tiny-skia` sisi server, memastikan kesesuaian hasil produksi hingga tingkat piksel.
3. **Inspeksi Atribut Fitur Tingkat Piksel (`GetFeatureInfo`)**:
   - Klik fitur mana pun langsung di kanvas peta untuk memicu permintaan OGC WMS `GetFeatureInfo` (server secara otomatis memperluas radius toleransi klik sesuai ukuran simbolisasi aktif serta mendukung pengambilan nilai piksel saluran raster), lalu menampilkan tabel atribut terstruktur pada panel mengambang di kanan.
4. **Pemfilteran Dinamis Waktu Nyata dengan CQL2**:
   - Tanpa memodifikasi data dasar maupun membuat lapisan baru, masukkan ekspresi filter standar `CQL2` langsung di kanvas (misalnya `PERSONS > 5000000` atau predikat spasial `S_INTERSECTS(...)`) untuk menyaring fitur yang ditampilkan secara instan.
5. **HUD GIS Mengambang dan Berbagi Cepat**:
   - Menampilkan secara waktu nyata sistem referensi koordinat aktif (seperti `EPSG:3857` / `EPSG:4326`), koordinat lintang-bujur kursor, penyebut skala standar OGC, dan tingkat zoom.
   - Mendukung penyalinan tautan WMS / WMTS / XYZ / TileJSON sesuai tampilan aktif dalam satu klik, atau ekspor berkas proyek asli **QGIS (`.qgs`)** untuk langsung dibuka di QGIS.
