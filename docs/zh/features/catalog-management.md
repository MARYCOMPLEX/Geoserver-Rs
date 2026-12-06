# 空间目录管理（工作区 / 数据源 / 图层 / 图层组 / 资源库）

GeoServer-RS 沿用 GIS 领域成熟清晰的 **Workspace / Store / Layer / LayerGroup** 四层空间目录模型，将元数据持久化于 **SQLite WAL**（单机与桌面端）或 **PostgreSQL**（高可用集群），并在读取侧借助 `ArcSwap<CatalogSnapshot>` 实现**无锁、纳秒级的原子并发快照读取**。

---

## 1. 工作区管理（`/workspaces`）

![工作区管理实机截图](/images/zh/08-workspaces.webp)

- **统一命名空间绑定**：每个工作区绑定唯一的 `namespace_uri`，自动映射专属的工作区虚拟服务端点（例如 `/geoserver/{workspace}/wms`、`/geoserver/{workspace}/wfs`）。
- **默认工作区与隔离模式（`isolated`）**：默认工作区支持在 OGC 请求中省略工作区前缀；开启隔离模式后，该工作区下的资源仅通过其专属虚拟服务端点对外可见，适用于多租户业务隔离。

---

## 2. 数据源管理（`/stores`）

![数据源管理实机截图](/images/zh/09-stores.webp)

- **统一多模态存储抽象**：在同一管理视图下统筹矢量、栅格、影像镶嵌、预切片瓦片及级联远程 OGC 服务数据源（PostGIS、GeoPackage、Shapefile、GeoJSON、FlatGeobuf、GeoParquet、GeoTIFF / COG、ImageMosaic、PMTiles、MBTiles、Cascading WMS / WMTS / WFS）。
- **连通性测试与原位枚举**：支持一键测试连接状态、自动发现数据源内的原生数据表或覆盖图层清单，并执行批量一键发布（`batch-publish`）。
- **凭据加密保护**：所有数据库连接口令与外部服务密钥均采用 **AES-256-GCM** 加密存储，管理接口响应严格脱敏，绝不向前端回传明文凭据。

---

## 3. 图层管理（`/layers`）

![图层管理实机截图](/images/zh/10-layers.webp)

- **全量目录检索与多维筛选**：支持按工作区、数据源、图层类型（矢量 / 栅格 / 瓦片）与启用状态组合筛选，直观展示限定名（`ws:layer`）、坐标系（CRS）、默认样式与边界状态。
- **精细化发布参数**：详情页支持配置 CRS 重投影策略、原生与经纬度边界框一键重算（`compute-bounds`）、时间与高程维度（`TIME` / `ELEVATION`）、属性字段裁剪及 SQL View 参数正则校验。
- **快捷联动预览**：每一图层条目均提供直达 **地图工作台** 与 **样式配图** 的操作入口。

---

## 4. 图层组管理（`/layer-groups`）

![图层组管理实机截图](/images/zh/11-layer-groups.webp)

- **复合底图编排**：可将多个矢量图层、栅格图层或子图层组按指定渲染次序编排为单一逻辑图层对外提供服务。
- **完整支持 5 种 OGC LayerGroup 模式**：涵盖 `SINGLE`（单一合并图层）、`OPAQUE`（不透明容器）、`NAMED`（树状可展开）、`CONTAINER`（纯目录容器）与 `EO`（对地观测模式），并支持实时合成预览与复合图例生成。

---

## 5. 图标符号与离线字体库（`/resources`）

![图标符号与离线字体库实机截图](/images/zh/12-resources.webp)

- **离线制图资产托管**：集中管理 SVG / PNG 点符号图标、自定义 `.ttf` / `.otf` 字体文件及 `GetFeatureInfo` 响应的 MiniJinja 模板文件。
- **离线字形完整渲染保障**：引擎自动将托管字体与内嵌开源回退字体统一注册至 `cosmic-text` 排版引擎，避免断网环境出现中文缺字方块，并同步提供本地 `/fonts/{fontstack}/{range}.pbf` 与 `/sprites/{style}` 离线静态资源服务。
