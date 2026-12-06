# 5 分钟快速上手

无论是在个人工作站部署**原生桌面 GIS 工作站**，还是在 Linux / Windows 服务器运行**无头空间数据引擎**，均可在 5 分钟内完成安装并发布标准 OGC 地图服务。

---

## 方式一：运行原生桌面工作站（`gs-desktop`）

适用于 GIS 制图工程师、空间数据分析师及本地开发联调场景。启动程序后自动托管内置纯 Rust `gs-server` 空间引擎，**无需手动配置端口与账号密码**。

### 从源码编译运行

前置依赖：
- **Rust** `1.85+`（仓库已内置 `.cargo/config.toml` 配置）
- **Node.js** `20+` 与 **pnpm** `9+`

```bash
# 1. 克隆仓库
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. 编译全离线前端资源并执行零外链审计
pnpm --dir ui install
pnpm --dir ui run verify

# 3. 编译纯 Rust 空间引擎
cargo build --release -p gs-server

# 4. 编译 Tauri v2 原生桌面工作站
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] 打包内置 Sidecar 引擎
> 编译 `gs-desktop` 时，Tauri 会检查 `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`。开发构建时，将已编译的 `gs-server` 可执行文件复制至该路径，即可将其内嵌至桌面端安装包中。

启动桌面端后，主界面默认呈现 **首页引导工作台**，通过三个步骤即可完成本地数据发布：

1. 进入 **「导入发布数据」**，拖入 `.shp` / `.gpkg` / `.tif` / `.geojson` / `.fgb` 文件（桌面端支持**本地路径零拷贝直注**，大体积影像无需复制即可发布）。
2. 在 **「地图工作台」** 预览实时渲染结果，核验多图层叠放、卷帘对比与要素属性拾取。
3. 在 **「样式配图」** 调整符号化规则或导出标准 SLD / MapLibre JSON，并于首页复制 **WMS / WFS / WMTS / OGC API** 服务端点接入 QGIS、OpenLayers 或 MapLibre。

---

## 方式二：运行无头服务端单二进制（`gs-server`）

适用于服务器生产部署、Docker 容器、内网集群与 CI/CD 自动化场景。

```bash
# 启动内置 Web Studio 与完整 OGC 服务协议的引擎
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

首次启动时，引擎将自动初始化 `data_dir` 目录（SQLite WAL 目录库与 AES-256-GCM 主密钥），并在标准错误输出（`stderr`）打印一次性随机生成的初始管理员口令：

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <一次性强随机密码>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

服务就绪后可访问以下默认端点：

| 入口地址 | 说明 |
| :--- | :--- |
| `http://127.0.0.1:8080/` | 内置离线 **GeoServer-RS Studio** Web 管理与制图工作台 |
| `http://127.0.0.1:8080/api/v1/docs` | 离线交互式 **OpenAPI 3.1（Scalar）** 接口文档 |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | OGC WMS 能力文档 |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | 现代 OGC API Features 根入口 |
| `http://127.0.0.1:8080/healthz` 与 `/metrics` | 健康检查探针与 Prometheus 监控指标 |

---

## 方式三：使用 Docker Compose 部署

仓库 `deploy/docker/` 目录已提供多阶段构建 Dockerfile 与 Compose 编排模板：

```bash
cd deploy/docker
docker compose up -d
```

生产环境建议使用 PostgreSQL 目录库以支持多副本无状态水平扩展，并配合 `deploy/helm/` 中的 Helm Chart 部署至 Kubernetes 集群，具体方案请参阅 [生产环境与离线内网部署](/zh/reference/deployment)。

---

## 使用内置样例数据验证

仓库 `assets/sample_data/` 与 `assets/sample_styles/` 目录提供开源洁净室样例数据，可直接用于功能验证：

- **矢量数据**：`provinces.geojson`、`cities.geojson`、`roads.geojson`、`sample_geodata.gpkg`、`sample_cities.shp`、`sample_provinces.shp`
- **栅格数据**：`sample_dem.tif`（单波段高程 DEM）、`sample_rgb.tif`（三波段遥感影像）
- **配图样式**：涵盖 SLD 1.0、SE 1.1 与 MapLibre v8 JSON 的示例样式文件

将上述任意文件拖入 **「导入发布数据」** 页面，即可在数秒内完成发布并在地图工作台中查看渲染效果。
