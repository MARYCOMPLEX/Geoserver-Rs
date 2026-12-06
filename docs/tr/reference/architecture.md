# Saf Rust Mimarisi ve Crate Katmanlarına Genel Bakış

GeoServer-RS, yüksek iç tutarlılığa ve düşük bağımlılığa sahip **çok crate'li bir Cargo Workspace katmanlı mimarisi** benimser; tüm yığın 16 temel kütüphane crate'i ve 2 çalıştırılabilir uygulamadan oluşur. Varsayılan derleme **hiçbir JVM veya harici C/C++ CBS dinamik kütüphanesine bağımlı değildir**; gereksinim duyulduğunda Feature Flag aracılığıyla `gdal-ext` gibi isteğe bağlı uzantılar etkinleştirilebilir.

---

## Makro Sistem Mimarisi

```text
┌────────────────────────────────────────────────────────────────────────────┐
│              İstemci Erişim Katmanı (OGC Clients & Studio UI)              │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                ▼                                          ▼
┌────────────────────────────────────────────────────────────────────────────┐
│            apps/gs-server (Axum + Tokio + rustls + rust-embed)             │
│         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        │
├───────────────────────────┬──────────────────────────┬─────────────────────┤
│        crates/gs-ows      │     crates/gs-ogcapi     │  crates/gs-admin-api│
│  WMS · WFS/T · WMTS · WCS │ Features/Tiles/Maps/Proc │ CRUD · Sync · Upload│
├───────────────────────────┴──────────────────────────┴─────────────────────┤
│  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    │
│  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   │
│  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-store-api --> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (isteğe bağlı gdal-ext)      │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir geçiş) │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Temel Crate Sorumluluk Tablosu

| Crate / Uygulama | Mimari Katman | Temel Sorumluluklar |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Altyapı Katmanı | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, iptal belirteci `DropGuard`, birleşik `GsError` (HTTP/OGC/RFC 7807), UUID v7, AES-256-GCM anahtar zarflama, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Mekansal Temel Katmanı | Birleşik geometri modeli, WKB/EWKB/WKT/GeoJSON/GML kodlayıcı/çözücü, `i_overlay` çokgen kırpma ve Boole işlemleri, geometri sadeleştirme, tampon (buffer), R-Tree mekansal dizini |
| `crates/gs-crs` | Koordinat Referans Katmanı | Gömülü çevrimdışı EPSG kayıt defteri (tüm CGCS2000 `4490–4554` serisi dahil), WKT1/WKT2 ayrıştırıcı, `proj4rs` koordinat dönüşümü, OGC eksen sırası uyumu, sınırlayıcı kutu yeniden projeksiyonu |
| `crates/gs-cql2` | Filtre İfadesi Katmanı | Birleşik Filter AST; CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML ayrıştırma, bellek içi değerlendirme ve parametreli SQL alt katman derlemesi |
| `crates/gs-catalog` | Katalog ve Kalıcılık | `Workspace`/`Store`/`Resource`/`Layer`/`LayerGroup`/`Style` alan modeli, `ArcSwap<CatalogSnapshot>` kilitsiz anlık görüntü, SQLite WAL / PostgreSQL deposu, YAML anlık görüntüleri |
| `crates/gs-security` | Güvenlik ve Mekansal Çit | JWT/API Key/Basic/OIDC/Desktop oturum kimlik doğrulama zinciri, RBAC, akış tabanlı mekansal erişim kontrolü (satır düzeyinde CQL2 + sütun izin listesi + çokgen kırpma), SSRF ve Host/Origin koruması |
| `crates/gs-store-api` | Depolama Soyutlama Katmanı | `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, `FeatureBatch` temel arayüz (Trait) tanımları |
| `crates/gs-stores` | Saf Rust Veri Depoları | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, Cascading OWS |
| `crates/gs-store-gdal` | İsteğe Bağlı Uzantı | `--features gdal-ext` ile isteğe bağlı GDAL/OGR sürücü entegrasyonu; nadir klasik uzaktan algılama ve vektör biçimlerine destek |
| `crates/gs-style` | Stil Derleme Katmanı | Birleşik `StyleIR`, SLD 1.0/SE 1.1 ve MapLibre v8 JSON çift yönlü derleyici, yapılandırılmış dönüştürme tanılama raporu, OGC ölçek paydasından Zoom düzeyine dönüşüm |
| `crates/gs-render` | Çizim ve Haritalama Motoru | `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + `rstar` çakışma önleme), `DirectRasterPipeline`, çizgi boyunca etiketleme, MVT/PNG/JPEG/WebP/SVG/PDF kodlayıcıları ve lejant çizimi |
| `crates/gs-tilecache` | Yerleşik Döşeme Önbelleği | Izgara kümesi (GridSet) hesaplaması, 3×3 Metatile Singleflight, `moka` L1 bellek + disk/MBTiles/S3 L2 önbelleği, WFS-T yazma sonrası geçersizleştirme ve ön oluşturma motoru |
| `crates/gs-ows` | Klasik OGC Protokolleri | Birleşik OWS dağıtıcısı, sanal servis kapsam yönlendirmesi, WMS 1.1.1/1.3.0, WFS 1.1/2.0(+T), WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | Modern OGC API | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + çevrimdışı HTML görünümü |
| `crates/gs-admin-api` | Yönetim Kontrol Düzlemi | `/api/v1/*` güçlü tipli REST API, sıfır kopyalamalı yerel kayıt, parçalı devam ettirilebilir yükleme, küme artımlı senkronizasyon protokolü, SSE canlı olay akışı |
| `crates/gs-migrator` | Geçiş Motoru | Klasik Java GeoServer `data_dir` XML/SLD/JCEKS/güvenlik kurallarının temiz oda ayrıştırıcısı ve geçiş raporu üretimi |
| `apps/gs-server` | Sunucu Uygulaması | Tek ikili CLI ve HTTP/HTTPS sunucusu (çevrimdışı `ui/dist` gömülü) |
| `apps/gs-desktop` | Masaüstü İş İstasyonu | Tauri v2 yerel masaüstü kabuğu; `gs-server` sürecini bağımsız alt süreç olarak yönetir ve sistem tepsisi, sıfır kopyalamalı sürükle-bırak, sistem anahtarlığı ve QGIS dışa aktarımı sunar |

---

## İleri Okuma

Bellek bütçesi yönetimi, Singleflight kilitleme, veritabanı şema tasarımı ve eşzamanlılık modeli gibi alt düzey ayrıntılar için tam İngilizce mimari teknik belgesine başvurun: [Sistem Mimarisi Teknik Belgesi (ARCHITECTURE.md)](/ARCHITECTURE).
