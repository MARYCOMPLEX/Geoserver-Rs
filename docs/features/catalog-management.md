# 空间目录管理（工作区 / 数据源 / 图层 / 图层组 / 资源库）

GeoServer-RS 延续了 GIS 领域成熟清晰的 **Workspace → Store → Layer → LayerGroup** 四层空间目录模型，并将元数据统一持久化于 **SQLite WAL**（单机/桌面端）或 **PostgreSQL**（高可用集群），读取侧通过 `ArcSwap<CatalogSnapshot>` 实现**完全无锁的纳秒级并发快照读取**。

---

## 1. 工作区管理 (`/workspaces`)

![工作区管理实机截图](/images/08-workspaces.png)

- **统一命名空间绑定**：每个工作区严格绑定唯一 `namespace_uri`，自动映射独立的工作区虚拟服务端点（如 `/geoserver/{workspace}/wms`、`/geoserver/{workspace}/wfs`）。
- **默认工作区与隔离工作区 (`isolated`)**：默认工作区支持在 OGC 请求中省略工作区前缀；开启隔离模式后，仅通过该工作区专属虚拟服务端点可见，适用于多租户业务隔离。

---

## 2. 数据源管理 (`/stores`)

![数据源管理实机截图](/images/09-stores.png)

- **统一多模态存储抽象**：在一个列表中统一管理矢量、栅格、影像镶嵌、预切片瓦片与级联远程 OGC 服务数据源（PostGIS、GeoPackage、Shapefile、GeoJSON、FlatGeobuf、GeoParquet、GeoTIFF/COG、ImageMosaic、PMTiles、MBTiles、Cascading WMS/WMTS/WFS）。
- **连接测试与原位扫描**：支持一键连通性测试、自动枚举数据源中的原生表/图层列表，并执行批量一键发布（`batch-publish`）。
- **凭据加密保护**：所有数据库连接密码与外部服务密钥均通过 **AES-256-GCM** 加密存储，接口响应严格脱敏，绝不明文回传前端。

---

## 3. 图层管理 (`/layers`)

![图层管理实机截图](/images/10-layers.png)

- **全量目录检索与多维筛选**：支持按工作区、数据源、图层类型（矢量 / 栅格 / 瓦片）与启用状态快速过滤，列表直观展示限定名 (`ws:layer`)、坐标系 (`CRS`)、默认样式与边界状态。
- **精细化发布配置**：点击进入详情可配置 CRS 重投影策略、原生/经纬度边界框一键重算（`compute-bounds`）、时间/高程维度（`TIME`/`ELEVATION`）、属性字段裁剪与 SQL View 参数正则校验。
- **一键联动预览**：每一行均提供直达 **地图工作台** 与 **样式配图** 的快捷入口。

---

## 4. 图层组管理 (`/layer-groups`)

![图层组管理实机截图](/images/11-layer-groups.png)

- **复合底图编排**：可将多个矢量、栅格图层或子图层组按指定渲染先后次序编排为单一逻辑图层对外发布。
- **完整支持 5 种 OGC LayerGroup 模式**：`SINGLE`（单一合并图层）、`OPAQUE`（不透明容器）、`NAMED`（树状可展开）、`CONTAINER`（纯目录容器）与 `EO`（对地观测模式），并支持实时合成地图预览与复合图例生成。

---

## 5. 图标符号与离线字体库 (`/resources`)

![图标符号与离线字体库实机截图](/images/12-resources.png)

- **离线制图资产集中托管**：集中管理 SVG/PNG 点符号图标、自定义 `.ttf`/`.otf` 字体文件与 `GetFeatureInfo` 的 MiniJinja 模板文件。
- **零豆腐块离线保障**：引擎自动将托管字体与内嵌开源回退字体融合注册到 `cosmic-text` 排版器，并对外提供本地 `/fonts/{fontstack}/{range}.pbf` 与 `/sprites/{style}` 离线服务。
