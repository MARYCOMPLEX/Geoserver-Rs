# Ana Kontrol Paneli ve Tek Tıkla Veri İçe Aktarma

GeoServer-RS Studio, mekansal veri sunucularıyla ilk kez karşılaşan kullanıcılar için öğrenme eşiğini radikal biçimde düşürecek şekilde tasarlanmıştır: geleneksel CBS yönetim panellerindeki karmaşık çok katmanlı form menüleri yerine sistem açıldığında doğrudan **“Veri İçe Aktar -> Haritayı İncele ve Biçimlendir -> Standart Servisleri Yayımla” üç adımlı başlangıç paneli** sunulur.

---

## 1. Ana Kontrol Paneli (Koyu ve Açık Çift Tema)

### Koyu Tema Ekran Görüntüsü

![GeoServer-RS Studio koyu tema ana kontrol paneli](/images/tr/01-dashboard-dark.webp)

### Açık Tema Ekran Görüntüsü

![GeoServer-RS Studio açık tema ana kontrol paneli](/images/tr/02-dashboard-light.webp)

### Arayüz Bölümleri

1. **Net Gruplandırılmış Sol Gezinme Menüsü (236px sabit genişlik)**:
   - **Çalışma Tezgahı**: Ana Kontrol Paneli, Veri İçe Aktarma ve Yayımlama, Harita Stüdyosu, Stil Stüdyosu
   - **Mekansal Veriler**: Çalışma Alanları, Veri Depoları, Katman Yönetimi, Katman Grupları, Simgeler ve Yazı Tipleri
   - **Servisler ve Operasyon**: Döşeme Önbelleği, Arka Plan Görevleri, Küme Senkronizasyonu, Klasik Sürüm Geçişi, Yapılandırma Anlık Görüntüleri, OGC Protokol Hata Ayıklama
   - **Sistem Yönetişimi**: Mekansal Erişim Kontrolü, Kullanıcılar ve Anahtarlar, Servisler ve Ayarlar, İzleme ve Hakkında
2. **Üstteki 3 Adımlı Hızlı Başlangıç Kartları**:
   - **1. Adım (Yerel Harita Verisi İçe Aktarma)**: Sürükle-bırak ve sıfır kopyalamalı yayımlama sihirbazına doğrudan açılır; dosyaları doğrudan kart alanına bırakarak içe aktarmayı başlatabilirsiniz.
   - **2. Adım (Haritayı Görüntüleme ve Stil Tasarlama)**: Tek tıkla etkileşimli Harita Stüdyosu veya Stil Stüdyosu ekranına geçer.
   - **3. Adım (Dışa Yayımlama ve Dağıtım)**: Protokol deneme konsoluna ve küme senkronizasyonuna hızlı erişim sağlar.
3. **Temel Çalışma Durumu KPI Kartları (Dört Eşit Simetrik Kart)**: Çalışma alanları ve veri depoları sayısını, yayımlanmış katman sayısı ile katalog revizyon numarasını (`rev`), toplam harita stili sayısını ve yerleşik döşeme önbelleği isabet oranı ile kapasite kullanımını anlık olarak özetler.
4. **Mekansal Katmanlarım ve Standart Harita Servis Adresleri (50/50 Simetrik İki Sütun)**:
   - Sol sütun son etkin katmanları listeler; herhangi birine tıklandığında katman doğrudan Harita Stüdyosu üzerinde önizleme için açılır.
   - Sağ sütun **WMS 1.3.0 / WFS 2.0.0 / WMTS 1.0.0 / OGC API Features** standart uç nokta adreslerini ve tek tıkla kopyalama düğmelerini sunar; bu adresler doğrudan QGIS, OpenLayers, MapLibre veya Leaflet istemcilerine yapıştırılabilir.

---

## 2. Tek Tıkla Veri İçe Aktarma ve Sıfır Kopyalamalı Yerel Kayıt (`/import`)

![Tek tıkla veri içe aktarma sihirbazı ekran görüntüsü](/images/tr/03-import-wizard.webp)

### Desteklenen Veri Biçimleri (Varsayılan Saf Rust, GDAL Gerektirmez)

| Kategori | Desteklenen Biçimler | Açıklama |
| :--- | :--- | :--- |
| **Vektör Dosyaları** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Öznitelik şemasını, geometri türünü ve mekansal referansı (`.prj` / `.cpg` karakter kodlaması dahil) otomatik olarak algılar |
| **Raster Görüntüleri** | GeoTIFF / COG (`.tif`/`.tiff`), ImageMosaic mozaik dizinleri | Çok bantlı RGB, tek bantlı DEM yükselti verileri, piramit önizlemeleri ve NoData saydamlık kanalını destekler |
| **Önceden Dilimlenmiş Paketler** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Yeniden çizim yapmadan vektör ve raster döşemelerini doğrudan aktarır |
| **Mekansal Veritabanları** | PostgreSQL / PostGIS | Veri depoları sayfasından doğrudan bağlanır; büyük tablolarda akış tabanlı sorgulama ve WFS-T işlemsel yazma destekler |

### Masaüstü ve Web Tarayıcısı Çift Kipli İçe Aktarma Mekanizması

- **Masaüstü İş İstasyonu (`gs-desktop`) — Sıfır Kopyalamalı Yerel Kayıt**: Gigabayt boyutundaki yerel GeoTIFF veya GeoPackage dosyaları seçildiğinde ya da sürüklendiğinde Tauri yerel dosya yolu aktarımıyla doğrudan mevcut disk yolu kaydedilir; **dosya kopyalanmaz, çift disk alanı harcanmaz** ve saniyeler içinde yayımlanır.
- **Web Tarayıcısı Kipi — Parçalı Devam Ettirilebilir Yükleme**: `/api/v1/import/uploads` üzerinden parçalı yükleme ve SHA-256 bütünlük doğrulaması uygular; Shapefile ZIP arşivlerini otomatik açar ve tek adımda veri deposu oluşturma, sınırlayıcı kutu hesaplama ve katman yayımlama işlemlerini tamamlar.
