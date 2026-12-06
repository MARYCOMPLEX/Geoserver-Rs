# GeoServer-RS：基于 Rust 的双模地理空间服务器与桌面工作站完整技术架构规范

> **文档状态**：v2（已并入 [审阅意见](./SPEC_REVIEW.md) 的修正，以及 2026-12-06 的 4 项新决策；全部功能见 [全量清单](./MASTER_BACKLOG.md)）  
> **仓库目录**：`geoserver-rust`（双许可证：`Apache-2.0 OR MIT`；净室政策见 [CLEAN_ROOM_POLICY.md](./CLEAN_ROOM_POLICY.md)）  
> **核心定位**：以现代纯异步 Rust 技术栈彻底重构 GeoServer，一套内核与一套前端同时交付 **Tauri v2 原生桌面 GIS 工作站** 与 **100% 离线内网就绪的单二进制无头服务端 / 云原生水平扩展集群**。

---

## 0. 决策记录

| 编号 | 决策 | 状态 |
| :--- | :--- | :--- |
| D-01 | 双模拓扑：Tauri v2 桌面 + React 共享前端 + `axum` 统一引擎 | 已定 |
| D-02 | 领域概念与 OGC 客户端兼容，内核全新；提供原版 `data_dir` 导入工具；不做 1:1 REST 契约兼容 | 已定 |
| D-03 | 纯 Rust 优先的默认核心，GDAL/PROJ 作为可选 `gdal-ext` | 已定（v2 改正表述，见 §1.1） |
| D-04 | 协议：WMS 1.1.1/1.3.0、WFS 1.1/2.0 + WFS-T、WMTS/XYZ/TMS、WCS 2.0.1、OGC API 六件套、MVT | 已定 |
| D-05 | 统一 `StyleIR`，导入导出 SLD 与 MapLibre Style；CPU 渲染（tiny-skia + cosmic-text） | 已定（v2 改正“双向一致”表述，见 §6.1） |
| D-06 | SQLite（桌面/单机）+ PostgreSQL（集群）+ `ArcSwap` 快照；统一 object_store | 已定（v2 改为持久化结构 + revision 追赶，见 §4.2） |
| D-07 | 桌面端定位：本地工作站 + 多远端管控与一键同步 | 已定 |
| D-08 | 前端：React 19 + TS + Vite + Tailwind/shadcn + MapLibre + TanStack + Monaco | 已定 |
| D-09 | 双态认证 + 内置空间 ACL + Prometheus/OTel | 已定（v2 修正桌面免密漏洞，见 §8.1） |
| D-10 | 单二进制自包含 + 系统服务 + Distroless 容器 + 离线内网就绪 | 已定（v2 补桌面离线缺口，见 §2.2） |
| **D-11** | **按标准从头实现（净室），不移植、不翻译原版 GeoServer 代码** | **2026-12-06 新定**，见 §11 |
| **D-12** | **产品名称沿用 GeoServer-RS** | **2026-12-06 新定**，见 §11.2 |
| **D-13** | **桌面端引擎作为独立子进程运行，崩溃不影响界面** | **2026-12-06 新定**，见 §2.3 |
| **D-14** | **确认不做 CSW、XML 版 WPS、WCS 1.0/1.1** | **2026-12-06 确认**，见 §7.3 |

**v2 修订要点**：改正“零 C 依赖”说法（§1.1、§3.3）；修正桌面本地管理接口的安全漏洞（§2.3、§8.1）；补齐桌面离线缺口（§2.2）；样式互转改为“有损 + 转换报告”（§6.1）；目录快照改用持久化结构，集群通知改为 revision 追赶（§4.2）；改正取消机制（§4.1）；补充镶嵌、级联、渲染变换等功能缺口（§7.2）；删除分阶段路线图（§10）；新增法务章节（§11）。

---

## 1. 架构愿景、对齐决策总览与原版痛点根治矩阵

### 1.1 已锁定的十大顶层架构决策

| 决策域 | 选定技术方案 | 核心架构收益 |
| :--- | :--- | :--- |
| **1. 双模运行拓扑** | **Tauri v2 桌面端 + React 19 前端 + 统一 `axum` Rust 核心引擎** | 桌面端以**独立子进程**运行与服务端同一个 `gs-server` 引擎二进制（引擎崩溃不影响界面，由桌面壳自动重启），并可管控多台远程服务器；服务端通过 `rust-embed` 内置同一套 Web 控制台，单可执行文件零外部静态文件 |
| **2. 原版兼容边界** | **领域概念与 OGC 客户端 100% 兼容 + 全新现代内核 + 原版 `data_dir` 导入器** | 保留 `Workspace/Store/Resource/Layer/LayerGroup/Style` 与虚拟服务 URL，QGIS / OpenLayers / MapLibre / Cesium 零修改切换；内部彻底抛弃散碎 XStream XML |
| **3. 空间底座与原生依赖** | **纯 Rust 优先的默认核心 + 可选 `gdal-ext` Cargo Feature** | 默认不依赖 GDAL/PROJ/GEOS，**运行时没有外部动态库**；SQLite、TLS 等少量原生代码静态链接进单个二进制；生僻传统遥感格式可按需开启 `gdal-ext` |
| **4. 服务协议矩阵** | **主力经典 OGC + 全系现代 OGC API + 矢量/栅格切片** | 覆盖 WMS 1.1.1/1.3.0、WFS 1.1/2.0 (含 WFS-T)、WMTS 1.0/XYZ/TMS、WCS 2.0.1，以及 OGC API (Features/Tiles/Maps/Styles/Coverages/Processes) 与 MVT；**确认不做** WCS 1.0/1.1、XML 版 WPS 与 CSW（决策 D-14，影响见 §7.3） |
| **5. 渲染与样式引擎** | **统一 `StyleIR`（导入导出 MapLibre Style JSON 与 OGC SLD 1.0/1.1，互转有损并生成转换报告）+ CPU 渲染管线** | `tiny-skia` + `cosmic-text`（中英多语种塑形）+ `rstar` R-tree 注记避让 + 3×3 元切片，无 GPU 容器也能稳定出图；前后端共用同一份样式来源，以服务端渲染作为权威预览 |
| **6. 目录存储与集群** | **SQLite WAL（桌面/单机默认）+ PostgreSQL（集群 `LISTEN/NOTIFY`）+ `ArcSwap` 无锁快照读（快照用 `imbl` 持久化结构）** | 彻底消灭原版全局读写锁阻塞与万级 XML 启动瓶颈；配合 `object_store`（本地盘 / S3 / MinIO / MBTiles）统一管理资源与瓦片，并支持 YAML/JSON 快照导入导出 |
| **7. 桌面端核心定位** | **本地个人空间工作站 + 多远端服务器管控与一键同步发布台** | 支持原生文件拖拽零拷贝建层、系统托盘常驻、MapLibre 分屏实时预览与配图，以及本地向远程服务器差异比对与一键发布 |
| **8. 前端技术栈** | **React 19 + TypeScript + Vite + Tailwind CSS + shadcn/ui + MapLibre GL JS + TanStack + Monaco** | 兼顾桌面级暗亮双色 GIS 工作台交互、百万行虚拟滚动属性表与 SLD/StyleJSON/CQL2 智能代码编辑 |
| **9. 安全与可观测性** | **双态认证（本地 OGC 只读端点免密、管理接口始终要求会话令牌 / 服务端零信任）+ 对标 GeoFence 的流式空间 ACL + 原生指标** | 支持 JWT/API Key/Basic/OIDC；在查询与读取计划层直接注入行级 CQL2 过滤、列掩码与多边形空间围栏裁剪；内建 Tower 限流与 Prometheus/OpenTelemetry |
| **10. 部署与网络适配** | **单二进制自包含 + 原生系统服务 + Distroless 容器 + 100% 离线内网就绪** | 零外网 CDN 请求（本地封装前端、Monaco、MapLibre、EPSG 库与基础中英文字体回退），原生支持 Windows/Linux `x86_64` 与 `aarch64` |

### 1.2 原版 Java GeoServer 3.x 痛点根治对照表

| 架构维度 | Java GeoServer 3.x (`main`) 现状 | GeoServer-RS (Rust 重构版) 架构升级 | 目标值（待基准测试验证） |
| :--- | :--- | :--- | :--- |
| **运行时与内存** | JVM 常驻堆 1–4 GB，GC 停顿拖累瓦片 P99 延迟 | 原生零 GC，按需流式内存池与零拷贝 Arrow/字节切片 | 空载常驻内存 **< 40 MB**，冷启动 **< 150 ms** |
| **上下文传递** | 重度依赖 6+ 个 `ThreadLocal` 与清理滤镜，难以异步化 | 显式不可变 `Arc<RequestContext>` 贯穿 Tokio 异步调用栈 | 100% 异步安全，零线程上下文串扰风险 |
| **目录并发控制** | 全局单把 `GeoServerConfigurationLock` 读写锁串行排队 | SQLite/PG ACID 写事务 + `ArcSwap<CatalogSnapshot>` RCU 无锁读 | 读路径 **0 锁竞争**（纳秒级指针加载） |
| **网络与 I/O 模型** | 同步阻塞 Servlet 线程独占，慢请求易耗尽连接池 | Tokio 非阻塞异步网络/对象存储 I/O + Rayon 独立计算线程池隔离光栅化 | 慢 I/O 与重 CPU 渲染物理隔离，互不饥饿 |
| **XML 解析与安全** | DOM/EMF 臃肿对象树 + 历史 XXE/XStream 反序列化高危面 | `quick-xml` 零拷贝流式拉取解析（无外部实体机制）+ `serde` 强类型校验 | 内存占用降 80%+，从根源免疫 XXE 与反序列化漏洞 |
| **前后端与桌面体验** | Apache Wicket 10 服务端有状态页面，无原生桌面工作站能力 | Tauri v2 原生桌面壳 + 前后端解耦 OpenAPI v3 + MapLibre 实时画布 | 兼具 QGIS 级预览配图体验与现代云控台能力 |

---

## 2. 双模运行拓扑与 100% 离线部署架构

### 2.1 桌面端与服务端一体化拓扑图

```mermaid
flowchart TB
    subgraph DesktopApp["模式 A：Tauri v2 原生桌面工作站 (Windows / macOS / Linux)"]
        subgraph ShellProc["桌面壳进程 (只负责界面与进程管理)"]
            WebView["共享前端工作台 (React 19 + MapLibre GL + Monaco)\n顶部切换器: [Local Engine] <-> [Remote Prod / Staging]"]
            TauriBridge["Tauri IPC Commands & Plugins\n原生拖拽路径提取 | 系统托盘 | 目录浏览 | 钥匙串 | 远端同步器\n引擎监管器: 启动 / 健康检查 / 崩溃自动重启"]
        end
        LocalServer["gs-server 独立子进程 (与服务端同一个二进制)\n127.0.0.1:动态端口 | 管理接口需会话令牌\n本地文件零拷贝挂载"]
        LocalDB[("本地单文件目录\n.geoserver.db (SQLite WAL)")]

        WebView <-->|"Tauri IPC (原生能力 + 会话令牌)"| TauriBridge
        WebView <-->|"HTTP / OGC / MVT / SSE (携带令牌)"| LocalServer
        TauriBridge -->|"spawn + stdin 传令牌 / stdout 就绪握手"| LocalServer
        LocalServer <--> LocalDB
    end

    subgraph ProdCluster["模式 B：无头服务端 / 多节点高可用集群 (Linux / Windows / K8s / 内网离线环境)"]
        LB["反向代理 / K8s Ingress / 负载均衡"]
        Node1["GeoServer-RS 单二进制节点 1\n(geoserver-rs serve)\n内嵌 rust-embed 离线 Web 控制台"]
        Node2["GeoServer-RS 单二进制节点 N\n(geoserver-rs serve)\nArcSwap 无锁目录快照"]
        PG[("PostgreSQL / PostGIS\n共享目录元数据 + LISTEN/NOTIFY 毫秒级广播\n(单机部署亦可直接用 SQLite)")]
        ObjStore[("统一 object_store\n本地磁盘 / S3 / MinIO / 阿里云 OSS\n存储样式资源、COG/PMTiles 与 L2 瓦片缓存")]

        LB --> Node1 & Node2
        Node1 & Node2 <-->|"ACID 写入 + 异步事件监听"| PG
        Node1 & Node2 <--> ObjStore
    end

    WebView -.->|"HTTPS + JWT / API Key / OIDC\n远程纳管 & 本地图层/样式一键推送发布"| LB
    Browser["运维浏览器 / QGIS / OpenLayers / MapLibre 客户端"] --> LB
    QGISLocal["本机 QGIS / ArcGIS / 调试页面"] --> LocalServer
```

### 2.2 100% 离线内网（Air-Gapped）自包含设计规范
针对政企内网、涉密网及无公网服务器场景，全系统严禁任何硬编码外网请求：
1. **前端静态资产全内聚**：React 产物、MapLibre GL JS 及其 WebWorker、Monaco Editor（含 XML/JSON/SQL Worker）全部在构建期本地打包，服务端通过 `rust-embed` 编译进单一可执行文件（支持 ETag 与 Brotli/Gzip 预压缩直出）。
2. **离线坐标参考系注册表（Embedded CRS Registry）**：内置编译期压缩的常用 EPSG 参数表（涵盖 WGS84 `4326`、Web Mercator `3857`、CGCS2000 全系高斯克吕格 `4490`–`4554`、Beijing54、Xian80 及全球 UTM 分带），同时兼容数据目录下 `user_projections/epsg.wkt` 自定义扩展。
3. **离线中英文字体回退包（Embedded Fallback Fonts）**：内置精简开源矢量字体子集（ASCII + 常用汉字 GB2312/通用规范汉字表）与开源符号图标集（GeoSilk/Maki SVG），并自动挂载宿主机系统字体目录与数据目录 `fonts/`，保证无外网、极简 Distroless Linux 容器渲染中文注记**零方块乱码**。
4. **离线演示底图**：内置一份轻量级全球/中国轮廓矢量切片（约 1–2 MB PMTiles 内嵌资源），使离线内网首次打开图层预览时即具备清晰的地理空间参考底图。
5. **原生系统服务自管理**：CLI 内置基于 `service-manager` 的跨平台服务子命令：
   - `geoserver-rs serve --config geoserver.toml`（前台/容器运行）
   - `geoserver-rs service install / start / stop / uninstall`（一键注册为 Windows Service 或 Linux `systemd` 守护进程）
   - `geoserver-rs migrate-geoserver --from /path/to/legacy_data_dir`（原版 Java GeoServer 数据目录一键迁移）
6. **Windows 桌面的 WebView2**：安装包使用 `offlineInstaller`（约增大 127 MB）或 `fixedRuntime`（约增大 180 MB，安全补丁需自行跟进）；不使用需要联网的默认 `downloadBootstrapper`。
7. **Linux 桌面**：AppImage 自带依赖；deb/rpm 写明 WebKitGTK 4.1 依赖。
8. **MapLibre 字形与图标**：服务端提供 `/fonts/{fontstack}/{range}.pbf`（内置拉丁字形）和 sprite；中日韩文字通过 `localIdeographFontFamily` 交给本地系统字体绘制，避免内置几十 MB 的 CJK 字形 PBF。
9. **无 GPU 环境**：虚拟机或远程桌面下 WebGL 会退回软件渲染，界面检测到后自动改用服务端栅格预览。
10. **离线更新**：桌面端除在线更新源外，支持导入签名过的离线更新包；服务端升级直接替换二进制。
11. **构建期外链扫描**：前端产物和内置 HTML 模板中不允许出现外部 `http(s)` 引用，CI 检查不通过即失败。

### 2.3 桌面端引擎子进程模型（决策 D-13）

桌面端由两个进程组成：**桌面壳**（Tauri，只负责界面、托盘、原生能力和进程管理）和**引擎**（`gs-server`，与服务端部署的是同一个二进制，作为 Tauri sidecar 随安装包分发）。引擎崩溃（包括原生库崩溃）不会影响界面，桌面壳会自动把它拉起来。

```mermaid
sequenceDiagram
    participant Shell as 桌面壳 (Tauri)
    participant Engine as gs-server 子进程
    participant UI as 前端 (WebView)

    Shell->>Shell: 检查数据目录锁文件，已有运行中的引擎则直接附着
    Shell->>Engine: spawn gs-server serve --child (stdin 写入会话令牌)
    Engine->>Engine: 选空闲端口，加载目录，打开 SQLite
    Engine-->>Shell: stdout 输出一行就绪 JSON {port, version, pid}
    Shell->>Shell: 校验版本兼容
    Shell->>UI: IPC 交付 {baseUrl, token}
    UI->>Engine: HTTP 请求 (Authorization: Bearer token)
    Note over Engine: 引擎崩溃
    Shell->>Shell: 记录退出码与最近日志，托盘提示
    Shell->>Engine: 指数退避重启（短时间连续崩溃则熔断，提示以安全模式启动）
    Shell->>UI: IPC 通知新端口/令牌，前端自动重连并刷新缓存
```

| 设计点 | 规则 |
| :--- | :--- |
| 令牌传递 | 由桌面壳生成随机令牌，经 **stdin** 交给引擎（不放命令行参数，避免在进程列表中暴露），经 IPC 交给前端 |
| 端口 | 引擎自选空闲端口，通过 stdout 就绪行告知；不写死端口 |
| 生命周期绑定 | 默认父进程退出则引擎退出：Windows 用 Job Object，Linux 用 `PR_SET_PDEATHSIG`，macOS 轮询父进程 |
| 后台常驻 | 可选“退出界面后保持本地服务运行”：引擎脱离 Job Object 独立运行，下次打开界面时通过锁文件附着；也可选择把本地引擎安装为系统服务 |
| 单实例 | 同一数据目录只允许一个引擎（锁文件中记录端口和 PID） |
| 日志 | 桌面壳捕获引擎 stdout/stderr 并滚动保存，崩溃时附带最近日志 |
| 版本 | 壳与引擎版本不兼容时拒绝连接并提示 |
| 安全模式 | 连续崩溃熔断后可选择安全模式启动：禁用 `gdal-ext` 等可选组件、目录只读 |
| GDAL | 桌面端 GDAL 跑在引擎进程内即可（引擎已与界面隔离）；服务端可选把 GDAL 读取放进独立 worker 子进程 |

---

## 3. Monorepo 目录布局与 Cargo Workspace 模块拆分

### 3.1 目标工作区目录规范（`e:\geoserver-rust`）

```text
geoserver-rust/
├── Cargo.toml                      # Workspace 根配置（统一依赖版本、lints、release LTO 优化）
├── rust-toolchain.toml             # 锁定 stable 工具链与 clippy/rustfmt 组件
├── crates/
│   ├── gs-kernel/                  # 基础设施：RequestContext、错误体系、ID、事件总线、配置与加密
│   ├── gs-geo/                     # 几何与空间算子：WKB/EWKB/WKT/GeoJSON/GML 编解码、裁剪、简化、布尔运算与 R-tree
│   ├── gs-crs/                     # 空间参考系：内置离线 EPSG 库、WKT/Proj 解析、proj4rs 坐标重投影与包络线变换
│   ├── gs-cql2/                    # 过滤与表达式引擎：CQL / ECQL / CQL2-Text / CQL2-JSON / OGC Filter XML 解析器与求值器
│   ├── gs-catalog/                 # 领域模型与目录引擎：Workspace/Store/Layer/Style、ArcSwap 快照、SQLite/PG 持久化、YAML 快照
│   ├── gs-security/                # 安全与空间 ACL：JWT/API-Key/Basic/OIDC、RBAC、行级 CQL2 注入、字段裁剪与多边形空间围栏
│   ├── gs-store-api/               # 数据源核心 Trait：VectorStore、FeatureStream、CoverageReader、TileSource 与 ResourcePool
│   ├── gs-stores/                  # 纯 Rust 数据源实现：PostGIS、GeoPackage、Shapefile、GeoJSON、FlatGeobuf、GeoParquet、COG/GeoTIFF、PMTiles、MBTiles
│   ├── gs-store-gdal/              # [可选 Feature: gdal-ext] 基于 GDAL/OGR C++ 绑定的传统生僻栅格/矢量数据源扩展
│   ├── gs-style/                   # 统一样式引擎：StyleIR、MapLibre Style JSON 编解码、OGC SLD 1.0/1.1 编解码、图例生成模型
│   ├── gs-render/                  # 渲染管线：DirectRasterPipeline、tiny-skia 矢量光栅化、cosmic-text 注记排版、R-tree 避让、MVT 编码
│   ├── gs-tilecache/               # 内置切片缓存 (Rust GWC)：3x3 元切片、Singleflight 防击穿、moka L1 + object_store L2、WFS-T 精准失效与预切片任务
│   ├── gs-ows/                     # 经典 OGC 协议栈：Dispatcher、虚拟服务路由、WMS 1.1/1.3、WFS 1.1/2.0 (含 WFS-T)、WMTS 1.0、WCS 2.0.1
│   ├── gs-ogcapi/                  # 现代 OGC API 协议栈：Features、Tiles、Maps、Styles、Coverages、Processes + OpenAPI 3 生成
│   ├── gs-admin-api/               # 控制面 REST API (/api/v1/*)：Catalog 管理、零拷贝注册、上传建层、监控剖析流、远端差异同步协议
│   └── gs-migrator/                # 迁移工具：解析原版 Java GeoServer data_dir (XML + SLD + layers.properties) 导入新内核
├── apps/
│   ├── gs-server/                  # 无头服务端与 CLI 可执行入口（内嵌 Web UI、systemd/Windows Service、优雅停机）
│   └── gs-desktop/                 # Tauri v2 桌面壳（只含界面与进程管理：以子进程方式启动并监管 gs-server、系统托盘、原生拖拽、多远端实例连接器）
├── ui/                             # React 19 + TypeScript + Vite + Tailwind + shadcn/ui + MapLibre GL + Monaco 共享前端工程
├── assets/                         # 离线内聚资产：精简 EPSG 表、开源中英文回退字体、默认图标集、离线轮廓底图 (.pmtiles)
└── deploy/                         # 多阶段 Distroless Dockerfile、docker-compose (含 PostGIS + MinIO)、K8s Helm Chart
```

### 3.2 Crate 分层依赖有向无环图（DAG）

```mermaid
flowchart TD
    Apps["应用层: apps/gs-server | apps/gs-desktop (Tauri v2)"]
    Proto["协议与接口层: gs-ows | gs-ogcapi | gs-admin-api | gs-migrator"]
    Tile["缓存与调度层: gs-tilecache"]
    Render["渲染与制图层: gs-render | gs-style"]
    Data["数据源实现层: gs-stores (纯 Rust) | gs-store-gdal (可选 Feature)"]
    Core["核心治理层: gs-catalog | gs-security | gs-store-api"]
    Math["空间与语言基础层: gs-geo | gs-crs | gs-cql2"]
    Kernel["内核微底座: gs-kernel"]

    Apps --> Proto
    Proto --> Tile & Render & Data & Core
    Tile --> Render & Core
    Render --> Data & Core & Math
    Data --> Core & Math
    Core --> Math & Kernel
    Math --> Kernel
```

### 3.3 核心第三方 Rust 技术栈选型表

| 子系统领域 | 选定 Crate | 选型依据与工程考量 |
| :--- | :--- | :--- |
| **异步运行时与并行** | `tokio` + `rayon` + `tokio-util` | `tokio` 承载高并发网络/磁盘/数据库异步流；`rayon` 独立线程池承载光栅化、重采样与几何裁剪，严防阻塞 Tokio Worker |
| **HTTP 框架与中间件** | `axum` + `tower` + `tower-http` + `rust-embed` | 零宏魔法、类型安全路由组合，复用 Tower 生态实现超时、压缩、CORS、并发限流与嵌入式静态控制台 |
| **OpenAPI 契约** | `utoipa` + `utoipa-scalar` | 从 Rust 结构体与 Handler 编译期生成 OpenAPI 3.1 JSON，内置轻量离线 Scalar API 调试台 |
| **无锁并发与缓存** | `arc-swap` + `imbl` + `moka` + `dashmap` | `arc-swap` 实现目录快照零锁读取；`imbl` 持久化结构让每次写入只做结构共享更新（O(log n)），避免整库复制；`moka` 提供 TinyLFU 异步缓存与请求合并（防击穿） |
| **持久化数据库** | `sqlx` (`sqlite`, `postgres`) | 异步连接池，一套抽象覆盖桌面 SQLite WAL 与集群 PostgreSQL（含 `PgListener`）。注意：SQLite 部分是静态链接的 C 库，`libsqlite3-sys` 必须全图单版本 |
| **几何与空间索引** | `geo` + `geo-types` + `i_overlay` + `rstar` + `wkt` | `geo` 提供基础算法，`i_overlay` 提供高性能鲁棒布尔多边形裁剪（瓦片裁剪/安全围栏核心），`rstar` 提供 R-tree 空间与注记碰撞索引 |
| **坐标参考系重投影** | `proj4rs` + `proj4wkt` + 自建 EPSG 注册表 (+ 可选 `proj`) | `proj4rs` 是纯 Rust 的 PROJ.4 移植：只接受 PROJ 字符串、不解析 WKT、没有 EPSG 库、只做 2D、以 WGS84 为中转，支持 NTv2 网格。因此需要自建 EPSG 注册表（代码→PROJ 串 + 轴序 + 范围），用 `proj4wkt` 做 WKT 转换，并与 PROJ 做批量精度对比；垂直变换明确不支持 |
| **纯 Rust 矢量格式** | `sqlx` (PostGIS/GPKG) + `shapefile` + `geojson` + `flatgeobuf` + `parquet`/`arrow` + `geozero` | 全流式零拷贝几何转换流水线，直接输出 WKB / GeoJSON / MVT (`prost` Protobuf) |
| **纯 Rust 栅格与切片** | `tiff` / `async-tiff` + `pmtiles` + `object_store` | 基于 HTTP Range Request 与异步分块解码实现本地/S3 云原生 COG 与 PMTiles 按需读取 |
| **2D 渲染与字体排版** | `tiny-skia` + `cosmic-text` + `resvg` + `image` / `png` / `jpeg-encoder` / `webp` | CPU SIMD 抗锯齿矢量绘制、完整 Unicode/CJK 双向文本断行与字体回退、SVG 符号光栅化与极速图像编码 |
| **XML 处理（OGC 兼容）** | `quick-xml` (`serde` + 流式 Writer) | 高吞吐流式解析与生成 Capabilities / SLD / WFS GML / WCS XML，无 DOM 内存爆炸与 XXE 隐患 |
| **安全密码学** | `jsonwebtoken` + `openidconnect` + `argon2` + `aes-gcm` | 标准 JWT/OIDC 认证、Argon2id 口令哈希、AES-256-GCM 数据源连接密钥落盘加密 |
| **可观测性** | `tracing` + `tracing-opentelemetry` + `metrics-exporter-prometheus` | 结构化追踪日志、慢查询/慢瓦片剖析及标准 Prometheus `/metrics` 暴露 |
| **模板引擎** | `minijinja` | OGC API HTML 视图与 GetFeatureInfo HTML 模板；原版 FreeMarker 模板由迁移工具尽力转换 |
| **TLS** | `rustls` + `ring` | 内置 HTTPS（内网单二进制部署常无前置代理）；避开 `aws-lc-rs` 的 CMake 构建依赖 |
| **桌面进程监管** | Tauri sidecar (`externalBin`) + `tauri-plugin-shell` + 平台 API（Job Object / `prctl`） | 引擎子进程启动、就绪握手、崩溃重启、父子生命周期绑定（§2.3） |
| **有损 WebP（可选）** | `webp`（静态链接 libwebp） | `image` 只支持纯 Rust 无损 WebP；有损编码作为 `webp-lossy` feature |

---

## 4. 核心领域模型、无锁目录引擎与 Trait 契约

### 4.1 显式请求上下文 `RequestContext`（彻底根除 `ThreadLocal`）
所有 HTTP 协议入口在中间件层统一构造不可变的 `Arc<RequestContext>`，作为首个参数显式传入 Catalog、Security、Store 与 Renderer：

```rust
pub struct RequestContext {
    pub request_id: Uuid,
    pub mode: RuntimeMode,                    // DesktopLocal | ServerHeadless
    pub virtual_scope: VirtualServiceScope,   // Global | Workspace(WorkspaceId) | Layer(WorkspaceId, LayerId)
    pub principal: Arc<SecurityPrincipal>,    // 认证主体、角色集、租户属性
    pub env_vars: Arc<HashMap<String, Value>>,// 动态样式参数 (对应原版 WMS env=k:v)
    pub client_ip: IpAddr,
    pub cancel_token: CancellationToken,      // 客户端断开连接或渲染超时时即时中止底层 SQL 与光栅化!
}
```
> [!TIP]
> **客户端断连即时止损**：客户端断开时 hyper 会丢弃响应 future，异步部分（PostGIS 查询、对象存储读取）随之自然中止；但已经交给 rayon 的 CPU 渲染任务不会自己停。因此每个请求持有一个 `DropGuard`，future 被丢弃时触发 `cancel_token`；渲染循环在每个图层、每批要素、每个栅格条带之间检查令牌，流式响应写入失败时立即停止。用户快速缩放平移时，被放弃的旧瓦片请求不再白白消耗算力。

### 4.2 `ArcSwap<CatalogSnapshot>` 无锁 RCU 目录引擎
为同时满足**超高频并发读**（每个瓦片/要素请求都要查图层、数据源、样式与安全规则）与**多节点强一致写**：

```rust
pub struct CatalogSnapshot {
    pub revision: u64,
    pub workspaces_by_id: imbl::HashMap<WorkspaceId, Arc<WorkspaceInfo>>,
    pub workspaces_by_name: imbl::HashMap<CompactString, WorkspaceId>,
    pub default_workspace: Option<WorkspaceId>,
    pub stores_by_id: imbl::HashMap<StoreId, Arc<StoreInfo>>,
    pub resources_by_id: imbl::HashMap<ResourceId, Arc<ResourceInfo>>,
    pub layers_by_id: imbl::HashMap<LayerId, Arc<LayerInfo>>,
    /// 支持 "ws:layer" 全限定名与虚拟服务局部名 O(1) 查找
    pub published_by_qname: imbl::HashMap<(WorkspaceId, CompactString), PublishedRef>,
    pub layer_groups_by_id: imbl::HashMap<LayerGroupId, Arc<LayerGroupInfo>>,
    pub styles_by_id: imbl::HashMap<StyleId, Arc<StyleInfo>>,
    pub acl_index: Arc<CompiledAclIndex>,
}

pub struct CatalogEngine {
    snapshot: ArcSwap<CatalogSnapshot>,       // 读路径：snapshot.load() 纳秒级无锁获取一致性视图
    repo: Arc<dyn CatalogRepository>,         // 写路径：SqliteCatalogRepo 或 PostgresCatalogRepo
    resource_pool: Arc<ResourcePool>,         // 运行时连接池与已编译样式/Reader 缓存
    event_tx: broadcast::Sender<CatalogEvent>,// 触发本地缓存清理、GWC 截断与桌面端 SSE 实时刷新
}
```
- **单机写路径**：REST/GUI 发起修改 → `CatalogRepository` 执行 SQLite WAL 事务并递增 `catalog_revision` → 在旧快照上用 `imbl` 做结构共享更新得到新 `CatalogSnapshot`（单实体 O(log n)，不复制整库）→ `snapshot.store(Arc::new(new_snapshot))` 原子切换 → 广播 `CatalogEvent` 清理对应 `ResourcePool` 缓存条目。批量操作（如一次发布上万个图层）走**批量事务 API**，整批只提交一次、只切换一次快照。
- **PostgreSQL 集群同步路径**：任一节点提交事务后执行 `pg_notify('gs_catalog_events', '<revision>')`，**通知只带 revision**（`NOTIFY` 载荷上限 8000 字节，且监听连接断开期间的通知会丢失）。其他节点收到通知后，按 `catalog_changelog` 从自己当前的 revision 往后增量拉取变更并原子刷新快照与 L1 瓦片缓存；监听连接断线重连后强制追赶一次；另有周期性 revision 对账兜底。无需外部消息队列或共享 NFS。

### 4.3 核心数据源抽象 Trait（`gs-store-api`）

```rust
#[async_trait]
pub trait VectorStore: Send + Sync + 'static {
    fn store_type(&self) -> &'static str;
    async fn list_native_layers(&self, ctx: &RequestContext) -> Result<Vec<NativeLayerMeta>>;
    async fn schema(&self, ctx: &RequestContext, native_name: &str) -> Result<Arc<FeatureSchema>>;

    /// 流式要素读取：原生支持 BBOX、CQL2 AST、列投影、分页排序与屏幕像素级几何简化下推
    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> Result<BoxStream<'static, Result<FeatureBatch>>>;

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> Result<u64>;
    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> Result<Option<BoundingBox>>;

    /// 可选高阶快路径：PostGIS ST_AsMVT 等原生数据库侧矢量瓦片直出
    async fn native_mvt_tile(
        &self,
        _ctx: &RequestContext,
        _req: &NativeMvtRequest,
    ) -> Result<Option<Bytes>> {
        Ok(None)
    }

    /// WFS-T 原子事务能力（Insert / Update / Replace / Delete）
    fn transaction_cap(&self) -> Option<&dyn VectorTransactionalStore> {
        None
    }
}

#[async_trait]
pub trait CoverageReader: Send + Sync + 'static {
    fn metadata(&self) -> &CoverageMetadata;

    /// 按目标地面分辨率自动匹配最优金字塔 Overview 并异步流式读取窗口块（支持 COG HTTP Range）
    async fn read_window(&self, ctx: &RequestContext, plan: &RasterReadPlan) -> Result<RasterTileBuffer>;

    /// 用于 WMS GetFeatureInfo 像素级精确采样与 RAT 属性表查询
    async fn sample_point(
        &self,
        ctx: &RequestContext,
        coord_native: Coord,
        dimensions: &DimensionSlice,
    ) -> Result<Option<RasterPixelSample>>;
}
```

---

## 5. 数据库 Schema 与配置资产持久化设计

SQLite（桌面/单机）与 PostgreSQL（集群）共用一套同构关系表（通过 `sqlx` 迁移脚本管理）：

| 表名 | 主键 / 唯一约束 | 核心字段说明 |
| :--- | :--- | :--- |
| `workspaces` | `id (UUID)`, `UNIQUE(name)` | `name`, `namespace_uri`, `is_default`, `isolated`, `settings_json`, `updated_at` |
| `stores` | `id (UUID)`, `UNIQUE(workspace_id, name)` | `workspace_id`, `name`, `kind` (`POSTGIS`/`GPKG`/`SHP`/`GEOPARQUET`/`COG`/`PMTILES`...), `enabled`, `conn_encrypted` (AES-256-GCM 密文), `description` |
| `resources` | `id (UUID)`, `UNIQUE(store_id, name)` | `store_id`, `workspace_id`, `name`, `native_name`, `kind` (`VECTOR`/`RASTER`/`TILE`), `native_srs`, `declared_srs`, `projection_policy`, `native_bbox_json`, `latlon_bbox_json`, `schema_override_json`, `dimensions_json`, `sql_view_json` |
| `layers` | `id (UUID)`, `UNIQUE(workspace_id, name)` | `workspace_id`, `resource_id`, `name`, `title`, `abstract_text`, `default_style_id`, `enabled`, `advertised`, `queryable`, `tile_cache_config_json`, `attribution_json` |
| `layer_styles` | `PRIMARY KEY (layer_id, style_id)` | 图层绑定的备选样式多对多关联表 |
| `layer_groups` | `id (UUID)`, `UNIQUE(workspace_id, name)` | `workspace_id` (可空表全局), `name`, `mode` (`SINGLE`/`NAMED`/`CONTAINER`/`EO`), `bounds_json`, `enabled`, `advertised` |
| `layer_group_items`| `PRIMARY KEY (group_id, sort_order)` | `target_kind` (`LAYER`/`GROUP`), `target_id`, `override_style_id` |
| `styles` | `id (UUID)`, `UNIQUE(workspace_id, name)` | `workspace_id` (可空), `name`, `source_format` (`MAPLIBRE_JSON`/`SLD_10`/`SLD_11`), `raw_content` (原文保留注释排版), `compiled_ir_json` (预编译 `StyleIR`), `legend_config_json` |
| `service_configs` | `UNIQUE(workspace_id, service_type)` | 全局 (`workspace_id IS NULL`) 或工作区级 `WMS`/`WFS`/`WCS`/`WMTS`/`OGCAPI` 参数配置 |
| `security_users` / `roles` / `api_keys` | `id (UUID)` | 本地用户（Argon2id 密码）、角色继承关系、带过期时间与作用域的 API Keys |
| `acl_rules` | `id (UUID)`, `priority INT` | `role_match`, `workspace_match`, `layer_match`, `service_match`, `access_mode`, `catalog_mode`, `cql2_filter`, `allowed_attributes_json`, `allowed_area_wkb` |
| `catalog_changelog`| `revision BIGSERIAL/INTEGER PK` | 审计与集群增量同步流水表（记录 `entity_type`, `entity_id`, `op`, `actor`, `changed_at`） |

> **GitOps 声明式互操作**：提供 `geoserver-rs config export --output snapshot.yaml` 与 `import`，可将整库或指定工作区导出为人类可读、脱敏占位符（`${ENV_DB_PASSWORD}`）的 YAML/JSON 文件，兼顾数据库的高并发事务与版本库代码审查体验。

---

## 6. 统一渲染引擎、双核样式 `StyleIR` 与内置二级切片缓存

### 6.1 双核样式中间表示 `StyleIR`（`gs-style`）
`gs-style` 用一个强类型的 `StyleIR` 作为**唯一的事实来源**，SLD 和 MapLibre Style 都只是它的导入/导出格式。设计约束：

- **互转必然有损**：SLD 有嵌套规则、比例尺分母、多个 FeatureTypeStyle、GraphicFill、栅格 ColorMap 和厂商参数；MapLibre 按 zoom 插值、按 source-layer 组织图层，并在客户端渲染矢量瓦片。每次导入导出都生成**转换报告**，逐条列出丢失或近似处理的语义。
- **不承诺像素一致**：前端 MapLibre（WebGL、SDF 字形、自带标注算法）与后端 tiny-skia 的结果只能“看起来接近”。配图界面以**服务端渲染为权威预览**，MapLibre 矢量预览标注为“近似预览”。
- **zoom 与比例尺分母换算**：统一使用 OGC 标准像素 0.28 mm，区分 256 与 512 像素瓦片（相差一级 zoom），并在文档里说明 Web 墨卡托下比例尺随纬度变化。

```mermaid
flowchart LR
    SLD["OGC SLD 1.0 / SE 1.1 XML"] --> SLDParser["SLD 双向编译器"]
    MBS["MapLibre Style JSON"] --> MBSParser["MapLibre 双向编译器"]
    VisualUI["桌面/Web 可视化配图面板"] --> MBSParser

    SLDParser <--> StyleIR["统一强类型 StyleIR\n- ScaleDenominator 比例尺区间规则\n- CQL2 / MapLibre Expression 求值 AST\n- Fill / Stroke (虚线/线帽/多级套线) / Mark / SVG Icon\n- TextSymbolizer (光晕 Halo / 沿线弯曲 / 锚点偏移 / 优先级)\n- RasterColorMap (线性插值 / 离散分级 / 波段合成 / 阴影晕渲)"]
    MBSParser <--> StyleIR

    StyleIR --> BackendRender["服务端 tiny-skia + cosmic-text 光栅渲染器\n(WMS / WMTS / OGC API Maps / 图例生成)"]
    StyleIR --> FrontendMap["前端 MapLibre GL JS 矢量实时渲染\n(桌面工作台预览 / OGC API Styles 下发)"]
```

### 6.2 高性能渲染流水线（`gs-render`）
1. **单层纯栅格快路径（`DirectRasterPipeline`）**：当请求为影像/DEM 且仅包含波段选择、拉伸或色带映射时，跳过矢量画布直接读取 COG/GeoTIFF 最优金字塔层，利用 `rayon` 分条带 SIMD 双线性/三次卷积逆投影重采样并直接编码 PNG/JPEG/WebP。
2. **通用矢量与混合管线（`VectorRenderPipeline`）**：
   - **数据库下推**：将目标画布像素分辨率换算为源坐标系容差，对 PostGIS 下推 `ST_SimplifyPreserveTopology` / `ST_ClipByBox2D`，对本地文件走 R-tree 索引过滤；
   - **两阶段绘制（几何层 → 全局注记层）**：先按图层顺序在 `tiny-skia::Pixmap` 绘制面、线、点符号；同时收集所有待绘文本进入全局注记队列，按优先级排序后调用 `cosmic-text` 计算字形包围盒（或沿折线路径分段包围盒），经 `rstar::RTree` 碰撞检测无重叠后再统一渲染文字与光晕（Halo），保证跨图层注记互不遮挡；
   - **混合透明自适应编码（`image/vnd.jpeg-png`）**：扫描输出 `Pixmap` Alpha 通道，全 `255` 不透明瓦片自动调用 `jpeg-encoder` 输出极小体积 JPEG，含半透明边缘瓦片自动走快速 PNG 编码；
   - **像素级精准 `GetFeatureInfo`**：针对点选坐标构造 `5×5` 像素微画布，复用当前比例尺生效的 `StyleIR` 符号尺寸动态外扩查询窗口，对命中的几何与符号包络执行精确相交判定，支持返回 GeoJSON、HTML、GML 及栅格波段值/RAT 属性。

### 6.3 内置二级切片引擎（`gs-tilecache`）
- **Singleflight 请求合并**：同一时刻 50 个并发请求命中同一未缓存瓦片 `(layer, style, gridset, z, x, y, dims_hash)` 时，仅触发 **1 次** `3×3` 元瓦片（`768×768`）渲染，切分为 9 张标准瓦片同时写入 L1 `moka` 内存缓存与 L2 `object_store`（本地文件目录、MBTiles 或 S3/MinIO），其余 49 个请求零重复计算直接共享结果；
- **标准网格集（GridSets）**：内置 `EPSG:3857` (`WebMercatorQuad`)、`EPSG:4326` (`WorldCRS84Quad`)、`CGCS2000` 国家天地图规范网格集，并支持自定义原点与比例尺序列；
- **WFS-T 写后自动精准失效**：订阅 `CatalogEvent::FeaturesMutated { layer_id, affected_bbox }`，自动计算受影响各层级的 `(z, x_min..x_max, y_min..y_max)` 范围并异步清理 L1/L2 过期瓦片。

---

## 7. 全协议路由矩阵与服务规范

服务端统一支持**全局端点**与**两级虚拟服务端点**（由前置 `VirtualServiceMiddleware` 自动提取并注入 `RequestContext.virtual_scope`）：
- 全局：`/geoserver/{ows|wms|wfs|wcs|gwc/service/wmts|ogc/...}`
- 工作区虚拟服务：`/geoserver/{workspace}/{ows|wms|wfs|wcs|gwc/service/wmts|ogc/...}`
- 图层级虚拟服务：`/geoserver/{workspace}/{layer}/{ows|wms|wfs|wcs|ogc/...}`

### 7.1 核心协议实现清单

| 协议大类 | 协议与版本 | 关键操作与核心特性 |
| :--- | :--- | :--- |
| **经典 WMS** | `1.1.1` / `1.3.0` | `GetCapabilities`、`GetMap`（注意 1.3.0 `EPSG:4326` 轴序 `Lat/Lon` 翻转严格合规）、`GetFeatureInfo`、`GetLegendGraphic`；支持 `cql_filter`、`env`、`time`、`elevation`、`tiled=true` |
| **经典 WFS** | `1.1.0` / `2.0.0` | `GetCapabilities`、`DescribeFeatureType`、`GetFeature`（分页、排序、属性选择、BBOX/CQL/FES 2.0 过滤；流式输出 GeoJSON / GML 3.1/3.2 / FlatGeobuf / CSV / Shapefile ZIP）、`GetPropertyValue`、**`Transaction` (WFS-T 原子增删改)** |
| **切片服务** | `WMTS 1.0.0` / `XYZ` / `TMS` / `TileJSON` | KVP 与 RESTful 双风格 WMTS；原生直出 PNG / JPEG / WebP / `jpeg-png` 栅格瓦片与 **Mapbox Vector Tiles (`.pbf`/`.mvt`)** |
| **经典 WCS** | `2.0.1` | `GetCapabilities`、`DescribeCoverage`、`GetCoverage`（支持多维 `SUBSET` 裁剪、`SCALESIZE`/`SCALEFACTOR`、`OUTPUTCRS` 重投影、`INTERPOLATION`、`RANGESUBSET` 波段提取，流式直出 Cloud-Optimized GeoTIFF） |
| **现代 OGC API** | `Features` / `Tiles` / `Maps` / `Styles` / `Coverages` / `Processes` (`1.0+`) | 挂载于 `/geoserver/[{ws}/]ogc/{api}/v1`；原生内建 `/openapi` 文档、`/conformance`、`/collections`、`/queryables`、`/sortables`、CQL2 过滤、JSON-FG 与离线可浏览 HTML 视图；`Processes` 提供异步空间算子任务队列（缓冲区、叠加裁剪、栅格重分类/等值线等） |
| **管理控制面** | `/api/v1/*` (OpenAPI 3.1) | Workspaces / Stores / Layers / LayerGroups / Styles CRUD；零拷贝本地路径挂载；文件分片上传自动嗅探建层；GWC 预切片/清理任务；安全与空间 ACL 管理；系统实时指标与慢请求流；**远端实例差异比对与同步包导入导出接口** |

### 7.2 补充能力（审阅补缺）

| 能力 | 说明 |
| :--- | :--- |
| 影像镶嵌 | 颗粒索引（几何 + 属性 + 时间/高程），可由目录扫描或 STAC 生成；按范围和维度筛选、按规则合成；支持时间序列 |
| 级联远程服务 | 远程 WMS / WMTS / WFS / XYZ 作为数据源发布，出站请求统一经过 SSRF 守卫 |
| 渲染变换 | 热力图、点聚合、等值线、栅格转多边形、风场箭头、抽稀，在样式中声明 |
| WMS 装饰层 | 比例尺、指北针、水印、图例叠加 |
| 维度 | 时间/高程/自定义维度的默认值策略、最近值匹配、区间与列表，在 Capabilities 中正确声明 |
| SQL 视图 | 参数化 SQL 图层；参数必须声明校验正则和默认值，一律使用绑定参数 |
| 内置 TLS | 单二进制直接对外提供 HTTPS |
| 多语言 | 界面中英文；Capabilities 标题/摘要多语言 |
| CITE 支撑 | 内置 CITE 测试数据加载器与严格模式开关 |

### 7.3 确认不做（决策 D-14）

| 不做的协议 | 影响 | 替代 |
| :--- | :--- | :--- |
| CSW 2.0.2 | 依赖 CSW 收割的元数据平台（如 GeoNetwork、INSPIRE 发现服务）无法直接对接 | 图层元数据通过 OGC API 的 collections 元数据与元数据链接提供 |
| WPS 1.0 / 2.0（XML） | 依赖 WPS 的老客户端和 QGIS 处理插件不可用 | OGC API - Processes |
| WCS 1.0 / 1.1 | 只支持 WCS 1.x 的老软件无法取数 | WCS 2.0.1、OGC API - Coverages |

管理接口同样不兼容原版 `/geoserver/rest/*`，现有运维脚本需要改写；迁移指南会给出新旧接口对照表。

---

## 8. 纵深安全、流式空间 ACL 与可观测性架构

### 8.1 双态认证与企业级防线
- **桌面本地引擎（`DesktopLocal`）**：引擎子进程默认只绑定 `127.0.0.1`。只绑定本机**并不安全**——同一台机器上浏览器打开的恶意网页可以通过 CSRF 或 DNS rebinding 访问本地端口。因此：管理接口**始终要求会话令牌**（由桌面壳生成，见 §2.3）；所有端点校验 `Host` 头，管理接口再校验 `Origin`，且禁止 CORS；只有 OGC 只读端点可以免密。用户开启局域网共享（绑定 `0.0.0.0`）时强制启用账号认证，可选 TLS；
- **服务端模式（`ServerHeadless`）**：首次启动自动生成高强度随机管理员初始口令输出至启动日志（彻底杜绝原版著名默认弱口令 `admin/geoserver` 被全网扫描攻陷的风险！）；支持 **JWT Bearer**、**API Key**（Header `X-API-Key` 或受控 URL `authkey` 参数以兼容老 GIS 客户端）、**HTTP Basic** 与 **OIDC / OAuth2（对接 Keycloak / 企业 SSO）**。

### 8.2 对标 GeoFence 的数据流层空间 ACL（`gs-security`）
不依赖外挂服务，直接在内核 `AclEngine` 中编译权限规则并作用于每一次数据读取计划，**一套规则自动穿透 WMS、WFS、WCS、WMTS、MVT 与全部 OGC API**：

```mermaid
flowchart LR
    Req["任意协议请求\n(WMS / WFS / WCS / MVT / OGC API)"] --> Eval["AclEngine.evaluate(ctx, layer, access_mode)"]
    Eval -->|"DENY"| Mode{"CatalogMode 策略"}
    Mode -->|"HIDE"| Hide["返回 404 / 从 Capabilities 隐身"]
    Mode -->|"CHALLENGE"| Chal["返回 401 / 403 提示登录"]
    Eval -->|"ALLOW (附带空间/行列约束)"| Rewrite["查询计划重写器 (Query / Raster Plan Rewriter)"]
    Rewrite --> VecPlan["矢量约束注入:\n1. 原查询 AND 角色行级 CQL2 表达式\n2. 仅投影允许字段白名单\n3. BBOX 收缩 + 几何与 AllowedArea 多边形实时交集裁剪 (i_overlay)"]
    Rewrite --> RasPlan["栅格约束注入:\n1. 读取窗口裁剪至 AllowedArea 外包框\n2. 将 AllowedArea 光栅化为 Alpha/NoData 掩膜"]
```

### 8.3 Web 安全、并发背压与实时剖析
- **SSRF 防护**：级联远程 WMS/WMTS 或外部图标 URL 统一经过 `OutboundUrlGuard` 校验（默认拦截 `127.0.0.0/8`、`169.254.169.254` 云元数据地址与内网私有网段，除非管理员在白名单显式放行）；
- **分级并发限流（替代 `control-flow`）**：通过自定义 Tower Layer 为 `GetMap/Render`、`WFS-Export`、`WCS-Download`、`Tile-Hit` 划分独立有界并发信号量（Semaphore）与单 IP 令牌桶，避免几个大范围 WCS 下载阻塞全站轻量切片请求；
- **SQL 视图防注入**：参数必须声明校验正则和默认值，执行时一律使用绑定参数，不拼接 SQL；
- **日志脱敏**：密码、令牌、API Key（包括为兼容老客户端放在 URL 里的 `authkey`）在访问日志和错误日志中一律打码；可以按 Key 禁用 URL 传参方式；
- **解析限制**：XML 不解析外部实体并限制深度和大小；JSON、CQL2 表达式、上传 zip（防 zip 炸弹与路径穿越）同样设上限；
- **可观测性**：暴露 `/metrics`（Prometheus 标准指标：各协议 QPS、P50/P95/P99 延迟、L1/L2 瓦片命中率、活跃数据源连接数、内存缓存字节数），并通过 `/api/v1/observability/live-stream`（SSE）向桌面/Web 控制台实时推送请求瀑布流与慢查询诊断。

---

## 9. Tauri v2 桌面工作站与共享 Web 控制台设计规范

### 9.1 GIS Studio 一体化界面布局（`ui/`）
摒弃传统表单翻页后台，采用类似 **QGIS + VS Code + Docker Desktop** 融合的现代暗/亮双色响应式工作台布局：

```text
+---------------------------------------------------------------------------------------------------+
| [Logo] GeoServer-RS Studio  [实例切换: [Local] 本地引擎 (子进程 :动态端口) | + 连接远程服务器] [同步发布] |
+----------------------+---------------------------------------------------+------------------------+
| 左侧资源导航树       | 中央交互式地图画布 (MapLibre GL 2D / 2.5D 倾斜)   | 右侧上下文配置/配图舱  |
| [Search] 全局搜索... | [矢量瓦片实时流 | WMS光栅对比卷帘 | 瓦片网格调试框] | [图层设置|可视化配图|  |
| - Workspaces         |                                                   |  Monaco代码|安全ACL]   |
|   - natural_earth    |            (直接拖拽本地 .shp / .gpkg /           |                        |
|     [DB] postgis_main|             .tif / .parquet / .pmtiles            |  - 比例尺显隐滑块      |
|     [LYR] countries  |             到此处即可零拷贝秒级注册并预览)       |  - 填充/描边/色带拾取  |
|     [LYR] dem_cog    |                                                   |  - SLD <-> JSON 互转   |
|   - Layer Groups     |                                                   |  - 一键复制服务 URL    |
|     [GRP] basemap    +---------------------------------------------------+------------------------+
| - Styles             | 底部多标签诊断台：[要素虚拟滚动属性表 (CQL2 实时筛选)] [实时请求耗时瀑布流]  |
| - Security & ACL     | GET /geoserver/wms?request=GetMap... 200 OK | 6.4ms | L1 Cache Hit | 18KB  |
+----------------------+---------------------------------------------------+------------------------+
```

### 9.2 桌面端专属增强与「本地 → 远端一键同步发布」协议
1. **本地零拷贝极速建层**：在 Tauri 桌面窗口拖入本地 `D:\data\orthophoto_cog.tif` 或 `.shp`/`.gpkg` 时，通过 Tauri `onDragDropEvent` 拿到本地物理路径，再携带会话令牌调用引擎子进程的管理接口注册引用（路径须在允许的数据目录白名单内），**0 字节文件复制、1 秒内完成建层并出图**；
2. **系统托盘与多配置档**：支持关闭主窗口最小化至系统托盘持续提供本地地图服务；支持一键切换不同的本地数据目录环境；
3. **本地调优 → 远程服务器一键推送同步（Workspace/Layer Sync）**：
   - 用户在本地工作站导入数据、调好 `StyleIR` 样式、配好图层组与 ACL 规则后，点击顶部 **「同步发布到远程服务器」**；
   - 客户端自动调用远程服务器的 `POST /api/v1/sync/diff` 计算元数据哈希差异树（新增/变更的 Workspace、Style、Store、Layer、ACL）；
   - 对于本地文件型数据源（如 Shapefile/GeoPackage/COG/PMTiles），可选择**分片可续传上传到远程服务器的暂存区**（逐片校验），或映射到远端已有的 PostGIS/S3 存储；
   - 元数据提交时携带本地看到的远端 `base_revision`，远端若已被他人修改则返回冲突，由用户在差异视图中处理；提交在单个远端事务内原子生效，生效后才把暂存文件移入正式位置；
   - 中途失败留下的暂存文件由远端定期回收；连接参数中的机密在提交前用远端密钥重新加密；
   - 内网摆渡场景可把同步内容导出为离线同步包，在远端导入。

---

## 10. 全量功能清单与质量验证

原 v1 的 Phase 1–5 分阶段路线图已删除。全部功能与 TODO（不分阶段、不排优先级）见 [全量清单](./MASTER_BACKLOG.md)，按子系统编号，可直接用于任务跟踪。

### 质量验证体系
1. **属性测试**：对 CQL2 解析器、`StyleIR` 与 SLD/MapLibre 的往返转换（以转换报告为准判定）、WKB、CRS 轴序变换编写 `proptest` 属性测试；
2. **像素快照回归**：建立标准矢量/栅格/中文注记测试集，每次渲染改动自动比对输出 PNG 的 SSIM / 像素误差阈值；
3. **OGC CITE 合规测试**：使用 OGC 官方 TeamEngine 及各测试套件的 Docker 镜像（`wms11`、`wms13`、`wfs11`、`wfs20`、`wmts10`、`wcs20`、`ogcapi-features10`、`ogcapi-tiles10` 等），测试编排脚本自行编写（不复用原版仓库的 GPL 脚本，见 §11.1）；
4. **压测与断连验证**：用 `oha` / `k6` 验证瓦片吞吐、Singleflight 防击穿、客户端断连后取消是否生效，以及长时间运行无内存泄漏；
5. **桌面子进程验证**：引擎崩溃自动重启、连续崩溃熔断、退出界面后附着、父进程被强杀后引擎是否退出。

---

## 11. 许可证、名称与净室实现规范

### 11.1 净室实现（决策 D-11）
GeoServer-RS **按标准从头实现**，不移植、不翻译原版 GeoServer 的代码，因此不受原版 GPL-2.0 约束，项目已采用 **`Apache-2.0 OR MIT`** 双许可证（见根目录 `LICENSE-APACHE`、`LICENSE-MIT` 与清单 `LIC-02`）。为保证这一点站得住，开发过程遵守以下规则：

| 规则 | 说明 |
| :--- | :--- |
| 允许的参考来源 | OGC 标准文本与 XSD、OGC CITE 测试、公开的用户文档、对原版服务的黑盒行为观察（发请求看响应） |
| 禁止 | 阅读或翻译原版源码来编写对应实现；复制原版代码、默认样式、FreeMarker 模板、界面文案、翻译文件、测试数据和构建脚本 |
| 架构层面 | 通用的架构思想（如目录装饰链、请求回调钩子、元切片）属于思想而非代码表达，可以借鉴；但实现必须独立编写。之前的前期架构调研笔记（仅限架构思想层面参考）只作为架构层面的参考，不得作为编码模板 |
| 互操作 | 迁移工具读取原版 `data_dir` 的 XML、SLD 和 keystore，属于对公开数据格式的互操作，按格式规范实现，并在代码中注明依据 |
| 参考登记 | 每个模块记录所依据的标准条款或公开文档 |
| 贡献者承诺 | PR 模板要求贡献者确认未复制原版代码 |
| 示例数据 | 自备，或使用许可明确的开放数据（如 Natural Earth） |

### 11.2 名称（决策 D-12）
产品名称沿用 **GeoServer-RS**。“GeoServer”是 OSGeo 旗下项目的名称，发布前仍需核对 OSGeo 的商标规则（必要时与项目方沟通），并在文档和关于页面写明“与 GeoServer 官方项目无隶属关系，仅在协议和概念上兼容”。

### 11.3 第三方资产
内嵌的 EPSG 数据集、字体（OFL）、图标集、底图数据、MapLibre（BSD）、Monaco（MIT）逐项核对许可证条款；依赖许可证清单自动生成，随二进制和安装包附带 NOTICE 文件。

> 以上不构成法律意见，正式发布前请咨询法务。
