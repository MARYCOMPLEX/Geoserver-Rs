# 正式環境與離線部署

GeoServer-RS 原生面向 **政企斷網／離線內網、傳統 Linux/Windows 實體主機以及雲端原生 Kubernetes 叢集** 三類核心部署形態。

---

## 1. 單機 Linux (`systemd`) 離線部署

1. 將編譯完成的單一二進位執行檔 `gs-server` 與範例組態檔 `geoserver.example.toml` 複製至目標離線主機（無須安裝 JDK / GDAL / PROJ / OpenSSL）：

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. 產生 32 位元組 AES-256-GCM 主金鑰用於加密資料來源密碼（請妥善備份，嚴禁提交至版本控制儲存庫）：

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. 驗證組態並安裝作業系統服務：

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker 與 Kubernetes 叢集部署

儲存庫 `deploy/` 目錄已內建完整的容器與編排範本：

- **Docker / Compose**：位於 `deploy/docker/`，採用多階段建置產出極精簡映像檔，開箱即支援於離線內網載入映像檔啟動。
- **Helm Chart**：位於 `deploy/helm/`，原生組態 `/healthz`（Liveness）、`/readyz`（Readiness）、`/metrics`（Prometheus ServiceMonitor）及多複本水平自動擴展（HPA）。
- **反向代理範本**：位於 `deploy/proxy/`，包含 Nginx / Caddy / systemd 強化範本，正確轉發 `X-Forwarded-Proto`、`X-Forwarded-Host` 與 SSE 串流（停用代理緩衝）。

### 多複本無狀態叢集建議架構

當部署 2 個以上 `gs-server` 複本時：
1. **目錄資料庫**：使用 `PostgreSQL` 取代本機 SQLite（可透過 `gs-server db migrate-to-postgres` 將單機 SQLite 一鍵平滑移轉至 PostgreSQL）。目錄異動透過 PostgreSQL `LISTEN/NOTIFY` 於毫秒級通知全叢集更新 `ArcSwap<CatalogSnapshot>`。
2. **L2 圖磚快取**：設定共享 S3 / MinIO 物件儲存（`object_store`）或共享高效能儲存磁碟區，避免各節點重複出圖。
3. **統一主金鑰**：所有叢集複本共用同一 `GS_MASTER_KEY` 以解密資料庫內的資料來源認證憑證。

---

## 3. 完全斷網（Air-Gapped）原始碼離線建置

若目標安全域不允許任何對外網路連線，可預先於連網中繼主機準備離線相依套件包：

```bash
# 於連網環境封裝 Rust 與前端離線相依套件快取
cargo vendor vendor/
pnpm --dir ui fetch

# 將完整儲存庫 + vendor/ + pnpm-store/ 移入內網後執行離線建置
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

更多內網憑證組態、安全沙盒及離線封裝檢核細則，請參閱 [離線與內網部署規範 (EN)](/OFFLINE_DEPLOYMENT)。
