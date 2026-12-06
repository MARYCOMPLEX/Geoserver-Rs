# 專案簡介與核心優勢

**GeoServer-RS** 是一套採用**純 Rust 語言從零無塵室（Clean-Room）實作**的新一代開源空間資料伺服器與雙形態原生桌面工作站。它專為現代雲端原生叢集與政企離線內部網路環境設計，完整實作主流 OGC 經典地理空間服務協定與新一代 OGC API 規範，並內建一套現代化、低門檻、支援明暗雙主題的 **GeoServer-RS Studio** 視覺化工作台。

> [!NOTE] 無塵室實作與開源授權聲明
> GeoServer-RS 係嚴格依據 OGC 公開標準規範獨立撰寫的無塵室（Clean-Room）實作，與 OSGeo 官方 Java GeoServer 專案（GPL-2.0）**無任何隸屬、衍生或原始碼重用關係**。本專案採用商業友善的 **Apache-2.0 OR MIT** 雙重授權條款開源，詳細合規政策請參閱 [無塵室開發規範](/CLEAN_ROOM_POLICY)。

---

## 為什麼選擇 GeoServer-RS？

傳統 Java GIS 伺服器在資源佔用、冷啟動速度、離線部署複雜度、多節點一致性以及桌面端操作體驗上長期面臨工程瓶頸。GeoServer-RS 針對這些核心挑戰進行了底層架構級重塑：

| 比較維度 | 傳統 Java GIS 伺服器 | GeoServer-RS（純 Rust） |
| :--- | :--- | :--- |
| **執行環境與相依性** | 需安裝 JDK / Tomcat / JAI / 外部動態函式庫 | **單一二進位執行檔靜態編譯**，預設零 JVM、零外部 GDAL/PROJ 動態函式庫（可選啟用 `gdal-ext`） |
| **啟動速度與記憶體** | 冷啟動需 10–30 秒，空載常駐 1–2 GB 堆積記憶體 | **毫秒級冷啟動**，空載記憶體僅數十 MB，無 GC 停頓 |
| **離線部署能力** | 常需額外掛載外掛程式、外部 CDN 字型或前端資源 | **100% 離線封裝**（前端 UI + MapLibre + Monaco + 開源字型 + EPSG 座標系統 + 底圖），CI 自動驗證 0 外部 URL |
| **產品形態** | 僅提供 Web 後台管理介面 | **原生桌面工作站 (`gs-desktop`) + 無頭伺服器 (`gs-server`) 雙形態**，本機配圖後可一鍵叢集同步至正式環境 |
| **目錄與併發鎖定** | 磁碟分散 XML 檔案 + 全域組態鎖 | **SQLite WAL / PostgreSQL** + `ArcSwap<CatalogSnapshot>` 無鎖原子快照讀取，支援叢集 `LISTEN/NOTIFY` 即時同步 |
| **樣式工程體驗** | 傳統純文字表單手動編輯 SLD | 統一 `StyleIR` 核心，**視覺化分級設色精靈 + SLD ↔ MapLibre 雙向轉換 + 診斷報告 + 權威預覽 + 版本回復** |
| **空間權限控管** | 需額外安裝 GeoFence 外掛模組 | **核心級原生 Spatial ACL**，支援資料列級 CQL2、欄位白名單與多邊形空間圍欄裁切，統一貫穿 WMS/WFS/WMTS/WCS/OGC API |
| **開源授權條款** | GPL-2.0（具高度授權傳染性） | **Apache-2.0 / MIT 雙重授權**（對商業整合與二次開發高度友善） |

---

## 核心技術堆疊一覽

- **非同步服務與控制平面**：`tokio`、`axum`、`tower`、`rustls`（內建 HTTPS 憑證熱重載）、OpenAPI 3.1 + 離線 Scalar API 文件
- **純 Rust 空間引擎**：`geo`、`i_overlay`（高效能多邊形裁切與布林運算）、`rstar`（空間 R-Tree 索引與標註避讓）、`proj4rs`（內嵌 EPSG / CGCS2000 投影轉換）
- **向量與網格算繪**：`tiny-skia`（向量反鋸齒算繪）、`cosmic-text`（多語系字形排版與沿線標註）、原生 GeoTIFF/COG/Shapefile/GeoPackage/FlatGeobuf/GeoParquet/PostGIS/PMTiles/MBTiles 讀取器
- **內建圖磚快取引擎 (`gs-tilecache`)**：3×3 Metatile 合併與 Singleflight 防擊穿、`moka` L1 記憶體快取 + 本機磁碟 / MBTiles / S3 `object_store` L2 快取、WFS-T 寫入後自動失效
- **桌面外殼與前端 Studio**：Tauri v2 原生桌面外殼（監管獨立 `gs-server` 子行程）+ React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Editor + Apple 風格離線可變字型（`Inter Variable` + `Noto Sans SC Variable` + `JetBrains Mono Variable`）

---

## 下一步閱讀

- 想在 5 分鐘內啟動並發布第一個圖層？請參閱 [5 分鐘快速上手](/zh-TW/guide/quick-start)
- 想一覽系統 22 個核心模組的完整實機介面？請參閱 [全功能實機圖鑑](/zh-TW/features/overview)
- 想了解原生桌面工作站與伺服端如何選型與協作？請參閱 [原生桌面工作站 vs 伺服器雙形態架構](/zh-TW/guide/desktop-vs-server)
- 計畫從原版 Java GeoServer 移轉現有服務？請參閱 [從原版 Java GeoServer 移轉](/zh-TW/guide/migration)
