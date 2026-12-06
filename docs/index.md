---
layout: home

hero:
  name: "GeoServer-RS"
  text: "纯 Rust 开源空间服务器 · 双形态 GIS 工作站"
  tagline: "零 JVM · 零外部动态库 · 100% 离线可用 · 兼容 OGC WMS / WFS / WMTS / WCS 与现代 OGC API · 内置明暗双主题现代化 Studio"
  image:
    src: /logo.svg
    alt: GeoServer-RS Logo
  actions:
    - theme: brand
      text: 5 分钟快速上手 →
      link: /guide/quick-start
    - theme: alt
      text: 全功能实机图鉴 (25 张截图)
      link: /features/overview
    - theme: alt
      text: 系统架构与协议矩阵
      link: /reference/architecture

features:
  - icon: 🦀
    title: 纯 Rust 高性能空间内核
    details: 基于 Tokio + Axum、tiny-skia、cosmic-text、geo、i_overlay 与 proj4rs 全栈重构。冷启动毫秒级，无 JVM 内存膨胀与 GC 停顿，单进程即可支撑高并发地图出图与要素流式分发。
  - icon: 🖥️
    title: 桌面工作站 + 集群服务端双形态
    details: 一套引擎同时驱动 Tauri v2 原生桌面工作站（本地零拷贝发布、拖放导入、内置 Sidecar 引擎）与无头单二进制服务端 / Kubernetes 水平扩展集群，支持本地配图后一键增量同步至远端生产集群。
  - icon: 🔌
    title: 100% 离线内网就绪
    details: 前端 Studio、MapLibre GL、Monaco 编辑器、离线开源可变字体、EPSG 坐标系库（含 CGCS2000）、基础符号库与参考底图全部内嵌于单二进制中，通过 CI 零外链审计，开箱适配政企涉密与断网环境。
  - icon: 🌍
    title: 完整 OGC 经典与现代协议栈
    details: 全面覆盖 WMS 1.1.1/1.3.0、WFS 1.1/2.0（含 WFS-T 事务编辑）、WMTS 1.0/XYZ/TMS/TileJSON、WCS 2.0.1，以及 OGC API Features / Tiles / Maps / Styles / Coverages / Processes。
  - icon: 🎨
    title: SLD ↔ MapLibre 双向样式工作室
    details: 以统一 StyleIR 为核心，支持 SLD 1.0 / SE 1.1 与 MapLibre v8 JSON 双向转换并生成逐项诊断报告；内置分级设色向导、实时权威服务端预览、卷帘对比与样式版本一键回滚。
  - icon: 🛡️
    title: 内核级空间围栏 ACL 与零信任安全
    details: 原生内置 RBAC、JWT / API Key / OIDC 鉴权与流式空间权限矩阵，支持按角色配置行级 CQL2 过滤、属性字段白名单与多边形空间围栏裁剪，统一覆盖所有 OGC 协议且全链路审计可追溯。
---

<div class="gs-hero-showcase">
  <img src="/images/01-dashboard-dark.png" alt="GeoServer-RS Studio 深色模式首页工作台实机截图" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">纯 Rust 模块化空间引擎</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">单文件部署 · 100% 离线内网</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 功能模块</div>
      <div class="gs-metric-label">明暗双主题现代 Studio UI</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">商业友好的洁净室双协议开源</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/04-map-studio-dark.png" alt="交互式地图工作台实机截图" />
      <div class="gs-shot-caption">交互式地图工作台：多图层叠放、比例尺 HUD、实时拾取与卷帘对比</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/06-style-studio-dark.png" alt="样式配图工作室实机截图" />
      <div class="gs-shot-caption">样式配图工作室：Monaco 编辑器、SLD ↔ MapLibre 双向转换与实时预览</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/02-dashboard-light.png" alt="浅色日间模式实机截图" />
      <div class="gs-shot-caption">WCAG AA 浅色主题：明暗双主题无缝切换，苹果风格离线开源可变字体</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/19-acl-studio.png" alt="空间围栏 ACL 权限矩阵实机截图" />
      <div class="gs-shot-caption">空间围栏 ACL：行级 CQL2 过滤、字段白名单与规则模拟器</div>
    </div>
  </div>
</div>
