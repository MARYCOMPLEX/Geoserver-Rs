# 版本更新日志

本页记录 GeoServer-RS 各正式版本的功能演进、架构变更与安全修复（遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 规范）。

---

## `v0.1.0` — 2026-12-06（首个开源完整预览版）

### 核心空间引擎（`gs-server` 与 16 个核心 Crate）
- **纯 Rust 空间内核**：完成 `gs-kernel`、`gs-geo`、`gs-crs`、`gs-cql2`、`gs-catalog`、`gs-security`、`gs-store-api`、`gs-stores`、`gs-style`、`gs-render`、`gs-tilecache`、`gs-ows`、`gs-ogcapi`、`gs-admin-api`、`gs-migrator` 全栈实现，默认零 JVM、零外部动态库依赖。
- **完整 OGC 协议栈**：全面支持 WMS 1.1.1 / 1.3.0、WFS 1.1 / 2.0（含 WFS-T 事务写入）、WMTS 1.0 / XYZ / TMS / TileJSON、WCS 2.0.1 以及现代 OGC API（Features / Tiles / Maps / Styles / Coverages / Processes）。
- **内置切片缓存与并发保护**：实现 `gs-tilecache`（`moka` L1 内存缓存与磁盘 / MBTiles / S3 L2 持久化存储、3×3 Metatile Singleflight 防击穿、WFS-T 自动缓存失效）及 `ArcSwap<CatalogSnapshot>` 无锁目录快照读取。
- **安全与空间围栏 ACL**：实现 Argon2id 口令哈希、JWT / API Key / Basic / OIDC 认证链、流式空间围栏 ACL（行级 CQL2 过滤、字段白名单与多边形裁剪）及全链路安全审计日志。
- **原版迁移验证**：基于原版 GeoServer `data/release` 经典数据集完成实测验证，覆盖工作区、矢量与栅格数据源、图层组、SLD 样式及 OGC 出图兼容性。

### 双形态桌面工作站与 Studio 2.0 UI（`gs-desktop` 与 `ui/`）
- **Tauri v2 原生桌面壳**：采用独立子进程模式监管 `gs-server --child`，支持 `stdin` 安全会话令牌握手、本地大文件零拷贝直注、系统托盘驻留、单实例窗口唤醒与受认证保护的局域网共享。
- **现代化 Studio 2.0 界面**：全新构建 22 个核心功能视图，提供 **曜石深色** 与 **WCAG AA 浅色** 双主题、三步新手引导首页、236px 分组侧边栏、全局命令面板（`Ctrl + K`）与底部诊断控制台。
- **离线开源可变字体打包**：本地内嵌 `Inter Variable`（支持 `opsz` 光学字号）、`Noto Sans SC Variable` 与 `JetBrains Mono Variable`（均为 SIL OFL 1.1 许可），通过 CI 零外链审计。
- **错误提示与容错加固**：过滤非 JSON HTML 网关异常原文并按错误类型对 Toast 通知去重，避免后端重启或离线期间出现重复弹窗。

### 文档与开源工程体系
- 新增基于 **VitePress** 的官方静态文档站（`docs/`）与 **GitHub Pages** 自动构建部署工作流（`.github/workflows/docs.yml`），附带 25 张全功能实机高清截图与多语言开源文档。
