# OGC 标准协议与在线调试台

GeoServer-RS 同时实现了经典的 **OGC Web Services (OWS)** 与新一代基于 REST/JSON 的 **OGC API** 协议簇，并内置了可视化 **OGC 协议调试台（OGC Demo Builder）**，无需打开 Postman 或手拼 URL 即可现场验证每一个接口的出图与数据返回。

---

## 在线协议调试台 (`/demo`)

![OGC 协议在线调试台实机截图](/images/18-ogc-demo.png)

### 调试台核心能力

- **全协议请求模板一键生成**：内置 WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`、WFS `GetFeature`（GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP）、WMTS `GetTile`、WCS `GetCoverage` 以及 OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes` 常用请求构造器。
- **动态图层与参数联动**：选择任意已发布图层后自动填充其真实坐标范围 (`BBOX`)、坐标系 (`CRS`) 与可用样式，自动处理 **WMS 1.3.0 `EPSG:4326` 纬度优先轴序** 等规范细节。
- **实时双模式响应渲染**：
  - 图片响应（PNG / JPEG / WebP / SVG）直接内联可视化展示并统计毫秒级渲染耗时与体积；
  - 文本/结构化响应（XML / GeoJSON / JSON）通过内置 Monaco 编辑器语法高亮展示，并支持一键复制 `curl` 命令或完整请求 URL。

---

## 完整 OGC 协议覆盖一览

| 协议体系 | 协议版本 / 规范 | 典型端点 | 关键能力 |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic` / `DescribeLayer`；支持 `CQL_FILTER`、`TIME`、`ELEVATION`、`ENV`、多输出格式（PNG/PNG8/JPEG/WebP/SVG/PDF） |
| **WFS & WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | 端到端流式要素查询（无全量内存缓冲）、分页、Stored Queries、WFS-T 原子事务编辑（PostGIS / GeoPackage）与自动缓存失效 |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`、`/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP & RESTful、3×3 Metatile、MVT 矢量瓦片、ETag / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` / `DescribeCoverage` / `GetCoverage`；支持空间/时间裁剪、重投影、重采样与波段子集 (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | 原生 JSON / GeoJSON / OpenAPI 3.1 与离线 HTML 浏览视图，支持 CQL2 过滤 |

> 完整逐参数支持清单与虚拟服务路由规则，请查阅 [OGC 协议支持矩阵 (EN)](/PROTOCOL_MATRIX)。
