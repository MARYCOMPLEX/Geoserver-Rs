# Studio Gaya Kartografi

**Studio Gaya (Style Studio)** mengakhiri pengalaman penyusunan gaya tradisional yang mengandalkan penulisan XML panjang secara manual dan uji coba buta. Modul ini menyatukan **panduan klasifikasi warna visual, Monaco Editor profesional, konversi dua arah SLD dan MapLibre beserta laporan diagnostik, pratinjau rendering otoritatif sisi server secara langsung, serta pemulihan riwayat versi** dalam satu ruang kerja terpadu.

---

## Tangkapan Layar Antarmuka (Tema Gelap dan Terang)

### Tangkapan Layar Tema Gelap

![Studio Gaya kartografi tema gelap](/images/id/06-style-studio-dark.webp)

### Tangkapan Layar Tema Terang

![Studio Gaya kartografi tema terang](/images/id/07-style-studio-light.webp)

---

## Sorotan Fitur Utama

1. **Inti `StyleIR` Terpadu dan Dukungan Asli Dua Format**:
   - Mendukung secara bersamaan **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** dan **MapLibre Style Specification v8 (JSON)**.
   - Saat disunting dan disimpan, **teks sumber asli beserta seluruh komentar dipertahankan utuh**, sementara backend langsung mengompilasinya menjadi `StyleIR` bertipe ketat untuk rendering berkecepatan tinggi oleh `gs-render`.
2. **Konversi Satu Klik SLD dan MapLibre Beserta Laporan Diagnostik**:
   - Klik tombol konversi di bilah alat untuk mengonversi dua arah antara SLD XML dan MapLibre JSON secara instan.
   - Menerapkan rumus ukuran piksel standar OGC 0,28 mm secara otomatis untuk konversi presisi antara `ScaleDenominator` dan `Zoom`, serta menghasilkan **Laporan Konversi (Conversion Report)** terstruktur yang menandai setiap aturan sebagai `Exact` (konversi persis), `Approximated` (pemetaan perkiraan), atau `Unsupported` (hanya didukung sisi server).
3. **Formulir Visual dan Panduan Klasifikasi Warna**:
   - Atur warna isian, ketebalan garis tepi, pola garis putus-putus, ukuran simbol titik, font dan halo label teks, serta gradasi pita warna raster DEM (`ColorMap`) melalui formulir visual tanpa perlu menghafal sintaks tag XML.
   - Mendukung penghitungan otomatis rentang warna bertingkat (*equal interval* maupun kuantil) berdasarkan kolom numerik vektor (seperti populasi, luas wilayah, atau elevasi) dan menghasilkan aturan gaya terkait secara otomatis.
4. **Monaco Code Editor Luring Terintegrasi**:
   - Mengintegrasikan Monaco Editor yang dikemas 100% luring (lengkap dengan worker XML/JSON/CQL2 lokal) bersama font ligatur `JetBrains Mono Variable`, mendukung penyimpanan cepat `Ctrl+S`, penyorotan sintaks, dan **penandaan garis bawah kesalahan sebaris (*inline diagnostics*)** langsung dari validator `gs-style`.
5. **Pratinjau Langsung Sisi Server dan Pemulihan Versi**:
   - Panel pratinjau kanan dapat diikat ke lapisan peta nyata mana pun untuk memanggil `/api/v1/styles/preview` dan `GetLegendGraphic` dari server guna memperbarui peta pratinjau serta legenda secara langsung.
   - Setiap penyimpanan otomatis merekam cuplikan versi gaya yang tidak dapat diubah (*immutable*), memungkinkan pembandingan selisih kapan saja dan pemulihan satu klik ke versi terdahulu.
