# Masaüstü İş İstasyonu ve Sunucu Çift Kipli Mimarisi

GeoServer-RS'nin en belirgin mühendislik özelliklerinden biri **“tek bir saf Rust mekansal motoruyla birbirini tamamlayan iki çalışma kipi”** yaklaşımıdır. İster kişisel dizüstü bilgisayarınızda yerel olarak harita tasarlayın, ister veri merkezinde yüksek erişilebilirlikli bir küme işletin; geometri hesaplaması, stil derlemesi, harita çizimi, mekansal erişim kontrolü ve OGC protokol işleme kodları **%100 ortaktır**. Böylece yerelde tasarlanan haritanın üretim ortamında farklı görünmesi gibi klasik tutarsızlıklar tamamen ortadan kalkar.

---

## Çift Kipli Mimari Karşılaştırması

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                     GeoServer-RS Studio (React 19 UI)                      │
│  Tek Açık/Koyu Arayüz · %100 Çevrimdışı Paket · Açık Kaynak Değişken Font  │
└───────────────────┬────────────────────────────────────┬───────────────────┘
                    │ Tauri IPC + 127.0.0.1 Geçici Port  │ Aynı Kaynak HTTP/S
                    ▼                                    ▼
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│  Kip A: Yerel Masaüstü İstasyonu   │   │  Kip B: Başsız Sunucu / Küme       │
│  gs-desktop (Tauri v2 Kabuğu)      │   │  gs-server (Tek İkili Dosya)       │
├────────────────────────────────────┤   ├────────────────────────────────────┤
│ • gs-server --child alt süreci     │   │ • Linux, Windows veya K8s uyumlu   │
│ • stdin ile CSPRNG oturum jetonu   │   │ • SQLite WAL / PostgreSQL katalog  │
│ • Sıfır kopyalamalı yerel kayıt    │   │ • LISTEN/NOTIFY küme sıcak eşleme  │
│ • Sistem tepsisi ve LAN paylaşımı  │   │ • Yerel systemd / Windows servisi  │
│ • Tek tıkla QGIS (.qgs) dışa aktar │   │ • Gömülü rustls TLS ve Prometheus  │
└───────────────────┬────────────────┘   └───────────────────▲────────────────┘
                    │                                        │
                    └──── Küme Senkronizasyonu (/api/v1/sync/*) ──┘
                        Diff Önizleme · Çakışma Denetimi · Atomik Uygula
```

---

## Kullanım Senaryoları ve Kip Seçim Rehberi

| Boyut | Yerel Masaüstü İş İstasyonu (`gs-desktop`) | Başsız Sunucu / Küme (`gs-server`) |
| :--- | :--- | :--- |
| **Hedef kullanıcılar** | CBS kartografları, uzaktan algılama ve mekansal veri analistleri, ön yüz/arka yüz geliştiricileri | Sistem yöneticileri, CBS platform mimarları, kurumsal harita servisi işletmecileri |
| **Başlatma modeli** | Çalıştırılabilir dosyaya çift tıklama; gömülü `gs-server` alt sürecini otomatik yönetir | CLI, `systemd`, Windows Hizmeti, Docker veya Helm |
| **Veri içe aktarma** | İşletim sistemi yerel dosya seçicisi ve **sıfır kopyalamalı yerel yol kaydı** | Tarayıcıdan parçalı devam ettirilebilir yükleme, sunucu dizini bağlama, doğrudan PostGIS bağlantısı |
| **Varsayılan güvenlik politikası** | Rastgele portta `127.0.0.1` dinler ve `stdin` üzerinden geçici oturum belirteci alır; yerel ağ paylaşımı açıldığında kimlik doğrulamayı zorunlu kılar | Varsayılan olarak zorunlu kimlik doğrulama (JWT / API Key / Basic / OIDC) ve kesintisiz TLS sertifika yenileme |
| **Arıza koruması ve güvenli kip** | Üstel geri çekilmeli yeniden başlatma, devre kesici ve tek tıkla Salt Okunur Güvenli Kip | `systemd` yalıtımı ve Kubernetes Liveness/Readiness yoklamaları |
| **Çoklu örnek yönetimi** | Üst çubuktaki örnek seçiciyle **yerel motor** ve dilediğiniz sayıda **uzak test/üretim kümesi** arasında anında geçiş | Tek düğüm veya harici yük dengeleyici arkasında çok kopyalı durumsuz küme |

---

## Önerilen Ekip İş Akışı: Yerelde Tasarla, Kümeye Artımlı Yayımla

1. **Sıfır kopyalamalı yerel yineleme**: Kişisel bilgisayarınızda `gs-desktop` ile büyük hacimli yerel Shapefile, GeoPackage veya GeoTIFF veri kümelerini doğrudan diskten bağlayın. **Stil Stüdyosu** üzerinden SLD veya MapLibre stillerini canlı düzenleyin ve yetkili sunucu çizimini kaydırmalı karşılaştırmayla doğrulayın.
2. **Uzak küme bağlantısı ekleme**: Üst örnek seçicisinden veya **Küme Senkronizasyonu** sayfasından test/üretim `gs-server` adresini ve kimlik bilgilerini tanımlayın (masaüstünde kimlik bilgileri işletim sisteminin yerel anahtarlığında şifrelenerek saklanır).
3. **Fark önizlemesi ve artımlı uygulama**: **Küme Senkronizasyonu** ekranında `Diff` karşılaştırması çalıştırarak eklenecek, güncellenecek veya silinecek çalışma alanları, katmanlar, stiller ve ACL kurallarını inceleyin; çakışma olmadığını doğruladıktan sonra tek tıkla `Apply` ile atomik olarak üretim kümesine aktarın.
4. **Anlık görüntü arşivleme ve hızlı geri alma**: **Yapılandırma Anlık Görüntüleri** sayfasından deterministik YAML/JSON anlık görüntülerini dışa aktarıp Git deposuna ekleyerek mekansal katalog yapılandırmaları için GitOps denetimi ve saniyeler içinde geri alma olanağı sağlayın.
