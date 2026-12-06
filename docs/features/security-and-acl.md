# 安全中心与空间围栏权限（Spatial ACL）

在政企空间数据平台中，仅仅控制“某个用户能不能访问某张图层”远远不够，往往还需要精确限定 **“某区域网格员只能看自己辖区多边形内的要素，且隐藏敏感属性列”**。GeoServer-RS 将 **RBAC 鉴权** 与 **流式空间围栏 ACL 引擎 (`gs-security`)** 直接构建于内核之中，统一拦截并下推至所有 OGC 协议。

---

## 1. 空间权限矩阵与规则模拟器 (`/acl`)

![空间围栏 ACL 权限矩阵实机截图](/images/19-acl-studio.png)

### 四维精细化空间权限控制

1. **主体与资源匹配**：按角色（Role）、工作区（Workspace）、具体图层（Layer）、协议类型（WMS / WFS / WMTS / WCS / OGC API）及动作（Read / Write / Admin）定义优先级有序规则，支持拖拽调整优先级顺序。
2. **行级 CQL2 过滤条件**：为规则附加标准 CQL2 表达式（例如 `region_code = '3301' AND status = 'PUBLIC'`），引擎在查询数据库或流式扫描文件时强制注入该条件。
3. **属性字段白名单（Column Allowlist）**：精确勾选允许暴露的属性列，敏感字段（如身份证号、内部编号）在 `DescribeFeatureType`、`GetFeature`、`GetFeatureInfo` 与 MVT 瓦片编码阶段全面剥离。
4. **多边形空间围栏裁剪（Spatial Fence Clipping）**：通过 WKT / GeoJSON 划定允许访问的地理围栏多边形，跨越围栏边界的矢量要素通过纯 Rust `i_overlay` 在输出前自动裁切，栅格与地图出图仅渲染围栏内区域。
5. **内置规则模拟器（ACL Test Simulator）**：输入“用户角色 + 目标图层 + 协议操作 + 测试坐标点”，即时演算命中的具体规则、最终判定（`ALLOW` / `DENY`）、生效的 CQL2 过滤条件与可见字段集合，杜绝配置误判。

---

## 2. 安全中心：用户、角色、API Key 与审计日志 (`/security`)

![安全中心实机截图](/images/20-security.png)

- **用户与角色管理**：所有本地账户口令使用抗 GPU 暴力破解的 **Argon2id** 哈希存储；支持角色继承与细粒度权限分配。
- **多协议认证链**：同时支持 **JWT Bearer Token**、**HTTP Basic**、**Scoped API Key**（带作用域与过期时间、支持一键吊销）及 **OIDC / OAuth2** 外部单点登录集成。
- **全链路安全审计日志**：所有管理面变更与安全敏感操作均记录操作人、来源 IP、`request_id`、变更对象与时间戳，并支持按条件检索与导出（`/api/v1/audit/export`）。
- **纵深防御默认启用**：内置出站 URL SSRF 拦截（禁止远程 SLD / 级联服务探测内网保留段）、Host/Origin 防护、禁止在 URL 查询参数中传递 Token（严格遵循 Header 鉴权规范）。更多细节见 [安全加固白皮书 (EN)](/SECURITY_HARDENING)。
