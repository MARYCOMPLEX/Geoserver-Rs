# Sıkça Sorulan Sorular ve Sorun Giderme (SSS)

## Kurulum ve Başlatma

### S1: GeoServer-RS çalıştırmak için önceden Java, GDAL veya PROJ kurmak gerekir mi?
**Hayır.** Varsayılan derleme, %100 saf Rust ile statik bağlanmış tek bir ikili dosyadır; `geo`, `i_overlay`, `proj4rs` (çevrimdışı EPSG/CGCS2000 kayıt defteri dahil), `tiny-skia`, `cosmic-text` ve SQLite yerleşiktir. Yalnızca çok nadir eski uzaktan algılama veya özel CAD biçimlerini okumanız gerektiğinde `--features gdal-ext` ile isteğe bağlı GDAL bağdaştırıcısını etkinleştirmeniz yeterlidir.

### S2: Başsız sunucuyu (`gs-server`) ilk kez başlattığımda rastgele oluşturulan yönetici parolasını kaydetmeyi unuttum; ne yapmalıyım?
Aşağıdaki CLI komutunu çalıştırarak `admin` parolasını güvenli biçimde yeniden oluşturabilir veya ortam değişkeni üzerinden sıfırlayabilirsiniz (parola Argon2id özetiyle kaydedilir):

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### S3: Windows'ta `gs-desktop.exe` dosyasına çift tıkladığımda neden yeni pencere açılmıyor?
GeoServer-RS Desktop, katalog veritabanının güvenliğini korumak için tek örnek kilidi kullanır. Daha önce pencereyi kapatıp “sistem tepsisinde arka planda çalış” seçeneğini etkinleştirdiyseniz `gs-desktop.exe` dosyasını yeniden açmak mevcut pencereyi öne getirir; ayrıca sistem tepsisindeki simgeye sağ tıklayarak **Çalışma Alanını Aç** veya **Çıkış** seçeneklerini kullanabilirsiniz.

---

## Harita Çizimi ve Stiller

### S4: WMS 1.3.0 ile `EPSG:4326` istendiğinde harita neden kayık veya boş görünüyor?
Resmi OGC WMS 1.3.0 belirtimine göre `EPSG:4326` için `BBOX` kesin olarak **enlem öncelikli (`ymin,xmin,ymax,xmax`)** sırasını izler; buna karşılık WMS 1.1.1 ve `CRS:84` **boylam önceliklidir (`xmin,ymin,xmax,ymax`)**. GeoServer-RS, OGC standartlarına sıkı biçimde uyar; istemciniz boylam öncelikli sıra bekliyorsa `CRS=CRS:84` veya `VERSION=1.1.1` kullanın.

### S5: Çevrimdışı Linux kapsayıcılarında çok dilli harita etiketleri boş kare (tofu) olarak görünür mü?
**Hayır.** Motor varsayılan olarak sıkıştırılmış yedek yazı tiplerini gömülü biçimde içerir ve ana sistemin yazı tipleri ile `<data_dir>/fonts/` altındaki yönetilen yazı tiplerini otomatik tarar; ayrıca Studio içindeki **Simgeler ve Yazı Tipleri** sayfasından özel `.ttf`/`.otf` yazı tiplerini yükleyip anında etkinleştirebilirsiniz.

### S6: Stil önizlemesinde MapLibre tuvali ile sunucu WMS çıktısı arasında etiket konumunda küçük farklar olması normal midir?
**Evet, beklenen bir durumdur.** Tarayıcı tarafındaki MapLibre GL JS hızlı yaklaşık çizim için WebGL SDF kullanırken, sunucu tarafındaki `gs-render` kesin çakışma önleme için `tiny-skia` + `cosmic-text` + `rstar` yetkili çizim hattını çalıştırır. Üretim çıktısını piksel düzeyinde doğrulamak için **Harita Stüdyosu** veya **Stil Stüdyosu** içindeki **yetkili sunucu önizlemesi / kaydırmalı karşılaştırma** özelliğini kullanın.

---

## Güvenlik ve Geçiş

### S7: Masaüstü uygulamasındaki haritaları yerel ağdaki (LAN) ekip arkadaşlarımla güvenli biçimde nasıl paylaşırım?
**Sistem Ayarları** veya sistem tepsisinden **Yerel Ağ Paylaşımı** açıldığında `gs-server` dinleme adresini `0.0.0.0` olarak değiştirir ve yetkisiz anonim erişimi engellemek için **tüm uç noktalarda kimlik doğrulamayı zorunlu kılar**. **Kullanıcılar ve Anahtarlar** sayfasından ekip arkadaşlarınıza en az yetki kapsamlı ve süreli API Key üretebilirsiniz.

### S8: Klasik Java GeoServer'dan geçiş yaptıktan sonra mevcut QGIS / OpenLayers kodlarımızı değiştirmemiz gerekir mi?
OGC servis uç noktası yolları (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` ve çalışma alanı sanal servisleri) uyumlu kaldığı için harita istemcileri neredeyse sıfır değişiklikle geçiş yapabilir. Yalnızca eski XML tabanlı `/geoserver/rest/*` otomasyon betiklerinin güçlü tipli JSON `/api/v1/*` yönetim arayüzüne uyarlanması gerekir.
