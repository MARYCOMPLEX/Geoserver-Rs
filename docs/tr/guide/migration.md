# Java GeoServer'dan Geçiş

GeoServer-RS; **mekansal alan kavramları** (`Workspace` / `Store` / `Layer` / `LayerGroup` / `Style`) ve **OGC servis uç noktası yolları** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` ve çalışma alanı sanal servisleri) açısından klasik Java GeoServer ile yüksek düzeyde uyumluluk korur. Mevcut **QGIS, OpenLayers, MapLibre, Leaflet, Cesium ve ArcGIS** istemcileri çoğu senaryoda kod değişikliği gerektirmeden sorunsuz biçimde geçiş yapabilir.

Ayrıca GeoServer-RS, temiz oda yaklaşımıyla geliştirilmiş otomatik geçiş motoru `gs-migrator` bileşenini yerleşik olarak sunar; hem komut satırından toplu geçişi hem de grafiksel **Klasik Sürüm Geçiş Sihirbazı** kullanımını destekler.

---

## Dört Adımda Geçiş Süreci

### 1. Adım: Salt Okunur Ön Denetim (Dry-Run)

Herhangi bir hedef katalog verisini değiştirmeden önce yol eşlemelerini, stil dönüştürme kalemlerini ve olası uyarıları görmek için yapılandırılmış tanılama raporu üreten `--dry-run` kipini çalıştırmanız önemle tavsiye edilir:

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### 2. Adım: Yol Eşleme ve Kimlik Bilgilerinin Güvenli Aktarımı

- **Dosya yolu yeniden yazımı**: Klasik `datastore.xml` ve `coveragestore.xml` dosyalarındaki mutlak dosya yollarını otomatik düzeltmek için `--remap-path "ESKI_ONEK=YENI_ONEK"` parametresi birden fazla kez kullanılabilir.
- **Şifrelenmiş veri deposu parolaları**: Eski `data_dir` dizininde PostGIS gibi veritabanı bağlantı parolaları JCEKS anahtar deposuyla şifrelenmişse, ana parolayı düz metin olarak komut satırı geçmişine bırakmamak için `--master-password-env LEGACY_MASTER_PW` ile ortam değişkeni adını belirtin. Geçiş motoru parolaları bellekte çözer ve hemen GeoServer-RS'nin **AES-256-GCM** ana anahtarıyla yeniden şifreleyerek kataloğa kaydeder.
- **Kullanıcı parolalarının sorunsuz yükseltilmesi**: Eski özet (hash) algoritmalarıyla içe aktarılan kullanıcı parolaları eski özet olarak işaretlenir ve kullanıcının GeoServer-RS'ye ilk başarılı oturum açışında şeffaf biçimde **Argon2id** algoritmasına yükseltilir.

### 3. Adım: Gerçek Geçişin Uygulanması (CLI veya Studio Görsel Sihirbazı)

Komut satırından yürütme:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

Alternatif olarak masaüstü veya Web Studio içindeki **Klasik Sürüm Geçişi** sayfasından kaynak dizin yolunu seçip yol eşleme kurallarını tanımladıktan sonra tek tıkla içe aktarmayı başlatabilir; başarıyla aktarılan çalışma alanları, veri depoları, katmanlar, katman grupları ve stiller hakkındaki özet istatistikleri anlık olarak izleyebilirsiniz (bkz. [Küme Senkronizasyonu, Anlık Görüntüler ve Geçiş](/tr/features/cluster-sync-and-snapshots)).

### 4. Adım: Harita Çıktısı Doğrulama ve Trafik Aktarımı

1. `migration-report.json` dosyasındaki her `EXACT`, `APPROXIMATED` ve `UNSUPPORTED` kaydını inceleyin (örneğin CSS/YSLD stilleri veya FreeMarker şablon dönüşüm ayrıntıları).
2. **Harita Stüdyosu** üzerinde kritik iş katmanlarını ve katman gruplarını tek tek önizleyerek koordinat referans sistemi, sınırlayıcı kutular, çok dilli etiketler ve harita stillerini doğrulayın.
3. Doğrulama tamamlandığında ters vekil sunucu (reverse proxy) veya DNS yönlendirmesini GeoServer-RS üzerine alın.

---

## Bilinçli Mimari Tercihler (Önceden Değerlendirin)

Kod tabanını yalın, güçlü tipli ve yüksek güvenlikli tutmak amacıyla GeoServer-RS aşağıdaki iki alanda eski sürümle bire bir geriye dönük uyumluluk hedeflemez:

1. **Yönetim Kontrol Düzlemi REST API**: Eski XML tabanlı `/geoserver/rest/*` uç noktaları taklit edilmez. Bunun yerine zorunlu kimlik doğrulama, `ETag` / `If-Match` iyimser eşzamanlılık denetimi ve RFC 7807 hata gövdeleri sunan modern **OpenAPI 3.1 güçlü tipli JSON `/api/v1/*`** yönetim API'si sağlanır. Ayrıntılı uç nokta eşleme tablosu için bkz. [Java GeoServer Geçiş Mühendislik Rehberi (EN)](/MIGRATION_GUIDE).
2. **Kullanımdan Kalkan Eski Protokoller**: Yerini modern standartlara bırakan **CSW 2.0.2**, **XML WPS 1.0/2.0** ve **WCS 1.0/1.1** uygulanmaz. Bunların yerine modern karşılıkları olan **OGC API Processes** ve **WCS 2.0.1 / OGC API Coverages** kullanılması önerilir.
