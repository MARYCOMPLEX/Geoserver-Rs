# 安全中心与空间围栏权限（Spatial ACL）

在政企空间数据平台中，仅依赖图层级访问控制难以满足细粒度数据治理与合规要求，通常还需要落实 **“特定区域角色仅可访问其管辖多边形范围内的要素，并隐藏敏感属性列”** 等策略。GeoServer-RS 将 **RBAC 鉴权体系** 与 **流式空间围栏 ACL 引擎（`gs-security`）** 直接集成于内核层，统一拦截并下推至全部 OGC 服务协议。

---

## 1. 空间权限矩阵与规则模拟器（`/acl`）

![空间围栏 ACL 权限矩阵实机截图](/images/zh/19-acl-studio.webp)

### 四维精细化空间权限控制

1. **主体与资源匹配**：按角色（Role）、工作区（Workspace）、具体图层（Layer）、协议类型（WMS / WFS / WMTS / WCS / OGC API）及操作动作（Read / Write / Admin）定义有序优先级规则，支持拖拽调整判定次序。
2. **行级 CQL2 过滤条件**：为权限规则绑定标准 CQL2 过滤表达式（如 `region_code = '3301' AND status = 'PUBLIC'`），引擎在数据库下推查询或文件流式扫描阶段强制注入该条件。
3. **属性字段白名单（Column Allowlist）**：显式限定允许对外暴露的属性字段集合，未授权敏感字段在 `DescribeFeatureType`、`GetFeature`、`GetFeatureInfo` 及 MVT 瓦片编码阶段全面剥离。
4. **多边形空间围栏裁剪（Spatial Fence Clipping）**：通过 WKT 或 GeoJSON 界定允许访问的地理围栏多边形；跨越边界的矢量要素在输出前由纯 Rust `i_overlay` 自动裁剪，栅格与地图出图仅渲染围栏覆盖区域。
5. **内置规则模拟器（ACL Test Simulator）**：输入“用户角色、目标图层、协议动作与测试坐标”，实时演算命中的具体规则、最终判定结果（`ALLOW` / `DENY`）、生效的 CQL2 过滤条件与可见字段清单，避免生产配置误判。

---

## 2. 安全中心：用户、角色、API Key 与审计日志（`/security`）

![安全中心实机截图](/images/zh/20-security.webp)

- **用户与角色管理**：所有本地账户口令采用抗 GPU 暴力破解的 **Argon2id** 哈希算法持久化存储；支持角色继承与细粒度权限分配。
- **多协议认证链**：统一支持 **JWT Bearer Token**、**HTTP Basic**、**Scoped API Key**（具备独立作用域、过期时间与即时吊销能力）以及 **OIDC / OAuth2** 外部单点登录集成。
- **全链路安全审计日志**：所有管理面变更与安全敏感事件均完整记录操作主体、来源 IP、`request_id`、目标资源与时间戳，支持多条件检索与导出（`/api/v1/audit/export`）。
- **纵深防御默认启用**：内置出站 URL SSRF 防护（阻断远程 SLD 或级联服务探测内网保留地址段）、Host / Origin 校验，并严格禁止通过 URL 查询参数传递认证令牌（仅接受请求头鉴权）。更多安全架构细节请参阅 [安全加固白皮书（EN）](/SECURITY_HARDENING)。
