# 版本更新日誌

本頁記錄 GeoServer-RS 各正式版本的重大功能演進、架構升級與安全性修正（遵循 [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) 規範）。

---

## `v0.1.0` — 2026-12-06（首個開源完整預覽版）

### 核心空間引擎 (`gs-server` & 16 Crates)
- **純 Rust 空間核心**：完成 `gs-kernel`、`gs-geo`、`gs-crs`、`gs-cql2`、`gs-catalog`、`gs-security`、`gs-store-api`、`gs-stores`、`gs-style`、`gs-render`、`gs-tilecache`、`gs-ows`、`gs-ogcapi`、`gs-admin-api`、`gs-migrator` 全堆疊實作，預設零 JVM、零外部動態函式庫。
- **完整 OGC 協定堆疊**：支援 WMS 1.1.1/1.3.0、WFS 1.1/2.0（含 WFS-T 交易寫入）、WMTS 1.0/XYZ/TMS/TileJSON、WCS 2.0.1 與現代 OGC API（Features / Tiles / Maps / Styles / Coverages / Processes）。
- **內建圖磚快取與高併發防護**：實作 `gs-tilecache`（L1 `moka` + L2 磁碟/MBTiles/S3、3×3 Metatile Singleflight、WFS-T 自動快取失效）與 `ArcSwap<CatalogSnapshot>` 無鎖目錄讀取。
- **安全與空間圍欄權限控管（ACL）**：實作 Argon2id 密碼雜湊、JWT / API Key / Basic / OIDC 驗證鏈、串流式空間圍欄權限控管（資料列級 CQL2 + 欄位白名單 + 多邊形裁切）與全鏈路安全稽核日誌。
- **原版移轉驗證**：通過原版 GeoServer `data/release` 經典資料集實測，完整驗證工作區、向量／網格資料來源、圖層群組、SLD 樣式與 OGC 出圖相容性。

### 原生桌面工作站與 Studio 2.0 UI (`gs-desktop` & `ui/`)
- **Tauri v2 原生桌面外殼**：以獨立子行程模式監管 `gs-server --child`，支援 `stdin` 安全權杖交握、本機檔案零拷貝直註、系統匣駐留、視窗聚焦復原與區域網路安全共享。
- **現代化 Studio 2.0 介面**：全新設計 22 個核心功能視圖，內建**曜石深色**與 **WCAG AA 淺色**雙主題、3 步驟新手引導首頁、236px 清晰分組側邊欄、全域命令面板（`Ctrl+K`）與底部即時診斷台。
- **100% 離線 Apple 風格開源字型**：本機封裝 `Inter Variable`（支援 `opsz` 光學字級）、`Noto Sans SC Variable` 與 `JetBrains Mono Variable`（皆為 SIL OFL 1.1 授權），通過 CI 零外部連結稽核。
- **錯誤提示與容錯強化**：過濾非 JSON HTML 閘道異常原文，並實作 Toast 依錯誤類型去重機制，杜絕後端離線或重啟時重複跳出通知。

### 文件與開源工程體系
- 新增基於 **VitePress** 的官方靜態文件網站（`docs/`）與自動部署 **GitHub Pages** 工作流程（`.github/workflows/docs.yml`），隨附 25 張全功能實機高畫質截圖與多語系開源技術文件。
