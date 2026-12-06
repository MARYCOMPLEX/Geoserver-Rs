# 从原版 Java GeoServer 迁移

GeoServer-RS 在**空间目录概念模型**（Workspace / Store / Layer / LayerGroup / Style）与 **OGC 服务端点路径**（`/geoserver/wms`、`/geoserver/wfs`、`/geoserver/wcs`、`/geoserver/gwc/service/wmts` 及工作区虚拟服务）层面与原版保持高度兼容，既有的 **QGIS、OpenLayers、MapLibre、Leaflet、Cesium、ArcGIS** 业务客户端通常无需改动调用代码即可平滑切换。

系统内置洁净室实现的自动迁移引擎 `gs-migrator`，同时支持命令行批量迁移与 Studio 图形化 **原版迁移向导**。

---

## 迁移四步流程

### 第 1 步：只读预检（Dry-Run）

正式迁移前建议先执行 `--dry-run` 生成结构化诊断报告，核验路径映射、样式转换项与潜在告警。该模式为严格只读操作，不会写入任何目标目录数据：

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### 第 2 步：路径重映射与凭据加密迁移

- **文件路径重写**：使用 `--remap-path "旧前缀=新前缀"`（支持重复指定）自动转换原版 `datastore.xml` / `coveragestore.xml` 中的绝对文件路径。
- **数据源加密口令**：若原版 `data_dir` 采用 JCEKS 密钥库加密 PostGIS 等数据库连接口令，可通过 `--master-password-env LEGACY_MASTER_PW` 指定环境变量名称（避免明文口令留存于命令历史），迁移引擎解密后立即使用 GeoServer-RS 的 **AES-256-GCM** 主密钥重新加密入库。
- **用户密码平滑升级**：历史哈希算法导入后将被标记为遗留凭证，用户在首次成功登录时由系统自动透明升级为 **Argon2id** 哈希。

### 第 3 步：执行正式迁移（CLI 或 Studio 向导）

命令行方式：

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

图形界面方式：在桌面端或 Web Studio 的 **「原版迁移」** 页面指定源目录与路径映射规则，执行导入并实时查看工作区、数据源、图层、图层组与样式的迁移统计明细（详见 [集群同步、原版迁移与配置快照](/zh/features/cluster-sync-and-snapshots)）。

### 第 4 步：出图核验与流量切换

1. 审查 `migration-report.json` 中的每一条 `EXACT` / `APPROXIMATED` / `UNSUPPORTED` 诊断项（如 CSS / YSLD 样式或 FreeMarker 模板的兼容转换详情）。
2. 在 **地图工作台** 逐一检查核心业务图层与图层组，核对坐标参考系、边界框、中文注记与符号渲染效果。
3. 核验通过后，将反向代理或 DNS 流量切换至 GeoServer-RS 实例。

---

## 明确的架构取舍说明

为确保接口强类型、精简实现与默认安全，GeoServer-RS 在以下两方面不提供对历史接口的 1:1 兼容，迁移前请提前评估：

1. **管理控制面 REST API**：不再兼容旧版 `/geoserver/rest/*` XML 管理接口，统一采用 **OpenAPI 3.1 强类型 JSON `/api/v1/*`** 接口体系，默认强制认证并支持 `ETag` / `If-Match` 乐观并发控制与 RFC 7807 标准错误响应。完整端点对照请参阅 [原版迁移工程指南（EN）](/MIGRATION_GUIDE)。
2. **已淘汰的历史协议**：不再实现逐步退出的 **CSW 2.0.2**、**XML WPS 1.0 / 2.0** 及 **WCS 1.0 / 1.1**，建议使用对应的现代标准接口替代：**OGC API Processes** 与 **WCS 2.0.1 / OGC API Coverages**。
