# Стандарты OGC и интерактивный отладчик протоколов

GeoServer-RS объединяет поддержку классических **OGC Web Services (OWS)** и современного семейства REST/JSON-спецификаций **OGC API**. В интерфейс Studio встроена интерактивная **Консоль отладки протоколов (OGC Demo Builder)**, позволяющая тестировать рендеринг карт и выдачу геоданных без сторонних утилит и ручного составления URL.

---

## Интерактивная консоль отладки (`/demo`)

![Скриншот консоли отладки OGC-протоколов](/images/ru/18-ogc-demo.webp)

### Возможности консоли

- **Готовые шаблоны запросов для всех протоколов**: конструкторы для WMS (`GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`), WFS (`GetFeature` в форматах GeoJSON, GML, CSV, FlatGeobuf, SHAPE-ZIP), WMTS (`GetTile`), WCS (`GetCoverage`), а также OGC API (`Features`, `Tiles`, `Maps`, `Styles`, `Coverages`, `Processes`).
- **Автоподстановка параметров слоя**: при выборе любого опубликованного слоя автоматически заполняются его реальный охват (`BBOX`), система координат (`CRS`) и доступные стили, с корректным соблюдением **порядка осей «широта, долгота» для `EPSG:4326` в WMS 1.3.0**.
- **Двухрежимный просмотр ответов**:
  - графические ответы (PNG / JPEG / WebP / SVG) отображаются прямо на странице со статистикой времени рендеринга в миллисекундах и размера файла;
  - текстовые и структурированные ответы (XML / GeoJSON / JSON) выводятся в редакторе Monaco с подсветкой синтаксиса и кнопкой копирования готовой команды `curl` или полного URL.

---

## Матрица поддерживаемых протоколов OGC

| Семейство | Версии и спецификации | Основные конечные точки | Ключевые возможности |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`, `DescribeLayer`; поддержка `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV`, вывод в PNG / PNG8 / JPEG / WebP / SVG / PDF |
| **WFS и WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Сквозная потоковая выдача объектов без буферизации всего набора в ОЗУ, пагинация, сохранённые запросы (Stored Queries), атомарные транзакции WFS-T (PostGIS / GeoPackage) с автоинвалидацией кеша |
| **WMTS / XYZ / TMS** | WMTS `1.0.0`, TMS `1.0.0`, TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | Режимы KVP и RESTful, метатайлы 3×3, векторные тайлы MVT, кеширование `ETag` / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities`, `DescribeCoverage`, `GetCoverage`; пространственная и временная обрезка, перепроецирование, передискретизация и выбор подмножества каналов (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | Нативные ответы JSON / GeoJSON / OpenAPI 3.1, автономные HTML-страницы просмотра и фильтрация CQL2 |

> Полная таблица параметров и правил маршрутизации виртуальных сервисов приведена в документе [Матрица протоколов OGC (EN)](/PROTOCOL_MATRIX).
