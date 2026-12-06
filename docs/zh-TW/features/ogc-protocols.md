# OGC 標準協定與線上除錯台

GeoServer-RS 同時實作經典 **OGC Web Services (OWS)** 與新一代基於 REST/JSON 的 **OGC API** 協定家族，並內建視覺化 **OGC 協定除錯台（OGC Demo Builder）**，無須開啟 Postman 或手動拼湊 URL 即可即時驗證每個端點的出圖與資料回應。

---

## 線上協定除錯台 (`/demo`)

![OGC 協定線上除錯台實機截圖](/images/zh-TW/18-ogc-demo.webp)

### 除錯台核心能力

- **全協定請求範本一鍵產生**：內建 WMS `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic`、WFS `GetFeature`（GeoJSON / GML / CSV / FlatGeobuf / SHAPE-ZIP）、WMTS `GetTile`、WCS `GetCoverage`，以及 OGC API `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes` 常用請求建構器。
- **動態圖層與參數聯動**：選取任意已發布圖層後自動填入其真實座標範圍 (`BBOX`)、座標系統 (`CRS`) 與可用樣式，並自動處理 **WMS 1.3.0 `EPSG:4326` 緯度優先軸序** 等規範細節。
- **即時雙模式回應呈現**：
  - 影像回應（PNG / JPEG / WebP / SVG）直接內嵌顯示，並統計毫秒級算繪耗時與檔案大小；
  - 文字／結構化回應（XML / GeoJSON / JSON）透過內建 Monaco 編輯器進行語法突顯呈現，並支援一鍵複製 `curl` 命令或完整請求 URL。

---

## 完整 OGC 協定涵蓋一覽

| 協定體系 | 協定版本 / 規範 | 典型端點 | 關鍵能力 |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities` / `GetMap` / `GetFeatureInfo` / `GetLegendGraphic` / `DescribeLayer`；支援 `CQL_FILTER`、`TIME`、`ELEVATION`、`ENV` 與多種輸出格式（PNG/PNG8/JPEG/WebP/SVG/PDF） |
| **WFS & WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | 端對端串流式要素查詢（無全量記憶體緩衝）、分頁、Stored Queries、WFS-T 原子交易編輯（PostGIS / GeoPackage）與自動快取失效 |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`、`/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP & RESTful、3×3 Metatile、MVT 向量圖磚、ETag / `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities` / `DescribeCoverage` / `GetCoverage`；支援空間／時間裁切、重新投影、重新取樣與波段子集 (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | 原生 JSON / GeoJSON / OpenAPI 3.1 與離線 HTML 瀏覽視圖，支援 CQL2 篩選 |

> 完整逐參數支援清單與虛擬服務路由規則，請參閱 [OGC 協定支援矩陣 (EN)](/PROTOCOL_MATRIX)。
