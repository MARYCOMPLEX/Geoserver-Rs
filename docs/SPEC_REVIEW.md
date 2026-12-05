# GeoServer-RS 架构规范审阅意见

> 审阅对象：[geoserver_rust_architecture_spec.md](./ARCHITECTURE.md)
> 配套全量清单：[geoserver_rust_master_backlog.md](./MASTER_BACKLOG.md)（下面每条问题的修正都已写进清单，标注“审阅修正”）

## 决策回执（2026-12-06）

| 待定事项 | 决定 | 落地位置 |
| :--- | :--- | :--- |
| 实现路径（B1） | 按标准从头实现（净室），不移植原版代码，因此不受 GPL 约束 | 规范 §11.1，清单 `LIC-01`、`LIC-12`–`LIC-17` |
| 产品名称（B1） | 沿用 GeoServer-RS；发布前仍需核对 OSGeo 商标规则 | 规范 §11.2，清单 `LIC-03`、`LIC-16` |
| 桌面进程模型（R12） | 引擎作为独立子进程运行，崩溃不影响界面 | 规范 §2.3，清单 `DSK-02`–`DSK-04`、`DSK-23`–`DSK-33`、`SRV-16`、`QA-19` |
| 已裁剪协议（§4） | 确认不做 CSW、XML 版 WPS、WCS 1.x | 规范 §7.3，清单 `LIC-11` |

B2–B7 和第 5 节的修订清单已全部并入规范 v2。项目许可证（`LIC-02`）已最终确定为 **`Apache-2.0 OR MIT`** 双许可证。

---

## 0. 总评

**方向没问题，但文档目前有 7 处必须改的问题、若干被说得过满的技术结论，以及一批相对原版 GeoServer 的功能缺口。**

- **站得住的部分**：双模拓扑（Tauri 桌面 + axum 无头服务）、概念兼容而内核重写、SQLite/PostgreSQL 双后端、显式 `RequestContext` 取代 `ThreadLocal`、在查询计划层做空间 ACL、Singleflight 元切片、`quick-xml` 流式 XML。这些选择都对准了原版的真实痛点。
- **主要问题**：好几处把“目标”写成了“事实”（性能数字、“100% 纯 Rust”、“前后端样式完全一致”）；桌面免密模式有安全漏洞；离线承诺在桌面端还不成立；目录引擎的写路径在大规模下会退化。
- **规模提醒**（不是要分阶段，只是如实说明）：原版有约 5,300 个主代码 Java 文件，积累了 20 多年。规范里定的范围（WMS/WFS-T/WCS/WMTS + 6 个 OGC API + 双核样式 + 渲染 + 切片 + 空间 ACL + 集群 + 桌面 + 迁移）相当于多人数年的工作量。全量清单在 §2 用它当作推导依据。

---

## 1. 必须修正的问题

### B1. 许可证与商标（法律风险，最优先）
- 原版 GeoServer 是 **GPL-2.0**。如果把 Java 代码**逐段翻译/移植**成 Rust，产物很可能被认定为衍生作品，必须用与 GPL 兼容的许可证发布。如果是**照着 OGC 标准做净室实现**（只参考规范和公开行为，不读、不翻译源码），则不受这个约束。规范没写选哪条路，必须先定。
- “GeoServer”是 OSGeo 项目的名称。用 **“GeoServer-RS”** 这类名字前，要看 OSGeo 的商标规则，或者换一个独立的名字（兼容性可以用“GeoServer-compatible”这类说法描述）。
- 内嵌资产的许可证需要逐项核对：EPSG Dataset 使用条款、Noto/思源字体（OFL）、Maki/GeoSilk 图标、Natural Earth 底图（公有领域）、MapLibre（BSD）、Monaco（MIT）。
- *以上不是法律意见，正式发布前请咨询法务。*

### B2. “100% 纯 Rust、零 C 依赖”这个说法不成立
| 依赖 | 实际情况 |
| :--- | :--- |
| `sqlx` SQLite | 通过 `libsqlite3-sys` 编译内置的 **C 版 SQLite**（静态链接） |
| TLS（`rustls`） | 默认的 `aws-lc-rs` 需要 C/CMake 工具链；改用 `ring` 也含 C/汇编 |
| 有损 WebP 编码 | `image` 只有纯 Rust 的**无损** WebP；有损编码要用 libwebp（C） |
| ZSTD / LERC 压缩的 COG | `zstd` 是 C 库（`ruzstd` 纯 Rust 但只能解码）；LERC 没有纯 Rust 实现 |

**建议改成**：“运行时**没有外部动态库依赖**，所有原生代码静态链接进单个二进制；默认不依赖 GDAL/PROJ/GEOS。”这个目标真实可达，部署体验也一样。

另外有一个**链接冲突**：`libsqlite3-sys` 声明了 `links = "sqlite3"`，整个依赖图里只能有一个版本。如果 `sqlx` 和 `rusqlite`（或某些 Tauri 插件）同时出现且版本不一致，会编译失败。要在 workspace 层统一锁定，并在 CI 里检查。

### B3. 桌面“本地免密”有安全漏洞
只绑定 `127.0.0.1` 拦不住**同一台机器上的浏览器**：
- 用户访问的任意恶意网页都可以向 `http://127.0.0.1:18080/api/v1/...` 发起请求（CSRF）；
- 通过 **DNS rebinding** 还能绕过同源限制，读到响应内容；
- 本机其他进程也能直接调用管理接口。

而管理接口能注册任意本地路径、读取文件、改配置，等于开了一个本地文件读取后门。**必须改为**：
1. 管理 API 永远要求令牌。桌面端启动时生成随机会话令牌，经 Tauri IPC 交给前端，不写进 URL；
2. 校验 `Host` 和 `Origin` 请求头（只接受 `127.0.0.1:端口`、`localhost:端口` 和 Tauri 自定义协议的来源）；
3. 管理接口禁止 CORS；
4. OGC 只读端点可以免密，但也要校验 `Host`，防止 rebinding。

### B4. 桌面端的“100% 离线”还没做到
- **Windows WebView2**：Tauri 默认的 `downloadBootstrapper` 安装时**需要联网**。离线环境必须用 `offlineInstaller`（安装包约增大 127 MB）或 `fixedRuntime`（约增大 180 MB，而且安全补丁要自己更新）。Win10 LTSC 和内网机器常常没有预装 WebView2。
- **Linux 桌面**：依赖系统的 WebKitGTK 4.1。离线发行版要么打 AppImage（自带依赖），要么写明 deb/rpm 的依赖。
- **MapLibre 的文字和图标**：MapLibre 需要服务端提供 `glyphs`（SDF 字形 PBF 分段文件）和 `sprite`。规范只提到服务端渲染用的字体，**没提 MapLibre 的字形服务**。中文字形全量生成 PBF 有几十 MB。建议用 `localIdeographFontFamily` 让中日韩文字走本地系统字体，拉丁字形则内置 PBF。
- **没有 GPU 的虚拟机/远程桌面**：WebView 会退回软件 WebGL，MapLibre 会非常卡。需要提供“服务端栅格预览”作为兜底。
- **桌面自动更新**：Tauri updater 默认需要更新服务器。离线环境需要支持导入签名过的离线更新包。

### B5. `StyleIR` 的“双向兼容”和“前后端一致”说过头了
- SLD 和 MapLibre Style 的语义模型不同：SLD 有嵌套规则、比例尺分母、多个 FeatureTypeStyle、GraphicFill、栅格 ColorMap 和大量厂商扩展参数；MapLibre 按 zoom 插值、做数据驱动表达式、一个图层对应一个 source-layer，而且是在**客户端对矢量瓦片**渲染。**双向转换必然有损**。
- 前端 MapLibre（WebGL + SDF 字形 + 它自己的标注算法）和后端 tiny-skia 不可能**像素级一致**，标注位置也一定不同。
- 规范漏了 **zoom 与比例尺分母的换算**（0.28 mm 标准像素、256/512 瓦片尺寸偏移、纬度相关性）。

**建议改成**：`StyleIR` 是唯一的事实来源；导入/导出时生成“**转换报告**”，逐条列出丢失或近似处理的语义；配图界面的权威预览用**服务端渲染**，MapLibre 矢量预览标为“近似预览”。

### B6. 目录引擎的写路径在大规模下会退化
- 规范写的是每次写入都 Clone 整个 `CatalogSnapshot`（多个 `HashMap`），单次写入是 O(n)。用 REST 批量导入 1 万个图层就变成 O(n²)，而且每次都有大量内存分配。
  **修正**：改用持久化（结构共享）数据结构（`imbl::HashMap`/`OrdMap`），单次写入 O(log n)；同时提供**批量事务 API**，一次提交只切换一次快照。
- PostgreSQL `NOTIFY`：载荷**上限 8000 字节**；监听连接断开期间的通知会**直接丢失**；不保证与业务数据的读取时序。
  **修正**：通知里只放 `revision`；节点按 `catalog_changelog` 从本地 revision 往后增量追赶；断线重连后强制追赶；加周期性 revision 对账作为兜底。

### B7. “客户端断连即时止损”的实现方式写错了
axum/hyper 没有现成的“断连信号”。客户端断开时，hyper 会**丢弃**响应 future，所以异步 I/O（SQL、对象存储）会自然中止；但**已经交给 rayon 的 CPU 渲染任务不会停**。
**修正**：用一个 `DropGuard` 在 future 被丢弃时触发 `CancellationToken`；渲染循环在每个图层、每批要素和每个栅格条带之间主动检查令牌；流式响应在写入失败时立即中止。

---

## 2. 技术风险（需要在设计里明确对策）

| 编号 | 风险 | 对策 |
| :--- | :--- | :--- |
| R1 | **`proj4rs` 的能力边界**：只接受 PROJ 字符串，**不解析 WKT、没有 EPSG 库**；只做 2D，**不支持垂直基准**；以 WGS84 为中转；支持 NTv2 网格。北京54/西安80 的七参数通常不公开，需要用户提供 | 自建 EPSG 注册表（代码 → PROJ 字符串 + 轴序 + 适用范围）；WKT1/WKT2 → PROJ 转换器；用户自定义七参数或 NTv2；明确声明不支持垂直变换；与 PROJ 做批量精度对比测试 |
| R2 | **纯 Rust TIFF/COG 解码覆盖不全**：JPEG-YCbCr、LERC、ZSTD、WebP、稀疏瓦片、内部掩膜、GeoKeys/GDAL_NODATA/GDAL_METADATA 的覆盖情况参差 | 建立 COG 一致性样本库（GDAL 生成的各种压缩/预测器/位深组合）；遇到不支持的格式给出明确报错，并提示开启 `gdal-ext` |
| R3 | **沿线文字**：`cosmic-text` 负责塑形和断行，**不负责沿路径排字** | 基于字形游程 + `ttf-parser`/`swash` 取字形轮廓，自己实现沿线放置（逐字旋转、最大弯折角、上下颠倒翻转） |
| R4 | **WFS 1.1/2.0 的体量**：DescribeFeatureType 要动态生成 XSD；GML 3.1/3.2 编码；FES 2.0 解析；轴序；CITE 依赖专门的测试数据集 | WFS 单独设一组工作项；内置 CITE 测试数据加载器 |
| R5 | **WFS-T 写入能力取决于数据源**：Shapefile/GeoParquet/COG 写入意义不大或不可行 | 只给 PostGIS/GeoPackage（以及可选的 SQL Server/MySQL）开事务能力，在 Capabilities 里如实声明 |
| R6 | **GetFeatureInfo 的 FreeMarker 模板**：Rust 没有 FTL 引擎 | 改用 `minijinja`；迁移工具对常见 FTL 写法做尽力转换，转换不了的列进报告 |
| R7 | **迁移工具的限制**：数据源密码由原版 keystore + 主密码加密；用户密码有 digest1/pbe/crypt 多种格式；SLD 厂商扩展参数、GWC 配置、ImageMosaic 索引 | 迁移时要求输入原主密码；保留原哈希格式作为“旧哈希”，用户首次登录时重新哈希；输出迁移报告 |
| R8 | **连接池爆炸**：几千个 PostGIS Store 各建一个池，会耗尽数据库连接 | 按连接串归一化后共享连接池；设全局连接上限和空闲回收；懒加载 |
| R9 | **GDAL 线程安全**：同一个 Dataset 不能跨线程使用 | 每线程一个 Dataset 池，或按 Store 串行化访问；放在独立的阻塞线程池 |
| R10 | **SQLite 放在网络盘**（SMB/NFS）上 WAL 会损坏 | 启动时检测并拒绝或警告；集群一律使用 PostgreSQL |
| R11 | **性能数字没有依据**（“< 40 MB”“< 150 ms”“流量降 60–80%”） | 标为“目标值”，写清楚由基准测试套件验证 |
| R12 | **桌面进程模型**：引擎内嵌在 Tauri 进程里，渲染 panic 或原生库崩溃会把整个 UI 带崩 | 渲染任务做 `catch_unwind` 隔离；`gdal-ext` 建议放在 sidecar 子进程（可选“引擎独立进程”模式） |
| R13 | **前端双运行环境**：服务端模式下的浏览器没有 Tauri IPC | 前端抽一层平台适配（`PlatformAdapter`：拖拽、文件对话框、密钥存储、托盘），浏览器端用降级实现 |
| R14 | **API Key 放在 URL 里**（为兼容 `authkey`）会泄露到日志和代理 | 日志统一脱敏；可以按 Key 禁用 URL 方式传递 |
| R15 | **同步发布的原子性**：大文件先上传、元数据后提交，中途失败会留下孤儿文件；远端可能已被别人修改 | 分片可续传上传到暂存区并校验；元数据提交带 `base_revision` 做乐观并发冲突检测；暂存区垃圾回收 |
| R16 | **SQL 视图参数注入**：`viewparams` 是 SQL 注入高危面 | 参数必须声明正则校验和默认值；一律使用绑定参数，不允许拼接 SQL |

---

## 3. 相对原版 GeoServer 的功能缺口（规范没写到，但用户会用到）

- **影像镶嵌（ImageMosaic 对应能力）**：颗粒索引、时间序列镶嵌、COG 目录或 STAC 驱动的镶嵌。这是遥感用户的核心功能，规范里完全没有。
- **级联远程服务**：Catalog 模型里有 WMS/WMTS Store，但数据源清单里没有实现；级联 WFS 也没提。
- **渲染变换**：热力图、点聚合、等值线、矢量场箭头（原版在 SLD 里调用 WPS 算子）。
- **WMS 装饰层**：比例尺、指北针、水印、图例叠加。
- **时间/高程维度**的完整语义：默认值策略、最近值匹配、区间与列表、在 Capabilities 中的呈现方式。
- **SQL 视图**（参数化 SQL 图层）及其参数校验。
- **元数据**：图层元数据链接、ISO 19115 / INSPIRE 字段。
- **国际化**：中英文界面；Capabilities 标题/摘要的多语言（原版支持 `InternationalString`）。
- **备份/恢复**、审计日志、磁盘配额、预切片任务管理。
- **KML 输出、MapML**（原版的扩展；如果不做，要写明不做）。
- **CITE 测试数据集**和服务端的 CITE 模式配置。
- **原生 HTTPS**：单二进制直接部署时，很多内网环境没有前置代理，需要内置 TLS（`rustls`）。

---

## 4. 已定决策的后果（保留决策，但要写进文档）

| 已裁剪的内容 | 影响 |
| :--- | :--- |
| CSW 2.0.2 | 无法接入依赖 CSW 收割的 SDI/元数据平台（如 GeoNetwork 收割、INSPIRE 发现服务）。可以用 OGC API Records 部分替代，但不在当前范围内 |
| WPS 1.0/2.0（XML） | 依赖 WPS 的老客户端和 QGIS 处理插件不可用；OGC API Processes 的客户端生态还在成长期 |
| WCS 1.0/1.1 | 部分老桌面软件和遗留系统只支持 WCS 1.x |
| 不做 1:1 REST 契约兼容 | 现有的 `/geoserver/rest/*` 运维脚本（Ansible/Terraform provider 等）需要改写 |

---

## 5. 规范逐节修订清单

| 章节 | 修订内容 |
| :--- | :--- |
| §1.1 第 3 行 | “100% 纯 Rust 零 C/C++ 动态库” → “无外部动态库，原生代码静态链接，默认不依赖 GDAL/PROJ/GEOS”（B2） |
| §1.2 | 性能数字改标为“目标值”（R11） |
| §2.1 | 补充 Host/Origin 校验和管理令牌；本地免密只适用于 OGC 只读端点（B3） |
| §2.2 | 补充 WebView2 离线模式、Linux 依赖、MapLibre glyphs/sprite、离线更新包、无 GPU 兜底（B4） |
| §3.3 | 补充 `imbl`、`proj4wkt`、`minijinja`、`rustls`+`ring`；注明 `libsqlite3-sys` 版本统一（B2、B6、R1、R6） |
| §4.1 | 重写取消机制（B7） |
| §4.2 | 改用持久化结构 + 批量事务；NOTIFY 只传 revision 并支持追赶（B6） |
| §6.1 | 双向转换改为“有损 + 转换报告”；权威预览用服务端渲染；补 zoom↔比例尺换算（B5） |
| §7 | 补镶嵌、级联、渲染变换、装饰层、维度、SQL 视图（§3） |
| §8 | 补 API Key 脱敏、SQL 视图参数校验、内置 TLS（R14、R16） |
| §9.2 | 同步协议补暂存区、续传、`base_revision` 冲突检测、孤儿文件回收（R15） |
| §10 | 删除 Phase 1–5，改为引用全量功能清单 |
| 新增 §11 | 许可证、商标与第三方资产合规（B1） |
