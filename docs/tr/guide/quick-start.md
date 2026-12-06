# 5 Dakikada Hızlı Başlangıç

İster kişisel bilgisayarınızda doğrudan **masaüstü CBS iş istasyonunu** çalıştırmak, ister Linux/Windows sunucularında **başsız (headless) mekansal veri sunucusunu** devreye almak isteyin; 5 dakika içinde kurulumu tamamlayıp ilk standart OGC harita servisinizi yayımlayabilirsiniz.

---

## Yöntem 1: Yerel Masaüstü İş İstasyonunu Çalıştırma (`gs-desktop`)

CBS kartografları, veri analistleri ve yerel geliştirme/hata ayıklama senaryoları için uygundur. Çift tıklayarak başlatıldığında gömülü saf Rust `gs-server` mekansal motorunu otomatik olarak yönetir; **manuel kullanıcı adı, parola veya port yapılandırması gerektirmez**.

### Kaynak Koddan Derleyip Çalıştırma

Ön koşullar:
- **Rust** `1.85+` (depo ayarları `.cargo/config.toml` içinde hazırdır)
- **Node.js** `20+` ve **pnpm** `9+`

```bash
# 1. Depoyu klonlayın
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. %100 çevrimdışı ön yüz varlıklarını derleyin ve sıfır dış bağlantı doğrulamasını çalıştırın
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Saf Rust mekansal veri sunucusunu derleyin
cargo build --release -p gs-server

# 4. Tauri v2 yerel masaüstü iş istasyonunu derleyin
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Gömülü Yan Süreç (Sidecar) Motorunu Paketleme
> `gs-desktop` derlenirken Tauri, `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]` konumundaki çalıştırılabilir dosyayı arar. Geliştirme veya paketleme öncesinde yeni derlediğiniz `gs-server` ikili dosyasını bu yola kopyalamanız, motorun masaüstü paketine otomatik olarak gömülmesini sağlar.

Masaüstü uygulaması açıldığında doğrudan **Ana Kontrol Paneli** karşılar ve 3 adımda yerel veri yayını yapılabilir:

1. **Veri İçe Aktar** adımına tıklayıp `.shp`, `.gpkg`, `.tif`, `.geojson` veya `.fgb` dosyalarını sürükleyip bırakın (masaüstü kipinde **sıfır kopyalamalı yerel kayıt** desteklenir; büyük hacimli görüntüler diskte kopyalanmadan milisaniyeler içinde yayımlanır).
2. **Harita Stüdyosu** görünümünde gerçek zamanlı haritayı inceleyin; katman sıralama, kaydırmalı karşılaştırma ve detay özniteliği sorgulama özelliklerini kullanın.
3. **Stil Stüdyosu** üzerinden renklendirmeyi düzenleyin veya standart SLD / MapLibre JSON çıktısı alın; ardından ana panelden tek tıkla **WMS / WFS / WMTS / OGC API** servis adreslerini kopyalayıp QGIS, OpenLayers veya MapLibre istemcilerine bağlayın.

---

## Yöntem 2: Başsız Tek İkili Sunucuyu Çalıştırma (`gs-server`)

Sunucu kurulumları, Docker kapsayıcıları, kurum içi kümeler ve CI/CD otomasyon hatları için uygundur.

```bash
# Gömülü Web Studio ve OGC servisleriyle birlikte tam motoru başlatın
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

İlk başlatmada motor, `data_dir` dizinini (SQLite WAL katalog veritabanı ve AES-256-GCM ana anahtarı) otomatik olarak ilklendirir ve tek seferlik rastgele oluşturulan başlangıç yönetici parolasını konsolun `stderr` çıktısına yazar:

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <tek seferlik güçlü rastgele parola>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Sunucu çalışmaya başladıktan sonra aşağıdaki uç noktalara erişebilirsiniz:

| Erişim Adresi | Açıklama |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Gömülü çevrimdışı **GeoServer-RS Studio** yönetim ve kartografya konsolu |
| `http://127.0.0.1:8080/api/v1/docs` | Çevrimdışı etkileşimli **OpenAPI 3.1 (Scalar)** API referansı |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | OGC WMS yetenek (Capabilities) belgesi |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | Modern OGC API Features giriş noktası |
| `http://127.0.0.1:8080/healthz` ve `/metrics` | Sağlık yoklama uç noktası ve Prometheus metrikleri |

---

## Yöntem 3: Docker ile Tek Komutta Kurulum

Depoda üretim düzeyinde çok aşamalı Dockerfile ve Docker Compose şablonları (`deploy/docker/` altında) hazır olarak sunulur:

```bash
cd deploy/docker
docker compose up -d
```

Üretim ortamında çok kopyalı durumsuz yatay ölçekleme için PostgreSQL katalog veritabanı ve Kubernetes Helm Chart (`deploy/helm/`) kullanılması önerilir. Ayrıntılar için bkz. [Üretim Ortamı ve Çevrimdışı Kurulum](/tr/reference/deployment).

---

## Yerleşik Örnek Veri Kümeleriyle Hızlı Deneme

Depodaki `assets/sample_data/` ve `assets/sample_styles/` dizinleri, sıfır kurulum zahmetiyle hemen test edilebilecek %100 açık kaynaklı temiz oda örnek verileri içerir:

- **Vektör verileri**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Raster verileri**: `sample_dem.tif` (tek bantlı sayısal yükseklik modeli DEM), `sample_rgb.tif` (üç bantlı uzaktan algılama görüntüsü)
- **Harita stilleri**: SLD 1.0, SE 1.1 ve MapLibre v8 JSON biçimlerinde örnek stil dosyaları

Yukarıdaki dosyalardan herhangi birini **Veri İçe Aktarma ve Yayımlama** sayfasına sürükleyip bırakarak 10 saniye içinde Harita Stüdyosu üzerinde canlı harita çıktısını görebilirsiniz.
