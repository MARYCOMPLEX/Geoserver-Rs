# 樣式配圖工作室

**樣式配圖工作室（Style Studio）** 徹底革新手寫冗長 XML 且需反覆盲改重啟的傳統配圖流程，將**視覺化分級設色精靈、Monaco 專業程式碼編輯器、SLD ↔ MapLibre 雙向轉換診斷、權威伺服端即時算繪預覽與版本歷程回復**整合於單一工作介面。

---

## 實機介面展示（深色 / 淺色雙主題）

### 深色主題實機截圖

![樣式配圖工作室深色主題](/images/zh-TW/06-style-studio-dark.webp)

### 淺色主題實機截圖

![樣式配圖工作室淺色主題](/images/zh-TW/07-style-studio-light.webp)

---

## 核心功能亮點

1. **統一 `StyleIR` 核心與雙格式原生支援**：
   - 同時支援 **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** 與 **MapLibre Style Specification v8 (JSON)**。
   - 編輯與儲存時**完整保留原始碼文字與註解**，後端即時編譯為強型別 `StyleIR` 供 `gs-render` 高速算繪。
2. **SLD ↔ MapLibre 一鍵雙向轉換與診斷報告**：
   - 點擊工具列轉換按鈕即可於 SLD XML 與 MapLibre JSON 之間雙向互轉。
   - 自動遵循 OGC 0.28 mm 標準像素公式執行 `ScaleDenominator ↔ Zoom` 精確換算，並產出結構化 **Conversion Report**（明確標示每一條規則屬於 `Exact` 精確轉換、`Approximated` 近似映射或 `Unsupported` 僅伺服端支援）。
3. **視覺化表單與分級設色精靈**：
   - 無須記憶 XML 標籤語法，即可透過視覺化表單調整填滿色、描邊寬度、虛線樣式、點符號大小、中文標註字型與光暈（Halo），以及網格 DEM 色帶拉伸（ColorMap）。
   - 支援針對向量數值欄位（如人口、面積、高程）自動計算等間距／分位數分級色帶，並自動產生對應樣式規則。
4. **內建離線 Monaco 程式碼編輯器**：
   - 整合 100% 離線封裝的 Monaco Editor（含本機 XML/JSON/CQL2 Worker）與 `JetBrains Mono Variable` 連字字型，支援 `Ctrl+S` 快捷鍵儲存、語法突顯與來自 `gs-style` 驗證器的**行內波浪底線錯誤定位**。
5. **即時伺服端預覽與版本回復**：
   - 右側預覽區可繫結任意真實圖層，即時呼叫伺服端 `/api/v1/styles/preview` 與 `GetLegendGraphic` 重新整理出圖與圖例。
   - 每次儲存皆自動留存不可變樣式版本快照，支援隨時檢視差異並一鍵回復至歷史版本。

> 完整 SLD / MapLibre 語法對應與轉換診斷規格，請參閱 [樣式相容性規格 (EN)](/STYLE_COMPATIBILITY)。
