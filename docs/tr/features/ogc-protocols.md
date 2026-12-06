# OGC Standart Protokolleri ve Çevrimiçi Protokol Deneme Konsolu

GeoServer-RS, hem klasik **OGC Web Services (OWS)** ailesini hem de yeni nesil REST/JSON tabanlı **OGC API** protokol kümesini aynı anda uygular. Ayrıca Postman açmaya veya elle URL oluşturmaya gerek bırakmayan görsel **OGC Protokol Deneme Konsolu (OGC Demo Builder)** ile her uç noktanın harita ve veri çıktısını anında doğrulamanızı sağlar.

---

## Çevrimiçi Protokol Deneme Konsolu (`/demo`)

![OGC protokol çevrimiçi deneme konsolu ekran görüntüsü](/images/tr/18-ogc-demo.webp)

### Deneme Konsolunun Temel Yetenekleri

- **Tek Tıkla Tüm Protokol Şablonları**: WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`, WFS `GetFeature` (GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP), WMTS `GetTile`, WCS `GetCoverage` ve OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes` için hazır istek oluşturucular içerir.
- **Dinamik Katman ve Parametre Eşleştirmesi**: Yayımlanmış herhangi bir katman seçildiğinde gerçek koordinat sınırları (`BBOX`), koordinat referans sistemi (`CRS`) ve kullanılabilir stiller otomatik doldurulur; **WMS 1.3.0 `EPSG:4326` enlem-öncelikli eksen sırası** gibi standart ayrıntıları otomatik olarak yönetilir.
- **Çift Kipli Canlı Yanıt Görünümü**:
  - Görüntü yanıtları (PNG / JPEG / WebP / SVG) doğrudan sayfa içinde önizlenir; milisaniye bazında çizim süresi ve yanıt boyutu raporlanır.
  - Metin ve yapılandırılmış yanıtlar (XML / GeoJSON / JSON) gömülü Monaco Düzenleyici içinde sözdizimi vurgulamasıyla görüntülenir; tek tıkla `curl` komutu veya tam istek URL'si kopyalanabilir.

---

## Eksiksiz OGC Protokol Kapsamı

| Protokol Ailesi | Sürüm / Belirtim | Tipik Uç Noktalar | Temel Yetenekler |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`, `DescribeLayer`; `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV` ve çoklu çıktı biçimleri (PNG/PNG8/JPEG/WebP/SVG/PDF) |
| **WFS ve WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Uçtan uca akış tabanlı detay sorgulama (tam bellek tamponlaması olmadan), sayfalama, Stored Queries, atomik WFS-T işlemsel düzenleme (PostGIS / GeoPackage) ve otomatik önbellek geçersizleştirme |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP ve RESTful, 3×3 Metatile, MVT vektör döşemeleri, ETag ve `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities`, `DescribeCoverage`, `GetCoverage`; mekansal/zamansal alt kümeleme, yeniden projeksiyon, yeniden örnekleme ve bant seçimi (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | Yerel JSON / GeoJSON / OpenAPI 3.1 ve çevrimdışı HTML gezinme arayüzü, CQL2 filtreleme desteği |

> Parametre düzeyinde eksiksiz uyumluluk listesi ve sanal servis yönlendirme kuralları için bkz. [OGC Protokol Destek Matrisi (EN)](/PROTOCOL_MATRIX).
