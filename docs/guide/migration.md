# 从原版 Java GeoServer 迁移

GeoServer-RS 在**空间领域概念**（Workspace / Store / Layer / LayerGroup / Style）与 **OGC 服务端点路径**（`/geoserver/wms`、`/geoserver/wfs`、`/geoserver/wcs`、`/geoserver/gwc/service/wmts` 及工作区虚拟服务）层面与原版保持高度一致，现有的 **QGIS、OpenLayers、MapLibre、Leaflet、Cesium、ArcGIS** 业务前端通常无需修改代码即可平滑切换。

同时，GeoServer-RS 内置了洁净室实现的自动迁移引擎 `gs-migrator`，既支持命令行批量迁移，也提供图形化 **原版迁移向导**。

---

## 迁移四步法

### 第 1 步：只读预检（Dry-Run）

强烈建议先执行 `--dry-run` 生成结构化迁移诊断报告，确认路径映射、样式转换项与潜在告警，不会修改任何目标目录数据：

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### 第 2 步：路径映射与凭据安全迁移

- **文件路径重写**：使用 `--remap-path "旧前缀=新前缀"`（可重复多次）自动修正原版 `datastore.xml` / `coveragestore.xml` 中的绝对文件路径。
- **数据源加密口令**：如原版 `data_dir` 使用 JCEKS 密钥库加密了 PostGIS 等数据库连接口令，可通过 `--master-password-env LEGACY_MASTER_PW` 指定包含主口令的环境变量名（避免明文口令落入命令行历史），迁移引擎会自动解密并立即使用 GeoServer-RS 的 **AES-256-GCM** 主密钥重新加密入库。
- **用户密码平滑升级**：原版旧哈希算法导入后会标记为历史哈希，用户在首次成功登录 GeoServer-RS 时自动透明升级为 **Argon2id**。

### 第 3 步：执行正式迁移（CLI 或 Studio 可视化向导）

命令行执行：

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

或在桌面端 / Web Studio 的 **「原版迁移」** 页面选择源目录路径、配置路径映射并点击一键导入，实时查看成功导入的工作区、数据源、图层、图层组与样式数量明细（详见 [集群同步、快照与原版迁移](/features/cluster-sync-and-snapshots)）。

### 第 4 步：出图核验与切流

1. 查看 `migration-report.json` 中的每一条 `EXACT` / `APPROXIMATED` / `UNSUPPORTED` 提示（例如 CSS/YSLD 样式或 FreeMarker 模板转换详情）。
2. 在 **地图工作台** 逐一预览关键业务图层与图层组，核验坐标系、边界框、中文注记与渲染样式。
3. 核验无误后将反向代理或 DNS 切流至 GeoServer-RS。

---

## 有意做出的架构取舍（请提前评估）

为了保持代码精简、强类型与高安全性，GeoServer-RS 在以下两处不追求与原版 1:1 历史兼容：

1. **管理控制面 REST API**：不再模拟老旧的 `/geoserver/rest/*` XML 接口，而是提供全新的 **OpenAPI 3.1 强类型 JSON `/api/v1/*`** 管理接口，强制鉴权并支持 `ETag` / `If-Match` 乐观并发控制与 RFC 7807 错误体。完整接口对照表见 [原版迁移工程指南 (EN)](/MIGRATION_GUIDE)。
2. **已淘汰的遗留协议**：不再实现已逐步退出的 **CSW 2.0.2**、**XML WPS 1.0/2.0** 及 **WCS 1.0/1.1**，推荐使用对应的现代标准替代：**OGC API Processes** 与 **WCS 2.0.1 / OGC API Coverages**。
