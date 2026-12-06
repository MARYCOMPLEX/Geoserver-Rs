<p align="center">
  <img src="docs/public/logo.svg" width="80" height="80" alt="GeoServer-RS Logo" />
</p>

<h1 align="center">GeoServer-RS</h1>

<p align="center">
  <strong>纯 Rust 洁净室开源空间数据服务器与双形态桌面 GIS 工作站</strong>
</p>

<p align="center">
  <a href="https://marycomplex.github.io/Geoserver-Rs/zh/"><strong>官方文档站</strong></a> ·
  <a href="README.md">English</a> ·
  <a href="https://marycomplex.github.io/Geoserver-Rs/zh/features/overview">全功能实机图鉴 (25 张截图)</a> ·
  <a href="docs/ARCHITECTURE.md">系统架构规范</a> ·
  <a href="CHANGELOG.md">更新日志</a>
</p>

<p align="center">
  <sub>
    <strong>全球多语言文档 (16 种语言):</strong><br />
    <a href="https://marycomplex.github.io/Geoserver-Rs/">English</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/zh/">简体中文</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/zh-TW/">繁體中文</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/ja/">日本語</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/ko/">한국어</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/de/">Deutsch</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/fr/">Français</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/es/">Español</a>
    <br />
    <a href="https://marycomplex.github.io/Geoserver-Rs/pt/">Português</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/ru/">Русский</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/ar/">العربية</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/it/">Italiano</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/tr/">Türkçe</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/vi/">Tiếng Việt</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/id/">Bahasa Indonesia</a> ·
    <a href="https://marycomplex.github.io/Geoserver-Rs/hi/">हिन्दी</a>
  </sub>
</p>

<p align="center">
  <a href="LICENSE-APACHE"><img alt="许可协议: Apache-2.0 OR MIT" src="https://img.shields.io/badge/license-Apache--2.0%20OR%20MIT-0f4c81?style=flat-square" /></a>
  <a href="Cargo.toml"><img alt="Rust 1.85+" src="https://img.shields.io/badge/rust-1.85%2B-1e293b?style=flat-square" /></a>
  <a href="docs/OFFLINE_DEPLOYMENT.md"><img alt="100% 离线内网就绪" src="https://img.shields.io/badge/deployment-100%25%20air--gapped-334155?style=flat-square" /></a>
  <a href="docs/ARCHITECTURE.md"><img alt="桌面端与服务端双形态" src="https://img.shields.io/badge/runtime-Desktop%20%2B%20Server-1e293b?style=flat-square" /></a>
  <a href="https://marycomplex.github.io/Geoserver-Rs/zh/"><img alt="多语言文档: 16 种语言" src="https://img.shields.io/badge/docs-16%20languages-0f4c81?style=flat-square" /></a>
</p>

<p align="center">
  <img src="docs/public/images/zh/01-dashboard-dark.webp" alt="GeoServer-RS Studio 深色模式工作台" width="100%" />
</p>

> **洁净室与非隶属声明**：GeoServer-RS 是严格依据 OGC 公开标准规范独立编写的纯 Rust 洁净室（Clean-Room）项目，与 OSGeo 官方 Java GeoServer 项目（GPL-2.0）**无任何隶属、赞助、背书或代码派生关系**。兼容性仅限定于 OGC 公开协议与领域概念层面。项目采用 **Apache-2.0 / MIT** 双许可协议开源，详见 [docs/CLEAN_ROOM_POLICY.md](docs/CLEAN_ROOM_POLICY.md)。

---

## 核心架构特性

- **纯 Rust 高性能空间内核（零 JVM、零外部运行时动态库）**：基于 `tokio`、`axum`、`geo`、`i_overlay`、`rstar`、`proj4rs`、`tiny-skia`、`cosmic-text`、`sqlx`（SQLite WAL / PostgreSQL）与 `rustls` 构建。具备毫秒级冷启动、可控内存开销与无 GC 停顿特性；可选 GDAL/OGR 驱动通过 `--features gdal-ext` 严格隔离。
- **桌面工作站与集群服务端双形态**：同一可执行引擎（`gs-server`）同时支撑**单二进制无头服务端 / Kubernetes 水平扩展集群**与 **Tauri v2 原生桌面工作站（`gs-desktop`）**。桌面端以隔离守护子进程运行引擎，支持本地大文件零拷贝直注、系统托盘驻留、QGIS 工程导出以及本地到生产集群的差异同步发布。
- **100% 离线内网自包含交付**：内置 React 19 Studio 工作台、MapLibre GL JS（本地 CSP Worker）、Monaco 编辑器（本地语言 Worker）、SIL OFL 1.1 开源可变字体（`Inter`、`Noto Sans SC`、`JetBrains Mono`）、EPSG / CGCS2000 坐标系注册表、制图图标集与离线参考底图，全部静态编入单一二进制文件，并由 CI 执行 `ui/scripts/check-offline.mjs` 零外链审计。
- **完整 OGC 经典服务与现代 OGC API 协议栈**：
  - **经典 OWS**：WMS 1.1.1 / 1.3.0、WFS 1.1.0 / 2.0.0（含 WFS-T 事务写入）、WMTS 1.0.0 / XYZ / TMS / TileJSON 3.0、WCS 2.0.1。
  - **现代 OGC API**：Features、Tiles、Maps、Styles、Coverages 与 Processes，内置 OpenAPI 3.1 文档与离线 HTML 视图。
  - **管理控制面**：强类型 OpenAPI 3.1 `/api/v1/*` REST API、离线 Scalar 调试文档（`/api/v1/docs`）、GitOps YAML/JSON 声明式配置快照与原版 `data_dir` 洁净室迁移工具（`gs-migrator`）。
- **统一 `StyleIR` 与 SLD / MapLibre 双向样式配图工作室**：支持 OGC SLD 1.0、SE 1.1 与 MapLibre Style v8 JSON 的可视化编辑与双向转换，输出结构化有损转换诊断报告，并提供服务端权威渲染预览、卷帘对比与样式版本回滚。
- **无锁目录引擎与内核级流式空间 ACL**：基于 `ArcSwap<CatalogSnapshot>` 与持久化 `imbl` 数据结构实现无锁并发读，配合 PostgreSQL `LISTEN/NOTIFY` 集群增量同步；内核统一执行 RBAC、行级 CQL2 过滤、属性字段白名单及 `i_overlay` 多边形空间围栏裁剪，穿透全部 OGC 协议。

---

## 实机界面预览

<table>
  <tr>
    <td width="50%">
      <img src="docs/public/images/zh/04-map-studio-dark.webp" alt="交互式地图工作台" />
      <p align="center"><strong>交互式地图工作台</strong> — 多图层叠加、卷帘对比、像素级 GetFeatureInfo 拾取与坐标 HUD</p>
    </td>
    <td width="50%">
      <img src="docs/public/images/zh/06-style-studio-dark.webp" alt="样式配图工作室" />
      <p align="center"><strong>样式配图工作室</strong> — SLD 与 MapLibre 双向转换、Monaco 编辑器与服务端权威预览</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/public/images/zh/02-dashboard-light.webp" alt="WCAG AA 浅色主题首页" />
      <p align="center"><strong>明暗双主题工作台</strong> — 曜石深色与 WCAG AA 浅色主题，内置离线可变字体包</p>
    </td>
    <td width="50%">
      <img src="docs/public/images/zh/19-acl-studio.webp" alt="空间围栏权限矩阵" />
      <p align="center"><strong>空间围栏权限矩阵</strong> — 行级 CQL2 过滤、字段白名单、多边形空间裁剪与规则模拟器</p>
    </td>
  </tr>
</table>

查看覆盖全部 22 个功能视图的 **25 张高清实机截图**：[全功能实机图鉴](https://marycomplex.github.io/Geoserver-Rs/zh/features/overview)（[仓库文档源文件](docs/zh/features/overview.md)）。

---

## 快速开始

### 1. 克隆代码仓库

```bash
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs
```

### 2. 编译并启动无头服务端（`gs-server`）

环境要求：Rust 1.85+、Node.js 22+、`pnpm` 9+。

```bash
# 1. 构建 100% 离线前端 UI 并校验零外链
pnpm --dir ui install
pnpm --dir ui run verify

# 2. 编译纯 Rust 服务端二进制文件
cargo build --release -p gs-server

# 3. 启动服务（首次运行将在终端打印一次性随机 Argon2id 管理员密码）
./target/release/gs-server serve --data-dir ./data_dir --bind 0.0.0.0:8080
```

浏览器访问 `http://127.0.0.1:8080/` 打开 **GeoServer-RS Studio**，或访问 `http://127.0.0.1:8080/api/v1/docs` 查看离线 OpenAPI 3.1 接口文档。

### 3. 编译原生桌面工作站（`gs-desktop`）

```bash
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

### 4. Docker 与 Kubernetes 部署

多阶段 Distroless Dockerfile、Docker Compose（SQLite 单机与 PostgreSQL 高可用集群）、Helm Chart 以及 Nginx、Caddy 与 systemd 模板均位于 [`deploy/`](deploy/) 目录。

```bash
cd deploy/docker
docker compose -f docker-compose.sqlite.yml up -d
```

---

## 文档站与技术规范

官方多语言文档门户发布于 **[https://marycomplex.github.io/Geoserver-Rs/zh/](https://marycomplex.github.io/Geoserver-Rs/zh/)**，基于 [`docs/`](docs/) 目录下的 VitePress 站点构建，并通过 [`.github/workflows/docs.yml`](.github/workflows/docs.yml) 自动部署至 GitHub Pages：

```bash
pnpm --dir docs install
pnpm --dir docs run docs:dev     # 本地热重载预览
pnpm --dir docs run docs:build   # 构建静态站点至 docs/.vitepress/dist
```

核心指南与工程技术规范：

- [项目简介与快速上手](https://marycomplex.github.io/Geoserver-Rs/zh/guide/introduction)
- [全功能实机图鉴（25 张截图）](https://marycomplex.github.io/Geoserver-Rs/zh/features/overview)
- [CLI 命令与 `/api/v1` 接口速查](https://marycomplex.github.io/Geoserver-Rs/zh/reference/api-and-cli)
- [系统架构设计规范（`docs/ARCHITECTURE.md`）](docs/ARCHITECTURE.md)
- [OGC 协议与参数支持矩阵（`docs/PROTOCOL_MATRIX.md`）](docs/PROTOCOL_MATRIX.md)
- [样式引擎兼容性矩阵（`docs/STYLE_COMPATIBILITY.md`）](docs/STYLE_COMPATIBILITY.md)
- [离线与内网部署指南（`docs/OFFLINE_DEPLOYMENT.md`）](docs/OFFLINE_DEPLOYMENT.md)
- [原版 Java GeoServer 迁移指南（`docs/MIGRATION_GUIDE.md`）](docs/MIGRATION_GUIDE.md)
- [安全加固指南（`docs/SECURITY_HARDENING.md`）](docs/SECURITY_HARDENING.md)
- [洁净室工程合规政策（`docs/CLEAN_ROOM_POLICY.md`）](docs/CLEAN_ROOM_POLICY.md)

---

## 工作区模块结构

| Crate / 应用 | 核心职责 |
| :--- | :--- |
| `crates/gs-kernel` | `RequestContext`、`RuntimeMode`、`VirtualServiceScope`、`SecurityPrincipal`、取消 `DropGuard`、`GsError`、UUID v7、AES-256-GCM 加密、`MemoryBudget`、`BackgroundTaskRegistry` |
| `crates/gs-geo` | 几何模型、WKB/EWKB/WKT/GeoJSON/GML 编解码、`i_overlay` 裁剪与布尔运算、几何简化、缓冲区分析、R-tree 空间索引 |
| `crates/gs-crs` | 内嵌离线 EPSG 与 CGCS2000 坐标系注册表、WKT1/WKT2 解析、`proj4rs` 坐标变换、OGC 轴序合规校验 |
| `crates/gs-cql2` | 统一过滤 AST（CQL / ECQL / CQL2-Text / CQL2-JSON / FES XML）、内存求值器、参数化 SQL 编译器 |
| `crates/gs-catalog` | 领域模型（`Workspace`、`Store`、`Resource`、`Layer`、`LayerGroup`、`Style`）、`ArcSwap<CatalogSnapshot>`、SQLite/PostgreSQL 仓储、YAML 快照 |
| `crates/gs-security` | 认证链（JWT / API Key / Basic / OIDC / 桌面会话令牌）、RBAC、流式空间 ACL 引擎、SSRF 与 Host/Origin 防护 |
| `crates/gs-store-api` | 数据源核心 Trait 契约（`VectorStore`、`VectorTransactionalStore`、`CoverageReader`、`TileSource`、`StoreFactory`） |
| `crates/gs-stores` | 纯 Rust 数据源实现：PostGIS、GeoPackage、Shapefile、GeoJSON、FlatGeobuf、GeoParquet、COG/GeoTIFF、PMTiles、MBTiles、影像镶嵌、级联 OWS |
| `crates/gs-store-gdal` | 可选 `--features gdal-ext` 扩展适配层，按需接入 GDAL/OGR 驱动 |
| `crates/gs-style` | 统一 `StyleIR`、SLD 1.0/SE 1.1 与 MapLibre Style v8 双向编译器、结构化转换报告、OGC 比例尺与层级换算 |
| `crates/gs-render` | `DirectRasterPipeline`、`VectorRenderPipeline`（`tiny-skia` + `cosmic-text` + `rstar`）、沿线弯曲注记、MVT/PNG/JPEG/WebP/SVG/PDF 编码与图例生成 |
| `crates/gs-tilecache` | 内置切片缓存：GridSets、3×3 元瓦片 Singleflight 防击穿、`moka` L1 内存与磁盘/MBTiles/S3 L2 缓存、WFS-T 自动失效与预切片 |
| `crates/gs-ows` | 经典 OGC 协议分发器、虚拟服务路由、WMS 1.1.1/1.3.0、WFS 1.1.0/2.0.0 + WFS-T、WMTS 1.0.0/XYZ/TMS、WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC API Features / Tiles / Maps / Styles / Coverages / Processes、OpenAPI 3.1 与离线 HTML 视图 |
| `crates/gs-admin-api` | `/api/v1/*` OpenAPI 3.1 REST API、本地路径零拷贝直注、分片断点续传、集群差异同步协议与 SSE 监控流 |
| `crates/gs-migrator` | 原版 Java GeoServer `data_dir`（XML / SLD / JCEKS / 安全规则）洁净室导入工具 |
| `apps/gs-server` | 单二进制无头服务端与 CLI 工具（`serve`、`service`、`config`、`migrate-geoserver`、`db`、`user`、`cache`、`crs`、`version`） |
| `apps/gs-desktop` | Tauri v2 原生桌面 GIS 工作站壳层，以隔离 Sidecar 子进程方式监管 `gs-server` |

---

## 参与贡献与安全披露

- 提交 Pull Request 前请阅读 [CONTRIBUTING.md](CONTRIBUTING.md)、[docs/CLEAN_ROOM_POLICY.md](docs/CLEAN_ROOM_POLICY.md) 与 [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)。
- 安全漏洞请依据 [SECURITY.md](SECURITY.md) 通过私密通道披露，切勿在公开 Issue 中发布。

## 开源许可

本项目采用以下双许可协议，您可任选其一使用：

- **Apache License, Version 2.0**（[LICENSE-APACHE](LICENSE-APACHE)）
- **MIT License**（[LICENSE-MIT](LICENSE-MIT)）
