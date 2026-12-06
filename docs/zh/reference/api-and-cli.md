# CLI 命令与 `/api/v1` 接口速查

`gs-server` 单二进制文件集成完整的命令行管理工具，覆盖服务端启动、操作系统服务安装、配置校验与快照、原版迁移、数据库运维、管理员账户重置、切片预热与离线 EPSG 坐标系查询。

---

## 1. CLI 子命令速查

| 命令 | 功能说明 | 常用示例 |
| :--- | :--- | :--- |
| `serve` | 启动 HTTP / HTTPS 空间服务端与内置 Web Studio | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | 安装、启停或卸载 Windows Service / Linux systemd 系统服务 | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | 校验 `geoserver.toml` 配置，或导入/导出 YAML / JSON 目录快照 | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | 从原版 Java GeoServer `data_dir` 执行目录与样式迁移 | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | 数据库迁移、完整性自检、在线热备及 SQLite 至 PostgreSQL 迁移 | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | 重置或创建本地管理员账户（采用 Argon2id 哈希） | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | 命令行提交切片金字塔预热（Seed）或清理（Truncate）任务 | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | 查询内嵌离线 EPSG 坐标系定义（支持 WKT / PROJ / JSON） | `gs-server crs info EPSG:4490` |
| `version` | 输出引擎版本、构建元数据、启用 Cargo 特性及模块注册清单 | `gs-server version` |

### `serve` 常用参数与环境变量

| CLI 参数 | 环境变量 | 默认值与说明 |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | 指定 `geoserver.toml` 配置文件路径（全局生效） |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | 指定空间目录及 SQLite、日志、缓存数据根目录 |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | 监听地址（例如 `127.0.0.1:8080`、`0.0.0.0:8080`） |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | 覆盖监听端口配置 |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | 内置 `rustls` HTTPS 证书与私钥路径（支持证书热重载） |
| `--safe-mode` | — | 以只读安全模式启动并禁用可选扩展，适用于故障排查 |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | 控制日志过滤表达式及 `text` / `json` 输出格式 |

---

## 2. 管理控制面 `/api/v1/*` 概览

所有管理控制面接口均遵守以下统一契约：
- **强制认证**：支持 `Authorization: Bearer <JWT>`、`X-API-Key: <key>` 与 HTTP Basic 鉴权，严格禁止通过 URL Query 参数传递认证令牌。
- **强类型 OpenAPI 3.1**：服务启动后可直接通过 `/api/v1/openapi.json` 获取规范文件，或在 `/api/v1/docs` 访问内置离线 Scalar 交互文档。
- **标准错误格式与乐观并发**：错误响应严格遵循 RFC 7807 `application/problem+json` 并携带唯一 `request_id`；写接口支持 `ETag` / `If-Match` 乐观并发控制与 `Idempotency-Key` 幂等保障。

### 核心接口分组

| 分组 | 典型路径 | 功能说明 |
| :--- | :--- | :--- |
| **认证会话** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | 登录签发 JWT、查询当前登录主体与角色权限 |
| **系统与监控** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | 健康状态、指标汇总、动态日志分级与目录重载 |
| **空间目录** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | 全量 CRUD、数据源连通性测试、原生图层枚举、批量发布与边界框计算 |
| **样式引擎** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | SLD 与 MapLibre 语法校验、双向转换诊断、实时预览及版本回滚 |
| **数据导入** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | 桌面端本地零拷贝直注与 Web 端分片断点上传 |
| **切片与任务** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | 缓存统计、网格集管理、Seed / Truncate 提交与异步任务取消 |
| **集群与快照** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | 远端集群差异对比与原子推送、YAML 快照导入导出、原版目录迁移 |
| **安全与 ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | RBAC 治理、空间围栏 ACL 规则编排与模拟测试、安全审计日志 |
| **实时事件流** | `GET /api/v1/events/catalog` | 通过 SSE 实时推送目录修订号更新与后台任务进度 |
