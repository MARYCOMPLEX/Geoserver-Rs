# 全功能實機演示總覽

本章節透過 **25 張連線真實純 Rust `gs-server` 空間引擎的實機高畫質截圖**，完整展示 GeoServer-RS Studio 的全部 22 個核心功能模組（涵蓋深色與淺色雙主題）。所有截圖中的工作區、資料來源、24 個向量／網格圖層、4 組複合圖層群組、27 套 SLD 樣式與 13 條空間權限控管（ACL）規則皆來自真實執行的 `gs-server` 執行個體，**零模擬資料、零外部 CDN 請求**。

---

## 模組導覽總表

| 分類 | 核心頁面 | 核心能力亮點 | 詳細圖文指南 |
| :--- | :--- | :--- | :--- |
| **工作台** | 首頁引導、資料匯入 | 3 步驟新手精靈、拖放零拷貝直註、標準 OGC 端點一鍵複製、明暗雙主題 | [檢視詳情 →](/zh-TW/features/dashboard-and-import) |
| **製圖與配圖** | 地圖工作台、樣式配圖 | 多圖層即時疊加、捲簾對比、像素級要素查詢、SLD ↔ MapLibre 雙向轉換、分級設色精靈 | [地圖工作台 →](/zh-TW/features/map-studio) · [樣式配圖 →](/zh-TW/features/style-studio) |
| **空間目錄** | 工作區、資料來源、圖層、圖層群組、圖示字型 | 統一管理向量／網格／圖磚來源、CRS 自動辨識、邊界計算、複合圖層群組與離線符號字型 | [檢視詳情 →](/zh-TW/features/catalog-management) |
| **圖磚與維運** | 圖磚快取、背景任務 | L1/L2 多層快取、3×3 Metatile、GridSet 管理、Seed/Truncate 預載與即時進度日誌 | [檢視詳情 →](/zh-TW/features/tile-cache-and-tasks) |
| **同步與移轉** | 叢集同步、原版移轉、組態快照 | 原生桌面工作站 → 遠端叢集 Diff/Apply 增量同步、Java `data_dir` 一鍵移轉、GitOps YAML 快照 | [檢視詳情 →](/zh-TW/features/cluster-sync-and-snapshots) |
| **協定除錯** | OGC 協定除錯台 | 互動式建構 WMS / WFS / WCS / WMTS / OGC API 請求，即時預覽出圖與 GeoJSON/XML 回應 | [檢視詳情 →](/zh-TW/features/ogc-protocols) |
| **安全治理** | 空間權限控管（ACL）、安全中心 | RBAC 使用者／角色／API Key、多邊形圍欄與資料列級 CQL2 裁切、規則模擬器、稽核日誌 | [檢視詳情 →](/zh-TW/features/security-and-acl) |
| **監控與設定** | 服務開關、系統設定、監控診斷、關於、登入 | 依協定精細速率限制與啟停、Prometheus 指標、即時日誌層級熱調整、雙模式身分驗證登入 | [檢視詳情 →](/zh-TW/features/observability-and-settings) |

---

## 明暗雙主題設計

GeoServer-RS Studio 內建 **曜石深色（Obsidian Dark `#080C12`）** 與 **高對比日間淺色（WCAG AA Daylight `#F3F5F8`）** 兩套完整設計權杖系統，並隨附離線開源 Apple 風格可變字型（`Inter Variable` + `Noto Sans SC Variable` + `JetBrains Mono Variable`），支援頂部導覽列一鍵無閃爍切換：

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/zh-TW/01-dashboard-dark.webp" alt="深色模式首頁工作台" />
    <div class="gs-shot-caption">曜石深色主題（適合長時間地圖製圖作業）</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/zh-TW/02-dashboard-light.webp" alt="淺色模式首頁工作台" />
    <div class="gs-shot-caption">WCAG AA 淺色主題（適合明亮辦公環境閱讀）</div>
  </div>
</div>

---

## 全域互動快捷能力

- **全域命令面板 (`Ctrl + K` / `Cmd + K`)**：於任意頁面按下快捷鍵即可模糊搜尋全部圖層、樣式、工作區與功能視圖，快速跳轉至目標畫面。
- **頂部執行個體切換器**：在原生桌面工作站中可隨時於 **本機內建引擎** 與任意多個 **遠端正式／測試 `gs-server` 執行個體** 之間一鍵切換。
- **底部即時狀態列**：常駐顯示引擎連線狀態、目錄修訂版號 (`rev`)、目前地圖座標系統／經緯度／縮放層級，以及一鍵展開的 **即時診斷主控台**。
