# OGC 标准协议与在线调试台

GeoServer-RS 同时实现经典的 **OGC Web Services（OWS）** 与基于 REST / JSON 的现代 **OGC API** 协议簇，并内置可视化 **OGC 协议调试台（OGC Demo Builder）**，无需依赖外部调试工具或手工拼接查询参数，即可在线验证各类协议接口的出图效果与结构化数据响应。

---

## 在线协议调试台（`/demo`）

![OGC 协议在线调试台实机截图](/images/zh/18-ogc-demo.webp)

### 调试台核心能力

- **全协议请求模板构造**：内置 WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`、WFS `GetFeature`（GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP）、WMTS `GetTile`、WCS `GetCoverage`，以及 OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes` 标准请求模板。
- **动态图层参数联动**：选定任意已发布图层后自动回填真实坐标范围（`BBOX`）、坐标参考系（`CRS`）与可用样式，并自动遵循 **WMS 1.3.0 `EPSG:4326` 纬度优先轴序** 等规范细节。
- **实时多模态响应展示**：
  - 影像响应（PNG / JPEG / WebP / SVG）直接内联渲染展示，并统计服务端渲染耗时与响应字节数；
  - 文本与结构化响应（XML / GeoJSON / JSON）经由内置 Monaco 编辑器高亮呈现，支持一键复制等效 `curl` 命令或完整请求 URL。

---

## 完整 OGC 协议覆盖矩阵

| 协议体系 | 协议版本 / 规范 | 典型端点 | 关键能力 |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic` / `DescribeLayer`；支持 `CQL_FILTER`、`TIME`、`ELEVATION`、`ENV` 及 PNG / PNG8 / JPEG / WebP / SVG / PDF 输出 |
| **WFS 与 WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | 端到端流式要素查询（无全量内存缓冲）、分页检索、Stored Queries、WFS-T 原子事务编辑（PostGIS / GeoPackage）及关联缓存自动失效 |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`、`/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP 与 RESTful 路由、3×3 Metatile、MVT 矢量瓦片、`ETag` 与 `304 Not Modified` 协商缓存 |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` / `DescribeCoverage` / `GetCoverage`；支持空间与时间裁剪、动态重投影、重采样与波段子集（`RANGESUBSET`） |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | 原生 JSON / GeoJSON / OpenAPI 3.1 与离线 HTML 浏览视图，支持标准 CQL2 过滤 |

> 逐参数兼容细节与工作区虚拟服务路由规范，请参阅 [OGC 协议支持矩阵（EN）](/PROTOCOL_MATRIX)。
