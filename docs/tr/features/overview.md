# Tüm Özellikler ve Canlı Ekran Görüntüsü Rehberi

Bu bölüm, **gerçek çalışan saf Rust `gs-server` mekansal motoruna bağlı olarak yakalanmış 25 yüksek çözünürlüklü ekran görüntüsü** eşliğinde GeoServer-RS Studio'nun tüm 22 temel işlev modülünü (hem koyu hem açık temada) kapsamlı biçimde tanıtır. Ekran görüntülerinde yer alan çalışma alanları, veri depoları, 24 vektör/raster katman, 4 bileşik katman grubu, 27 SLD stili ve 13 mekansal erişim kontrolü (ACL) kuralının tamamı canlı bir `gs-server` örneğinden sunulmaktadır; **sahte (mock) veri ve harici CDN isteği sıfırdır**.

---

## Modül Gezinme Haritası

| Kategori | Temel Sayfalar | Öne Çıkan Yetenekler | Ayrıntılı Rehber |
| :--- | :--- | :--- | :--- |
| **Çalışma Tezgahı** | Ana Kontrol Paneli, Veri İçe Aktarma | 3 adımlı başlangıç rehberi, sürükle-bırak sıfır kopyalamalı kayıt, tek tıkla OGC adresi kopyalama, açık/koyu tema | [Ayrıntıları İncele](/tr/features/dashboard-and-import) |
| **Haritalama ve Stil** | Harita Stüdyosu, Stil Stüdyosu | Çoklu katman bindirme, kaydırmalı karşılaştırma, piksel düzeyinde detay sorgulama, çift yönlü SLD / MapLibre dönüştürme, sınıflandırma sihirbazı | [Harita Stüdyosu](/tr/features/map-studio) · [Stil Stüdyosu](/tr/features/style-studio) |
| **Mekansal Katalog** | Çalışma Alanları, Veri Depoları, Katmanlar, Katman Grupları, Simgeler ve Yazı Tipleri | Birleşik vektör/raster/döşeme deposu yönetimi, otomatik CRS algılama, sınır hesaplama, bileşik katman grupları ve çevrimdışı sembol/yazı tipleri | [Ayrıntıları İncele](/tr/features/catalog-management) |
| **Önbellek ve Operasyon** | Döşeme Önbelleği, Arka Plan Görevleri | L1/L2 çok katmanlı önbellek, 3×3 Metatile, ızgara kümesi (GridSet) yönetimi, Seed/Truncate ön ısıtma ve canlı SSE ilerleme günlükleri | [Ayrıntıları İncele](/tr/features/tile-cache-and-tasks) |
| **Senkronizasyon ve Geçiş** | Küme Senkronizasyonu, Klasik Sürüm Geçişi, Yapılandırma Anlık Görüntüleri | Yerel masaüstünden uzak kümeye Diff/Apply artımlı senkronizasyon, Java `data_dir` tek tıkla geçiş, GitOps YAML anlık görüntüleri | [Ayrıntıları İncele](/tr/features/cluster-sync-and-snapshots) |
| **Protokol Hata Ayıklama** | OGC Protokol Deneme Konsolu | Etkileşimli WMS / WFS / WCS / WMTS / OGC API istek oluşturucu, anlık harita önizleme ve GeoJSON/XML inceleme | [Ayrıntıları İncele](/tr/features/ogc-protocols) |
| **Güvenlik Yönetişimi** | Mekansal Erişim Kontrolü (ACL), Güvenlik Merkezi | RBAC kullanıcı/rol/API Key yönetimi, çokgen çit kırpma ve satır düzeyinde CQL2 filtreleme, kural simülatörü, denetim günlükleri | [Ayrıntıları İncele](/tr/features/security-and-acl) |
| **İzleme ve Ayarlar** | Servis Anahtarları, Sistem Ayarları, İzleme ve Tanılama, Hakkında, Oturum Açma | Protokol bazlı ince kotalar ve açma/kapama, Prometheus metrikleri, kesintisiz günlük düzeyi ayarı, çift kipli kimlik doğrulama | [Ayrıntıları İncele](/tr/features/observability-and-settings) |

---

## Açık ve Koyu Çift Tema Tasarımı

GeoServer-RS Studio, **Obsidyen Koyu (`#080C12`)** ve **yüksek kontrastlı WCAG AA Gündüz Açık (`#F3F5F8`)** olmak üzere iki eksiksiz tasarım belirteci (design token) kümesiyle gelir; gömülü açık kaynaklı değişken yazı tipleri (`Inter Variable`, `Noto Sans SC Variable`, `JetBrains Mono Variable`) ile üst gezinme çubuğundan sayfa yenilenmeden tek tıkla geçiş yapılabilir:

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/tr/01-dashboard-dark.webp" alt="Koyu tema ana kontrol paneli" />
    <div class="gs-shot-caption">Obsidyen Koyu tema (uzun süreli kartografya çalışmaları için göz yormayan tasarım)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/tr/02-dashboard-light.webp" alt="Açık tema ana kontrol paneli" />
    <div class="gs-shot-caption">WCAG AA Açık tema (aydınlık ofis ortamlarında yüksek okunabilirlik)</div>
  </div>
</div>

---

## Genel Etkileşim Kısayolları

- **Genel Komut Paleti (`Ctrl + K` / `Cmd + K`)**: Herhangi bir sayfadayken bu kısayolla tüm katmanlar, stiller, çalışma alanları ve yönetim görünümleri arasında bulanık arama yaparak doğrudan hedef sayfaya geçebilirsiniz.
- **Üst Çubuk Örnek Seçici**: Masaüstü kipinde **yerleşik yerel motor** ile dilediğiniz sayıda **uzak test veya üretim `gs-server` örneği** arasında tek tıkla geçiş yapabilirsiniz.
- **Alt Canlı Durum Çubuğu**: Motor bağlantı durumunu, katalog revizyon numarasını (`rev`), etkin harita CRS bilgisini, imleç koordinatlarını, yakınlaştırma düzeyini ve tek tıkla açılan **canlı tanılama konsolunu** sürekli olarak gösterir.
