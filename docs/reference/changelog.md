# 版本更新日志

本页记录 GeoServer-RS 各正式版本的重大功能演进、架构升级与安全修复（遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 规范）。

---

## `v0.1.0` — 2026-12-06（首个开源完整预览版）

### 核心空间引擎 (`gs-server` & 16 Crates)
- **纯 Rust 空间内核**：完成 `gs-kernel`、`gs-geo`、`gs-crs`、`gs-cql2`、`gs-catalog`、`gs-security`、`gs-store-api`、`gs-stores`、`gs-style`、`gs-render`、`gs-tilecache`、`gs-ows`、`gs-ogcapi`、`gs-admin-api`、`gs-migrator` 全栈实现，默认零 JVM、零外部动态库。
- **完整 OGC 协议栈**：支持 WMS 1.1.1/1.3.0、WFS 1.1/2.0（含 WFS-T 事务写入）、WMTS 1.0/XYZ/TMS/TileJSON、WCS 2.0.1 及现代 OGC API（Features / Tiles / Maps / Styles / Coverages / Processes）。
- **内置切片与高并发保护**：实现 `gs-tilecache`（L1 `moka` + L2 磁盘/MBTiles/S3、3×3 Metatile Singleflight、WFS-T 自动缓存失效）与 `ArcSwap<CatalogSnapshot>` 无锁目录读取。
- **安全与空间围栏 ACL**：实现 Argon2id 密码、JWT / API Key / Basic / OIDC 认证链、流式空间围栏 ACL（行级 CQL2 + 列白名单 + 多边形裁剪）与全链路审计日志。
- **原版迁移验证**：通过原版 GeoServer `data/release` 经典数据集实测，完整验证工作区、矢量/栅格数据源、图层组、SLD 样式与 OGC 出图兼容性。

### 双形态桌面工作站与 Studio 2.0 UI (`gs-desktop` & `ui/`)
- **Tauri v2 原生桌面壳**：独立子进程监管 `gs-server --child`，支持 `stdin` 安全令牌握手、本地文件零拷贝直注、系统托盘驻留、窗口聚焦恢复与局域网安全共享。
- **现代化 Studio 2.0 界面**：全新设计 22 个核心功能视图，内置 **曜石深色** 与 **WCAG AA 浅色** 双主题、3 步新手引导首页、236px 清晰分组侧边栏、全局命令面板（`Ctrl+K`）与底部诊断台。
- **100% 离线苹果风格开源字体**：本地打包 `Inter Variable`（支持 `opsz` 光学字号）、`Noto Sans SC Variable` 与 `JetBrains Mono Variable`（全部 SIL OFL 1.1），通过 CI 零外链审计。
- **错误提示与容错加固**：过滤非 JSON HTML 网关异常原文并实现 Toast 按错误类型去重，杜绝后端离线/重启时的弹窗刷屏。

### 文档与开源工程体系
- 新增基于 **VitePress** 的官方静态文档站（`docs/`）与自动部署 **GitHub Pages** 工作流（`.github/workflows/docs.yml`），附 25 张全功能实机高清截图与中英文开源文档。
