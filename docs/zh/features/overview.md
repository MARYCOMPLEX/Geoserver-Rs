# 全功能实机演示总览

本章节通过 **25 张连接真实纯 Rust `gs-server` 空间引擎的实机高清截图**，系统展示 GeoServer-RS Studio 的全部 22 个核心功能模块（涵盖深色与浅色双主题）。截图中的所有工作区、数据源、24 个矢量与栅格图层、4 组复合图层组、27 套 SLD 样式及 13 条空间 ACL 规则均来源于真实运行的 `gs-server` 实例，**无模拟数据、无外部 CDN 资源请求**。

---

## 模块导航索引

| 分类 | 核心页面 | 核心能力摘要 | 详细说明 |
| :--- | :--- | :--- | :--- |
| **工作台** | 首页引导、数据导入 | 三步新手向导、拖拽与零拷贝直注、标准 OGC 地址一键复制、明暗双主题 | [查看详情](/zh/features/dashboard-and-import) |
| **制图与配图** | 地图工作台、样式配图 | 多图层实时叠加、卷帘对比、像素级要素拾取、SLD 与 MapLibre 双向转换、分级设色向导 | [地图工作台](/zh/features/map-studio) · [样式配图](/zh/features/style-studio) |
| **空间目录** | 工作区、数据源、图层、图层组、图标字体 | 统一管理矢量/栅格/瓦片源、CRS 自动识别、边界计算、复合图层组与离线符号字体 | [查看详情](/zh/features/catalog-management) |
| **切片与运维** | 切片缓存、后台任务 | L1 / L2 多级缓存、3×3 Metatile、GridSet 管理、Seed / Truncate 预热与实时进度日志 | [查看详情](/zh/features/tile-cache-and-tasks) |
| **同步与迁移** | 集群同步、原版迁移、配置快照 | 本地桌面端至远端集群 Diff / Apply 增量同步、Java `data_dir` 自动迁移、GitOps YAML 快照 | [查看详情](/zh/features/cluster-sync-and-snapshots) |
| **协议调试** | OGC 协议调试台 | 交互式构造 WMS / WFS / WCS / WMTS / OGC API 请求，实时预览出图与 GeoJSON / XML 响应 | [查看详情](/zh/features/ogc-protocols) |
| **安全治理** | 空间权限 ACL、安全中心 | RBAC 用户/角色/API Key、多边形围栏与行级 CQL2 裁剪、规则模拟器、审计日志 | [查看详情](/zh/features/security-and-acl) |
| **监控与配置** | 服务开关、系统设置、监控诊断、关于、登录 | 分协议精细限流与启停、Prometheus 指标、实时日志级别热调、双模式身份鉴权登录 | [查看详情](/zh/features/observability-and-settings) |

---

## 明暗双主题设计

GeoServer-RS Studio 内置 **曜石深色（Obsidian Dark `#080C12`）** 与 **高对比度日间浅色（WCAG AA Daylight `#F3F5F8`）** 两套完整设计令牌体系，并本地打包离线开源可变字体（`Inter Variable`、`Noto Sans SC Variable`、`JetBrains Mono Variable`），支持通过顶部导航栏无闪烁即时切换：

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/zh/01-dashboard-dark.webp" alt="深色模式首页工作台" />
    <div class="gs-shot-caption">曜石深色主题（适用于长时间制图与监控大屏）</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/zh/02-dashboard-light.webp" alt="浅色模式首页工作台" />
    <div class="gs-shot-caption">WCAG AA 浅色主题（适用于明亮办公环境阅读）</div>
  </div>
</div>

---

## 全局快捷交互能力

- **全局命令面板（`Ctrl + K` / `Cmd + K`）**：在任意页面按下快捷键即可模糊检索全部图层、样式、工作区及功能入口，直接跳转至目标视图。
- **顶部实例切换器**：在桌面工作站模式下，可随时于 **本地内置引擎** 与多个 **远端生产或测试 `gs-server` 实例** 之间一键切换。
- **底部实时状态栏**：常驻显示引擎连接状态、目录修订号（`rev`）、当前地图坐标参考系/经纬度/缩放级别，以及可随时展开的 **实时诊断控制台**。
