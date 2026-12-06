# CLI Komutları ve `/api/v1` API Hızlı Başvuru

`gs-server` tek ikili dosyası; servis çalıştırma, işletim sistemi servisi kurulumu, yapılandırma anlık görüntüleri, klasik sürüm geçişi, veritabanı bakımı, yönetici hesabı sıfırlama, döşeme ön oluşturma ve çevrimdışı EPSG koordinat referans sistemi sorgulama araçlarını yerleşik olarak barındırır.

---

## 1. CLI Alt Komutları Hızlı Başvuru

| Komut | Açıklama | Yaygın Örnek |
| :--- | :--- | :--- |
| `serve` | HTTP/HTTPS mekansal sunucuyu ve gömülü Web Studio'yu başlatır | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Windows Hizmeti veya Linux `systemd` servisini kurar / yönetir / kaldırır | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | `geoserver.toml` dosyasını doğrular veya YAML/JSON katalog anlık görüntüsü içe/dışa aktarır | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Klasik Java GeoServer `data_dir` dizininden otomatik geçiş yapar | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Veritabanı göçü, bütünlük denetimi, çevrimiçi sıcak yedekleme ve SQLite -> PostgreSQL geçişi | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Yerel yönetici hesabını sıfırlar veya oluşturur (Argon2id özetiyle) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Komut satırından döşeme piramidi ön oluşturma (Seed) veya temizleme (Truncate) başlatır | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Gömülü çevrimdışı EPSG koordinat referans sistemi tanımını sorgular (WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | Sürüm numarası, derleme üstverileri, etkin Cargo özellikleri ve modül listesini yazdırır | `gs-server version` |

### `serve` Yaygın Parametreleri ve Ortam Değişkenleri

| CLI Parametresi | Ortam Değişkeni | Varsayılan / Açıklama |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | `geoserver.toml` yapılandırma dosyasının yolunu belirtir (genel parametre) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Mekansal katalog ile SQLite/günlük/önbellek kök dizinini belirtir |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Dinleme adresi (ör. `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Dinleme bağlantı noktasını geçersiz kılar |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Gömülü `rustls` HTTPS sertifika ve özel anahtar yolları (kesintisiz yenileme destekli) |
| `--safe-mode` | — | Arıza giderme amacıyla isteğe bağlı uzantıları devre dışı bırakıp salt okunur güvenli kipte başlatır |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Günlük filtreleme düzeyini ve `text` / `json` çıktı biçimini belirler |

---

## 2. Yönetim Kontrol Düzlemi `/api/v1/*` Genel Bakış

Tüm yönetim düzlemi uç noktaları aşağıdaki birleşik sözleşmeye uyar:
- **Zorunlu Kimlik Doğrulama**: `Authorization: Bearer <JWT>`, `X-API-Key: <key>` veya HTTP Basic desteklenir (URL sorgu parametresi içinde belirteç gönderilmesi kesinlikle yasaktır).
- **Güçlü Tipli OpenAPI 3.1**: Sunucu başlatıldığında `/api/v1/openapi.json` adresinden belirtim alınabilir veya `/api/v1/docs` üzerinden gömülü çevrimdışı Scalar etkileşimli belgeleri açılabilir.
- **Standart Hata Gövdesi ve Eşzamanlılık Kilidi**: Hata yanıtları RFC 7807 `application/problem+json` biçiminde ve `request_id` alanı ile döner; yazma uç noktaları `ETag` / `If-Match` iyimser eşzamanlılık denetimi ile `Idempotency-Key` eşgüçlü istek anahtarını destekler.

### Temel Uç Nokta Grupları

| Grup | Tipik Yollar | İşlev Açıklaması |
| :--- | :--- | :--- |
| **Kimlik Doğrulama ve Oturum** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Oturum açıp JWT üretme, etkin özne ve rolleri sorgulama |
| **Sistem ve İzleme** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Sağlık durumu, metrik özeti, dinamik günlük düzeyi, katalog yeniden yükleme |
| **Mekansal Katalog** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | Tam CRUD, bağlantı testi, yerel katman listeleme, toplu yayımlama, sınırlayıcı kutu hesaplama |
| **Stil Motoru** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | SLD/MapLibre doğrulama, dönüştürme raporu, canlı önizleme ve sürüm geri alma |
| **Veri İçe Aktarma** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Masaüstü sıfır kopyalamalı kayıt ve Web parçalı devam ettirilebilir yükleme |
| **Önbellek ve Görevler** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Önbellek istatistikleri, ızgara kümeleri, Seed/Truncate başlatma ve görev iptali |
| **Küme ve Anlık Görüntüler** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Uzak küme fark karşılaştırması ve aktarımı, YAML anlık görüntü içe/dışa aktarma, klasik sürüm geçişi |
| **Güvenlik ve ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | RBAC yönetimi, mekansal erişim kontrolü kural yönetimi ve simülasyonu, denetim günlükleri |
| **Canlı Olay Akışı** | `GET /api/v1/events/catalog` | Katalog revizyon değişikliklerini ve arka plan görev ilerlemesini SSE ile anlık yayınlama |
