# 项目简介与核心优势

**GeoServer-RS** 是一套采用**纯 Rust 语言从零洁净室实现**的开源空间数据服务器与双形态桌面 GIS 工作站。该项目面向云原生集群与政企离线内网部署场景，完整实现主流 OGC 经典地理空间服务协议与现代 OGC API 规范，并集成支持明暗双主题的 **GeoServer-RS Studio** 可视化运维与制图工作台。

> [!NOTE] 洁净室与开源许可声明
> GeoServer-RS 严格依据 OGC 公开技术标准独立编写，与 OSGeo 官方 Java GeoServer 项目（GPL-2.0）**无任何隶属、派生或代码复用关系**。项目采用商业友好的 **Apache-2.0 OR MIT** 双许可协议开源，详细合规政策请参阅 [洁净室开发规范](/CLEAN_ROOM_POLICY)。

---

## 与传统 Java GIS 服务器的核心差异

针对传统 Java GIS 服务器在运行时开销、冷启动耗时、离线部署复杂度、集群一致性及桌面制图协作等方面的长期工程瓶颈，GeoServer-RS 在底层架构层面进行了系统重构：

| 对比维度 | 传统 Java GIS 服务器 | GeoServer-RS（纯 Rust） |
| :--- | :--- | :--- |
| **运行时与依赖** | 依赖 JDK / Tomcat / JAI 及外部原生动态库 | **单二进制静态编译**，默认零 JVM、零外部 GDAL / PROJ 动态库（可按需启用 `gdal-ext`） |
| **启动速度与内存** | 冷启动 10–30 秒，空载常驻 1–2 GB 堆内存 | **毫秒级冷启动**，空载内存占用数十 MB，无 GC 停顿 |
| **离线内网部署** | 常依赖外部插件或在线字体与前端资源 | **全链路离线打包**（前端 UI、MapLibre、Monaco、开源字体、EPSG 坐标系库与参考底图），CI 自动校验零外部 URL |
| **产品形态** | 仅提供 Web 后台管理界面 | **原生桌面工作站（`gs-desktop`）与无头服务端（`gs-server`）双形态**，支持本地制图后增量同步至生产集群 |
| **目录与并发控制** | 分散式磁盘 XML 文件与全局配置锁 | **SQLite WAL / PostgreSQL** 结合 `ArcSwap<CatalogSnapshot>` 无锁原子快照读，支持集群 `LISTEN/NOTIFY` 实时同步 |
| **样式工程体验** | 偏重纯文本表单编辑 SLD | 统一 `StyleIR` 中间表示，集成**可视化分级设色向导、SLD 与 MapLibre 双向转换、诊断报告、服务端权威预览与版本回滚** |
| **空间安全治理** | 需额外安装独立权限扩展模块 | **内核级原生 Spatial ACL**，支持行级 CQL2 过滤、字段白名单与多边形围栏裁剪，统一覆盖 WMS / WFS / WMTS / WCS / OGC API |
| **开源许可协议** | GPL-2.0（强传染性） | **Apache-2.0 / MIT 双协议**（支持商业集成与二次开发） |

---

## 核心技术栈

- **异步服务与控制面**：`tokio`、`axum`、`tower`、`rustls`（支持 HTTPS 证书热重载）、OpenAPI 3.1 规范及离线 Scalar 接口文档。
- **纯 Rust 空间内核**：`geo`、`i_overlay`（高性能多边形裁剪与布尔运算）、`rstar`（空间 R-Tree 索引与注记避让）、`proj4rs`（内嵌 EPSG 与 CGCS2000 坐标转换）。
- **矢量与栅格渲染**：`tiny-skia`（抗锯齿矢量渲染）、`cosmic-text`（多语言字形排版与沿线注记），以及原生 GeoTIFF / COG / Shapefile / GeoPackage / FlatGeobuf / GeoParquet / PostGIS / PMTiles / MBTiles 读取器。
- **内置切片引擎（`gs-tilecache`）**：3×3 Metatile 合并与 Singleflight 防击穿、`moka` L1 内存缓存结合本地磁盘 / MBTiles / S3 `object_store` L2 缓存、WFS-T 写后自动缓存失效。
- **桌面壳与前端 Studio**：Tauri v2 原生桌面壳（监管独立 `gs-server` 子进程）配合 React 19、Tailwind CSS v4、MapLibre GL JS、Monaco Editor 及离线开源可变字体（`Inter Variable`、`Noto Sans SC Variable`、`JetBrains Mono Variable`）。

---

## 延伸阅读

- 安装部署并发布首个图层：[5 分钟快速上手](/zh/guide/quick-start)
- 浏览全部 22 个功能模块实机界面：[全功能实机图鉴](/zh/features/overview)
- 了解桌面端与服务端选型及协作流程：[桌面端与服务端双形态架构](/zh/guide/desktop-vs-server)
- 规划既有 Java GeoServer 业务平滑迁移：[从原版 Java GeoServer 迁移](/zh/guide/migration)
