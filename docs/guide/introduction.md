# 项目简介与核心优势

**GeoServer-RS** 是一套采用**纯 Rust 语言从零洁净室实现**的新一代开源空间数据服务器与双形态桌面 GIS 工作站。它面向现代云原生集群与政企离线内网场景，完整实现了主流 OGC 经典地理空间服务协议与新一代 OGC API 规范，并提供一套现代化、低门槛、支持明暗双主题的 **GeoServer-RS Studio** 可视化工作台。

> [!NOTE] 洁净室与开源许可声明
> GeoServer-RS 是严格依据 OGC 公开标准规范独立编写的洁净室（Clean-Room）实现，与 OSGeo 官方 Java GeoServer 项目（GPL-2.0）**无任何隶属、派生或代码复用关系**。项目采用商业友好的 **Apache-2.0 OR MIT** 双许可协议开源，详细合规政策见 [洁净室开发规范](/CLEAN_ROOM_POLICY)。

---

## 为什么选择 GeoServer-RS？

传统 Java GIS 服务器在资源占用、冷启动速度、离线部署复杂度、多节点一致性以及桌面端交互体验上存在长期痛点。GeoServer-RS 针对这些工程难题进行了底层架构级重塑：

| 对比维度 | 传统 Java GIS 服务器 | GeoServer-RS（纯 Rust） |
| :--- | :--- | :--- |
| **运行时与依赖** | 依赖 JDK / Tomcat / JAI / 外部动态库 | **单二进制静态编译**，默认零 JVM、零外部 GDAL/PROJ 动态库（可选开启 `gdal-ext`） |
| **启动速度与内存** | 冷启动 10–30 秒，空载常驻 1–2 GB 堆内存 | **毫秒级冷启动**，空载内存仅数十 MB，无 GC 停顿 |
| **离线内网部署** | 常需外置插件、外链字体/前端资源 | **100% 离线打包**（前端 UI + MapLibre + Monaco + 开源字体 + EPSG 坐标系 + 底图），CI 自动校验 0 外部 URL |
| **产品形态** | 仅 Web 后台管理界面 | **原生桌面工作站 (`gs-desktop`) + 无头服务端 (`gs-server`) 双形态**，本地配图后一键同步至生产集群 |
| **目录与并发锁** | 磁盘分散 XML 文件 + 全局配置锁 | **SQLite WAL / PostgreSQL** + `ArcSwap<CatalogSnapshot>` 无锁原子快照读，支持集群 `LISTEN/NOTIFY` 实时同步 |
| **样式工程体验** | 传统纯文本表单编辑 SLD | 统一 `StyleIR` 内核，**可视化分级设色向导 + SLD ↔ MapLibre 双向转换 + 诊断报告 + 权威预览 + 版本回滚** |
| **空间安全治理** | 需额外安装 GeoFence 插件 | **内核级原生 Spatial ACL**，支持行级 CQL2、字段白名单与多边形围栏裁剪，统一穿透 WMS/WFS/WMTS/WCS/OGC API |
| **开源许可协议** | GPL-2.0（传染性较强） | **Apache-2.0 / MIT 双协议**（商业集成与二次开发友好） |

---

## 核心技术栈一览

- **异步服务与控制面**：`tokio`、`axum`、`tower`、`rustls`（内置 HTTPS 证书热重载）、OpenAPI 3.1 + 离线 Scalar API 文档
- **纯 Rust 空间引擎**：`geo`、`i_overlay`（高性能多边形裁剪与布尔运算）、`rstar`（空间 R-Tree 索引与标注避让）、`proj4rs`（内嵌 EPSG / CGCS2000 投影转换）
- **矢量与栅格渲染**：`tiny-skia`（矢量抗锯齿渲染）、`cosmic-text`（多语言字形排版与沿线标注）、原生 GeoTIFF/COG/Shapefile/GeoPackage/FlatGeobuf/GeoParquet/PostGIS/PMTiles/MBTiles 读取器
- **内置切片引擎 (`gs-tilecache`)**：3×3 Metatile 合并与 Singleflight 防击穿、`moka` L1 内存缓存 + 本地磁盘 / MBTiles / S3 `object_store` L2 缓存、WFS-T 写后自动失效
- **桌面壳与前端 Studio**：Tauri v2 原生桌面壳（监管独立 `gs-server` 子进程）+ React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Editor + 苹果风格离线可变字体（`Inter Variable` + `Noto Sans SC Variable` + `JetBrains Mono Variable`）

---

## 下一步阅读

- 想在 5 分钟内跑起来并发布第一个图层？查看 [5 分钟快速上手](/guide/quick-start)
- 想一览软件 22 个核心模块的全部实机界面？查看 [全功能实机图鉴](/features/overview)
- 想了解桌面端和服务端该如何选型与联动？查看 [桌面端 vs 服务端双形态](/guide/desktop-vs-server)
- 计划从原版 Java GeoServer 迁移现有业务？查看 [从原版 Java GeoServer 迁移](/guide/migration)
