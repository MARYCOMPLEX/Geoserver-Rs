# Proje Tanıtımı ve Temel Avantajlar

**GeoServer-RS**, **tamamen saf Rust diliyle sıfırdan temiz oda (clean-room) yaklaşımıyla geliştirilmiş** yeni nesil açık kaynaklı bir mekansal veri sunucusu ve çift kipli masaüstü CBS iş istasyonudur. Modern bulut-yerel kümeler ve kamu/kurumsal çevrimdışı iç ağ ortamları için tasarlanmıştır; başlıca klasik OGC coğrafi bilgi servisi protokollerini ve yeni nesil OGC API belirtimlerini eksiksiz biçimde uygular ve açık/koyu çift temalı modern **GeoServer-RS Studio** görsel çalışma ortamını sunar.

> [!NOTE] Temiz Oda ve Açık Kaynak Lisans Beyanı
> GeoServer-RS, kamuya açık OGC standart belirtimlerine sıkı biçimde uyularak bağımsız olarak yazılmış bir temiz oda (clean-room) uygulamasıdır; resmi OSGeo Java GeoServer projesi (GPL-2.0) ile **hiçbir kurumsal bağlılığı, türetme ilişkisi veya kod paylaşımı yoktur**. Proje, ticari kullanıma elverişli **Apache-2.0 OR MIT** çift açık kaynak lisansı altında yayımlanmaktadır. Ayrıntılı uyumluluk politikası için bkz. [Temiz Oda Geliştirme Politikası (EN)](/CLEAN_ROOM_POLICY).

---

## Neden GeoServer-RS?

Geleneksel Java tabanlı CBS sunucuları; kaynak tüketimi, soğuk başlatma süresi, çevrimdışı kurulum karmaşıklığı, çok düğümlü tutarlılık ve masaüstü etkileşim deneyimi açısından uzun süredir devam eden mühendislik sorunları barındırır. GeoServer-RS, bu sorunları temel mimari düzeyinde yeniden ele alır:

| Karşılaştırma Boyutu | Geleneksel Java CBS Sunucusu | GeoServer-RS (Saf Rust) |
| :--- | :--- | :--- |
| **Çalışma Zamanı ve Bağımlılıklar** | JDK, Tomcat, JAI ve harici dinamik kütüphaneler gerektirir | **Tek ikili statik derleme**; varsayılan olarak sıfır JVM ve harici GDAL/PROJ dinamik kütüphanesi (isteğe bağlı `gdal-ext`) |
| **Başlatma Süresi ve Bellek** | 10–30 saniye soğuk başlangıç, boşta 1–2 GB yığın belleği | **Milisaniye düzeyinde soğuk başlangıç**, boşta yalnızca onlarca MB bellek, çöp toplama (GC) duraklaması yok |
| **Çevrimdışı İç Ağ Kurulumu** | Genellikle harici eklentiler ve dış kaynaklı yazı tipi/ön yüz bağlantıları gerektirir | **%100 çevrimdışı paketleme** (Studio UI, MapLibre, Monaco, açık kaynak yazı tipleri, EPSG kütüphanesi, altlık harita); CI sıfır dış URL doğrulaması |
| **Ürün Biçimi** | Yalnızca Web yönetim paneli | **Yerel masaüstü iş istasyonu (`gs-desktop`) + başsız sunucu (`gs-server`) çift kipi**; yerelde harita hazırlayıp tek tıkla üretim kümesine senkronizasyon |
| **Katalog ve Eşzamanlılık Kilidi** | Diske dağılmış XML dosyaları ve genel yapılandırma kilidi | **SQLite WAL / PostgreSQL** + `ArcSwap<CatalogSnapshot>` kilitsiz atomik anlık görüntü okuması; kümede `LISTEN/NOTIFY` gerçek zamanlı eşitleme |
| **Stil Mühendisliği Deneyimi** | Klasik düz metin formlarında SLD düzenleme | Birleşik `StyleIR` çekirdeği; **görsel sınıflandırma sihirbazı + çift yönlü SLD / MapLibre dönüştürme + tanılama raporu + yetkili önizleme + sürüm geri alma** |
| **Mekansal Güvenlik Yönetişimi** | Harici GeoFence eklentisi kurulumu gerektirir | **Çekirdek düzeyinde yerleşik Mekansal Erişim Kontrolü (Spatial ACL)**; satır düzeyinde CQL2, sütun izin listesi ve çokgen çit kırpma tüm WMS/WFS/WMTS/WCS/OGC API uç noktalarında geçerli |
| **Açık Kaynak Lisansı** | GPL-2.0 (güçlü copyleft kısıtlamaları) | **Apache-2.0 / MIT çift lisansı** (ticari entegrasyon ve ikincil geliştirmeye uygun) |

---

## Temel Teknoloji Yığınına Genel Bakış

- **Eşzamansız Servis ve Yönetim Katmanı**: `tokio`, `axum`, `tower`, `rustls` (yerleşik HTTPS sertifikası kesintisiz yenileme), OpenAPI 3.1 ve çevrimdışı Scalar API dokümantasyonu
- **Saf Rust Mekansal Motor**: `geo`, `i_overlay` (yüksek performanslı çokgen kırpma ve Boole işlemleri), `rstar` (mekansal R-Tree dizini ve etiket çakışma önleme), `proj4rs` (gömülü EPSG / CGCS2000 projeksiyon dönüşümü)
- **Vektör ve Raster İşleme**: `tiny-skia` (kenar yumuşatmalı vektör çizimi), `cosmic-text` (çok dilli glif dizgisi ve çizgi boyunca etiketleme), yerel GeoTIFF/COG/Shapefile/GeoPackage/FlatGeobuf/GeoParquet/PostGIS/PMTiles/MBTiles okuyucuları
- **Yerleşik Döşeme Önbelleği Motoru (`gs-tilecache`)**: 3×3 Metatile birleştirme ve Singleflight yığılma koruması, `moka` L1 bellek önbelleği + yerel disk / MBTiles / S3 `object_store` L2 kalıcı önbelleği, WFS-T yazma sonrası otomatik geçersizleştirme
- **Masaüstü Kabuğu ve Ön Yüz Studio**: Tauri v2 yerel masaüstü kabuğu (bağımsız `gs-server` alt sürecini denetler) + React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Düzenleyici + çevrimdışı açık kaynaklı değişken yazı tipleri (`Inter Variable`, `Noto Sans SC Variable`, `JetBrains Mono Variable`)

---

## Sonraki Adımlar

- 5 dakika içinde kurup ilk katmanınızı yayımlamak için bkz. [5 Dakikada Hızlı Başlangıç](/tr/guide/quick-start)
- Yazılımın 22 temel modülünü gerçek ekran görüntüleriyle incelemek için bkz. [Tüm Özellikler Rehberi](/tr/features/overview)
- Masaüstü ve sunucu kiplerinin nasıl seçileceğini ve birlikte nasıl kullanılacağını öğrenmek için bkz. [Masaüstü İş İstasyonu ve Sunucu Mimarisi](/tr/guide/desktop-vs-server)
- Mevcut Java GeoServer ortamından geçiş planlıyorsanız bkz. [Java GeoServer'dan Geçiş](/tr/guide/migration)
