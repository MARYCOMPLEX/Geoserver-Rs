# Mekansal Katalog Yönetimi (Çalışma Alanları / Veri Depoları / Katmanlar / Katman Grupları / Kaynak Kütüphanesi)

GeoServer-RS, CBS alanında rüştünü ispatlamış **Çalışma Alanı (`Workspace`) -> Veri Deposu (`Store`) -> Katman (`Layer`) -> Katman Grubu (`LayerGroup`)** dört katmanlı mekansal katalog modelini sürdürür. Üstveriler tek makinede ve masaüstünde **SQLite WAL**, yüksek erişilebilirlikli kümelerde ise **PostgreSQL** içinde kalıcı olarak saklanır; okuma tarafında `ArcSwap<CatalogSnapshot>` sayesinde **tamamen kilitsiz, nanosaniye düzeyinde eşzamanlı anlık görüntü okuması** gerçekleştirilir.

---

## 1. Çalışma Alanı Yönetimi (`/workspaces`)

![Çalışma alanı yönetimi ekran görüntüsü](/images/tr/08-workspaces.webp)

- **Birleşik Ad Alanı Bağlaması**: Her çalışma alanı benzersiz bir `namespace_uri` ile eşlenir ve otomatik olarak kendisine özgü sanal servis uç noktaları (`/geoserver/{workspace}/wms`, `/geoserver/{workspace}/wfs` vb.) oluşturur.
- **Varsayılan ve Yalıtılmış Çalışma Alanı (`isolated`)**: Varsayılan çalışma alanı OGC isteklerinde çalışma alanı önekini atlamaya izin verir; yalıtılmış kip açıldığında kaynaklar yalnızca o çalışma alanının özel sanal servis uç noktalarından görünür hale gelir ve çok kiracılı (multi-tenant) izolasyon sağlar.

---

## 2. Veri Deposu Yönetimi (`/stores`)

![Veri deposu yönetimi ekran görüntüsü](/images/tr/09-stores.webp)

- **Birleşik Çok Biçimli Depolama Soyutlaması**: Vektör, raster, görüntü mozaiği, önceden dilimlenmiş döşeme ve zincirleme uzak OGC servis veri depolarının tamamını tek listede yönetir (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles, Cascading WMS/WMTS/WFS).
- **Bağlantı Testi ve Yerinde Tarama**: Tek tıkla bağlantı testi, veri deposundaki yerel tablo ve katmanların otomatik listelenmesi ile toplu tek tık yayımlama (`batch-publish`) özelliklerini sunar.
- **Şifreli Kimlik Bilgisi Koruması**: Tüm veritabanı parolaları ve harici servis anahtarları **AES-256-GCM** ile şifrelenerek saklanır; API yanıtlarında maskelenir ve hiçbir zaman ön yüze düz metin olarak döndürülmez.

---

## 3. Katman Yönetimi (`/layers`)

![Katman yönetimi ekran görüntüsü](/images/tr/10-layers.webp)

- **Kapsamlı Katalog Arama ve Çok Boyutlu Filtreleme**: Çalışma alanı, veri deposu, katman türü (vektör / raster / döşeme) ve etkinleştirme durumuna göre hızlı süzme sağlar; tabloda tam nitelikli ad (`ws:layer`), koordinat referans sistemi (`CRS`), varsayılan stil ve sınır durumu net biçimde görüntülenir.
- **İnce Ayrıntılı Yayımlama Yapılandırması**: Katman ayrıntılarında CRS yeniden projeksiyon politikası, yerel ve coğrafi sınırlayıcı kutuların tek tıkla yeniden hesaplanması (`compute-bounds`), zaman/yükseklik boyutları (`TIME`/`ELEVATION`), öznitelik alanı süzme ve SQL View parametre düzenli ifade doğrulaması yapılandırılabilir.
- **Tek Tıkla Bağlantılı Önizleme**: Her katman satırında doğrudan **Harita Stüdyosu** ve **Stil Stüdyosu** ekranlarına açılan kısayollar bulunur.

---

## 4. Katman Grubu Yönetimi (`/layer-groups`)

![Katman grubu yönetimi ekran görüntüsü](/images/tr/11-layer-groups.webp)

- **Bileşik Altlık Harita Orkestrasyonu**: Birden çok vektör veya raster katman ya da alt katman grubu, belirlenen çizim sırasına göre birleştirilip dış dünyaya tek bir mantıksal katman olarak yayımlanabilir.
- **5 OGC LayerGroup Kipinin Tamamı**: `SINGLE` (tek birleştirilmiş katman), `OPAQUE` (opak kapsayıcı), `NAMED` (ağaç olarak genişletilebilir), `CONTAINER` (yalnızca katalog kapsayıcısı) ve `EO` (Yer Gözlem kipi) tam olarak desteklenir; canlı bileşik harita önizlemesi ve birleşik lejant üretimi sunulur.

---

## 5. Simge ve Çevrimdışı Yazı Tipi Kütüphanesi (`/resources`)

![Simge ve çevrimdışı yazı tipi kütüphanesi ekran görüntüsü](/images/tr/12-resources.webp)

- **Çevrimdışı Kartografya Varlıklarının Merkezi Yönetimi**: SVG/PNG nokta sembollerini, özel `.ttf`/`.otf` yazı tipi dosyalarını ve `GetFeatureInfo` için MiniJinja şablonlarını tek merkezde barındırır.
- **Eksik Karakter Karesi Olmayan Çevrimdışı Garanti**: Motor, yönetilen yazı tiplerini gömülü açık kaynaklı yedek yazı tipleriyle birleştirerek `cosmic-text` dizgi motoruna kaydeder ve `/fonts/{fontstack}/{range}.pbf` ile `/sprites/{style}` uç noktaları üzerinden çevrimdışı olarak sunar.
