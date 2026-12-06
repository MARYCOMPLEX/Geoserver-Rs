# Servis Yapılandırması, Çalışma İzleme ve Kimlik Doğrulama

Mekansal veri orkestrasyonu ve kartografyanın ötesinde GeoServer-RS Studio; protokol bazlı parametre yönetişimi, çalışma zamanı gözlemlenebilirliği, çevrimdışı öz denetim ve çoklu örnek kimlik doğrulamasını kapsayan eksiksiz bir üretim operasyon kontrol paneli sunar.

---

## 1. OGC Servislerini Genel Açma/Kapama ve Parametre Ayarları (`/services`)

![OGC servis yapılandırması ekran görüntüsü](/images/tr/21-services.webp)

- **Protokol Bazlı Hassas Yönetişim**: **WMS / WFS / WMTS / WCS / OGC API** servislerinin her biri bağımsız olarak etkinleştirilebilir veya devre dışı bırakılabilir (devre dışı bırakılan protokol uç noktaları saldırı yüzeyini daraltmak üzere anında `404 / ServiceDisabled` yanıtı döner).
- **Servis Düzeyinde Kotalar ve Üstveriler**: Her protokolün genel başlığı, özeti, tek harita isteğinde izin verilen azami piksel boyutu, WFS tek sayfada döndürülecek en fazla detay sayısı, varsayılan kenar yumuşatma ve önbellekleme politikası yapılandırılabilir; ayrıca çalışma alanı bazında geçersiz kılınabilir.

---

## 2. Genel Sistem Ayarları (`/settings`)

![Genel sistem ayarları ekran görüntüsü](/images/tr/22-settings.webp)

- **Site ve Operasyon Yapılandırması**: Harici ters vekil temel adresi (`proxy_base_url`), karakter kümesi, sayısal duyarlılık, iletişim bilgileri ve varsayılan eşzamanlılık QoS kotaları tek noktadan yönetilir.
- **Masaüstü İş İstasyonuna Özgü Yetenekler**: `gs-desktop` kipinde birden çok yerel `data_dir` çalışma profilini yönetme, “pencere kapatıldığında sistem tepsisinde arka planda çalışmaya devam et” seçeneği ve kimlik doğrulama korumalı **yerel ağ (LAN) güvenli paylaşımını** tek tıkla etkinleştirme desteklenir.

---

## 3. Çalışma İzleme ve Gözlemlenebilirlik (`/observability`)

![Çalışma izleme ve tanılama paneli ekran görüntüsü](/images/tr/23-observability.webp)

- **Canlı Temel Metrik Panosu**: İstek hızı (QPS), P50/P95/P99 yanıt gecikmeleri, etkin eşzamanlı istek sayısı, bellek bütçesi doluluk düzeyi, katalog anlık görüntü revizyonu (`rev`) ve veritabanı bağlantı havuzu sağlığını otomatik olarak toplar ve görselleştirir.
- **Yerleşik Prometheus Uç Noktası**: `/metrics` uç noktası Grafana panolarına doğrudan bağlanabilen standart Prometheus metin metriklerini yayımlar; `/healthz` ve `/readyz` uç noktaları Kubernetes sağlık yoklamalarına tam uyumludur.
- **Yeniden Başlatmadan Dinamik Günlük Düzeyi Ayarı**: Karmaşık harita çizimi veya SQL sorunlarını canlı ortamda servisi kesmeden incelemek için arayüzden `tracing` filtre ifadesi anlık olarak değiştirilebilir (örneğin `info` düzeyinden geçici olarak `gs_render=debug,info` düzeyine geçiş).

---

## 4. Hakkında ve Modül Envanteri (`/about`)

![GeoServer-RS hakkında sayfası ekran görüntüsü](/images/tr/24-about.webp)

- Çalışan motor sürümünü, derleme özellik bayraklarını (Feature Flags), yüklü saf Rust çekirdek modül kayıt defterinin sağlık durumunu (sağlıklı / düşürülmüş / devre dışı), çift açık kaynak lisans beyanını (`Apache-2.0 OR MIT`) ve temiz oda bağımsız geliştirme bildirimini açık biçimde gösterir.

---

## 5. Çift Kipli Kimlik Doğrulama Oturumu (`/login`)

![Kimlik doğrulama ve oturum açma ekran görüntüsü](/images/tr/25-login.webp)

- Başsız sunucu ve uzak küme erişim senaryolarında **kullanıcı adı/parola (Argon2id + JWT)** ve **API Key** ile oturum açmayı destekler; masaüstü kipinde yerel gömülü motora bağlanırken ise Tauri kabuğu `stdin` üzerinden güvenli oturum belirteciyle parolasız otomatik el sıkışma gerçekleştirir.
