# Üretim Ortamı ve Çevrimdışı İç Ağ Kurulumu

GeoServer-RS; **kamu/kurumsal tamamen çevrimdışı (air-gapped) iç ağlar, klasik Linux/Windows fiziksel sunucuları ve bulut-yerel Kubernetes kümeleri** olmak üzere üç temel üretim kurulum biçimi için sıfırdan tasarlanmıştır.

---

## 1. Tek Sunuculu Linux (`systemd`) Çevrimdışı Kurulumu

1. Derlenmiş tek ikili `gs-server` dosyasını ve örnek `geoserver.example.toml` yapılandırmasını hedef çevrimdışı sunucuya kopyalayın (JDK, GDAL, PROJ veya OpenSSL kurulumu gerekmez):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Veri deposu parolalarını şifrelemek için 32 baytlık AES-256-GCM ana anahtarını oluşturun (güvenli biçimde yedekleyin ve kesinlikle kaynak kod deposuna eklemeyin):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Yapılandırmayı doğrulayın ve sistem servisini kurun:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker ve Kubernetes Küme Kurulumu

Depodaki `deploy/` dizini, üretime hazır kapsayıcı ve orkestrasyon şablonlarını içerir:

- **Docker / Compose**: `deploy/docker/` altında yer alır; çok aşamalı derleme ile son derece küçük kapsayıcı imajları üretir ve çevrimdışı iç ağlarda imaj aktarımıyla doğrudan çalışır.
- **Helm Chart**: `deploy/helm/` altında yer alır; `/healthz` (Liveness), `/readyz` (Readiness), `/metrics` (Prometheus ServiceMonitor) ve çok kopyalı yatay ölçekleme (HPA) ayarlarıyla birlikte gelir.
- **Ters Vekil (Reverse Proxy) Şablonları**: `deploy/proxy/` altında Nginx, Caddy ve sıkılaştırılmış `systemd` şablonlarını içerir; `X-Forwarded-Proto`, `X-Forwarded-Host` başlıklarını ve tamponlamasız SSE akışlarını doğru biçimde iletir.

### Çok Kopyalı Durumsuz Küme İçin Önerilen Mimari

İki veya daha fazla `gs-server` kopyası çalıştırılırken:
1. **Katalog Veritabanı**: Yerel SQLite yerine `PostgreSQL` kullanın (tek sunucudaki SQLite kataloğu `gs-server db migrate-to-postgres` komutuyla kesintisiz biçimde PostgreSQL'e aktarılabilir). Katalog değişiklikleri PostgreSQL `LISTEN/NOTIFY` üzerinden milisaniyeler içinde tüm düğümlerdeki `ArcSwap<CatalogSnapshot>` anlık görüntüsünü yeniler.
2. **L2 Döşeme Önbelleği**: Yinelenen harita çizimini önlemek için paylaşılan S3 / MinIO nesne depolaması (`object_store`) veya yüksek performanslı ortak depolama birimi yapılandırın.
3. **Ortak Ana Anahtar**: Veritabanındaki şifreli veri deposu kimlik bilgilerini çözebilmek için tüm küme kopyalarının aynı `GS_MASTER_KEY` değerini paylaşmasını sağlayın.

---

## 3. Tamamen Çevrimdışı (Air-Gapped) Kaynak Kod Derlemesi

Hedef güvenlik bölgesinde hiçbir dış ağ erişimine izin verilmiyorsa, internete bağlı bir hazırlık makinesinde çevrimdışı bağımlılık paketleri önceden hazırlanabilir:

```bash
# İnternet erişimli ortamda Rust ve ön yüz çevrimdışı bağımlılıklarını paketleyin
cargo vendor vendor/
pnpm --dir ui fetch

# Tüm depoyu + vendor/ + pnpm-store/ dizinlerini iç ağa taşıyıp çevrimdışı derleyin
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

İç ağ TLS sertifikaları, güvenlik yalıtımı (sandbox) ve çevrimdışı paket doğrulama ayrıntıları için bkz. [Çevrimdışı ve İç Ağ Kurulum Belirtimi (EN)](/OFFLINE_DEPLOYMENT).
