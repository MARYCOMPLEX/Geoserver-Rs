# البنية المعمارية بلغة Rust الخالصة وطبقات الحزم (`Crates`)

يعتمد **GeoServer-RS** بنية معمارية متعددة الحزم (**Cargo Workspace**) عالية التماسك ومنخفضة الاقتران، تتألف من **16 حزمة مكتبية أساسية (`Crates`) وتطبيقين تنفيذيين**. لا يعتمد البناء الافتراضي على أي بيئة `JVM` أو مكتبات GIS ديناميكية خارجية مكتوبة بلغة C/C++، مع إتاحة تفعيل الامتدادات الاختيارية مثل `gdal-ext` عند الحاجة عبر أعلام الميزات (`Feature Flags`).

---

## المخطط المعماري العام للنظام

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                   Client Access Layer (OGC Clients & Studio UI)            │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                ▼                                          ▼
┌────────────────────────────────────────────────────────────────────────────┐
│              apps/gs-server (Axum + Tokio + rustls + rust-embed)           │
│         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        │
├───────────────────────────┬──────────────────────────┬─────────────────────┤
│        crates/gs-ows      │     crates/gs-ogcapi     │  crates/gs-admin-api│
│  WMS · WFS/T · WMTS · WCS │ Features/Tiles/Maps/Proc │ CRUD · Sync · Upload│
├───────────────────────────┴──────────────────────────┴─────────────────────┤
│  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    │
│  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   │
│  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-store-api ──▶ crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (opt: --features gdal-ext)   │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir import)│
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## جدول مسؤوليات الحزم الأساسية (`Crates`)

| الحزمة أو التطبيق | الطبقة المعمارية | المسؤولية الأساسية |
| --- | --- | --- |
| `crates/gs-kernel` | البنية التحتية | `RequestContext` و `RuntimeMode` و `VirtualServiceScope` ورموز الإلغاء `DropGuard` وأخطاء `GsError` الموحدة (HTTP / OGC / RFC 7807) ومعرّفات UUID v7 وتغليف مفاتيح `AES-256-GCM` و `MemoryBudget` و `BackgroundTaskRegistry` |
| `crates/gs-geo` | الأساس المكاني | نموذج الهندسة الموحد، وترميز/فك ترميز `WKB/EWKB/WKT/GeoJSON/GML`، واقتطاع المضلعات والعمليات المنطقية عبر `i_overlay`، وتبسيط الأشكال، والنطاقات العازلة، وفهرسة `R-Tree` المكانية |
| `crates/gs-crs` | الإسناد الإحداثي | سجل `EPSG` المدمج دون اتصال (شاملاً سلسلة `CGCS2000` من `4490` إلى `4554`)، وتحليل `WKT1/WKT2`، وتحويل الإحداثيات عبر `proj4rs`، والامتثال لترتيب محاور OGC، وإعادة إسقاط المربعات المحيطة |
| `crates/gs-cql2` | تعبيرات التصفية | شجرة تصفية موحدة (`Filter AST`) لتحليل `CQL` و `ECQL` و `CQL2-Text` و `CQL2-JSON` و `OGC Filter XML`، وتقييمها في الذاكرة، وتصريفها إلى استعلامات SQL ذات معاملات محمية |
| `crates/gs-catalog` | الفهرس والاستمرارية | نماذج المجال `Workspace` و `Store` و `Resource` و `Layer` و `LayerGroup` و `Style`، ولقطات `ArcSwap<CatalogSnapshot>` دون أقفال، ومستودعات `SQLite WAL` و `PostgreSQL`، ولقطات `YAML` |
| `crates/gs-security` | الأمان والسياج المكاني | سلسلة المصادقة لـ `JWT` و `API Key` و `Basic` و `OIDC` وجلسة سطح المكتب، ونظام `RBAC`، والتحكم في الوصول المكاني المتدفق (تصفية صفوف `CQL2` + القائمة البيضاء للأعمدة + اقتطاع المضلعات)، وحماية `SSRF` و `Host/Origin` |
| `crates/gs-store-api` | تجريد التخزين | السمات البرمجية (`Traits`) الأساسية: `VectorStore` و `VectorTransactionalStore` و `CoverageReader` و `TileSource` و `VectorQuery` و `FeatureBatch` |
| `crates/gs-stores` | التخزين بلغة Rust الخالصة | محركات القراءة والكتابة لـ `PostGIS` و `GeoPackage` و `Shapefile` و `GeoJSON` و `FlatGeobuf` و `GeoParquet` و `COG/GeoTIFF` و `PMTiles` و `MBTiles` و `ImageMosaic` و `Cascading OWS` |
| `crates/gs-store-gdal` | الامتداد الاختياري | ربط اختياري بمشغّلات `GDAL/OGR` عبر `--features gdal-ext` لدعم الصيغ التاريخية أو المتخصصة النادرة في الاستشعار عن بعد والبيانات الاتجاهية |
| `crates/gs-style` | تصريف الأنماط | التمثيل الموحد `StyleIR`، والمصرّف ثنائي الاتجاه بين `SLD 1.0 / SE 1.1` و `MapLibre v8 JSON`، وتقرير التحويل التشخيصي، وتحويل مقياس رسم `OGC` إلى مستوى التكبير `Zoom` |
| `crates/gs-render` | محرك التصيير الخرائطي | مسار التصيير الاتجاهي `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + تجنب التداخل عبر `rstar`)، ومسار التصيير النقطي المباشر `DirectRasterPipeline`، والكتابة على طول الخطوط، ومشفّرات `MVT/PNG/JPEG/WebP/SVG/PDF` وتصيير مفاتيح الرموز |
| `crates/gs-tilecache` | ذاكرة البلاطات المدمجة | حساب شبكات `GridSet`، والبلاطات الفائقة `3×3 Metatile` مع `Singleflight`، وذاكرة `L1` عبر `moka` مع `L2` على القرص أو `MBTiles` أو `S3`، والإبطال التلقائي بعد معاملات `WFS-T` ومحرك التوليد المسبق |
| `crates/gs-ows` | بروتوكولات OGC الكلاسيكية | الموزّع الموحد لخدمات `OWS`، وتوجيه نطاق الخدمات الافتراضية، وخدمات `WMS 1.1.1/1.3.0` و `WFS 1.1/2.0(+T)` و `WMTS 1.0/XYZ/TMS` و `WCS 2.0.1` |
| `crates/gs-ogcapi` | واجهات OGC API الحديثة | واجهات `OGC API` لكل من `Features` و `Tiles` و `Maps` و `Styles` و `Coverages` و `Processes` مع `OpenAPI 3.1` وواجهات عرض `HTML` غير متصلة |
| `crates/gs-admin-api` | مستوى التحكم الإداري | واجهة `REST API` محكمة الأنواع `/api/v1/*`، والتسجيل المحلي دون نسخ، والرفع المجزأ القابل للاستئناف، وبروتوكول المزامنة التزايدية للعناقيد، وتدفق الأحداث الفوري `SSE` |
| `crates/gs-migrator` | محرك الترحيل | تحليل بالتنفيذ النظيف لملفات XML و SLD ومخازن JCEKS وقواعد الأمان في مجلد `data_dir` لخادم Java GeoServer وتوليد تقارير الترحيل |
| `apps/gs-server` | تطبيق الخادم | ملف ثنائي واحد يجمع أداة CLI وخادم HTTP/HTTPS (مع تضمين حزمة الواجهة غير المتصلة `ui/dist`) |
| `apps/gs-desktop` | محطة عمل سطح المكتب | غلاف سطح مكتب أصلي مبني على `Tauri v2` يشرف على عملية فرعية معزولة من `gs-server` ويوفر صينية النظام، والتسجيل دون نسخ، ومخزن مفاتيح النظام، والتصدير إلى QGIS |

---

## قراءة متعمقة

للتفاصيل الداخلية المتعلقة بميزانية الذاكرة، وأقفال `Singleflight`، وتصميم مخططات قواعد البيانات، ونموذج التزامن، يُرجى مراجعة الورقة المعمارية الكاملة باللغة الإنجليزية: [الورقة البيضاء للبنية المعمارية (ARCHITECTURE.md)](/ARCHITECTURE).
