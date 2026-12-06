# 生产环境与离线内网部署

GeoServer-RS 原生面向 **政企断网/离线内网、传统 Linux/Windows 物理机以及云原生 Kubernetes 集群** 三类核心部署形态。

---

## 1. 单机 Linux (`systemd`) 离线部署

1. 将编译好的单二进制 `gs-server` 与示例配置 `geoserver.example.toml` 拷贝至目标离线主机（无需安装 JDK / GDAL / PROJ / OpenSSL）：

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. 生成 32 字节 AES-256-GCM 主密钥用于加密数据源密码（妥善备份、严禁提交至代码库）：

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. 校验配置并安装系统服务：

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Docker & Kubernetes 集群部署

仓库 `deploy/` 目录已内置完整的容器与编排资产：

- **Docker / Compose**：位于 `deploy/docker/`，基于多阶段编译生成极小镜像，开箱支持离线内网导入镜像运行。
- **Helm Chart**：位于 `deploy/helm/`，原生配置 `/healthz`（Liveness）、`/readyz`（Readiness）、`/metrics`（Prometheus ServiceMonitor）及多副本水平扩展（HPA）。
- **反向代理模板**：位于 `deploy/proxy/`，包含 Nginx / Caddy / systemd 加固模板，正确转发 `X-Forwarded-Proto`、`X-Forwarded-Host` 与 SSE 流（关闭缓冲）。

### 多副本无状态集群推荐架构

当部署 2 个及以上 `gs-server` 副本时：
1. **目录数据库**：使用 `PostgreSQL` 替代本地 SQLite（通过 `gs-server db migrate-to-postgres` 可将单机 SQLite 一键平滑迁移至 PostgreSQL）。目录变更通过 PostgreSQL `LISTEN/NOTIFY` 在毫秒级通知全集群刷新 `ArcSwap<CatalogSnapshot>`。
2. **L2 瓦片缓存**：配置共享 S3 / MinIO 对象存储（`object_store`）或共享高性能存储卷，避免重复出图。
3. **统一主密钥**：所有集群副本共享同一 `GS_MASTER_KEY` 以解密数据库内数据源凭据。

---

## 3. 完全断网（Air-Gapped）源码离线构建

如目标安全域不允许任何外网访问，可在联网中转机提前准备离线包：

```bash
# 在联网环境打包 Rust 与前端离线依赖缓存
cargo vendor vendor/
pnpm --dir ui fetch

# 拷贝整个仓库 + vendor/ + pnpm-store/ 进入内网后离线构建
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

更多内网证书配置、安全沙箱及离线包校验细则，请查阅 [离线与内网部署规范 (EN)](/OFFLINE_DEPLOYMENT)。
