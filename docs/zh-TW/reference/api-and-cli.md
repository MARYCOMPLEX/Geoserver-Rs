# CLI 命令與 `/api/v1` 介面速查

`gs-server` 單一二進位執行檔內建完整命令列工具，涵蓋服務執行、作業系統服務註冊、組態快照、原版移轉、資料庫維運、管理員帳戶重設、圖磚預載與離線 EPSG 座標系統查詢。

---

## 1. CLI 子命令速查

| 命令 | 說明 | 常用範例 |
| :--- | :--- | :--- |
| `serve` | 啟動 HTTP/HTTPS 空間伺服器與內建 Web Studio | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | 安裝／啟停／解除安裝 Windows Service 或 Linux systemd 服務 | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | 驗證 `geoserver.toml` 或匯入／匯出 YAML/JSON 目錄組態快照 | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | 自原版 Java GeoServer `data_dir` 自動移轉 | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | 資料庫移轉、完整性自檢、線上熱備份與 SQLite → PostgreSQL 移轉 | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | 重設或建立本機管理員帳戶（Argon2id 雜湊） | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | 透過命令列發起圖磚金字塔預載（Seed）或清除（Truncate） | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | 查詢內建離線 EPSG 座標系統定義（WKT / PROJ / JSON） | `gs-server crs info EPSG:4490` |
| `version` | 輸出版本號、建置中繼資料、已啟用 Cargo 功能旗標與模組清單 | `gs-server version` |

### `serve` 常用參數與環境變數

| CLI 參數 | 環境變數 | 預設值 / 說明 |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | 指定 `geoserver.toml` 組態檔路徑（全域參數） |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | 指定空間目錄與 SQLite／日誌／快取根目錄 |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | 監聽位址（如 `127.0.0.1:8080`、`0.0.0.0:8080`） |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | 覆寫監聽連接埠 |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | 內建 `rustls` HTTPS 憑證與私鑰路徑（支援熱重載） |
| `--safe-mode` | — | 以唯讀安全模式啟動，停用選用擴充以便進行故障排除 |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | 控制日誌篩選層級與 `text` / `json` 輸出格式 |

---

## 2. 管理控制平面 `/api/v1/*` 概覽

所有管理平面 API 端點皆遵循下列統一契約：
- **強制驗證**：支援 `Authorization: Bearer <JWT>`、`X-API-Key: <key>` 或 HTTP Basic（嚴格禁止透過 URL Query 傳遞權杖）。
- **強型別 OpenAPI 3.1**：服務啟動後可直接存取 `/api/v1/openapi.json` 取得規格，或於 `/api/v1/docs` 開啟內建離線 Scalar 互動式文件。
- **標準錯誤格式與併發鎖**：錯誤回應遵循 RFC 7807 `application/problem+json` 並附帶 `request_id`；寫入端點支援 `ETag` / `If-Match` 樂觀併發控制與 `Idempotency-Key` 冪等鍵。

### 核心端點分組

| 分組 | 典型路徑 | 功能說明 |
| :--- | :--- | :--- |
| **驗證工作階段** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | 登入簽發 JWT、查詢目前主體與角色 |
| **系統與監控** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | 健康狀態、指標彙整、動態日誌層級、目錄重載 |
| **空間目錄** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | 完整 CRUD、連線測試、原生圖層列舉、批次發布、邊界框計算 |
| **樣式引擎** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | SLD/MapLibre 驗證、轉換報告、即時預覽與版本回復 |
| **資料匯入** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | 原生桌面工作站零拷貝註冊與 Web 分塊斷點續傳 |
| **圖磚與任務** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | 快取統計、格網集、Seed/Truncate 提交與任務取消 |
| **叢集與快照** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | 遠端叢集差異比對與推送、YAML 組態快照匯入匯出、原版移轉 |
| **安全與權限控管** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | RBAC 管理、空間圍欄 ACL 編排與規則模擬測試、稽核日誌 |
| **即時事件串流** | `GET /api/v1/events/catalog` | SSE 推送目錄修訂版號變更與背景任務進度 |
