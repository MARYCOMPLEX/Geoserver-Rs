# Pertanyaan Umum dan Pemecahan Masalah (FAQ)

## Instalasi dan Pemulaian

### T1: Apakah menjalankan GeoServer-RS memerlukan instalasi Java, GDAL, atau PROJ terlebih dahulu?
**Tidak.** Kompilasi bawaan berupa biner tunggal Rust murni tertaut statis yang telah menyertakan `geo`, `i_overlay`, `proj4rs` (beserta registri EPSG/CGCS2000 luring), `tiny-skia`, `cosmic-text`, dan SQLite. Anda hanya perlu mengaktifkan adaptor GDAL secara opsional melalui `--features gdal-ext` jika perlu membaca segelintir format penginderaan jauh atau CAD lawas yang bersifat khusus.

### T2: Bagaimana jika lupa mencatat kata sandi administrator acak saat pertama kali menjalankan `gs-server` headless?
Jalankan perintah CLI berikut untuk membuat ulang secara aman atau mengatur ulang kata sandi `admin` melalui variabel lingkungan (disimpan dalam format hash Argon2id):

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### T3: Mengapa mengklik ganda `gs-desktop.exe` di Windows tidak membuka jendela baru?
GeoServer-RS Desktop menerapkan penguncian instans tunggal untuk menjaga integritas basis data katalog. Jika sebelumnya Anda menutup jendela dalam mode "tetap berjalan di baki sistem", mengklik ganda `gs-desktop.exe` otomatis membangunkan dan membawa jendela lama ke depan; Anda juga dapat mengklik kanan ikon di baki sistem lalu memilih **Buka Studio** atau **Keluar**.

---

## Rendering Peta dan Gaya

### T4: Mengapa permintaan WMS 1.3.0 dengan `EPSG:4326` menghasilkan peta bergeser atau kosong?
Berdasarkan spesifikasi resmi OGC WMS 1.3.0, parameter `BBOX` untuk `EPSG:4326` secara ketat mengikuti urutan **lintang lebih dahulu (`ymin,xmin,ymax,xmax`)**, sedangkan WMS 1.1.1 dan `CRS:84` menggunakan **bujur lebih dahulu (`xmin,ymin,xmax,ymax`)**. GeoServer-RS mematuhi standar OGC secara ketat; apabila klien Anda mengharapkan urutan bujur-lintang, gunakan `CRS=CRS:84` atau `VERSION=1.1.1`.

### T5: Apakah label multibahasa (seperti aksara CJK) di dalam kontainer Linux luring akan rusak menjadi kotak kosong?
**Tidak.** Mesin menyertakan font cadangan ringkas secara bawaan serta memindai otomatis font sistem host dan font terkelola pada `<data_dir>/fonts/`. Selain itu, Anda dapat mengunggah font kustom `.ttf`/`.otf` seperti Noto Sans melalui halaman **Ikon dan Font** di Studio agar langsung berlaku.

### T6: Apakah wajar jika terdapat perbedaan kecil pada posisi teks antara kanvas MapLibre dan keluaran WMS sisi server pada pratinjau gaya?
**Ya, hal tersebut sesuai rancangan.** MapLibre GL JS di sisi browser menggunakan perkiraan cepat WebGL SDF, sedangkan mesin `gs-render` sisi server menjalankan penghindaran tabrakan label presisi berbasis `tiny-skia` + `cosmic-text` + `rstar` (rendering otoritatif). Gunakan fitur **Pratinjau Otoritatif Server** atau **Perbandingan Geser** di Studio Peta maupun Studio Gaya untuk memverifikasi hasil akhir sebelum produksi.

---

## Keamanan dan Migrasi

### T7: Bagaimana cara berbagi peta secara aman dari mode desktop kepada rekan satu jaringan LAN?
Saat mengaktifkan **Berbagi LAN** melalui **Pengaturan Sistem** atau menu baki sistem, `gs-server` mengalihkan alamat pengikatan ke `0.0.0.0` dan **secara otomatis mewajibkan autentikasi pada seluruh titik akhir** guna mencegah akses anonim tanpa izin. Selanjutnya, buka halaman **Pengguna dan Kunci** untuk menerbitkan API Key berlingkup hak akses minimum dan batas kedaluwarsa bagi rekan tim Anda.

### T8: Setelah bermigrasi dari GeoServer Java, apakah kode klien QGIS atau OpenLayers lama perlu diubah?
Jalur titik akhir layanan OGC (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts`, serta layanan virtual per ruang kerja) tetap kompatibel sehingga aplikasi peta klien hampir tidak memerlukan perubahan kode. Hanya skrip otomasi manajemen lama yang perlu disesuaikan dari API XML `/geoserver/rest/*` ke API JSON bertipe ketat `/api/v1/*`.
