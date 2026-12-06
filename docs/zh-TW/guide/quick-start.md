# 5 分鐘快速上手

無論您希望在個人電腦上直接執行**原生桌面工作站**，還是在 Linux／Windows 主機上進行**無頭空間資料伺服器離線部署**，都能在 5 分鐘內完成建置並發布第一個標準 OGC 地圖服務。

---

## 方式一：執行原生桌面工作站 (`gs-desktop`)

適用於 GIS 製圖工程師、空間資料分析師與本機開發除錯場景。雙擊執行檔即可啟動，系統會自動託管內建純 Rust `gs-server` 空間引擎，**無須手動設定帳號密碼與連接埠**。

### 從原始碼編譯執行

前置相依套件：
- **Rust** `1.85+`（儲存庫已內建 `.cargo/config.toml` 組態）
- **Node.js** `20+` 與 **pnpm** `9+`

```bash
# 1. 複製儲存庫
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. 編譯 100% 離線前端資源並執行零外部連結驗證
pnpm --dir ui install
pnpm --dir ui run verify

# 3. 編譯純 Rust 空間引擎
cargo build --release -p gs-server

# 4. 編譯 Tauri v2 原生桌面工作站
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] 封裝內建 Sidecar 引擎
> 編譯 `gs-desktop` 時，Tauri 會檢查 `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`。於開發除錯期間，將剛編譯完成的 `gs-server` 複製至該路徑即可自動封裝進原生桌面外殼中。

啟動原生桌面工作站後，主畫面將直接呈現**首頁引導工作台**，僅需 3 個步驟即可完成本機空間資料發布：

1. 點擊 **「立即匯入資料」**，直接拖放 `.shp` / `.gpkg` / `.tif` / `.geojson` / `.fgb` 檔案（桌面端支援**本機零拷貝直註**，大容量遙測影像毫秒級即可完成發布）。
2. 前往 **「地圖工作台」** 檢視即時算繪地圖，體驗多圖層疊加、捲簾對比與點擊要素屬性查詢。
3. 在 **「樣式配圖」** 調整配色或匯出標準 SLD / MapLibre JSON，並於首頁一鍵複製 **WMS / WFS / WMTS / OGC API** 服務端點，直接接入 QGIS / OpenLayers / MapLibre。

---

## 方式二：執行無頭伺服器單一執行檔 (`gs-server`)

適用於實體伺服器、Docker 容器、內部網路叢集與 CI/CD 自動化部署。

```bash
# 啟動內建 Web Studio 與 OGC 服務的完整引擎
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

首次啟動時，引擎會自動初始化 `data_dir` 目錄（SQLite WAL 目錄資料庫 + AES-256-GCM 主金鑰），並於主控台 `stderr` 輸出一次性隨機產生的初始管理員密碼：

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <一次性高強度隨機密碼>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

啟動完成後即可透過下列端點存取服務：

| 入口端點 | 說明 |
| :--- | :--- |
| `http://127.0.0.1:8080/` | 內建離線 **GeoServer-RS Studio** Web 管理與製圖工作台 |
| `http://127.0.0.1:8080/api/v1/docs` | 離線互動式 **OpenAPI 3.1 (Scalar)** API 介面文件 |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | OGC WMS 服務能力文件 |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | 現代 OGC API Features 入口 |
| `http://127.0.0.1:8080/healthz` & `/metrics` | 健康檢查探針與 Prometheus 監控指標 |

---

## 方式三：使用 Docker 一鍵部署

儲存庫已提供完整的正式環境多階段 Dockerfile 與 Compose 編排範本（位於 `deploy/docker/`）：

```bash
cd deploy/docker
docker compose up -d
```

正式環境建議搭配 PostgreSQL 目錄資料庫實現多複本無狀態水平擴展，並使用 Helm Chart（`deploy/helm/`）部署至 Kubernetes 叢集，詳情請參閱 [正式環境與離線部署](/zh-TW/reference/deployment)。

---

## 快速體驗內建範例資料

儲存庫 `assets/sample_data/` 與 `assets/sample_styles/` 隨附 100% 開源無塵室範例資料，無須額外準備即可直接驗證系統能力：

- **向量資料**：`provinces.geojson`、`cities.geojson`、`roads.geojson`、`sample_geodata.gpkg`、`sample_cities.shp`、`sample_provinces.shp`
- **網格資料**：`sample_dem.tif`（單波段數值高程 DEM）、`sample_rgb.tif`（三波段遙測影像）
- **配圖樣式**：包含 SLD 1.0、SE 1.1 與 MapLibre v8 JSON 多套範例樣式檔

直接將上述任一檔案拖放至 **匯入發布資料** 頁面，10 秒內即可在互動式地圖工作台檢視即時出圖效果。
