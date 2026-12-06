# Etkileşimli Harita Stüdyosu

**Harita Stüdyosu (Map Studio)**; günlük kartografya doğrulaması, çoklu katman sıralama denetimi ve detay özniteliği sorgulaması için bütünleşik bir etkileşimli harita tuvalidir. Altyapısında yerel çevrimdışı paketlenmiş **MapLibre GL JS** ile saf Rust `gs-render` sunucusunun canlı **WMS / MVT döşemelerini** birleştirir; hem GPU donanım hızlandırmasını hem de GPU bulunmayan ortamlarda otomatik olarak yetkili sunucu çizimine geri dönüşü destekler.

---

## Canlı Arayüz Görünümleri (Koyu ve Açık Çift Tema)

### Koyu Tema Ekran Görüntüsü

![Etkileşimli Harita Stüdyosu koyu tema ekran görüntüsü](/images/tr/04-map-studio-dark.webp)

### Açık Tema Ekran Görüntüsü

![Etkileşimli Harita Stüdyosu açık tema ekran görüntüsü](/images/tr/05-map-studio-light.webp)

---

## Öne Çıkan Yetenekler

1. **Çoklu Katman Bindirme ve Canlı Görünürlük Kontrolü**:
   - Sol katman ağacından yayımlanmış herhangi bir vektör/raster katman veya katman grubu etkinleştirilebilir; katman çizim sırası, saydamlık kaydırıcısı ve bağlı stil dinamik olarak değiştirilebilir, ayrıca tek tıkla hedef katmanın sınırlarına yakınlaştırma (Zoom to Layer) yapılabilir.
2. **İstemci Önizlemesi ve Yetkili Sunucu Çizimi Kaydırmalı Karşılaştırması (Swipe)**:
   - Tek tıkla bölünmüş ekran kaydırmalı karşılaştırma kipi açılabilir; aynı katmanın farklı stil sürümleri veya WebGL vektör döşemeleri ile sunucu taraflı `tiny-skia` yetkili WMS raster çıktısı yan yana sürüklenerek karşılaştırılır ve üretim ortamında piksel düzeyinde tutarlılık güvence altına alınır.
3. **Piksel Düzeyinde Detay Özniteliği Sorgulama (`GetFeatureInfo`)**:
   - Harita tuvalinde herhangi bir detaya tıklandığında otomatik olarak OGC WMS `GetFeatureInfo` isteği tetiklenir (sunucu etkin sembol boyutuna göre isabet tampon yarıçapını otomatik genişletir; hem vektör detaylarını hem raster bant piksel değerlerini örnekler) ve sağdaki açılır panelde yapılandırılmış öznitelik tablosu gösterilir.
4. **CQL2 Canlı Dinamik Filtreleme**:
   - Alt veriyi değiştirmeden veya yeni bir katman oluşturmadan doğrudan çalışma alanında standart `CQL2` filtre ifadeleri (örneğin `PERSONS > 5000000` veya mekansal yüklem `S_INTERSECTS(...)`) girilerek tuvaldeki detaylar anlık olarak süzülebilir.
5. **Yüzer Cam Görünümlü CBS HUD Göstergesi ve Hızlı Paylaşım**:
   - Etkin koordinat referans sistemini (`EPSG:3857` / `EPSG:4326`), imlecin anlık enlem/boylam değerini, OGC standart ölçek paydasını ve yakınlaştırma düzeyini gerçek zamanlı gösterir.
   - Etkin görünüme ait WMS / WMTS / XYZ / TileJSON bağlantılarını tek tıkla kopyalamayı veya doğrudan QGIS içinde açılabilen yerel **QGIS (`.qgs`)** proje dosyası dışa aktarmayı destekler.
