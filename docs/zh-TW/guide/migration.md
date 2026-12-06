# 從原版 Java GeoServer 移轉

GeoServer-RS 在**空間領域模型**（Workspace / Store / Layer / LayerGroup / Style）與 **OGC 服務端點路徑**（`/geoserver/wms`、`/geoserver/wfs`、`/geoserver/wcs`、`/geoserver/gwc/service/wmts` 以及工作區虛擬服務）層面與原版保持高度一致，現有的 **QGIS、OpenLayers、MapLibre、Leaflet、Cesium、ArcGIS** 業務前端通常無須修改程式碼即可平滑切換。

同時，GeoServer-RS 內建無塵室實作的自動移轉引擎 `gs-migrator`，同時支援命令列批次移轉與圖形化**原版移轉精靈**。

---

## 移轉四步驟

### 第 1 步：唯讀預檢（Dry-Run）

強烈建議先行執行 `--dry-run` 產生結構化移轉診斷報告，核對路徑映射、樣式轉換項目與潛在警告，過程不會修改任何目標目錄資料：

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### 第 2 步：路徑映射與認證憑證安全移轉

- **檔案路徑重寫**：透過 `--remap-path "舊前綴=新前綴"`（可重複指定多次）自動修正原版 `datastore.xml` / `coveragestore.xml` 中的絕對檔案路徑。
- **資料來源加密密碼**：若原版 `data_dir` 使用 JCEKS 金鑰庫加密 PostGIS 等資料庫連線密碼，可透過 `--master-password-env LEGACY_MASTER_PW` 指定存放主密碼的環境變數名稱（避免明文密碼留存於命令列歷史紀錄），移轉引擎會自動解密並立即改以 GeoServer-RS 的 **AES-256-GCM** 主金鑰重新加密入庫。
- **使用者密碼平滑升級**：原版舊式雜湊演算法匯入後會標記為歷史雜湊，使用者於首次成功登入 GeoServer-RS 時系統將自動無感升級為 **Argon2id**。

### 第 3 步：執行正式移轉（CLI 或 Studio 視覺化精靈）

命令列執行方式：

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

亦可於原生桌面工作站或 Web Studio 的 **「原版移轉」** 頁面選取來源目錄路徑、設定路徑映射並點擊一鍵匯入，即時檢視成功匯入的工作區、資料來源、圖層、圖層群組與樣式明細（詳見 [叢集同步、組態快照與原版移轉](/zh-TW/features/cluster-sync-and-snapshots)）。

### 第 4 步：出圖檢核與流量切換

1. 檢視 `migration-report.json` 中的每一筆 `EXACT` / `APPROXIMATED` / `UNSUPPORTED` 提示（例如 CSS/YSLD 樣式或 FreeMarker 範本的轉換詳情）。
2. 於 **地圖工作台** 逐一預覽關鍵業務圖層與圖層群組，檢核座標系統、邊界框、中文標註與算繪樣式。
3. 確認無誤後，將反向代理伺服器或 DNS 流量切換至 GeoServer-RS。

---

## 刻意取捨的架構邊界（請提前評估）

為維持程式碼精簡、強型別契約與高安全性，GeoServer-RS 在下列兩處不追求與原版 1:1 歷史相容：

1. **管理控制平面 REST API**：不再模擬舊式 `/geoserver/rest/*` XML 介面，改為提供全新的 **OpenAPI 3.1 強型別 JSON `/api/v1/*`** 管理介面，預設強制驗證並支援 `ETag` / `If-Match` 樂觀併發控制與 RFC 7807 錯誤回應格式。完整端點對照表請參閱 [原版移轉工程指南 (EN)](/MIGRATION_GUIDE)。
2. **已淘汰之歷史協定**：不再實作逐步退場的 **CSW 2.0.2**、**XML WPS 1.0/2.0** 及 **WCS 1.0/1.1**，建議採用對應的現代標準替代方案：**OGC API Processes** 與 **WCS 2.0.1 / OGC API Coverages**。
