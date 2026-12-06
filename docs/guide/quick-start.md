# 5 分钟快速上手

无论你想在个人电脑上直接运行**桌面 GIS 工作站**，还是在 Linux/Windows 服务器上部署**无头空间数据引擎**，都可以在 5 分钟内完成安装并发布第一个标准 OGC 地图服务。

---

## 方式一：运行原生桌面工作站 (`gs-desktop`)

适合 GIS 制图工程师、数据分析师与本地开发调试场景。双击即可启动，自动托管内置纯 Rust `gs-server` 空间引擎，**无需配置账号密码与端口**。

### 从源码编译运行

前置依赖：
- **Rust** `1.85+`（仓库已内置 `.cargo/config.toml` 配置）
- **Node.js** `20+` 与 **pnpm** `9+`

```bash
# 1. 克隆仓库
git clone https://github.com/<your-org>/geoserver-rust.git
cd geoserver-rust

# 2. 编译 100% 离线前端资源并执行零外链校验
pnpm --dir ui install
pnpm --dir ui run verify

# 3. 编译纯 Rust 空间引擎
cargo build --release -p gs-server

# 4. 编译 Tauri v2 原生桌面工作站
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] 打包内置 Sidecar 引擎
> 编译 `gs-desktop` 时，Tauri 会检查 `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`。开发调试时将刚编译好的 `gs-server` 复制到该路径即可自动打入桌面端壳体中。

运行桌面端后，主界面会直接打开 **首页引导工作台**，3 步即可完成本地数据发布：

1. 点击 **「立即导入数据」**，直接拖入 `.shp` / `.gpkg` / `.tif` / `.geojson` / `.fgb` 文件（桌面端支持**本地零拷贝直注**，大体积影像毫秒级发布）。
2. 在 **「地图工作台」** 查看实时渲染地图，体验图层叠放、卷帘对比与点击要素拾取。
3. 在 **「样式配图」** 调整配色或导出标准 SLD / MapLibre JSON，并从首页一键复制 **WMS / WFS / WMTS / OGC API** 地址接入 QGIS / OpenLayers / MapLibre。

---

## 方式二：运行无头服务端单二进制 (`gs-server`)

适合服务器部署、Docker 容器、内网集群与 CI/CD 自动化。

```bash
# 启动内置 Web Studio + OGC 服务的完整引擎
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

首次启动时，引擎会自动初始化 `data_dir` 目录（SQLite WAL 目录库 + AES-256-GCM 主密钥），并在控制台 `stderr` 输出一次性随机生成的初始管理员密码：

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <一次性强随机密码>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

启动完成后即可访问：

| 入口地址 | 说明 |
| :--- | :--- |
| `http://127.0.0.1:8080/` | 内置离线 **GeoServer-RS Studio** Web 管理与制图工作台 |
| `http://127.0.0.1:8080/api/v1/docs` | 离线交互式 **OpenAPI 3.1 (Scalar)** 接口文档 |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | OGC WMS 能力文档 |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | 现代 OGC API Features 入口 |
| `http://127.0.0.1:8080/healthz` & `/metrics` | 健康探针与 Prometheus 监控指标 |

---

## 方式三：使用 Docker 一键部署

仓库已提供完整的生产级多阶段 Dockerfile 与 Compose 编排模板（位于 `deploy/docker/`）：

```bash
cd deploy/docker
docker compose up -d
```

生产环境推荐使用 PostgreSQL 目录库实现多副本无状态水平扩展，并配合 Helm Chart（`deploy/helm/`）部署至 Kubernetes 集群，详见 [生产环境与离线部署](/reference/deployment)。

---

## 快速体验内置样例数据

仓库 `assets/sample_data/` 与 `assets/sample_styles/` 已附带 100% 开源洁净室样例数据，可零门槛直接测试：

- **矢量数据**：`provinces.geojson`、`cities.geojson`、`roads.geojson`、`sample_geodata.gpkg`、`sample_cities.shp`、`sample_provinces.shp`
- **栅格数据**：`sample_dem.tif`（单波段高程 DEM）、`sample_rgb.tif`（三波段遥感影像）
- **配图样式**：包含 SLD 1.0、SE 1.1 与 MapLibre v8 JSON 多套示例样式文件

直接将上述任意文件拖入 **导入发布数据** 页面，10 秒内即可在地图工作台看到出图效果！
