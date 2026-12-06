# 空間目錄管理（工作區 / 資料來源 / 圖層 / 圖層群組 / 資源庫）

GeoServer-RS 延續 GIS 領域成熟清晰的 **Workspace → Store → Layer → LayerGroup** 四層空間目錄模型，並將中繼資料統一持久化於 **SQLite WAL**（單機／原生桌面工作站）或 **PostgreSQL**（高可用叢集），讀取端透過 `ArcSwap<CatalogSnapshot>` 實現**完全無鎖的奈秒級併發快照讀取**。

---

## 1. 工作區管理 (`/workspaces`)

![工作區管理實機截圖](/images/zh-TW/08-workspaces.webp)

- **統一命名空間繫結**：每個工作區嚴格繫結唯一 `namespace_uri`，自動對應獨立的工作區虛擬服務端點（例如 `/geoserver/{workspace}/wms`、`/geoserver/{workspace}/wfs`）。
- **預設工作區與隔離工作區 (`isolated`)**：預設工作區可在 OGC 請求中省略工作區前綴；啟用隔離模式後，僅能透過該工作區專屬虛擬服務端點存取，適合多租戶業務隔離情境。

---

## 2. 資料來源管理 (`/stores`)

![資料來源管理實機截圖](/images/zh-TW/09-stores.webp)

- **統一多模態儲存抽象**：於單一清單集中管理向量、網格、影像鑲嵌、預製圖磚與串接遠端 OGC 服務資料來源（PostGIS、GeoPackage、Shapefile、GeoJSON、FlatGeobuf、GeoParquet、GeoTIFF/COG、ImageMosaic、PMTiles、MBTiles、Cascading WMS/WMTS/WFS）。
- **連線測試與原位掃描**：支援一鍵連通性測試、自動列舉資料來源中的原生資料表／圖層清單，並執行批次一鍵發布（`batch-publish`）。
- **認證憑證加密保護**：所有資料庫連線密碼與外部服務金鑰皆以 **AES-256-GCM** 加密儲存，API 回應嚴格執行遮罩處理，絕不以明文回傳前端。

---

## 3. 圖層管理 (`/layers`)

![圖層管理實機截圖](/images/zh-TW/10-layers.webp)

- **全量目錄檢索與多維篩選**：支援依工作區、資料來源、圖層型別（向量／網格／圖磚）與啟用狀態快速篩選，清單清楚呈現限定名稱 (`ws:layer`)、座標系統 (`CRS`)、預設樣式與邊界框狀態。
- **精細化發布組態**：點擊進入詳情可設定 CRS 重新投影策略、原生／經緯度邊界框一鍵重算（`compute-bounds`）、時間／高程維度（`TIME`/`ELEVATION`）、屬性欄位裁切與 SQL View 參數正規表示式驗證。
- **一鍵聯動預覽**：每一列均提供直達 **地圖工作台** 與 **樣式配圖** 的快捷入口。

---

## 4. 圖層群組管理 (`/layer-groups`)

![圖層群組管理實機截圖](/images/zh-TW/11-layer-groups.webp)

- **複合底圖編排**：可將多個向量、網格圖層或子圖層群組依指定算繪先後次序編排為單一邏輯圖層對外發布。
- **完整支援 5 種 OGC LayerGroup 模式**：`SINGLE`（單一合併圖層）、`OPAQUE`（不透明容器）、`NAMED`（樹狀可展開）、`CONTAINER`（純目錄容器）與 `EO`（對地觀測模式），並支援即時合成地圖預覽與複合圖例產製。

---

## 5. 圖示符號與離線字型庫 (`/resources`)

![圖示符號與離線字型庫實機截圖](/images/zh-TW/12-resources.webp)

- **離線製圖資產集中託管**：統一管理 SVG/PNG 點符號圖示、自訂 `.ttf`/`.otf` 字型檔與 `GetFeatureInfo` 的 MiniJinja 範本檔。
- **零方塊字離線保障**：引擎自動將託管字型與內嵌開源備援字型融合註冊至 `cosmic-text` 排版引擎，並對外提供本機 `/fonts/{fontstack}/{range}.pbf` 與 `/sprites/{style}` 離線資源服務。
