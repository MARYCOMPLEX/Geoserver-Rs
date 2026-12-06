# 纯 Rust 架构与 Crate 分层概览

GeoServer-RS 采用高内聚、低耦合的 **Cargo Workspace 多 Crate 分层架构**，全栈由 16 个核心库 Crate 与 2 个可执行前端应用构成。默认构建**不依赖任何 JVM 或外部 C/C++ GIS 动态库**，并支持通过 Feature Flag 按需启用 `gdal-ext` 等可选扩展。

---

## 宏观系统架构

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                   客户端接入层 (OGC Clients & Studio UI)                    │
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
│                      └── crates/gs-store-gdal (可选 --features gdal-ext)    │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir 导入)  │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## 核心 Crate 职责表

| Crate / App | 所属层次 | 核心职责 |
| :--- | :--- | :--- |
| `crates/gs-kernel` | 基础设施层 | `RequestContext`、`RuntimeMode`、`VirtualServiceScope`、取消令牌 `DropGuard`、统一 `GsError`（HTTP/OGC/RFC 7807）、UUID v7、AES-256-GCM 密钥封装、`MemoryBudget`、`BackgroundTaskRegistry` |
| `crates/gs-geo` | 空间基础层 | 统一几何模型、WKB/EWKB/WKT/GeoJSON/GML 编解码、`i_overlay` 多边形裁剪与布尔运算、几何抽稀、缓冲区、R-Tree 空间索引 |
| `crates/gs-crs` | 坐标参考层 | 内嵌离线 EPSG 注册表（含全系列 CGCS2000 `4490–4554`）、WKT1/WKT2 解析、`proj4rs` 坐标转换、OGC 轴序合规、边界框重投影 |
| `crates/gs-cql2` | 过滤表达式层 | 统一 Filter AST，支持 CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML 解析、内存求值与参数化 SQL 下推编译 |
| `crates/gs-catalog` | 目录与持久化 | `Workspace`/`Store`/`Resource`/`Layer`/`LayerGroup`/`Style` 领域模型、`ArcSwap<CatalogSnapshot>` 无锁快照、SQLite WAL / PostgreSQL 仓储、YAML 快照 |
| `crates/gs-security` | 安全与空间围栏 | JWT/API Key/Basic/OIDC/Desktop 会话认证链、RBAC、流式空间 ACL（行级 CQL2 + 列白名单 + 多边形裁剪）、SSRF 与 Host/Origin 防护 |
| `crates/gs-store-api` | 存储抽象层 | `VectorStore`、`VectorTransactionalStore`、`CoverageReader`、`TileSource`、`VectorQuery`、`FeatureBatch` 等核心 Trait |
| `crates/gs-stores` | 纯 Rust 存储实现 | PostGIS、GeoPackage、Shapefile、GeoJSON、FlatGeobuf、GeoParquet、COG/GeoTIFF、PMTiles、MBTiles、ImageMosaic、Cascading OWS |
| `crates/gs-store-gdal` | 可选扩展层 | 通过 `--features gdal-ext` 可选接入 GDAL/OGR 驱动，适配冷门历史遥感/矢量格式 |
| `crates/gs-style` | 样式编译层 | 统一 `StyleIR`，SLD 1.0/SE 1.1 与 MapLibre v8 JSON 双向编译器、结构化转换诊断报告、OGC 比例尺 ↔ Zoom 换算 |
| `crates/gs-render` | 渲染出图引擎 | `VectorRenderPipeline`（`tiny-skia` + `cosmic-text` + `rstar` 避让）、`DirectRasterPipeline`、沿线注记、MVT/PNG/JPEG/WebP/SVG/PDF 编码器与图例渲染 |
| `crates/gs-tilecache` | 内置切片缓存 | GridSet 网格计算、3×3 Metatile Singleflight、`moka` L1 内存 + 磁盘/MBTiles/S3 L2 缓存、WFS-T 写后失效与预热引擎 |
| `crates/gs-ows` | 经典 OGC 协议 | 统一 OWS 分发器、虚拟服务作用域路由、WMS 1.1.1/1.3.0、WFS 1.1/2.0(+T)、WMTS 1.0/XYZ/TMS、WCS 2.0.1 |
| `crates/gs-ogcapi` | 现代 OGC API | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + 离线 HTML 视图 |
| `crates/gs-admin-api` | 管理控制面 | `/api/v1/*` 强类型 REST API、本地零拷贝直注、分片断点上传、集群增量同步协议、SSE 实时事件流 |
| `crates/gs-migrator` | 迁移引擎 | 原版 Java GeoServer `data_dir` XML/SLD/JCEKS/安全规则洁净室解析与迁移报告生成 |
| `apps/gs-server` | 服务端应用 | 单二进制 CLI 与 HTTP/HTTPS 服务端（嵌入离线 `ui/dist`） |
| `apps/gs-desktop` | 桌面工作站 | Tauri v2 原生桌面壳，以独立子进程模式监管 `gs-server` 并提供托盘、零拷贝拖放、系统 Keyring 与 QGIS 导出 |

---

## 深入阅读

如需了解内存预算控制、单飞行锁、数据库表设计及并发模型等底层细节，请参阅完整英文架构白皮书：[系统架构白皮书 (ARCHITECTURE.md)](/ARCHITECTURE)。
