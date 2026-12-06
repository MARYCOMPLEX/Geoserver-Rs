# Küme Senkronizasyonu, Klasik Sürüm Geçişi ve Yapılandırma Anlık Görüntüleri

GeoServer-RS, kurumsal mekansal verilerin **“eski sistemden geçiş -> yerel masaüstünde kartografya -> üretim kümesine yayım -> GitOps felaket kurtarma ve geri alma”** şeklindeki tüm yaşam döngüsünü kapsayan üç yerel mühendislik aracı sunar.

---

## 1. Küme ve Uzak Örnek Senkronizasyonu (`/sync`)

![Küme ve uzak örnek senkronizasyonu ekran görüntüsü](/images/tr/15-sync.webp)

- **Bildirimsel Fark (Diff) Karşılaştırması**: Masaüstü uygulamasında veya ana düğümde hedef uzak `gs-server` örneği seçildiğinde sistem; çalışma alanları, veri depoları, katmanlar, katman grupları, stiller ve ACL kuralları üzerindeki yapısal farkları (ekleme / değiştirme / silme / çakışma) otomatik hesaplar.
- **İyimser Kilit Çakışma Koruması ve Atomik Aktarım**: Katalog revizyon numarası ve `ETag` üzerinden uzak taraftaki eşzamanlı değişiklikleri tespit ederek üretim yapılandırmasının yanlışlıkla üzerine yazılmasını engeller; fark listesi onaylandıktan sonra tek tıkla artımlı `Apply` yürütülür ve denetim ile geriye dönük izleme için tam senkronizasyon geçmişi kaydedilir.

---

## 2. Java GeoServer Tek Tıkla Geçiş Sihirbazı (`/migration`)

![Java GeoServer geçiş sihirbazı ekran görüntüsü](/images/tr/16-migration.webp)

- **Tam Otomatik `data_dir` Çözümleme**: Klasik Java GeoServer dizinindeki çalışma alanlarını, ad alanlarını, vektör/raster veri depolarını, katmanları, katman gruplarını, SLD stillerini, güvenlik kurallarını ve GWC yapılandırmalarını temiz oda motoruyla ayrıştırır.
- **Güvenlik Öncelikli Ön Denetim Akışı**:
  - Önce **Dry-Run Ön Denetim Kipi** seçilerek içe aktarılacak varlıkların listesi, yol eşleme kuralları (`OLD_PREFIX=NEW_PREFIX`) ve yaklaşık dönüştürülen veya desteklenmeyen kalemlerin ayrıntılı tanılama dökümü görsel olarak incelenebilir.
  - Doğrulama sonrası özel geçiş betiği yazmaya gerek kalmadan tek tıkla gerçek içe aktarma gerçekleştirilir.

---

## 3. Yapılandırma Anlık Görüntüleri ve GitOps Geri Alma (`/snapshots`)

![Yapılandırma anlık görüntüleri ve GitOps geri alma ekran görüntüsü](/images/tr/17-snapshots.webp)

- **İnsan ve Makine Tarafından Okunabilir Bildirimsel Anlık Görüntü**: Tüm mekansal kataloğu (çalışma alanları, veri deposu ayarları, katmanlar, katman grupları, stiller ve servis yapılandırmaları) tek tıkla deterministik sıralı bir **YAML / JSON anlık görüntü dosyasına** aktarır; kod incelemesi ve değişiklik takibi için doğrudan Git deposuna gönderilebilir.
- **Güvenli Maskeleme ve Esnek İçe Aktarma Politikaları**: Dışa aktarılan anlık görüntülerde düz metin parolalar varsayılan olarak çıkarılır; geri yükleme veya ortamlar arası aktarım sırasında `Skip` (mevcutları atla), `Overwrite` (üzerine yaz) veya `Fail` (çakışmada durdur) stratejileri seçilerek felaket kurtarma ya da yeni veri merkezi klonlama süreçlerinde tüm servis kataloğu saniyeler içinde yeniden kurulabilir.
