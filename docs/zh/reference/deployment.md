# 生产环境与离线内网部署

GeoServer-RS 原生适配 **政企隔离/离线内网、Linux / Windows 物理服务器以及云原生 Kubernetes 集群** 三类典型生产部署形态。

---

## 1. 单机 Linux（`systemd`）离线部署

1. 将编译完成的单二进制文件 `gs-server` 与示例配置文件 `geoserver.example.toml` 拷贝至目标离线主机（无需预装 JDK、GDAL、PROJ 或 OpenSSL）：

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. 生成 32 字节 AES-256-GCM 主密钥用于加密数据源口令（需妥善异地备份，严禁提交至代码仓库）：

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. 校验配置文件并注册为系统服务：

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker 与 Kubernetes 集群部署

仓库 `deploy/` 目录提供完整的容器化与编排交付物：

- **Docker 与 Compose**：位于 `deploy/docker/`，基于多阶段构建输出精简运行时镜像，支持导出镜像归档后直接导入离线内网运行。
- **Helm Chart**：位于 `deploy/helm/`，预置 `/healthz`（Liveness）、`/readyz`（Readiness）、`/metrics`（Prometheus ServiceMonitor）探针及水平自动扩缩容（HPA）配置。
- **反向代理模板**：位于 `deploy/proxy/`，提供 Nginx、Caddy 与 systemd 安全沙箱模板，正确透传 `X-Forwarded-Proto`、`X-Forwarded-Host` 并针对 SSE 实时事件流关闭代理缓冲。

### 多副本无状态集群推荐架构

当集群部署 2 个及以上 `gs-server` 副本时，应遵循以下共享组件规范：
1. **目录数据库**：采用 `PostgreSQL` 替代本地 SQLite（可通过 `gs-server db migrate-to-postgres` 将单机 SQLite 平滑迁移至 PostgreSQL）。目录变更经由 PostgreSQL `LISTEN/NOTIFY` 机制在毫秒级广播至全部节点，原子刷新内存中的 `ArcSwap<CatalogSnapshot>`。
2. **L2 瓦片缓存**：配置共享 S3 / MinIO 兼容对象存储（`object_store`）或共享高性能网络存储卷，避免集群节点间重复渲染瓦片。
3. **统一加密主密钥**：集群内所有副本须配置一致的 `GS_MASTER_KEY`，以正确解密目录库中的数据源连接凭据。

---

## 3. 完全断网（Air-Gapped）源码离线构建

对于禁止访问外部互联网的安全域，可在受控联网中转机提前准备离线依赖归档：

```bash
# 在联网环境中打包 Rust 与前端离线依赖缓存
cargo vendor vendor/
pnpm --dir ui fetch

# 将源码仓库、vendor/ 与 pnpm-store/ 介质导入内网后执行完全离线构建
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

关于内网私有 CA 证书注入、进程沙箱隔离与离线归档完整性校验细则，请参阅 [离线与内网部署规范（EN）](/OFFLINE_DEPLOYMENT)。
