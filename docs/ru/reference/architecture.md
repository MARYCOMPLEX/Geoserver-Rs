# Архитектура на чистом Rust и иерархия крейтов

GeoServer-RS построен по принципу высокосвязной и слабосвязанной **многомодульной архитектуры Cargo Workspace**: вся система состоит из 16 базовых библиотечных крейтов и 2 исполняемых приложений. Сборка по умолчанию **не требует JVM и внешних динамических C/C++ ГИС-библиотек**, при этом сохраняется возможность подключать опциональные расширения вроде `gdal-ext` через флаги Cargo.

---

## Макроархитектура системы

```text
┌────────────────────────────────────────────────────────────────────────────┐
│               Уровень клиентов (OGC Clients и Studio UI)                   │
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
│  crates/gs-store-api ──> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (опц. --features gdal-ext)   │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir)       │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Матрица ответственности крейтов

| Крейт / Приложение | Уровень | Основные обязанности |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Базовая инфраструктура | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, токены отмены `DropGuard`, унифицированный тип ошибок `GsError` (HTTP/OGC/RFC 7807), UUID v7, шифрование ключей AES-256-GCM, `MemoryBudget`, `BackgroundTaskRegistry` |
| `crates/gs-geo` | Пространственное ядро | Единая модель геометрии, кодеки WKB/EWKB/WKT/GeoJSON/GML, полигональное отсечение и булевы операции `i_overlay`, генерализация, буферизация, пространственные индексы R-Tree |
| `crates/gs-crs` | Системы координат | Встроенный автономный справочник EPSG (включая линейку CGCS2000 `4490–4554`), разбор WKT1/WKT2, преобразования координат `proj4rs`, соблюдение порядка осей OGC, перепроецирование охватов |
| `crates/gs-cql2` | Язык фильтрации | Единое дерево выражений Filter AST: разбор CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML, вычисление в памяти и компиляция в параметризованные SQL-предикаты |
| `crates/gs-catalog` | Каталог и хранение | Доменные сущности `Workspace`/`Store`/`Resource`/`Layer`/`LayerGroup`/`Style`, неблокирующие снимки `ArcSwap<CatalogSnapshot>`, репозитории SQLite WAL и PostgreSQL, снимки YAML |
| `crates/gs-security` | Безопасность и ACL | Цепочка аутентификации JWT / API Key / Basic / OIDC / Desktop, RBAC, потоковый пространственный контроль доступа (построчный CQL2 + белый список полей + полигональное отсечение), защита от SSRF и проверка `Host`/`Origin` |
| `crates/gs-store-api` | Абстракция хранилищ | Базовые типажи `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery`, `FeatureBatch` |
| `crates/gs-stores` | Драйверы на чистом Rust | PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic, каскадные OWS |
| `crates/gs-store-gdal` | Опциональное расширение | Подключаемый через `--features gdal-ext` адаптер драйверов GDAL/OGR для редких унаследованных форматов ДЗЗ и векторов |
| `crates/gs-style` | Компиляция стилей | Единое представление `StyleIR`, двунаправленный компилятор SLD 1.0 / SE 1.1 и MapLibre v8 JSON, структурированный отчёт конвертации, пересчёт масштабов OGC и уровней Zoom |
| `crates/gs-render` | Движок рендеринга | Конвейеры `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + разрешение коллизий `rstar`) и `DirectRasterPipeline`, подписи вдоль линий, кодировщики MVT/PNG/JPEG/WebP/SVG/PDF и генерация легенд |
| `crates/gs-tilecache` | Встроенный тайловый кеш | Расчёт сеток GridSet, метатайлы 3×3 с защитой Singleflight, двухуровневый кеш (L1 `moka` в ОЗУ + L2 диск/MBTiles/S3), инвалидация после WFS-T и движок прогрева |
| `crates/gs-ows` | Классические OGC OWS | Единый диспетчер OWS, маршрутизация виртуальных сервисов, WMS 1.1.1/1.3.0, WFS 1.1/2.0(+T), WMTS 1.0/XYZ/TMS, WCS 2.0.1 |
| `crates/gs-ogcapi` | Современные OGC API | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + автономные HTML-представления |
| `crates/gs-admin-api` | Плоскость управления | Строго типизированный REST API `/api/v1/*`, локальная регистрация без копирования, чанковая загрузка с докачкой, протокол инкрементальной синхронизации кластера, поток событий SSE |
| `crates/gs-migrator` | Движок миграции | Разбор каталога `data_dir` классического Java GeoServer (XML, SLD, JCEKS, правила безопасности) по методу «чистой комнаты» и генерация отчёта миграции |
| `apps/gs-server` | Серверное приложение | Единый исполняемый файл CLI и HTTP/HTTPS-сервер со встроенной автономной сборкой `ui/dist` |
| `apps/gs-desktop` | Настольная станция | Нативная оболочка Tauri v2, управляющая изолированным дочерним процессом `gs-server` и обеспечивающая системный трей, регистрацию файлов перетаскиванием, системное хранилище ключей и экспорт QGIS |

---

## Углублённая техническая спецификация

Подробные проектные решения по контролю бюджета памяти, механизму Singleflight, схеме базы данных и модели конкурентности описаны в полной англоязычной спецификации: [Архитектура системы (ARCHITECTURE.md)](/ARCHITECTURE).
