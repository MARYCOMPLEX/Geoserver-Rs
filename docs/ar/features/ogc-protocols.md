# بروتوكولات OGC القياسية ومنصة الاختبار التفاعلية

ينفّذ **GeoServer-RS** في آنٍ واحد كلاً من منظومة **خدمات الويب المكانية الكلاسيكية (`OGC Web Services / OWS`)** والجيل الحديث من واجهات **`OGC API`** المبنية على REST و JSON، ويوفّر **منصة اختبار تفاعلية مدمجة لبروتوكولات OGC (`OGC Demo Builder`)** للتحقق الفوري من صور الخرائط والبيانات المرجعة لكل نقطة خدمة دون الحاجة إلى أدوات خارجية مثل Postman أو تركيب عناوين URL يدوياً.

---

## منصة اختبار البروتوكولات التفاعلية (`/demo`)

![لقطة شاشة حية لمنصة اختبار بروتوكولات OGC](/images/ar/18-ogc-demo.webp)

### القدرات الأساسية لمنصة الاختبار

- **توليد قوالب طلبات لجميع البروتوكولات بنقرة واحدة**: تضم المنصة منشئات جاهزة لطلبات `WMS` (`GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`)، و `WFS` (`GetFeature` بصيغ `GeoJSON` و `GML` و `CSV` و `FlatGeobuf` و `SHAPE-ZIP`)، و `WMTS` (`GetTile`)، و `WCS` (`GetCoverage`)، وواجهات `OGC API` (`Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes`).
- **ربط ديناميكي بالطبقات والمعاملات**: عند اختيار أي طبقة منشورة، تُملأ تلقائياً حدودها الحقيقية (`BBOX`) ونظام إحداثياتها (`CRS`) وأنماطها المتاحة، مع المعالجة التلقائية لتفاصيل المعيار مثل **أولوية خط العرض في `EPSG:4326` ضمن `WMS 1.3.0`**.
- **عرض فوري ثنائي النمط للاستجابات**:
  - تُعرض الاستجابات الصورية (`PNG` / `JPEG` / `WebP` / `SVG`) مضمّنةً مباشرةً مع إحصاءات زمن التصيير بالمللي ثانية وحجم الاستجابة.
  - تُعرض الاستجابات النصية والمهيكلة (`XML` / `GeoJSON` / `JSON`) بتلوين صياغي عبر محرر `Monaco` المدمج، مع زر لنسخ أمر `curl` أو عنوان الطلب الكامل.

---

## ملخص تغطية بروتوكولات OGC

| منظومة البروتوكول | الإصدار / المعيار | نقاط الوصول النموذجية | القدرات الرئيسية |
| --- | --- | --- | --- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` و `GetMap` و `GetFeatureInfo` و `GetLegendGraphic` و `DescribeLayer`؛ دعم `CQL_FILTER` و `TIME` و `ELEVATION` و `ENV` وصيغ إخراج متعددة (`PNG`/`PNG8`/`JPEG`/`WebP`/`SVG`/`PDF`) |
| **WFS و WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | استعلام متدفق للمعالم من البداية إلى النهاية دون تخزين مؤقت كامل في الذاكرة، ترقيم الصفحات، الاستعلامات المخزّنة (`Stored Queries`)، وتحرير المعاملات الذري `WFS-T` لـ `PostGIS` و `GeoPackage` مع إبطال تلقائي لذاكرة البلاطات |
| **WMTS / XYZ / TMS** | `WMTS 1.0.0` / `TMS 1.0.0` / `TileJSON 3.0` | `/geoserver/gwc/service/wmts` و `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | واجهتا KVP و RESTful، بلاطات فائقة `3×3 Metatile`، بلاطات `MVT` الاتجاهية، وترويسات `ETag` / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` و `DescribeCoverage` و `GetCoverage`؛ دعم الاقتطاع المكاني والزمني، وإعادة الإسقاط، وإعادة أخذ العينات، وانتقاء النطاقات (`RANGESUBSET`) |
| **OGC API** | `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes` | `/geoserver/ogc/{api}/v1` | استجابات أصلية بصيغ `JSON` و `GeoJSON` و `OpenAPI 3.1` وواجهات تصفح `HTML` غير متصلة، مع دعم التصفية عبر `CQL2` |

> للاطلاع على قائمة المعاملات التفصيلية الكاملة وقواعد توجيه الخدمات الافتراضية، يُرجى مراجعة [مصفوفة دعم بروتوكولات OGC (EN)](/PROTOCOL_MATRIX).
