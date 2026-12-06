# Güvenlik Merkezi ve Mekansal Erişim Kontrolü (Spatial ACL)

Kamu ve kurumsal mekansal veri platformlarında yalnızca “bir kullanıcının bir katmana erişip erişemeyeceğini” denetlemek çoğu zaman yetersiz kalır; genellikle **“belirli bir bölgedeki saha görevlisinin yalnızca kendi yetki çokgeni içindeki detayları görmesi ve hassas öznitelik sütunlarının gizlenmesi”** gerekir. GeoServer-RS, **RBAC kimlik doğrulaması** ile **akış tabanlı mekansal erişim kontrolü motorunu (`gs-security`)** doğrudan çekirdeğe entegre ederek tüm OGC protokollerinde tutarlı biçimde uygular ve alt katmanlara aktarır.

---

## 1. Mekansal Erişim Kontrolü Matrisi ve Kural Simülatörü (`/acl`)

![Mekansal erişim kontrolü yetki matrisi ekran görüntüsü](/images/tr/19-acl-studio.webp)

### Dört Boyutlu İnce Ayrıntılı Mekansal Yetkilendirme

1. **Özne ve Kaynak Eşleştirme**: Rol (Role), çalışma alanı (Workspace), katman (Layer), protokol türü (WMS / WFS / WMTS / WCS / OGC API) ve eylem (Read / Write / Admin) bazında öncelik sıralı kurallar tanımlanır; öncelik sırası sürükle-bırak ile ayarlanabilir.
2. **Satır Düzeyinde CQL2 Filtresi**: Kurallara standart CQL2 ifadeleri eklenir (örneğin `region_code = '3301' AND status = 'PUBLIC'`); motor veritabanı sorgularında veya dosya akışı taramalarında bu koşulu zorunlu olarak uygular.
3. **Öznitelik Sütunu İzin Listesi (Column Allowlist)**: Paylaşımına izin verilen öznitelik alanları tek tek seçilir; hassas sütunlar (kimlik numarası, dahili sicil vb.) `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo` ve MVT döşeme kodlaması aşamalarında tamamen ayıklanır.
4. **Çokgen Mekansal Çit Kırpma (Spatial Fence Clipping)**: WKT veya GeoJSON ile izin verilen coğrafi yetki çokgeni belirlenir; sınırı aşan vektör detayları çıktı verilmeden önce saf Rust `i_overlay` ile otomatik olarak kırpılır, raster ve harita çıktılarında ise yalnızca yetki çokgeni içi çizilir.
5. **Yerleşik Kural Simülatörü (ACL Test Simulator)**: “Kullanıcı rolü + hedef katman + protokol işlemi + test koordinat noktası” girilerek eşleşen kural, nihai karar (`ALLOW` / `DENY`), yürürlüğe giren CQL2 filtresi ve görünür sütun kümesi anlık olarak simüle edilir; yapılandırma hatalarının önüne geçilir.

---

## 2. Güvenlik Merkezi: Kullanıcılar, Roller, API Anahtarları ve Denetim Günlükleri (`/security`)

![Güvenlik merkezi ekran görüntüsü](/images/tr/20-security.webp)

- **Kullanıcı ve Rol Yönetimi**: Tüm yerel hesap parolaları GPU kaba kuvvet saldırılarına dirençli **Argon2id** özetiyle saklanır; rol kalıtımı ve ince ayrıntılı yetki ataması desteklenir.
- **Çoklu Kimlik Doğrulama Zinciri**: **JWT Bearer Token**, **HTTP Basic**, **kapsamlı API Key** (yetki kapsamı ve son geçerlilik tarihi tanımlı, tek tıkla iptal edilebilir) ile **OIDC / OAuth2** harici tek oturum açma (SSO) entegrasyonunu aynı anda destekler.
- **Uçtan Uca Güvenlik Denetim Günlükleri**: Yönetim düzlemindeki tüm değişiklikler ve güvenliğe duyarlı işlemler; işlemi yapan kullanıcı, kaynak IP, `request_id`, hedef nesne ve zaman damgasıyla kaydedilir; koşula göre sorgulanabilir ve dışa aktarılabilir (`/api/v1/audit/export`).
- **Varsayılan Olarak Etkin Derinlemesine Savunma**: Giden URL'lerde SSRF engellemesi (uzak SLD veya zincirleme servislerin iç ağ adres aralıklarını taramasını önler), Host/Origin koruması ve URL sorgu parametresi içinde belirteç (Token) aktarımının kesin olarak yasaklanması (yalnızca HTTP başlığıyla kimlik doğrulama) yerleşiktir. Ayrıntılar için bkz. [Güvenlik Sıkılaştırma Rehberi (EN)](/SECURITY_HARDENING).
