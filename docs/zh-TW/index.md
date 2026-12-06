---
layout: home

hero:
  name: "GeoServer-RS"
  text: "純 Rust 開源空間伺服器 · 雙形態 GIS 工作站"
  tagline: "零 JVM · 零外部動態函式庫 · 100% 離線可用 · 相容 OGC WMS / WFS / WMTS / WCS 與現代 OGC API · 內建明暗雙主題現代化 Studio"
  image:
    src: /logo.svg
    alt: GeoServer-RS Logo
  actions:
    - theme: brand
      text: 5 分鐘快速上手 →
      link: /zh-TW/guide/quick-start
    - theme: alt
      text: 全功能實機圖鑑 (25 張截圖)
      link: /zh-TW/features/overview
    - theme: alt
      text: 系統架構與協定矩陣
      link: /zh-TW/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: 純 Rust 高效能空間核心
    details: 基於 Tokio + Axum、tiny-skia、cosmic-text、geo、i_overlay 與 proj4rs 全堆疊重構。具備毫秒級冷啟動，徹底消除 JVM 記憶體膨脹與 GC 停頓，單一行程即可支撐高併發地圖出圖與空間要素串流分發。
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: 原生桌面工作站 + 叢集伺服器雙形態
    details: 以單一引擎同時驅動 Tauri v2 原生桌面工作站（本機零拷貝發布、拖放匯入、內建 Sidecar 引擎）與無頭單一二進位執行檔伺服器／Kubernetes 水平擴展叢集，支援本機配圖後一鍵增量同步至遠端正式叢集。
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100% 離線內網就緒
    details: 前端 Studio、MapLibre GL、Monaco 編輯器、離線開源可變字型、EPSG 座標系統資料庫（含 CGCS2000）、基礎符號庫與參考底圖皆完整內嵌於單一二進位執行檔中，並通過 CI 零外部連結稽核，開箱即適用政企機敏與斷網環境。
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: 完整 OGC 經典與現代協定堆疊
    details: 全面涵蓋 WMS 1.1.1/1.3.0、WFS 1.1/2.0（含 WFS-T 交易編輯）、WMTS 1.0/XYZ/TMS/TileJSON、WCS 2.0.1，以及現代化 OGC API Features / Tiles / Maps / Styles / Coverages / Processes。
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: SLD ↔ MapLibre 雙向樣式工作室
    details: 以統一 StyleIR 為核心，支援 SLD 1.0 / SE 1.1 與 MapLibre v8 JSON 雙向轉換並產出逐項診斷報告；內建分級設色精靈、即時權威伺服端預覽、捲簾對比與樣式版本一鍵回復。
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: 核心級空間圍欄權限控管與零信任安全
    details: 原生內建 RBAC、JWT / API Key / OIDC 身分驗證與串流式空間權限矩陣，支援依角色設定資料列級 CQL2 篩選、屬性欄位白名單與多邊形空間圍欄裁切，統一涵蓋所有 OGC 協定並提供全鏈路可追溯稽核。
---

<div class="gs-hero-showcase">
  <img src="/images/zh-TW/01-dashboard-dark.webp" alt="GeoServer-RS Studio 深色模式首頁工作台實機截圖" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">純 Rust 模組化空間引擎</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">單一執行檔離線部署 · 100% 斷網可用</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 功能模組</div>
      <div class="gs-metric-label">明暗雙主題現代 Studio UI</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">商業友善的無塵室雙重開源授權</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/zh-TW/04-map-studio-dark.webp" alt="互動式地圖工作台實機截圖" />
      <div class="gs-shot-caption">互動式地圖工作台：多圖層疊加、比例尺 HUD、即時要素點選查詢與捲簾對比</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/zh-TW/06-style-studio-dark.webp" alt="樣式配圖工作室實機截圖" />
      <div class="gs-shot-caption">樣式配圖工作室：Monaco 編輯器、SLD ↔ MapLibre 雙向轉換與即時預覽</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/zh-TW/02-dashboard-light.webp" alt="淺色日間模式實機截圖" />
      <div class="gs-shot-caption">WCAG AA 淺色主題：明暗雙主題無縫切換，搭配 Apple 風格離線開源可變字型</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/zh-TW/19-acl-studio.webp" alt="空間圍欄 ACL 權限矩陣實機截圖" />
      <div class="gs-shot-caption">空間圍欄權限控管：資料列級 CQL2 篩選、欄位白名單與規則模擬器</div>
    </div>
  </div>
</div>
