# Sürüm Değişiklik Günlüğü

Bu sayfa GeoServer-RS'nin resmi sürümlerindeki önemli işlevsel gelişmeleri, mimari yükseltmeleri ve güvenlik düzeltmelerini kaydeder ([Keep a Changelog](https://keepachangelog.com/en/1.1.0/) biçimini izler).

---

## `v0.1.0` — 2026-12-06 (İlk Tam Açık Kaynak Önizleme Sürümü)

### Temel Mekansal Motor (`gs-server` ve 16 Crate)
- **Saf Rust Mekansal Çekirdek**: `gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api` ve `gs-migrator` modüllerinin tamamı varsayılan olarak sıfır JVM ve sıfır harici dinamik kütüphane bağımlılığıyla tamamlandı.
- **Eksiksiz OGC Protokol Yığını**: WMS 1.1.1/1.3.0, WFS 1.1/2.0 (WFS-T işlemsel yazma dahil), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 ve modern OGC API (Features / Tiles / Maps / Styles / Coverages / Processes) desteği sağlandı.
- **Yerleşik Döşeme Önbelleği ve Yüksek Eşzamanlılık Koruması**: `gs-tilecache` (L1 `moka` + L2 disk/MBTiles/S3, 3×3 Metatile Singleflight, WFS-T otomatik önbellek geçersizleştirme) ve `ArcSwap<CatalogSnapshot>` kilitsiz katalog okuma mekanizması eklendi.
- **Güvenlik ve Mekansal Erişim Kontrolü (Spatial ACL)**: Argon2id parola özetleme, JWT / API Key / Basic / OIDC kimlik doğrulama zinciri, akış tabanlı mekansal erişim kontrolü (satır düzeyinde CQL2 + sütun izin listesi + çokgen kırpma) ve uçtan uca denetim günlükleri geliştirildi.
- **Klasik Sürüm Geçiş Doğrulaması**: Klasik Java GeoServer `data/release` referans veri kümesi üzerinde test edilerek çalışma alanları, vektör/raster veri depoları, katman grupları, SLD stilleri ve OGC harita çıktısı uyumluluğu doğrulandı.

### Çift Kipli Masaüstü İş İstasyonu ve Studio 2.0 Arayüzü (`gs-desktop` ve `ui/`)
- **Tauri v2 Yerel Masaüstü Kabuğu**: `gs-server --child` sürecini bağımsız alt süreç olarak yönetir; `stdin` güvenli belirteç el sıkışması, sıfır kopyalamalı yerel dosya kaydı, sistem tepsisinde çalışma, pencere odak geri yükleme ve yerel ağ (LAN) güvenli paylaşımı sunar.
- **Modern Studio 2.0 Arayüzü**: **Obsidyen Koyu** ve **WCAG AA Açık** çift temasıyla 22 temel işlev görünümü, 3 adımlı başlangıç paneli, 236px net gruplandırılmış kenar çubuğu, genel komut paleti (`Ctrl+K`) ve alt tanılama konsolu sıfırdan tasarlandı.
- **%100 Çevrimdışı Açık Kaynaklı Değişken Yazı Tipleri**: `Inter Variable` (`opsz` optik boyut destekli), `Noto Sans SC Variable` ve `JetBrains Mono Variable` (tümü SIL OFL 1.1 lisanslı) yerel olarak paketlendi ve CI sıfır dış bağlantı denetiminden geçirildi.
- **Hata Bildirimi ve Dayanıklılık İyileştirmeleri**: JSON olmayan ham HTML ağ geçidi hataları filtrelendi ve hata türüne göre Toast yinelenme önleme eklendi; arka uç çevrimdışı veya yeniden başlatılırken oluşan bildirim taşmaları giderildi.

### Dokümantasyon ve Açık Kaynak Mühendislik Altyapısı
- **VitePress** tabanlı resmi statik dokümantasyon sitesi (`docs/`) ve otomatik **GitHub Pages** dağıtım iş akışı (`.github/workflows/docs.yml`) eklendi; 25 canlı ekran görüntüsü ve çok dilli açık kaynak dokümantasyon oluşturuldu.
