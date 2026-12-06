# 安全中心與空間圍欄權限控管（Spatial ACL）

在政企空間資料平台中，僅控制「特定使用者能否存取某張圖層」往往不足以滿足資安要求，實務上常需精確限定 **「特定轄區人員僅能檢視所屬多邊形範圍內的空間要素，並隱藏機敏屬性欄位」**。GeoServer-RS 將 **RBAC 身分驗證** 與 **串流式空間圍欄權限控管引擎 (`gs-security`)** 直接建構於核心層，統一攔截並下推至所有 OGC 協定。

---

## 1. 空間權限矩陣與規則模擬器 (`/acl`)

![空間圍欄 ACL 權限矩陣實機截圖](/images/zh-TW/19-acl-studio.webp)

### 四維精細化權限控管

1. **主體與資源比對**：依角色（Role）、工作區（Workspace）、特定圖層（Layer）、協定類型（WMS / WFS / WMTS / WCS / OGC API）及動作（Read / Write / Admin）定義具優先序之規則，支援拖曳調整優先順序。
2. **資料列級 CQL2 篩選條件**：為規則附加標準 CQL2 運算式（例如 `region_code = '3301' AND status = 'PUBLIC'`），引擎於查詢資料庫或串流掃描檔案時強制注入該條件。
3. **屬性欄位白名單（Column Allowlist）**：精確勾選允許公開之屬性欄位，機敏欄位（如身分證字號、內部編號）將在 `DescribeFeatureType`、`GetFeature`、`GetFeatureInfo` 與 MVT 圖磚編碼階段全面剝離。
4. **多邊形空間圍欄裁切（Spatial Fence Clipping）**：透過 WKT / GeoJSON 劃定允許存取之地理圍欄多邊形，跨越圍欄邊界的向量要素由純 Rust `i_overlay` 於輸出前自動裁切，網格與地圖出圖亦僅算繪圍欄範圍內區域。
5. **內建規則模擬器（ACL Test Simulator）**：輸入「使用者角色 + 目標圖層 + 協定操作 + 測試座標點」，即時演算命中的規則、最終判定（`ALLOW` / `DENY`）、生效之 CQL2 篩選條件與可見欄位集合，杜絕組態誤判。

---

## 2. 安全中心：使用者、角色、API Key 與稽核日誌 (`/security`)

![安全中心實機截圖](/images/zh-TW/20-security.webp)

- **使用者與角色管理**：所有本機帳戶密碼皆採用抗 GPU 暴力破解的 **Argon2id** 雜湊演算法儲存；支援角色繼承與細粒度權限分配。
- **多協定驗證鏈**：同時支援 **JWT Bearer Token**、**HTTP Basic**、**Scoped API Key**（具作用域與到期日、支援一鍵撤銷）以及 **OIDC / OAuth2** 外部單一登入（SSO）整合。
- **全鏈路安全稽核日誌**：所有管理控制平面變更與資安敏感操作皆完整記錄操作人員、來源 IP、`request_id`、變更物件與時間戳記，並支援依條件檢索與匯出（`/api/v1/audit/export`）。
- **縱深防禦預設啟用**：內建對外連線 URL SSRF 攔截（禁止遠端 SLD 或串接服務探測內網保留網段）、Host/Origin 防護，並嚴格禁止於 URL 查詢參數傳遞權杖（強制採用 Header 驗證規範）。更多細節請參閱 [安全強化白皮書 (EN)](/SECURITY_HARDENING)。
