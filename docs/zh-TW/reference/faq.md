# 常見問題與疑難排解 FAQ

## 安裝與啟動

### Q1：執行 GeoServer-RS 需要預先安裝 Java、GDAL 或 PROJ 嗎？
**不需要。** 預設建置為 100% 純 Rust 靜態連結單一二進位執行檔，內建 `geo`、`i_overlay`、`proj4rs`（含離線 EPSG/CGCS2000 資料庫）、`tiny-skia`、`cosmic-text` 及 SQLite。僅當您需要讀取極少數冷門歷史遙測／CAD 專有格式時，才需透過 `--features gdal-ext` 選用啟用 GDAL 轉接層。

### Q2：首次啟動無頭伺服器 `gs-server` 時忘記記下隨機管理員密碼怎麼辦？
執行下列 CLI 命令即可安全重新產生或透過環境變數重設 `admin` 密碼（以 Argon2id 雜湊寫入資料庫）：

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### Q3：Windows 雙擊 `gs-desktop.exe` 未彈出新視窗？
GeoServer-RS 原生桌面工作站採用單一執行個體鎖以保護目錄資料庫安全。若先前關閉視窗並啟用了「系統匣背景駐留」，再次雙擊 `gs-desktop.exe` 會自動喚醒並置頂既有視窗；您亦可於系統匣圖示按下右鍵選擇 **「開啟工作台」** 或 **「結束」**。

---

## 地圖算繪與樣式

### Q4：為什麼 WMS 1.3.0 請求 `EPSG:4326` 時地圖位置偏移或呈現空白？
依據 OGC WMS 1.3.0 正式規範，`EPSG:4326` 的 `BBOX` 嚴格遵循 **緯度優先（`ymin,xmin,ymax,xmax`）**，而 WMS 1.1.1 與 `CRS:84` 則為 **經度優先（`xmin,ymin,xmax,ymax`）**。GeoServer-RS 嚴格遵守 OGC 規範；若用戶端習慣採用經度優先順序，請改用 `CRS=CRS:84` 或 `VERSION=1.1.1`。

### Q5：離線內網 Linux 容器算繪中文地圖標註會出現「口口口」方塊字嗎？
**不會。** 引擎預設內嵌精簡備援字型，並自動掃描宿主作業系統字型與 `<data_dir>/fonts/` 託管字型；同時您亦可於 Studio 的 **「圖示與字型」** 頁面直接上傳思源黑體等自訂 `.ttf`/`.otf` 字型並立即生效。

### Q6：樣式預覽中的 MapLibre 畫布與伺服端 WMS 出圖有細微文字位置差異屬正常現象嗎？
**屬於預期行為。** 瀏覽器端 MapLibre GL JS 採用 WebGL SDF 快速近似算繪，而伺服端 `gs-render` 採用 `tiny-skia` + `cosmic-text` + `rstar` 精確碰撞避讓（權威算繪）。請於 **地圖工作台** 或 **樣式配圖** 中使用 **伺服端權威預覽／捲簾對比** 確認最終正式出圖效果。

---

## 安全與移轉

### Q7：原生桌面工作站如何安全分享地圖給區域網路同事？
在 **系統設定** 或系統匣中開啟 **「區域網路共享」** 後，`gs-server` 會將監聽位址切換為 `0.0.0.0` 並**強制啟用全端點身分驗證**，防止未授權匿名存取；您可前往 **「使用者與金鑰」** 頁面為同事簽發具備最小權限作用域與到期期限的 API Key。

### Q8：從原版 Java GeoServer 移轉後，既有 QGIS / OpenLayers 程式碼需要修改嗎？
OGC 服務端點路徑（`/geoserver/wms`、`/geoserver/wfs`、`/geoserver/wcs`、`/geoserver/gwc/service/wmts` 與工作區虛擬服務）維持相容，地圖用戶端幾乎零修改即可切換。僅既有之自動化維運腳本需自舊式 XML `/geoserver/rest/*` 遷移至強型別 JSON `/api/v1/*`。
