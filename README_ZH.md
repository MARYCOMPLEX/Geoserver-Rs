<p align="center">
  <img src="docs/public/logo.svg" width="84" height="84" alt="GeoServer-RS Logo" />
</p>

<h1 align="center">GeoServer-RS</h1>

<p align="center">
  <strong>纯 Rust 洁净室开源空间数据服务器与双形态桌面 GIS 工作站</strong>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="docs/index.md">官方文档站 (VitePress Pages)</a> ·
  <a href="docs/features/overview.md">全功能实机图鉴 (25 张截图)</a> ·
  <a href="docs/guide/quick-start.md">5 分钟快速上手</a> ·
  <a href="CHANGELOG.md">更新日志</a>
</p>

<p align="center">
  <img alt="License: Apache-2.0 OR MIT" src="https://img.shields.io/badge/license-Apache--2.0%20OR%20MIT-0284C7.svg" />
  <img alt="Rust 1.85+" src="https://img.shields.io/badge/rust-1.85%2B-orange.svg" />
  <img alt="100% 离线内网就绪" src="https://img.shields.io/badge/offline-100%25%20%E7%A6%BB%E7%BA%BF%E5%B0%B1%E7%BB%AA-059669.svg" />
  <img alt="桌面端 + 服务端双形态" src="https://img.shields.io/badge/mode-%E6%A1%8C%E9%9D%A2%E7%AB%AF%20%2B%20%E6%9C%8D%E5%8A%A1%E7%AB%AF-6366F1.svg" />
</p>

<p align="center">
  <img src="docs/public/images/01-dashboard-dark.png" alt="GeoServer-RS Studio 深色模式工作台" width="100%" />
</p>

> **洁净室与非隶属声明**：GeoServer-RS 是严格依据 OGC 公开标准规范独立编写的纯 Rust 洁净室（Clean-Room）实现，与 OSGeo 官方 Java GeoServer 项目（GPL-2.0）**无任何隶属、背书或代码派生关系**。项目采用商业友好的 **Apache-2.0 / MIT** 双协议开源，详见 [docs/CLEAN_ROOM_POLICY.md](docs/CLEAN_ROOM_POLICY.md)。

---

## 核心特性

- **纯 Rust 高性能空间内核（零 JVM、零外部动态库）**：基于 `tokio`、`axum`、`geo`、`i_overlay`、`rstar`、`proj4rs`、`tiny-skia`、`cosmic-text`、`sqlx`（SQLite WAL / PostgreSQL）与 `rustls` 构建。毫秒级启动、极低内存占用、无 GC 停顿；冷门格式可通过 `--features gdal-ext` 按需启用 GDAL 扩展。
- **桌面工作站 + 集群服务端双形态**：同一套纯 Rust 引擎 (`gs-server`) 同时驱动 **单二进制服务端 / K8s 水平扩展集群** 与 **Tauri v2 原生桌面工作站 (`gs-desktop`)**，桌面端支持大文件零拷贝直注、系统托盘驻留、一键导出 QGIS 工程及本地配图增量同步至生产集群。
- **100% 离线内网可用**：内置离线 React 19 Studio UI、MapLibre GL JS、Monaco 编辑器、SIL OFL 1.1 苹果风格开源可变字体（`Inter` / `Noto Sans SC` / `JetBrains Mono`）、EPSG/CGCS2000 坐标系库与参考底图，通过 CI 零外链审计。
- **完整 OGC 经典与现代协议栈**：
  - **经典 OWS**：WMS 1.1.1/1.3.0、WFS 1.1.0/2.0.0（含 WFS-T 事务写入）、WMTS 1.0.0 / XYZ / TMS / TileJSON 3.0、WCS 2.0.1
  - **现代 OGC API**：Features、Tiles、Maps、Styles、Coverages、Processes（OpenAPI 3.1 + 离线 HTML 视图）
  - **管理控制面**：OpenAPI 3.1 `/api/v1/*` REST API + 离线 Scalar 文档 + GitOps YAML 配置快照 + 原版 `data_dir` 一键迁移引擎
- **SLD ↔ MapLibre 双向样式配图工作室**：统一 `StyleIR` 编译内核，支持分级设色向导、双向互转诊断报告、服务端权威预览、卷帘对比与样式版本回滚。
- **内核级空间围栏 ACL 与无锁目录**：`ArcSwap<CatalogSnapshot>` 并发无锁读取，内置 RBAC、行级 CQL2 过滤、属性字段白名单与 `i_overlay` 多边形空间围栏裁剪，统一覆盖全协议。

---

## 实机界面预览

<table>
  <tr>
    <td width="50%">
      <img src="docs/public/images/04-map-studio-dark.png" alt="交互式地图工作台" />
      <p align="center"><strong>交互式地图工作台</strong> — 多图层叠加、卷帘对比、像素级要素拾取与 GIS HUD</p>
    </td>
    <td width="50%">
      <img src="docs/public/images/06-style-studio-dark.png" alt="样式配图工作室" />
      <p align="center"><strong>样式配图工作室</strong> — SLD ↔ MapLibre 互转、Monaco 编辑器与服务端权威预览</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/public/images/02-dashboard-light.png" alt="浅色主题首页" />
      <p align="center"><strong>明暗双主题设计</strong> — 曜石深色与 WCAG AA 浅色主题，苹果风格离线可变字体</p>
    </td>
    <td width="50%">
      <img src="docs/public/images/19-acl-studio.png" alt="空间围栏 ACL" />
      <p align="center"><strong>空间围栏权限矩阵</strong> — 行级 CQL2 过滤、字段白名单、多边形裁剪与规则模拟器</p>
    </td>
  </tr>
</table>

👉 查看全部 22 个功能视图的 **25 张高清实机截图演示**：[全功能实机图鉴](docs/features/overview.md)。

---

## 快速开始

### 启动无头服务端（单二进制）

```bash
# 1. 编译 100% 离线前端 UI 并校验零外链
pnpm --dir ui install
pnpm --dir ui run verify

# 2. 编译纯 Rust 服务端引擎
cargo build --release -p gs-server

# 3. 启动服务（首次运行会在终端输出一次性随机管理员密码）
./target/release/gs-server serve --data-dir ./data_dir --bind 0.0.0.0:8080
```

浏览器打开 `http://127.0.0.1:8080/` 进入 **GeoServer-RS Studio**，或访问 `http://127.0.0.1:8080/api/v1/docs` 查看离线 OpenAPI 3.1 文档。

### 编译原生桌面工作站 (`gs-desktop`)

```bash
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

### 启动本地文档站（VitePress / GitHub Pages）

仓库已内置完整的 **VitePress 文档站**（`docs/`）与 **GitHub Pages 自动发布工作流**（[`.github/workflows/docs.yml`](.github/workflows/docs.yml)）。在 GitHub 仓库 `Settings -> Pages` 中将 Source 设为 **GitHub Actions**，推送到 `main` 分支后即可自动上线文档网站：

```bash
pnpm --dir docs install
pnpm --dir docs run docs:dev    # 本地预览文档站
pnpm --dir docs run docs:build  # 构建静态站点至 docs/.vitepress/dist
```

---

## 开源许可

本项目采用以下双许可协议，您可任选其一使用：

- **Apache License, Version 2.0**（[LICENSE-APACHE](LICENSE-APACHE)）
- **MIT License**（[LICENSE-MIT](LICENSE-MIT)）
