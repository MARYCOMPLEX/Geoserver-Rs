---
layout: home

hero:
  name: "GeoServer-RS"
  text: "纯 Rust 开源空间服务器与双形态 GIS 工作站"
  tagline: "零 JVM · 零外部动态库 · 100% 离线就绪 · 兼容 OGC WMS / WFS / WMTS / WCS 与现代 OGC API · 内置明暗双主题 Studio"
  image:
    src: /logo.svg
    alt: GeoServer-RS 徽标
  actions:
    - theme: brand
      text: 快速上手指南
      link: /zh/guide/quick-start
    - theme: alt
      text: 全功能实机图鉴（25 张截图）
      link: /zh/features/overview
    - theme: alt
      text: 系统架构与协议矩阵
      link: /zh/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: 纯 Rust 高性能空间内核
    details: 基于 Tokio、Axum、tiny-skia、cosmic-text、geo、i_overlay 与 proj4rs 全栈构建。冷启动耗时毫秒级，无 JVM 堆内存膨胀与 GC 停顿，单进程即可承载高并发地图渲染与要素流式分发。
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: 桌面工作站与集群服务端双形态
    details: 同一核心引擎同时驱动 Tauri v2 原生桌面工作站（支持本地零拷贝注册、拖拽导入与内置 Sidecar 引擎）以及无头单二进制服务端与 Kubernetes 水平扩展集群，支持本地制图后增量同步至远端生产环境。
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 全链路离线内网就绪
    details: 前端 Studio、MapLibre GL、Monaco 编辑器、离线开源可变字体、EPSG 坐标系库（含 CGCS2000）、基础符号库与参考底图均内嵌于单二进制文件，经 CI 零外链审计，适用于断网与隔离内网部署。
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: 完整 OGC 经典与现代协议栈
    details: 完整覆盖 WMS 1.1.1 / 1.3.0、WFS 1.1 / 2.0（含 WFS-T 事务编辑）、WMTS 1.0 / XYZ / TMS / TileJSON、WCS 2.0.1，以及 OGC API Features / Tiles / Maps / Styles / Coverages / Processes。
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: SLD 与 MapLibre 双向样式工作室
    details: 以统一 StyleIR 为中间表示，支持 SLD 1.0 / SE 1.1 与 MapLibre v8 JSON 双向转换并生成逐项诊断报告；内置分级设色向导、服务端权威实时预览、卷帘对比与样式版本回滚。
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: 内核级空间围栏 ACL 与零信任安全
    details: 原生内置 RBAC、JWT / API Key / OIDC 鉴权与流式空间权限矩阵，支持按角色配置行级 CQL2 过滤、属性字段白名单与多边形空间围栏裁剪，统一覆盖全部 OGC 协议并留存完整审计日志。
---

<div class="gs-hero-showcase">
  <img src="/images/zh/01-dashboard-dark.webp" alt="GeoServer-RS Studio 深色模式首页工作台实机截图" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">纯 Rust 模块化空间引擎</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">单二进制部署 · 全链路离线内网</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 功能模块</div>
      <div class="gs-metric-label">明暗双主题现代 Studio 界面</div>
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
      <img src="/images/zh/04-map-studio-dark.webp" alt="交互式地图工作台实机截图" />
      <div class="gs-shot-caption">交互式地图工作台：多图层叠放、比例尺 HUD、实时要素拾取与卷帘对比</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/zh/06-style-studio-dark.webp" alt="样式配图工作室实机截图" />
      <div class="gs-shot-caption">样式配图工作室：Monaco 编辑器、SLD 与 MapLibre 双向转换与实时预览</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/zh/02-dashboard-light.webp" alt="浅色日间模式实机截图" />
      <div class="gs-shot-caption">WCAG AA 浅色主题：明暗双主题无缝切换，内置离线开源可变字体</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/zh/19-acl-studio.webp" alt="空间围栏 ACL 权限矩阵实机截图" />
      <div class="gs-shot-caption">空间围栏 ACL：行级 CQL2 过滤、字段白名单与规则模拟器</div>
    </div>
  </div>
</div>
