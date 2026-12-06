# 純 Rust 架構與 Crate 分層概覽

GeoServer-RS 採用高內聚、低耦合的 **Cargo Workspace 多 Crate 分層架構**，全堆疊由 16 個核心程式庫 Crate 與 2 個可執行前端應用程式構成。預設建置**不依賴任何 JVM 或外部 C/C++ GIS 動態函式庫**，並支援透過 Feature Flag 按需啟用 `gdal-ext` 等選用擴充模組。

---

## 宏觀系統架構

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                   用戶端接入層 (OGC Clients & Studio UI)                    │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                ▼                                          ▼
┌────────────────────────────────────────────────────────────────────────────┐
│              apps/gs-server (Axum + Tokio + rustls + rust-embed)           │
│         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        │
├───────────────────────────┬──────────────────────────┬─────────────────────┤
│        crates/gs-ows      │     crates/gs-ogcapi     │  crates/gs-admin-api│
│  WMS · WFS/T · WMTS · WCS │ Features/Tiles/Maps/Proc │ CRUD · Sync · Upload│
├───────────────────────────┴──────────────────────────┴─────────────────────┤
│  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    │
│  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   │
│  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-store-api ──▶ crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (選用 --features gdal-ext)    │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir 匯入)  │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## 核心 Crate 職責表

| Crate / App | 所屬層級 | 核心職責 |
| :--- | :--- | :--- |
| `crates/gs-kernel` | 基礎設施層 | `RequestContext`、`RuntimeMode`、`VirtualServiceScope`、取消權杖 `DropGuard`、統一 `GsError`（HTTP/OGC/RFC 7807）、UUID v7、AES-256-GCM 金鑰封裝、`MemoryBudget`、`BackgroundTaskRegistry` |
| `crates/gs-geo` | 空間基礎層 | 統一幾何模型、WKB/EWKB/WKT/GeoJSON/GML 編解碼、`i_overlay` 多邊形裁切與布林運算、幾何簡化、緩衝區、R-Tree 空間索引 |
| `crates/gs-crs` | 座標參考層 | 內嵌離線 EPSG 註冊表（含全系列 CGCS2000 `4490–4554`）、WKT1/WKT2 解析、`proj4rs` 座標轉換、OGC 軸序合規、邊界框重新投影 |
| `crates/gs-cql2` | 篩選運算式層 | 統一 Filter AST，支援 CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML 解析、記憶體求值與參數化 SQL 下推編譯 |
| `crates/gs-catalog` | 目錄與持久化 | `Workspace`/`Store`/`Resource`/`Layer`/`LayerGroup`/`Style` 領域模型、`ArcSwap<CatalogSnapshot>` 無鎖快照、SQLite WAL / PostgreSQL 儲存層、YAML 組態快照 |
| `crates/gs-security` | 安全與空間圍欄 | JWT/API Key/Basic/OIDC/Desktop 工作階段驗證鏈、RBAC、串流式空間權限控管（資料列級 CQL2 + 欄位白名單 + 多邊形裁切）、SSRF 與 Host/Origin 防護 |
| `crates/gs-store-api` | 儲存抽象層 | `VectorStore`、`VectorTransactionalStore`、`CoverageReader`、`TileSource`、`VectorQuery`、`FeatureBatch` 等核心 Trait |
| `crates/gs-stores` | 純 Rust 儲存實作 | PostGIS、GeoPackage、Shapefile、GeoJSON、FlatGeobuf、GeoParquet、COG/GeoTIFF、PMTiles、MBTiles、ImageMosaic、Cascading OWS |
| `crates/gs-store-gdal` | 選用擴充層 | 透過 `--features gdal-ext` 選用接入 GDAL/OGR 驅動程式，支援冷門歷史遙測／向量格式 |
| `crates/gs-style` | 樣式編譯層 | 統一 `StyleIR`、SLD 1.0/SE 1.1 與 MapLibre v8 JSON 雙向編譯器、結構化轉換診斷報告、OGC 比例尺 ↔ Zoom 換算 |
| `crates/gs-render` | 算繪出圖引擎 | `VectorRenderPipeline`（`tiny-skia` + `cosmic-text` + `rstar` 避讓）、`DirectRasterPipeline`、沿線標註、MVT/PNG/JPEG/WebP/SVG/PDF 編碼器與圖例算繪 |
| `crates/gs-tilecache` | 內建圖磚快取 | GridSet 格網計算、3×3 Metatile Singleflight、`moka` L1 記憶體 + 磁碟/MBTiles/S3 L2 快取、WFS-T 寫入後失效與預載引擎 |
| `crates/gs-ows` | 經典 OGC 協定 | 統一 OWS 分派器、虛擬服務作用域路由、WMS 1.1.1/1.3.0、WFS 1.1/2.0(+T)、WMTS 1.0/XYZ/TMS、WCS 2.0.1 |
| `crates/gs-ogcapi` | 現代 OGC API | OGC API Features / Tiles / Maps / Styles / Coverages / Processes + OpenAPI 3.1 + 離線 HTML 視圖 |
| `crates/gs-admin-api` | 管理控制平面 | `/api/v1/*` 強型別 REST API、本機零拷貝直註、分塊斷點續傳、叢集增量同步協定、SSE 即時事件串流 |
| `crates/gs-migrator` | 移轉引擎 | 原版 Java GeoServer `data_dir` XML/SLD/JCEKS/安全規則無塵室解析與移轉報告產生 |
| `apps/gs-server` | 伺服端應用程式 | 單一二進位執行檔 CLI 與 HTTP/HTTPS 伺服器（內嵌離線 `ui/dist`） |
| `apps/gs-desktop` | 原生桌面工作站 | Tauri v2 原生桌面外殼，以獨立子行程模式監管 `gs-server`，並提供系統匣、零拷貝拖放、系統 Keyring 與 QGIS 匯出 |

---

## 深入閱讀

如需了解記憶體預算控管、Singleflight 機制、資料庫結構設計及併發模型等底層細節，請參閱完整英文架構白皮書：[系統架構白皮書 (ARCHITECTURE.md)](/ARCHITECTURE)。
