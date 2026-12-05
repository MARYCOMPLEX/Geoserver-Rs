# GeoServer-RS 全量功能点与 TODO 清单

> 范围依据：[架构规范](./ARCHITECTURE.md) 中的全部已定决策，加上 [审阅意见](./SPEC_REVIEW.md) 中的修正和补缺。
> 说明：**不分阶段、不排优先级**，按子系统列出全部条目。条目编号固定，方便以后跟踪引用。
> 标记：〔审阅修正〕= 根据审阅意见新增或修改的条目；（可选）= 以 Cargo feature 或配置开关提供，不默认启用。

**合计：61 个子系统，862 个条目**（基线决策已完成 4 条；〔审阅修正〕79 条；（可选）21 条）

| # | 子系统 | 编号前缀 | 条目数 | 已完成 |
| :-- | :-- | :-- | --: | --: |
| 1 | 法务与项目治理 | `LIC` | 18 | 4 |
| 2 | 工程仓库与构建 | `REPO` | 24 | 0 |
| 3 | 内核 | `KRN` | 23 | 0 |
| 4 | 配置与运行模式 | `CFG` | 16 | 0 |
| 5 | 坐标参考系 | `CRS` | 21 | 0 |
| 6 | 过滤与表达式 | `EXP` | 21 | 0 |
| 7 | 几何与空间算子 | `GEO` | 16 | 0 |
| 8 | 目录领域模型 | `CAT` | 30 | 0 |
| 9 | 持久化 | `PER` | 17 | 0 |
| 10 | 集群 | `CLU` | 12 | 0 |
| 11 | 资源池 | `POOL` | 13 | 0 |
| 12 | 数据源抽象 | `SAPI` | 14 | 0 |
| 13 | 矢量数据源 | `VEC` | 32 | 0 |
| 14 | 栅格数据源 | `RAS` | 16 | 0 |
| 15 | 镶嵌与多维 | `MOS` | 11 | 0 |
| 16 | 级联远程服务 | `CAS` | 8 | 0 |
| 17 | GDAL 扩展 | `GDAL` | 8 | 0 |
| 18 | 统一样式模型 | `STY` | 15 | 0 |
| 19 | SLD | `SLD` | 12 | 0 |
| 20 | MapLibre 样式 | `MBS` | 8 | 0 |
| 21 | 渲染引擎 | `RND` | 19 | 0 |
| 22 | 标注 | `LBL` | 13 | 0 |
| 23 | 栅格渲染 | `RRND` | 12 | 0 |
| 24 | 输出编码 | `ENC` | 20 | 0 |
| 25 | 渲染变换 | `RTX` | 8 | 0 |
| 26 | 图例与装饰 | `LEG` | 8 | 0 |
| 27 | 切片缓存 | `TILE` | 19 | 0 |
| 28 | OWS 公共层 | `OWS` | 15 | 0 |
| 29 | WMS | `WMS` | 19 | 0 |
| 30 | WFS | `WFS` | 14 | 0 |
| 31 | WFS-T 事务 | `WFST` | 10 | 0 |
| 32 | WMTS / XYZ / TMS | `WMTS` | 11 | 0 |
| 33 | WCS 2.0.1 | `WCS` | 13 | 0 |
| 34 | OGC API 公共层 | `OAC` | 13 | 0 |
| 35 | OGC API Features | `OAF` | 7 | 0 |
| 36 | OGC API Tiles | `OAT` | 6 | 0 |
| 37 | OGC API Maps | `OAM` | 3 | 0 |
| 38 | OGC API Styles | `OAS` | 4 | 0 |
| 39 | OGC API Coverages | `OACV` | 3 | 0 |
| 40 | OGC API Processes | `OAP` | 8 | 0 |
| 41 | 扩展点机制 | `EXT` | 5 | 0 |
| 42 | 管理 REST API | `API` | 25 | 0 |
| 43 | 导入与上传 | `IMP` | 11 | 0 |
| 44 | 本地到远程同步 | `SYNC` | 14 | 0 |
| 45 | 原版 GeoServer 迁移 | `MIG` | 16 | 0 |
| 46 | 认证 | `AUTH` | 16 | 0 |
| 47 | 授权与空间 ACL | `ACL` | 15 | 0 |
| 48 | Web 安全加固 | `SEC` | 15 | 0 |
| 49 | 限流与资源治理 | `QOS` | 9 | 0 |
| 50 | 可观测性 | `OBS` | 11 | 0 |
| 51 | 审计 | `AUD` | 5 | 0 |
| 52 | 前端基础 | `UI` | 18 | 0 |
| 53 | 前端功能页面 | `UIX` | 32 | 0 |
| 54 | 桌面端 | `DSK` | 33 | 0 |
| 55 | 服务端 CLI 与部署 | `SRV` | 16 | 0 |
| 56 | 离线资产 | `OFF` | 12 | 0 |
| 57 | 打包分发 | `PKG` | 7 | 0 |
| 58 | 国际化 | `I18N` | 5 | 0 |
| 59 | 文档 | `DOC` | 11 | 0 |
| 60 | 测试与质量 | `QA` | 19 | 0 |
| 61 | 性能基准 | `PERF` | 7 | 0 |

---

## 1. 法务与项目治理 `LIC`
- [x] `LIC-01` 实现路径已定：按标准从头实现（净室），不移植、不翻译原版代码（决策 D-11）〔审阅修正〕
- [x] `LIC-02` 选定项目许可证：双许可 `Apache-2.0 OR MIT`（净室实现不受 GPL 约束）〔审阅修正〕
- [x] `LIC-03` 产品名称已定：GeoServer-RS（决策 D-12）〔审阅修正〕
- [ ] `LIC-04` Rust 依赖许可证清单自动生成（cargo-about），并用 cargo-deny 设许可证白名单
- [ ] `LIC-05` 前端依赖许可证清单自动生成
- [ ] `LIC-06` 内嵌资产许可证核对：EPSG 数据集、CJK/拉丁字体、图标集、底图数据〔审阅修正〕
- [ ] `LIC-07` 二进制与安装包附带 NOTICE / THIRD-PARTY 文件
- [ ] `LIC-08` 贡献规范（CONTRIBUTING、DCO 或 CLA）
- [ ] `LIC-09` 漏洞披露策略（SECURITY.md）与安全公告流程
- [ ] `LIC-10` 行为准则（CODE_OF_CONDUCT）
- [x] `LIC-11` 已确认不做 CSW、XML 版 WPS、WCS 1.x（决策 D-14）；影响说明写入规范 §7.3〔审阅修正〕
- [ ] `LIC-12` 编写净室开发规范：只依据 OGC 标准、公开文档和黑盒行为实现，禁止阅读、翻译或复制原版源码
- [ ] `LIC-13` 每个模块登记所依据的标准条款或公开文档
- [ ] `LIC-14` 不复制原版的默认样式、模板、界面文案、翻译文件、测试数据和构建脚本；示例数据自备或使用许可明确的开放数据
- [ ] `LIC-15` PR 模板加入贡献者净室承诺勾选项
- [ ] `LIC-16` 核对 OSGeo 商标规则（必要时与项目方沟通），文档与关于页写明“与 GeoServer 官方项目无隶属关系”
- [ ] `LIC-17` 迁移工具对原版 data_dir / keystore 的读取按公开格式实现，并在代码中注明依据
- [ ] `LIC-18` 迁移指南中给出新旧管理接口对照表（不兼容原版 `/geoserver/rest/*`）

## 2. 工程仓库与构建 `REPO`
- [ ] `REPO-01` Cargo workspace 根配置，在 `[workspace.dependencies]` 统一依赖版本
- [ ] `REPO-02` `rust-toolchain.toml` 锁定工具链版本和组件
- [ ] `REPO-03` workspace 级 lints（默认禁止 `unsafe_code`，按需逐 crate 放开；clippy 规则集）
- [ ] `REPO-04` `rustfmt.toml` 统一格式
- [ ] `REPO-05` cargo-deny：许可证、安全公告、重复依赖、禁用来源检查
- [ ] `REPO-06` `libsqlite3-sys` 全图单版本锁定，CI 检查 `links` 冲突〔审阅修正〕
- [ ] `REPO-07` Cargo feature 矩阵：`gdal-ext`、`postgres`、`s3`、`azure`、`gcs`、`tls`、`desktop`、`webp-lossy`、`oidc`、`ldap`
- [ ] `REPO-08` release profile：LTO、`codegen-units=1`、strip；panic 策略保持 `unwind`（catch_unwind 隔离需要）〔审阅修正〕
- [ ] `REPO-09` 全局分配器选型（mimalloc / jemalloc / 系统默认）并做基准
- [ ] `REPO-10` pnpm workspace 管理 `ui/`
- [ ] `REPO-11` `build.rs` 检测并嵌入 `ui/dist`，缺失时给出明确报错
- [ ] `REPO-12` 交叉编译目标：`x86_64`/`aarch64` 的 `windows-msvc`、`linux-gnu`、`linux-musl`
- [ ] `REPO-13` musl 静态构建验证（含 SQLite、TLS）
- [ ] `REPO-14` macOS 桌面目标（`x86_64` + `aarch64` 通用包）
- [ ] `REPO-15` 由 OpenAPI 生成前端 TypeScript 类型和客户端
- [ ] `REPO-16` 约定式提交规范与 CHANGELOG 自动生成
- [ ] `REPO-17` 版本信息注入（`--version` 输出 git sha、启用的 features、构建时间）
- [ ] `REPO-18` pre-commit 钩子（fmt、clippy、前端 lint）
- [ ] `REPO-19` CI：fmt/clippy/test/deny 的 Windows/Linux/macOS 矩阵
- [ ] `REPO-20` CI 编译缓存（rust-cache / sccache）
- [ ] `REPO-21` 依赖自动更新机器人
- [ ] `REPO-22` 可复现构建检查
- [ ] `REPO-23` SBOM 生成（CycloneDX）
- [ ] `REPO-24` 文档写明“无外部动态库、原生代码静态链接”，删除“零 C 依赖”说法〔审阅修正〕

## 3. 内核 `KRN`
- [ ] `KRN-01` `RequestContext` 结构定义与构造中间件
- [ ] `KRN-02` `RuntimeMode`（DesktopLocal / ServerHeadless）
- [ ] `KRN-03` `VirtualServiceScope`（全局 / 工作区 / 图层）
- [ ] `KRN-04` `SecurityPrincipal`（主体、角色、属性、认证方式）
- [ ] `KRN-05` `CancellationToken` + `DropGuard`：future 被丢弃时自动取消〔审阅修正〕
- [ ] `KRN-06` 统一错误类型、错误码体系，以及到 HTTP / OGC 异常 / problem+json 的映射
- [ ] `KRN-07` 强类型 ID（UUID v7 newtype）
- [ ] `KRN-08` 名称校验规则（工作区/图层/样式合法字符、长度、保留字）
- [ ] `KRN-09` 事件总线与事件类型定义
- [ ] `KRN-10` ISO 8601 时间、区间、周期解析工具
- [ ] `KRN-11` 计算线程池封装（rayon）：提交、结果回传、取消检查点
- [ ] `KRN-12` 阻塞线程池封装（文件 I/O、GDAL）
- [ ] `KRN-13` `catch_unwind` panic 隔离封装与 panic 计数指标〔审阅修正〕
- [ ] `KRN-14` 主密钥加载（环境变量 / 文件 / OS 钥匙串）与 AES-256-GCM 封装
- [ ] `KRN-15` 主密钥轮换与全量重新加密
- [ ] `KRN-16` `Secret<T>` 类型（Debug/Display 脱敏、zeroize）
- [ ] `KRN-17` 全局内存预算器（渲染、导出、处理任务按字节申请）
- [ ] `KRN-18` 临时文件管理（自动清理、目录配额）
- [ ] `KRN-19` 后台任务框架（注册、进度、取消、持久化状态、日志）
- [ ] `KRN-20` 定时任务调度器
- [ ] `KRN-21` 优雅停机协调器（停止接收新请求、等待在途请求、超时强制退出）
- [ ] `KRN-22` 健康状态聚合（liveness / readiness）
- [ ] `KRN-23` 模块与功能状态注册表（对应原版 ModuleStatus）

## 4. 配置与运行模式 `CFG`
- [ ] `CFG-01` `geoserver.toml` 配置模型与 JSON Schema
- [ ] `CFG-02` 配置优先级：命令行 > 环境变量 > 配置文件 > 默认值
- [ ] `CFG-03` `${VAR:-default}` 环境变量占位符解析
- [ ] `CFG-04` 数据目录布局（db、resources、cache、logs、tmp、fonts、user_projections、staging）
- [ ] `CFG-05` 首次启动初始化（建库、可选示例工作区、生成管理员随机口令）
- [ ] `CFG-06` 桌面模式默认配置与服务端模式默认配置
- [ ] `CFG-07` `proxy_base_url` 配置，以及按 `Forwarded`/`X-Forwarded-*` 动态推导
- [ ] `CFG-08` 可信代理列表（只信任列表内代理的转发头）
- [ ] `CFG-09` 部分配置热重载（日志级别、限流参数、CORS）
- [ ] `CFG-10` 全局设置：联系信息、字符集、坐标小数位、详细异常开关
- [ ] `CFG-11` 网络绑定：多地址、IPv6、Linux Unix socket
- [ ] `CFG-12` 内置 TLS：证书加载、文件变更自动重载〔审阅修正〕
- [ ] `CFG-13` 桌面局域网共享时生成自签名证书（可选）
- [ ] `CFG-14` HTTP/2 支持
- [ ] `CFG-15` 请求体大小、头大小、读写超时配置
- [ ] `CFG-16` `config validate` 配置校验命令

## 5. 坐标参考系 `CRS`
- [ ] `CRS-01` EPSG 注册表生成工具：从 EPSG 数据集导出 代码→PROJ 串、名称、轴序、单位、适用范围〔审阅修正〕
- [ ] `CRS-02` 注册表压缩嵌入与按需解压
- [ ] `CRS-03` CRS 标识解析：`EPSG:x`、`urn:ogc:def:crs:EPSG::x`、`http://www.opengis.net/def/crs/EPSG/0/x`、`CRS:84`、OGC CRS84
- [ ] `CRS-04` 轴序规则表：EPSG 权威轴序 vs 东北序，按 WMS 1.3 / WFS 1.1 / WFS 2.0 / WCS 2.0 / OGC API 分别处理
- [ ] `CRS-05` WKT1 解析（含 ESRI `.prj` 方言）
- [ ] `CRS-06` WKT2 解析
- [ ] `CRS-07` WKT → PROJ 串转换器〔审阅修正〕
- [ ] `CRS-08` CRS → WKT1 / WKT2 输出（`.prj` 写出、GML、Capabilities）
- [ ] `CRS-09` 坐标变换器缓存（源/目标 CRS 对）
- [ ] `CRS-10` 包络线变换（边缘加密采样、跨反子午线、极区）
- [ ] `CRS-11` 中国坐标系：CGCS2000 全系 3°/6° 带、北京54、西安80
- [ ] `CRS-12` 用户提供七参数/三参数的配置入口〔审阅修正〕
- [ ] `CRS-13` 用户自定义 CRS（user_projections）
- [ ] `CRS-14` NTv2 网格文件加载与使用
- [ ] `CRS-15` 投影有效范围检查与越界处理
- [ ] `CRS-16` 单位换算与比例尺分母计算
- [ ] `CRS-17` 输出坐标小数位控制
- [ ] `CRS-18` 遇到垂直基准/3D 变换请求时明确报错（不静默忽略）〔审阅修正〕
- [ ] `CRS-19` CRS 搜索 API（按代码、名称、范围）
- [ ] `CRS-20` 反子午线（日期变更线）处理
- [ ] `CRS-21` 与 PROJ 批量点精度对比回归测试〔审阅修正〕

## 6. 过滤与表达式 `EXP`
- [ ] `EXP-01` 统一过滤/表达式 AST
- [ ] `EXP-02` CQL（GeoServer 方言）解析
- [ ] `EXP-03` ECQL 解析
- [ ] `EXP-04` CQL2-Text 解析
- [ ] `EXP-05` CQL2-JSON 解析
- [ ] `EXP-06` OGC Filter 1.0 XML 解析
- [ ] `EXP-07` OGC Filter 1.1 / FES 2.0 XML 解析
- [ ] `EXP-08` 空间谓词：BBOX、INTERSECTS、CONTAINS、WITHIN、DISJOINT、TOUCHES、OVERLAPS、CROSSES、EQUALS、DWITHIN、BEYOND
- [ ] `EXP-09` 时间谓词（CQL2 时间算子全集）
- [ ] `EXP-10` 比较、LIKE（大小写、通配符、转义）、BETWEEN、IN、IS NULL
- [ ] `EXP-11` 数组谓词（A_EQUALS、A_CONTAINS、A_CONTAINEDBY、A_OVERLAPS）
- [ ] `EXP-12` 算术运算与函数调用
- [ ] `EXP-13` 函数注册表（字符串、数学、几何、日期、条件、`env()`）
- [ ] `EXP-14` AST 内存求值器
- [ ] `EXP-15` AST → SQL 编译（PostGIS / SQLite / GeoPackage 方言），一律参数绑定
- [ ] `EXP-16` 常量折叠与 AST 简化
- [ ] `EXP-17` AST 序列化为 CQL2-Text / CQL2-JSON / FES XML
- [ ] `EXP-18` 属性名校验与到实际列名的映射（含属性覆盖重命名）
- [ ] `EXP-19` 下推拆分：数据源能处理的部分下推，其余在内存求值
- [ ] `EXP-20` 复杂度上限（深度、节点数），防止 DoS
- [ ] `EXP-21` 解析往返属性测试

## 7. 几何与空间算子 `GEO`
- [ ] `GEO-01` 统一几何模型与 Z/M 维度保留策略
- [ ] `GEO-02` WKB / EWKB / TWKB 读写
- [ ] `GEO-03` WKT 读写
- [ ] `GEO-04` GeoJSON 几何读写
- [ ] `GEO-05` GML 2 / 3.1 / 3.2 几何读写
- [ ] `GEO-06` 几何有效性检测与修复
- [ ] `GEO-07` 按屏幕容差简化（保拓扑）
- [ ] `GEO-08` 按画布/瓦片裁剪（点、线、面）
- [ ] `GEO-09` 布尔运算（交、并、差）
- [ ] `GEO-10` 缓冲区
- [ ] `GEO-11` 标注锚点（质心、内点、最难达点）
- [ ] `GEO-12` 面积与长度（平面、椭球）
- [ ] `GEO-13` 坐标批量变换
- [ ] `GEO-14` R-tree 空间索引封装
- [ ] `GEO-15` 曲线几何线性化
- [ ] `GEO-16` 超大几何分块处理，防止内存爆炸

## 8. 目录领域模型 `CAT`
- [ ] `CAT-01` Workspace / Namespace 模型（一一绑定、URI）
- [ ] `CAT-02` Store 及子类型（矢量、栅格、预切片、远程 WMS、远程 WMTS、远程 WFS、镶嵌）
- [ ] `CAT-03` Resource 子类型：FeatureType、Coverage、TileResource、WMSLayer、WMTSLayer
- [ ] `CAT-04` Layer 模型（enabled、advertised、queryable、opaque，默认/备选样式）
- [ ] `CAT-05` LayerGroup 各模式（SINGLE、OPAQUE、NAMED、CONTAINER、EO）
- [ ] `CAT-06` 图层组嵌套与循环检测
- [ ] `CAT-07` Style 模型（全局/工作区，源格式、原文、编译后 IR）
- [ ] `CAT-08` 属性覆盖（重命名、隐藏、类型、别名）
- [ ] `CAT-09` 投影策略（强制声明 / 重投影到声明 / 保持原生）
- [ ] `CAT-10` 边界自动计算（原生 + WGS84）与手工覆盖
- [ ] `CAT-11` 维度配置（时间、高程、自定义；默认值策略、呈现方式）
- [ ] `CAT-12` 关键词、元数据链接、数据链接、归属与版权
- [ ] `CAT-13` 多语言标题与摘要
- [ ] `CAT-14` 图层标识符与权威 URL
- [ ] `CAT-15` 服务配置模型（WMS/WFS/WCS/WMTS/OGC API，全局与工作区覆盖）
- [ ] `CAT-16` 默认工作区语义
- [ ] `CAT-17` 隔离工作区（只能通过虚拟服务访问）
- [ ] `CAT-18` 名称唯一性与限定名解析（`ws:layer`、虚拟服务局部名）
- [ ] `CAT-19` 校验器（必填项、引用存在、命名冲突）
- [ ] `CAT-20` 级联删除与删除影响报告
- [ ] `CAT-21` 重命名级联（图层组、ACL、切片缓存、样式引用）
- [ ] `CAT-22` 克隆（工作区、图层、样式）
- [ ] `CAT-23` `CatalogSnapshot` 改用持久化结构（`imbl`），单次写入 O(log n)〔审阅修正〕
- [ ] `CAT-24` 反向引用索引（按 store、workspace、style 查引用方）
- [ ] `CAT-25` 批量事务 API：多实体一次提交，只切换一次快照〔审阅修正〕
- [ ] `CAT-26` 乐观并发：实体版本号 / ETag
- [ ] `CAT-27` 目录事件：Added / Modified / Removed / FeaturesMutated
- [ ] `CAT-28` 目录分页、排序、过滤查询（大目录 UI 用）
- [ ] `CAT-29` 目录全文搜索（名称、标题、关键词）
- [ ] `CAT-30` SQL 视图图层模型（SQL 文本、参数、校验正则、默认值、几何列声明）〔审阅修正〕

## 9. 持久化 `PER`
- [ ] `PER-01` `CatalogRepository` trait
- [ ] `PER-02` SQLite 实现（WAL、busy_timeout、外键约束）
- [ ] `PER-03` PostgreSQL 实现
- [ ] `PER-04` 迁移框架与 SQLite/PG 双方言迁移脚本
- [ ] `PER-05` 全部表结构：workspaces、stores、resources、layers、layer_styles、layer_groups、layer_group_items、styles、style_versions、service_configs、settings、users、roles、role_members、groups、api_keys、acl_rules、catalog_changelog、tasks、tile_layers、gridsets、audit_log、sync_staging、cluster_nodes
- [ ] `PER-06` 连接参数加密存储
- [ ] `PER-07` 每个写事务同步写入 changelog
- [ ] `PER-08` 启动时流式并行加载全量快照
- [ ] `PER-09` 数据库完整性检查命令
- [ ] `PER-10` 检测 SQLite 位于网络盘时拒绝启动或告警〔审阅修正〕
- [ ] `PER-11` SQLite 在线备份（backup API）
- [ ] `PER-12` PostgreSQL 备份恢复指引
- [ ] `PER-13` YAML/JSON 快照导出（机密用 `${ENV}` 占位符）
- [ ] `PER-14` 快照导入（dry-run、差异预览、冲突策略）
- [ ] `PER-15` 资源文件（图标、字体、模板、SVG）存储走 object_store
- [ ] `PER-16` 资源路径安全（禁止 `..`、限制在数据根目录内）
- [ ] `PER-17` SQLite → PostgreSQL 一键迁移命令

## 10. 集群 `CLU`
- [ ] `CLU-01` PG `LISTEN/NOTIFY` 监听器，通知只携带 revision〔审阅修正〕
- [ ] `CLU-02` 基于 changelog 从本地 revision 增量追赶〔审阅修正〕
- [ ] `CLU-03` 断线重连后强制追赶〔审阅修正〕
- [ ] `CLU-04` 周期性 revision 对账兜底〔审阅修正〕
- [ ] `CLU-05` 节点注册与心跳表，节点列表 API
- [ ] `CLU-06` 跨节点 L1 瓦片缓存失效
- [ ] `CLU-07` 跨节点 ResourcePool 失效
- [ ] `CLU-08` `pg_advisory_lock` 保证定时任务、迁移、预切片只在一个节点执行
- [ ] `CLU-09` 后台任务跨节点认领（`FOR UPDATE SKIP LOCKED`）
- [ ] `CLU-10` 写操作只走主库，读快照可用只读副本
- [ ] `CLU-11` 滚动升级：schema 版本检查，拒绝不兼容的旧节点
- [ ] `CLU-12` 多进程集群一致性测试

## 11. 资源池 `POOL`
- [ ] `POOL-01` 数据源实例缓存（按 store id + 版本号）
- [ ] `POOL-02` 按归一化连接串共享连接池〔审阅修正〕
- [ ] `POOL-03` 全局连接数上限与空闲回收〔审阅修正〕
- [ ] `POOL-04` FeatureSchema 缓存
- [ ] `POOL-05` CoverageReader 缓存（含 COG 头 / IFD 缓存）
- [ ] `POOL-06` 编译后样式缓存
- [ ] `POOL-07` CRS 变换器缓存
- [ ] `POOL-08` 远程服务 Capabilities 缓存（TTL）
- [ ] `POOL-09` 冷加载 Singleflight 合并
- [ ] `POOL-10` 目录事件驱动的精确失效
- [ ] `POOL-11` 缓存容量配置与指标
- [ ] `POOL-12` 数据源健康检查与断路器（连续失败暂停访问）
- [ ] `POOL-13` 手动重置接口（对应原版 reset）

## 12. 数据源抽象 `SAPI`
- [ ] `SAPI-01` `VectorStore` trait
- [ ] `SAPI-02` `VectorQuery` 模型（bbox、filter、properties、sort、offset/limit、目标 CRS、简化容差、hints）
- [ ] `SAPI-03` `FeatureSchema` 模型（字段类型、几何类型、主键、可空）
- [ ] `SAPI-04` `FeatureBatch` 数据结构选型（Arrow RecordBatch 或行式）并实现
- [ ] `SAPI-05` 能力声明（过滤下推、排序、分页、快速计数、事务、原生 MVT）
- [ ] `SAPI-06` 事务 trait（insert / update / replace / delete，返回 fid）
- [ ] `SAPI-07` 要素 ID（fid）生成规则与稳定性保证
- [ ] `SAPI-08` `CoverageReader` trait、`RasterReadPlan`、Overview 选择策略
- [ ] `SAPI-09` `DimensionSlice` 多维切片模型
- [ ] `SAPI-10` `TileSource` trait（PMTiles、MBTiles、远程 XYZ 预切片源）
- [ ] `SAPI-11` 数据源工厂注册表，连接参数用 JSON Schema 描述（驱动 UI 动态表单）
- [ ] `SAPI-12` 连接测试接口
- [ ] `SAPI-13` 原生图层枚举（发布向导用）
- [ ] `SAPI-14` 数据统计接口（要素数、范围、字段统计、唯一值，供分级设色用）

## 13. 矢量数据源 `VEC`
**PostGIS**
- [ ] `VEC-01` 连接（TLS、schema、search_path）
- [ ] `VEC-02` 表、视图、物化视图发现
- [ ] `VEC-03` geometry / geography 列识别与 SRID 读取
- [ ] `VEC-04` 过滤、排序、分页下推
- [ ] `VEC-05` 估算计数与精确计数
- [ ] `VEC-06` `ST_AsMVT` 原生瓦片快路径
- [ ] `VEC-07` 屏幕容差简化下推
- [ ] `VEC-08` 事务写入
- [ ] `VEC-09` 主键识别与无主键表处理
- [ ] `VEC-10` SQL 视图执行（参数正则校验、绑定参数）〔审阅修正〕
- [ ] `VEC-11` 游标流式读取

**GeoPackage**
- [ ] `VEC-12` 要素表读取与 GPKG 几何头解析
- [ ] `VEC-13` R-tree 空间索引扩展
- [ ] `VEC-14` 写入与事务
- [ ] `VEC-15` 多表发现

**Shapefile**
- [ ] `VEC-16` `.shp` / `.shx` / `.dbf` 读取
- [ ] `VEC-17` `.prj` 解析
- [ ] `VEC-18` `.cpg` 编码识别与中文 GBK 自动探测
- [ ] `VEC-19` `.qix` 使用或自建 R-tree 侧缓存
- [ ] `VEC-20` 目录型数据源（一个目录多个 shp）

**其他文件格式**
- [ ] `VEC-21` GeoJSON 读取（大文件流式 + 侧索引）
- [ ] `VEC-22` GeoJSONSeq（换行分隔）读取
- [ ] `VEC-23` FlatGeobuf 本地与 HTTP Range 读取，利用空间索引
- [ ] `VEC-24` GeoParquet 本地与对象存储读取，列裁剪
- [ ] `VEC-25` GeoParquet 行组 bbox 统计剪枝（含 1.1 bbox 列与原生几何编码）
- [ ] `VEC-26` CSV（经纬度列 / WKT 列）读取
- [ ] `VEC-27` 内存临时图层（桌面拖入后的临时数据）

**可选关系库**
- [ ] `VEC-28` SQL Server 数据源（可选）
- [ ] `VEC-29` MySQL 数据源（可选）
- [ ] `VEC-30` Oracle 数据源（可选，经 `gdal-ext` 或 OCI）
- [ ] `VEC-31` DuckDB 数据源（可选）

**通用**
- [ ] `VEC-32` 矢量数据源一致性测试套件（同一组数据跑所有驱动）

## 14. 栅格数据源 `RAS`
- [ ] `RAS-01` GeoTIFF/COG 结构读取：IFD、瓦片/条带、Overview、GeoKeys、ModelTransformation
- [ ] `RAS-02` 压缩支持：None / LZW / Deflate / PackBits / JPEG（含 YCbCr）/ WebP / ZSTD 解码；LERC 经 `gdal-ext`〔审阅修正〕
- [ ] `RAS-03` 预测器 2 / 3
- [ ] `RAS-04` 数据类型：8/16/32 位整型、float32/64、多波段、调色板
- [ ] `RAS-05` NoData、内部掩膜、alpha 波段
- [ ] `RAS-06` GDAL_METADATA（scale/offset、波段描述）
- [ ] `RAS-07` 本地文件 mmap 读取
- [ ] `RAS-08` 对象存储 / HTTP Range 读取与块缓存
- [ ] `RAS-09` IFD / 头信息缓存
- [ ] `RAS-10` 不支持的格式明确报错并提示启用 `gdal-ext`〔审阅修正〕
- [ ] `RAS-11` PMTiles 读取（栅格 + 矢量）
- [ ] `RAS-12` MBTiles 读取
- [ ] `RAS-13` 世界文件（`.tfw` / `.pgw` / `.jgw`）+ 普通图片读取
- [ ] `RAS-14` COG 一致性样本库（各种压缩、预测器、位深组合）〔审阅修正〕
- [ ] `RAS-15` 栅格统计与直方图（配图拉伸用）
- [ ] `RAS-16` 栅格属性表（RAT）读取

## 15. 镶嵌与多维 `MOS`
- [ ] `MOS-01` 镶嵌数据源：颗粒索引表（几何 + 属性 + 时间/高程）〔审阅修正〕
- [ ] `MOS-02` 扫描目录建索引
- [ ] `MOS-03` 从 STAC Catalog / STAC API 建索引
- [ ] `MOS-04` 按请求范围和维度筛选颗粒
- [ ] `MOS-05` 颗粒合成规则（叠放顺序、最新优先、按属性排序）
- [ ] `MOS-06` 颗粒 CRS / 分辨率不一致时的处理
- [ ] `MOS-07` 足迹裁剪
- [ ] `MOS-08` 颗粒增删 API（对应原版 structuredcoverages）
- [ ] `MOS-09` 时间序列镶嵌
- [ ] `MOS-10` NetCDF 多维读取（评估纯 Rust 方案，否则经 `gdal-ext`）
- [ ] `MOS-11` 维度取值枚举与 Capabilities 呈现

## 16. 级联远程服务 `CAS`
- [ ] `CAS-01` 远程 WMS Store：Capabilities 解析、图层发布、GetMap 代理与重投影〔审阅修正〕
- [ ] `CAS-02` 远程 WMTS Store
- [ ] `CAS-03` 远程 WFS Store（作为矢量数据源）
- [ ] `CAS-04` 远程 XYZ / TileJSON 源
- [ ] `CAS-05` 远程认证（Basic / Header / API Key）与凭据加密存储
- [ ] `CAS-06` 出站请求统一经过 SSRF 守卫
- [ ] `CAS-07` 超时、重试、连接池、断路器
- [ ] `CAS-08` 远程 GetFeatureInfo 转发

## 17. GDAL 扩展 `GDAL`
- [ ] `GDAL-01` `gdal-ext` feature 开关与构建文档
- [ ] `GDAL-02` GDAL 栅格读取适配到 `CoverageReader`
- [ ] `GDAL-03` OGR 矢量读取适配到 `VectorStore`
- [ ] `GDAL-04` 每线程 Dataset 池，保证线程安全〔审阅修正〕
- [ ] `GDAL-05` 服务端可选：GDAL 读取放进独立 worker 子进程（桌面端引擎本身已是独立子进程）〔审阅修正〕
- [ ] `GDAL-06` 可用 GDAL 驱动探测与 UI 展示
- [ ] `GDAL-07` GDAL 配置项透传（GDAL_CACHEMAX 等）
- [ ] `GDAL-08` 打包：Windows 附带 GDAL 的变体、Linux 镜像变体

## 18. 统一样式模型 `STY`
- [ ] `STY-01` `StyleIR` 结构定义（规则、比例尺区间、过滤、符号器）
- [ ] `STY-02` 符号器：点、线、面、文字、栅格
- [ ] `STY-03` 填充：纯色、图案、GraphicFill
- [ ] `STY-04` 描边：宽度、线帽、连接、虚线、偏移、多重描边
- [ ] `STY-05` 标记：常用形状、WKT 形状、SVG、外部图片
- [ ] `STY-06` 表达式：属性、函数、`env`、zoom / 比例尺
- [ ] `STY-07` zoom ↔ 比例尺分母换算规则（0.28 mm 像素、256/512 瓦片、纬度修正）〔审阅修正〕
- [ ] `STY-08` 样式校验与带行号的诊断信息
- [ ] `STY-09` 转换报告结构（丢失/近似的语义逐条列出）〔审阅修正〕
- [ ] `STY-10` 按几何类型自动生成默认样式
- [ ] `STY-11` 分级设色生成（等间隔、分位数、自然断点、标准差、唯一值）与配色方案库
- [ ] `STY-12` 样式引用资源（图标、字体）解析与打包
- [ ] `STY-13` 样式版本历史与回滚
- [ ] `STY-14` 样式预编译缓存
- [ ] `STY-15` `StyleIR` JSON 序列化（存入 compiled_ir_json）

## 19. SLD `SLD`
- [ ] `SLD-01` SLD 1.0 解析
- [ ] `SLD-02` SE 1.1 解析
- [ ] `SLD-03` SLD 1.0 / SE 1.1 写出
- [ ] `SLD-04` NamedLayer / UserLayer、多个 FeatureTypeStyle
- [ ] `SLD-05` Rule：MinScale / MaxScale、ElseFilter、Filter
- [ ] `SLD-06` GeoServer 常用厂商参数（group、spaceAround、followLine、maxDisplacement、repeat、autoWrap、conflictResolution、goodnessOfFit、priority、partials、labelAllGroup 等）
- [ ] `SLD-07` 栅格：ColorMap（ramp / intervals / values）、ChannelSelection、ContrastEnhancement、ShadedRelief
- [ ] `SLD-08` GeoServer 扩展函数映射（Recode、Categorize、Interpolate 等）
- [ ] `SLD-09` 不支持元素的转换报告〔审阅修正〕
- [ ] `SLD-10` SLD 包（zip，含图标）导入导出
- [ ] `SLD-11` 禁止外部实体，限制文档大小
- [ ] `SLD-12` SLD 中渲染变换声明解析

## 20. MapLibre 样式 `MBS`
- [ ] `MBS-01` Style Spec v8 解析
- [ ] `MBS-02` 图层类型：fill、line、symbol、circle、raster、hillshade、background、heatmap；fill-extrusion 降级处理
- [ ] `MBS-03` 表达式引擎（match、case、interpolate、step、get、zoom、coalesce 等）
- [ ] `MBS-04` sources 映射到目录图层（重写为本服务 MVT / OGC API Tiles URL）
- [ ] `MBS-05` `StyleIR` → MapLibre Style 导出（glyphs / sprite 指向本服务）
- [ ] `MBS-06` sprite 生成（把样式引用的 SVG/PNG 打包，含 @2x）
- [ ] `MBS-07` glyphs PBF 服务：内置拉丁字形，CJK 走 `localIdeographFontFamily`〔审阅修正〕
- [ ] `MBS-08` 不支持特性的转换报告〔审阅修正〕

## 21. 渲染引擎 `RND`
- [ ] `RND-01` 渲染请求模型（尺寸、范围、CRS、DPI、图层、样式、过滤、维度、env）
- [ ] `RND-02` 地图上下文与比例尺计算（OGC 标准像素、DPI 修正）
- [ ] `RND-03` 按比例尺筛选规则，同一数据源的多条规则合并为一次查询
- [ ] `RND-04` 查询范围按符号尺寸外扩
- [ ] `RND-05` 几何变换与简化流水线
- [ ] `RND-06` 绘制：面、线、点、图案填充、虚线、偏移线
- [ ] `RND-07` 图层透明度与混合模式
- [ ] `RND-08` 绘制顺序（FeatureTypeStyle 顺序、z-order 属性排序）
- [ ] `RND-09` SVG 图标光栅化与缓存
- [ ] `RND-10` 外部图片图标加载（本地资源或白名单 URL）
- [ ] `RND-11` 元切片渲染与切分（buffer、gutter）
- [ ] `RND-12` 渲染超时、内存上限、最大要素数、错误策略（跳过 / 报错）
- [ ] `RND-13` 取消令牌检查点（按图层、要素批、栅格条带）〔审阅修正〕
- [ ] `RND-14` 背景色与透明背景
- [ ] `RND-15` 抗锯齿开关
- [ ] `RND-16` 高 DPI 输出（format_options=dpi）
- [ ] `RND-17` 渲染各阶段耗时指标
- [ ] `RND-18` 渲染任务 panic 隔离〔审阅修正〕
- [ ] `RND-19` 像素快照测试数据集

## 22. 标注 `LBL`
- [ ] `LBL-01` 字体管理：内置回退字体、系统字体、数据目录字体、字体名映射
- [ ] `LBL-02` 文本塑形（CJK、阿拉伯文、天城文、混排）
- [ ] `LBL-03` 点标注：锚点、位移、旋转
- [ ] `LBL-04` 沿线标注：自研沿路径排字（逐字旋转、最大弯折角、倒置翻转）〔审阅修正〕
- [ ] `LBL-05` 面标注（内点放置，可选沿面）
- [ ] `LBL-06` 文字光晕
- [ ] `LBL-07` 自动换行与中文断行规则
- [ ] `LBL-08` 跨图层全局冲突检测
- [ ] `LBL-09` 优先级、同名去重（group）、重复间距（repeat）
- [ ] `LBL-10` 最大位移候选位置搜索
- [ ] `LBL-11` 元切片之间标注一致
- [ ] `LBL-12` 标注底框 / 盾标（shield）
- [ ] `LBL-13` 缺字检测与告警

## 23. 栅格渲染 `RRND`
- [ ] `RRND-01` 单栅格图层直接渲染快路径
- [ ] `RRND-02` Overview 选择（与 WCS 策略一致）
- [ ] `RRND-03` 重投影重采样：最近邻、双线性、三次卷积
- [ ] `RRND-04` 按条带并行处理
- [ ] `RRND-05` 波段选择与 RGB 合成
- [ ] `RRND-06` 对比度拉伸：最小最大、百分比截断、标准差、伽马、直方图均衡
- [ ] `RRND-07` 色带映射（ramp / intervals / values）
- [ ] `RRND-08` 山体阴影
- [ ] `RRND-09` NoData 与透明处理
- [ ] `RRND-10` 调色板图像处理
- [ ] `RRND-11` 应用栅格 ACL 掩膜
- [ ] `RRND-12` 镶嵌合成渲染

## 24. 输出编码 `ENC`
- [ ] `ENC-01` PNG（真彩、8 位调色板量化 png8）
- [ ] `ENC-02` JPEG（质量参数）
- [ ] `ENC-03` `image/vnd.jpeg-png` 按透明度自适应
- [ ] `ENC-04` WebP 无损（纯 Rust）
- [ ] `ENC-05` WebP 有损（可选，静态链接 libwebp）〔审阅修正〕
- [ ] `ENC-06` GIF
- [ ] `ENC-07` GeoTIFF / COG 写出
- [ ] `ENC-08` SVG 输出
- [ ] `ENC-09` PDF 输出
- [ ] `ENC-10` UTFGrid
- [ ] `ENC-11` MVT 编码
- [ ] `ENC-12` GeoJSON 流式输出
- [ ] `ENC-13` GML 2 / 3.1 / 3.2 流式输出
- [ ] `ENC-14` CSV
- [ ] `ENC-15` Shapefile ZIP（含 `.prj`、`.cpg`）
- [ ] `ENC-16` GeoPackage 写出
- [ ] `ENC-17` FlatGeobuf 写出
- [ ] `ENC-18` KML 输出（可选）
- [ ] `ENC-19` MapML 输出（可选）
- [ ] `ENC-20` 响应压缩协商（gzip / br / zstd）

## 25. 渲染变换 `RTX`
- [ ] `RTX-01` 渲染变换框架（在样式中声明，作用于查询结果）〔审阅修正〕
- [ ] `RTX-02` 热力图
- [ ] `RTX-03` 点聚合
- [ ] `RTX-04` 栅格等值线
- [ ] `RTX-05` 栅格转多边形
- [ ] `RTX-06` 矢量场箭头（u/v 风场）
- [ ] `RTX-07` 网格抽稀
- [ ] `RTX-08` 参数校验与资源上限

## 26. 图例与装饰 `LEG`
- [ ] `LEG-01` GetLegendGraphic：逐规则生成图标与标签
- [ ] `LEG-02` 栅格色带图例
- [ ] `LEG-03` 图例选项（字体、尺寸、横排、标题、规则名、forceLabels）
- [ ] `LEG-04` 动态图例（只显示当前比例尺/范围内可见的规则）
- [ ] `LEG-05` 图例 JSON 输出
- [ ] `LEG-06` 图层组图例合成
- [ ] `LEG-07` 外部图例 URL 配置
- [ ] `LEG-08` WMS 装饰层：比例尺、指北针、水印、图例叠加、文本框〔审阅修正〕

## 27. 切片缓存 `TILE`
- [ ] `TILE-01` GridSet：内置 WebMercatorQuad、WorldCRS84Quad、天地图 CGCS2000，支持自定义
- [ ] `TILE-02` OGC 2D TileMatrixSet JSON 输出
- [ ] `TILE-03` 切片图层配置（格式、样式、元切片因子、gutter、过期时间、参数过滤器）
- [ ] `TILE-04` 参数过滤器（STYLES、TIME、ELEVATION、CQL_FILTER、env 白名单）
- [ ] `TILE-05` 缓存键（图层、样式、网格、z/x/y、格式、参数哈希）
- [ ] `TILE-06` L1 内存缓存
- [ ] `TILE-07` L2 存储：文件目录（GWC 布局 / XYZ 布局）、MBTiles、S3/MinIO、Azure、GCS
- [ ] `TILE-08` Singleflight 元切片请求合并
- [ ] `TILE-09` 预切片任务：范围、级别、并发、进度、取消、断点续跑
- [ ] `TILE-10` 清理任务：按范围、级别、样式、参数
- [ ] `TILE-11` 样式/图层修改与 WFS-T 写入后自动失效
- [ ] `TILE-12` 磁盘配额与淘汰策略
- [ ] `TILE-13` HTTP 缓存头（Cache-Control、ETag、Last-Modified、304）
- [ ] `TILE-14` 空瓦片优化
- [ ] `TILE-15` WMS `tiled=true` 请求命中缓存
- [ ] `TILE-16` 缓存统计（命中率、占用空间）
- [ ] `TILE-17` 预切片源（PMTiles / MBTiles 图层）直接输出，不重新渲染
- [ ] `TILE-18` 带 ACL 过滤的图层按角色分缓存或禁用缓存〔审阅修正〕
- [ ] `TILE-19` 集群下 L2 共享、L1 失效广播

## 28. OWS 公共层 `OWS`
- [ ] `OWS-01` 路由：全局、工作区虚拟服务、图层虚拟服务
- [ ] `OWS-02` KVP 解析（键大小写不敏感、重复键、URL 编码）
- [ ] `OWS-03` POST XML 请求解析
- [ ] `OWS-04` 服务与版本协商（AcceptVersions、默认版本）
- [ ] `OWS-05` 异常报告：OWS 1.0 / 1.1 / 2.0、WMS 1.1.1 / 1.3.0 ServiceException、INIMAGE、BLANK、JSON
- [ ] `OWS-06` 服务启停（全局与工作区）
- [ ] `OWS-07` Capabilities 公共元素（ServiceIdentification、ServiceProvider、OperationsMetadata）
- [ ] `OWS-08` updateSequence 与 Capabilities 缓存 / ETag
- [ ] `OWS-09` URL 生成（proxy_base_url、虚拟服务路径）
- [ ] `OWS-10` XML 输出转义与命名空间管理
- [ ] `OWS-11` 请求 ID 回显
- [ ] `OWS-12` CITE 严格模式开关
- [ ] `OWS-13` 服务级 env 注入
- [ ] `OWS-14` OGC XSD 本地提供（`/schemas`）
- [ ] `OWS-15` SOAP 封装（可选）

## 29. WMS `WMS`
- [ ] `WMS-01` GetCapabilities 1.1.1（图层树、图层组、样式、维度、边界、CRS 列表限制）
- [ ] `WMS-02` GetCapabilities 1.3.0
- [ ] `WMS-03` Capabilities 多语言
- [ ] `WMS-04` GetMap 参数全集：LAYERS、STYLES、SLD、SLD_BODY、BBOX、CRS/SRS、WIDTH、HEIGHT、FORMAT、TRANSPARENT、BGCOLOR、EXCEPTIONS、TIME、ELEVATION、DIM_*、CQL_FILTER、FILTER、FEATUREID、ENV、FORMAT_OPTIONS、TILED、TILESORIGIN、INTERPOLATIONS、ANGLE
- [ ] `WMS-05` 1.3.0 轴序处理
- [ ] `WMS-06` 远程 SLD URL 拉取（经 SSRF 守卫）
- [ ] `WMS-07` 尺寸、内存、超时、要素数上限
- [ ] `WMS-08` GetFeatureInfo：text/plain、text/html、application/json、GML2、GML3、text/xml
- [ ] `WMS-09` GetFeatureInfo 按样式符号尺寸精确命中
- [ ] `WMS-10` GetFeatureInfo 栅格取值与 RAT
- [ ] `WMS-11` GetFeatureInfo HTML 模板（minijinja）〔审阅修正〕
- [ ] `WMS-12` FEATURE_COUNT、BUFFER
- [ ] `WMS-13` GetLegendGraphic
- [ ] `WMS-14` DescribeLayer
- [ ] `WMS-15` GetStyles（可选）
- [ ] `WMS-16` 各模式图层组的渲染语义
- [ ] `WMS-17` 维度：默认值策略、最近值、区间/列表/周期、Capabilities 声明
- [ ] `WMS-18` 级联远程 WMS 渲染
- [ ] `WMS-19` 多帧动画输出（可选）

## 30. WFS `WFS`
- [ ] `WFS-01` GetCapabilities 1.1.0
- [ ] `WFS-02` GetCapabilities 2.0.0
- [ ] `WFS-03` DescribeFeatureType：动态生成 XSD（GML 3.1 / 3.2 命名空间）
- [ ] `WFS-04` GetFeature：TYPENAMES 多类型、PROPERTYNAME、BBOX、FILTER、CQL_FILTER、RESOURCEID / FEATUREID、SORTBY、STARTINDEX、COUNT / MAXFEATURES、SRSNAME
- [ ] `WFS-05` resultType=hits
- [ ] `WFS-06` 2.0 分页 next / previous 链接
- [ ] `WFS-07` 输出格式：GML 3.2 / 3.1 / 2、GeoJSON、CSV、SHAPE-ZIP、GeoPackage、FlatGeobuf
- [ ] `WFS-08` 全程流式输出，不整体缓冲
- [ ] `WFS-09` GetPropertyValue
- [ ] `WFS-10` 存储查询：ListStoredQueries、DescribeStoredQueries、GetFeatureById、CreateStoredQuery、DropStoredQuery
- [ ] `WFS-11` Join 查询（可选，在 Capabilities 中声明）
- [ ] `WFS-12` 最大要素数与超时限制
- [ ] `WFS-13` 轴序与 srsName 格式处理
- [ ] `WFS-14` CITE 测试数据与配置〔审阅修正〕

## 31. WFS-T 事务 `WFST`
- [ ] `WFST-01` Transaction：Insert / Update / Replace / Delete（1.1 与 2.0）
- [ ] `WFST-02` 单数据源原子事务；跨数据源事务的处理策略并写入文档
- [ ] `WFST-03` fid 生成策略与 InsertResults
- [ ] `WFST-04` 请求 CRS → 原生 CRS 坐标转换
- [ ] `WFST-05` 属性类型与非空校验
- [ ] `WFST-06` LockFeature / GetFeatureWithLock（可选；不实现则 Capabilities 不声明 Locking 一致性类）
- [ ] `WFST-07` 写入后失效切片缓存与资源缓存
- [ ] `WFST-08` 事务前后钩子（审计、校验扩展点）
- [ ] `WFST-09` ACL 写权限与写入范围约束（只能编辑围栏内要素）
- [ ] `WFST-10` 只对可写数据源开放事务（PostGIS / GeoPackage / 可选 SQL Server、MySQL）〔审阅修正〕

## 32. WMTS / XYZ / TMS `WMTS`
- [ ] `WMTS-01` WMTS 1.0 GetCapabilities（KVP + REST 资源 URL 模板）
- [ ] `WMTS-02` GetTile：KVP 与 REST
- [ ] `WMTS-03` WMTS GetFeatureInfo
- [ ] `WMTS-04` 维度支持（TIME 等）
- [ ] `WMTS-05` XYZ 端点 `/tiles/{layer}/{z}/{x}/{y}.{ext}`
- [ ] `WMTS-06` TMS 1.0
- [ ] `WMTS-07` TileJSON 3.0
- [ ] `WMTS-08` MVT 输出（每图层一个 source-layer、属性选择、缓冲、简化、裁剪）
- [ ] `WMTS-09` 栅格瓦片各格式输出
- [ ] `WMTS-10` 天地图与自定义网格兼容
- [ ] `WMTS-11` 瓦片缓存头

## 33. WCS 2.0.1 `WCS`
- [ ] `WCS-01` GetCapabilities
- [ ] `WCS-02` DescribeCoverage（域集、范围类型、CRS、维度）
- [ ] `WCS-03` GetCoverage：SUBSET（空间 / 时间 / 高程，trim 与 slice）
- [ ] `WCS-04` SUBSETTINGCRS / OUTPUTCRS
- [ ] `WCS-05` Scaling 扩展（SCALESIZE、SCALEFACTOR、SCALEAXES、SCALEEXTENT）
- [ ] `WCS-06` Interpolation 扩展
- [ ] `WCS-07` Range Subsetting 扩展
- [ ] `WCS-08` 输出：GeoTIFF / COG（压缩与瓦片参数）；PNG / JPEG（可选）
- [ ] `WCS-09` Overview 策略（QUALITY / SPEED / NONE）
- [ ] `WCS-10` 输出尺寸与内存上限，流式写出
- [ ] `WCS-11` 多维覆盖与镶嵌覆盖
- [ ] `WCS-12` KVP 与 XML POST
- [ ] `WCS-13` EO 扩展（可选）

## 34. OGC API 公共层 `OAC`
- [ ] `OAC-01` 路由前缀 `/ogc/{api}/v1`，支持全局与虚拟服务
- [ ] `OAC-02` landing page、conformance、api（OpenAPI 3）
- [ ] `OAC-03` 内容协商：Accept 头与 `f=` 参数
- [ ] `OAC-04` HTML 视图（minijinja 模板，资源离线）
- [ ] `OAC-05` links 生成（self、alternate、next、prev）
- [ ] `OAC-06` 错误响应（RFC 7807 problem+json）
- [ ] `OAC-07` CRS 扩展（crs、bbox-crs、Content-Crs 头）
- [ ] `OAC-08` 分页（limit / offset 或游标）
- [ ] `OAC-09` collections 列表与详情（空间、时间范围）
- [ ] `OAC-10` queryables / sortables（JSON Schema）
- [ ] `OAC-11` CQL2：filter、filter-lang、filter-crs
- [ ] `OAC-12` 各 API 的 OpenAPI 片段合并
- [ ] `OAC-13` API 版本响应头

## 35. OGC API Features `OAF`
- [ ] `OAF-01` `/collections/{id}/items`（bbox、datetime、limit、properties、sortby、filter）
- [ ] `OAF-02` `/collections/{id}/items/{fid}`
- [ ] `OAF-03` 输出：GeoJSON、JSON-FG、HTML、CSV、FlatGeobuf；GML（可选）
- [ ] `OAF-04` numberMatched / numberReturned
- [ ] `OAF-05` Part 4 事务：POST / PUT / PATCH / DELETE（可选）
- [ ] `OAF-06` Part 5 schema 端点
- [ ] `OAF-07` 通过 ogcapi-features10 一致性测试

## 36. OGC API Tiles `OAT`
- [ ] `OAT-01` `/tiles`、`/tileMatrixSets`、`/collections/{id}/tiles/{tms}/{z}/{y}/{x}`
- [ ] `OAT-02` 矢量瓦片与地图瓦片
- [ ] `OAT-03` 多图层数据集瓦片
- [ ] `OAT-04` tileset 元数据
- [ ] `OAT-05` 与切片缓存共用存储
- [ ] `OAT-06` 通过 ogcapi-tiles10 一致性测试

## 37. OGC API Maps `OAM`
- [ ] `OAM-01` `/map` 与 `/collections/{id}/map`（bbox、width/height、crs、styles、datetime、bgcolor、transparent）
- [ ] `OAM-02` 地图瓦片
- [ ] `OAM-03` 图例

## 38. OGC API Styles `OAS`
- [ ] `OAS-01` `/styles` 列表与 `/styles/{id}`（多种编码：SLD 1.0、SE 1.1、MapLibre）
- [ ] `OAS-02` `/styles/{id}/metadata`
- [ ] `OAS-03` 样式增删改（受权限控制）
- [ ] `OAS-04` `/collections/{id}/styles`

## 39. OGC API Coverages `OACV`
- [ ] `OACV-01` `/collections/{id}/coverage`（subset、scale、properties、bbox、datetime）
- [ ] `OACV-02` domainset、rangetype
- [ ] `OACV-03` GeoTIFF / COG 输出

## 40. OGC API Processes `OAP`
- [ ] `OAP-01` `/processes` 列表与进程描述
- [ ] `OAP-02` 同步与异步执行、jobs、results、dismiss
- [ ] `OAP-03` 作业队列持久化与跨节点认领
- [ ] `OAP-04` 进程清单：缓冲区、裁剪、叠加（交/并/差）、简化、重投影、要素统计、栅格裁剪、栅格重分类、分区统计、等值线、坡度坡向、要素导出打包
- [ ] `OAP-05` 输入支持引用本服务图层与内联 GeoJSON
- [ ] `OAP-06` 资源上限（输入大小、执行时长、并发数）
- [ ] `OAP-07` 结果存储与过期清理
- [ ] `OAP-08` 进程插件 trait 与注册

## 41. 扩展点机制 `EXT`
- [ ] `EXT-01` 编译期扩展注册表（数据源、输出格式、进程、认证提供者、渲染变换、OGC API 模块）
- [ ] `EXT-02` 输出格式注册与按 MIME 类型协商
- [ ] `EXT-03` 请求生命周期钩子（对应原版 DispatcherCallback：init / dispatched / executed / finished）
- [ ] `EXT-04` 目录事件订阅扩展点
- [ ] `EXT-05` 扩展开发文档与示例 crate

## 42. 管理 REST API `API`
- [ ] `API-01` `/api/v1` 路由与版本策略
- [ ] `API-02` OpenAPI 3.1 生成与离线 API 文档页
- [ ] `API-03` Workspaces CRUD
- [ ] `API-04` Stores CRUD + 连接测试 + 原生图层枚举
- [ ] `API-05` Resources / Layers CRUD + 一步发布（同时创建 resource 和 layer）
- [ ] `API-06` 批量发布（一个 store 下多张表）
- [ ] `API-07` LayerGroups CRUD
- [ ] `API-08` Styles CRUD + 校验 + 格式转换 + 预览渲染 + 版本历史
- [ ] `API-09` 服务配置（全局 / 工作区）
- [ ] `API-10` 全局设置
- [ ] `API-11` 安全：用户、角色、组、API Key、认证提供者、ACL 规则
- [ ] `API-12` ACL 规则测试接口（给定用户/图层/操作返回决策和命中理由）
- [ ] `API-13` 切片缓存：图层配置、GridSet、预切片 / 清理任务
- [ ] `API-14` 任务：列表、进度、取消、日志
- [ ] `API-15` 资源文件（图标、字体、模板）上传下载
- [ ] `API-16` CRS 查询
- [ ] `API-17` 系统：状态、版本、模块、指标摘要、日志级别、实时日志
- [ ] `API-18` 目录重载与缓存重置
- [ ] `API-19` 快照导入导出
- [ ] `API-20` 统一的分页、过滤、排序、字段选择规范
- [ ] `API-21` ETag / If-Match 乐观并发
- [ ] `API-22` 统一错误格式
- [ ] `API-23` 写操作全部写审计日志
- [ ] `API-24` 幂等键（批量操作、上传）
- [ ] `API-25` SSE 事件流（目录变更、任务进度、实时请求流）

## 43. 导入与上传 `IMP`
- [ ] `IMP-01` 本地路径零拷贝注册（受路径白名单约束）
- [ ] `IMP-02` 分片可续传上传〔审阅修正〕
- [ ] `IMP-03` 上传校验和
- [ ] `IMP-04` 格式自动嗅探（扩展名 + 魔数）
- [ ] `IMP-05` zip 解包（shp 组合、gpkg、tif），防 zip 炸弹和路径穿越
- [ ] `IMP-06` 导入向导：目标工作区/Store、CRS 确认、编码确认、字段映射
- [ ] `IMP-07` 把文件数据导入 PostGIS（可选）
- [ ] `IMP-08` 整个目录批量导入
- [ ] `IMP-09` 导入任务进度与报告
- [ ] `IMP-10` 自动生成默认样式和切片配置
- [ ] `IMP-11` 导入后自动计算边界与字段统计

## 44. 本地到远程同步 `SYNC`
- [ ] `SYNC-01` 远程实例连接管理（地址、凭据安全存储、证书信任）
- [ ] `SYNC-02` 差异计算（实体指纹 / 哈希树）
- [ ] `SYNC-03` 差异预览数据（新增 / 修改 / 删除 / 冲突）
- [ ] `SYNC-04` 选择性同步（按工作区、图层、样式）
- [ ] `SYNC-05` 依赖闭包计算（选了图层自动带上 store、style、图层组）
- [ ] `SYNC-06` 文件型数据上传到远端暂存区（续传、校验）〔审阅修正〕
- [ ] `SYNC-07` 数据源映射（本地文件 → 远端 object_store 路径或远端已有 PostGIS）
- [ ] `SYNC-08` 连接参数改写与机密重加密（本地密钥 → 远端密钥）
- [ ] `SYNC-09` 远端原子提交，带 base_revision 冲突检测〔审阅修正〕
- [ ] `SYNC-10` 暂存区孤儿文件回收〔审阅修正〕
- [ ] `SYNC-11` 同步历史与回滚
- [ ] `SYNC-12` 反向拉取（远端 → 本地）
- [ ] `SYNC-13` 离线同步包导出导入（内网摆渡）
- [ ] `SYNC-14` 同步权限校验（远端管理员或工作区管理员）

## 45. 原版 GeoServer 迁移 `MIG`
- [ ] `MIG-01` 解析全局配置：global.xml、wms/wfs/wcs/wmts.xml、logging.xml
- [ ] `MIG-02` 解析 workspaces、namespaces、stores、featuretypes、coverages、layers、layergroups XML
- [ ] `MIG-03` 样式迁移：SLD、MBStyle 直接转换；CSS、YSLD 尽力转换并出报告
- [ ] `MIG-04` 原版 keystore 解密（要求输入原主密码）〔审阅修正〕
- [ ] `MIG-05` 用户与角色迁移，兼容 digest1 / pbe / crypt 密码格式，首次登录重新哈希〔审阅修正〕
- [ ] `MIG-06` layers.properties、services.properties、rest.properties → ACL 规则
- [ ] `MIG-07` GeoFence 规则导入（可选）
- [ ] `MIG-08` GWC 配置迁移（gwc-gs.xml、gwc-layers、gridsets）
- [ ] `MIG-09` ImageMosaic 配置 → 镶嵌数据源
- [ ] `MIG-10` SQL 视图迁移
- [ ] `MIG-11` FreeMarker 模板 → minijinja 尽力转换〔审阅修正〕
- [ ] `MIG-12` 数据文件路径重映射
- [ ] `MIG-13` 迁移报告（成功、警告、不支持项）
- [ ] `MIG-14` dry-run 模式
- [ ] `MIG-15` 通过 REST 从运行中的原版实例在线拉取（可选）
- [ ] `MIG-16` 迁移后对比验证（同一请求在新旧服务器上出图的差异统计）

## 46. 认证 `AUTH`
- [ ] `AUTH-01` 可配置顺序的认证中间件链
- [ ] `AUTH-02` 本地用户库（Argon2id）
- [ ] `AUTH-03` 首次启动生成随机管理员口令（不提供默认弱口令）
- [ ] `AUTH-04` 密码策略（长度、复杂度、过期）
- [ ] `AUTH-05` 登录接口与会话（HttpOnly、SameSite Cookie、CSRF 令牌）
- [ ] `AUTH-06` JWT 签发与校验（密钥轮换、过期、刷新）
- [ ] `AUTH-07` API Key（作用域、过期、最后使用时间；可单独禁用 URL 传参方式）
- [ ] `AUTH-08` HTTP Basic
- [ ] `AUTH-09` OIDC 登录（授权码 + PKCE），角色声明映射
- [ ] `AUTH-10` 作为资源服务器校验外部 Bearer JWT（JWKS 缓存）
- [ ] `AUTH-11` LDAP 认证与组映射（可选）
- [ ] `AUTH-12` 请求头认证（由可信反向代理注入用户）
- [ ] `AUTH-13` 桌面会话令牌经 Tauri IPC 下发，不出现在 URL 中〔审阅修正〕
- [ ] `AUTH-14` 暴力破解防护（失败计数、延迟、锁定）
- [ ] `AUTH-15` 登出与令牌吊销
- [ ] `AUTH-16` TOTP 双因素（可选）

## 47. 授权与空间 ACL `ACL`
- [ ] `ACL-01` 角色模型（层级继承）与用户组
- [ ] `ACL-02` 内置角色：管理员、工作区管理员、普通角色
- [ ] `ACL-03` 服务操作级规则（如 WFS Transaction 要求编辑角色）
- [ ] `ACL-04` 管理 API 路径级权限
- [ ] `ACL-05` 目录可见性模式：HIDE / MIXED / CHALLENGE
- [ ] `ACL-06` 规则模型：优先级，按角色/用户/IP 段/服务/操作/工作区/图层匹配
- [ ] `ACL-07` 行级 CQL2 读过滤与写过滤
- [ ] `ACL-08` 字段级可读 / 可写白名单
- [ ] `ACL-09` 空间围栏：矢量相交过滤与裁剪，栅格掩膜
- [ ] `ACL-10` 围栏 CRS 处理
- [ ] `ACL-11` 规则编译索引与缓存
- [ ] `ACL-12` 在所有数据访问点统一注入（WMS、WFS、WCS、WMTS、MVT、OGC API、GetFeatureInfo、图例）
- [ ] `ACL-13` 匿名访问策略
- [ ] `ACL-14` 默认拒绝 / 默认允许 配置
- [ ] `ACL-15` 跨协议 ACL 一致性测试（同一套规则验证全部协议）

## 48. Web 安全加固 `SEC`
- [ ] `SEC-01` 管理 API 校验 Host 与 Origin〔审阅修正〕
- [ ] `SEC-02` OGC 端点校验 Host，防 DNS rebinding〔审阅修正〕
- [ ] `SEC-03` CORS：OGC 端点可配置，管理端点禁止〔审阅修正〕
- [ ] `SEC-04` 安全响应头（CSP、X-Content-Type-Options、Referrer-Policy、frame-ancestors；HSTS 可选）
- [ ] `SEC-05` 出站 URL 守卫（私网、云元数据地址、跟随重定向时逐跳校验）
- [ ] `SEC-06` XML 解析限制（无实体、深度、大小）
- [ ] `SEC-07` JSON 解析大小与深度限制
- [ ] `SEC-08` 本地路径访问白名单
- [ ] `SEC-09` 上传文件类型与大小限制
- [ ] `SEC-10` SQL 视图参数校验〔审阅修正〕
- [ ] `SEC-11` 日志脱敏（密码、令牌、API Key、authkey）〔审阅修正〕
- [ ] `SEC-12` API 响应中的机密字段只写不读
- [ ] `SEC-13` 依赖漏洞扫描（cargo-audit、npm audit）
- [ ] `SEC-14` 模糊测试：XML、CQL、SLD、WKB、TIFF、KVP、MVT 解析
- [ ] `SEC-15` 对照 OWASP ASVS 的安全检查清单

## 49. 限流与资源治理 `QOS`
- [ ] `QOS-01` 全局并发上限
- [ ] `QOS-02` 分类并发池（render、tile-hit、wfs-export、wcs、process、admin）
- [ ] `QOS-03` 按 IP / 按用户的令牌桶
- [ ] `QOS-04` 排队超时，返回 429 / 503
- [ ] `QOS-05` 按服务配置请求超时
- [ ] `QOS-06` 单请求内存预算
- [ ] `QOS-07` 慢请求熔断
- [ ] `QOS-08` IP 黑白名单
- [ ] `QOS-09` 请求优先级（管理请求、已认证用户优先）

## 50. 可观测性 `OBS`
- [ ] `OBS-01` 结构化日志（JSON / 文本），按模块设置级别
- [ ] `OBS-02` 日志文件滚动与保留
- [ ] `OBS-03` 访问日志（耗时、字节数、缓存命中、用户）
- [ ] `OBS-04` Prometheus `/metrics`（各服务 QPS、延迟直方图、缓存命中率、连接池、内存、任务）
- [ ] `OBS-05` OpenTelemetry OTLP 导出（可选）
- [ ] `OBS-06` 实时请求流（SSE）
- [ ] `OBS-07` 慢请求剖析（查询 / 渲染 / 编码各阶段耗时）
- [ ] `OBS-08` 数据源慢查询记录（SQL 文本脱敏）
- [ ] `OBS-09` `/healthz` 与 `/readyz`
- [ ] `OBS-10` 系统信息（内存、CPU、磁盘、线程）
- [ ] `OBS-11` 请求历史存储与查询（对应原版 monitor 扩展，可选）

## 51. 审计 `AUD`
- [ ] `AUD-01` 审计日志（操作人、时间、操作、变更前后差异）
- [ ] `AUD-02` 登录与登录失败审计
- [ ] `AUD-03` ACL 拒绝事件审计（可采样）
- [ ] `AUD-04` 审计查询 API 与导出
- [ ] `AUD-05` 保留期策略

## 52. 前端基础 `UI`
- [ ] `UI-01` React 19 + Vite + TypeScript 工程
- [ ] `UI-02` Tailwind + shadcn/ui 组件库，暗色 / 亮色主题
- [ ] `UI-03` 路由
- [ ] `UI-04` 由 OpenAPI 生成的 API 客户端 + TanStack Query
- [ ] `UI-05` `PlatformAdapter`：Tauri 实现与浏览器降级实现（拖拽、文件对话框、密钥存储、托盘）〔审阅修正〕
- [ ] `UI-06` 登录页与认证状态管理
- [ ] `UI-07` 实例切换上下文（本地 / 多个远程）
- [ ] `UI-08` 全局错误处理与通知
- [ ] `UI-09` 表单框架，以及基于 JSON Schema 的动态表单（数据源参数）
- [ ] `UI-10` 虚拟滚动表格
- [ ] `UI-11` MapLibre 封装组件（离线资源、本地 glyphs / sprite）
- [ ] `UI-12` Monaco 封装（离线 worker；SLD、JSON、CQL2、SQL 语法高亮与补全）
- [ ] `UI-13` 国际化框架
- [ ] `UI-14` 快捷键与命令面板
- [ ] `UI-15` 可访问性（键盘操作、对比度、ARIA）
- [ ] `UI-16` 单元测试与组件测试
- [ ] `UI-17` 浏览器 E2E 测试
- [ ] `UI-18` 构建产物外链扫描（禁止外部 URL）〔审阅修正〕

## 53. 前端功能页面 `UIX`
- [ ] `UIX-01` 总览仪表盘（服务状态、指标、最近变更、告警）
- [ ] `UIX-02` 资源导航树（工作区 / Store / 图层 / 图层组 / 样式，懒加载、大目录分页、搜索）
- [ ] `UIX-03` 工作区管理
- [ ] `UIX-04` 数据源创建向导（选类型 → 填参数 → 测试连接 → 发布图层）
- [ ] `UIX-05` 图层编辑（基本信息、CRS 与边界计算、字段、维度、样式绑定、缓存、元数据、ACL 预览）
- [ ] `UIX-06` 图层组编辑（拖拽排序、嵌套、样式覆盖、边界计算）
- [ ] `UIX-07` 地图预览：MapLibre 矢量 / 服务端 WMS 栅格 / 卷帘对比 / 瓦片网格调试
- [ ] `UIX-08` 检测到无 GPU 时自动切换为服务端栅格预览〔审阅修正〕
- [ ] `UIX-09` 要素点选属性面板
- [ ] `UIX-10` 属性表（虚拟滚动、CQL2 筛选、排序、定位到地图、导出）
- [ ] `UIX-11` 要素编辑（可写数据源的几何与属性编辑）
- [ ] `UIX-12` 样式编辑器：可视化面板（填充、描边、标注、规则、比例尺）+ 代码视图（SLD / MapLibre）
- [ ] `UIX-13` 分级设色向导（字段、方法、色带、分类数）
- [ ] `UIX-14` 样式转换报告展示〔审阅修正〕
- [ ] `UIX-15` 样式实时预览，以服务端渲染为准〔审阅修正〕
- [ ] `UIX-16` 图例预览
- [ ] `UIX-17` 图标与字体资源管理
- [ ] `UIX-18` 服务配置页（WMS / WFS / WCS / WMTS / OGC API，全局与工作区）
- [ ] `UIX-19` 全局设置页
- [ ] `UIX-20` 安全管理：用户、角色、组、API Key、认证提供者
- [ ] `UIX-21` ACL 规则编辑器（列表、拖拽调整优先级、在地图上绘制围栏、规则测试器）
- [ ] `UIX-22` 切片缓存页（图层缓存配置、GridSet 编辑、预切片/清理任务、磁盘占用）
- [ ] `UIX-23` 任务中心（进度、日志、取消）
- [ ] `UIX-24` 日志查看器（实时、过滤）
- [ ] `UIX-25` 实时请求瀑布流与慢请求诊断
- [ ] `UIX-26` 演示页 / 请求构建器（WMS、WFS、WCS、OGC API；复制 URL；QGIS 连接说明）
- [ ] `UIX-27` 各协议服务地址一键复制
- [ ] `UIX-28` 导入中心（拖拽、上传进度、导入报告）
- [ ] `UIX-29` 同步发布界面（差异树、勾选、映射、执行、历史）
- [ ] `UIX-30` 迁移向导界面（选择原版 data_dir、查看报告）
- [ ] `UIX-31` 快照导入导出界面
- [ ] `UIX-32` 关于 / 版本 / 许可证页

## 54. 桌面端 `DSK`
- [ ] `DSK-01` Tauri v2 工程与最小化权限配置（capabilities）
- [ ] `DSK-02` 引擎子进程生命周期：应用启动时拉起 `gs-server` 子进程，崩溃后指数退避自动重启（决策 D-13）
- [ ] `DSK-03` 引擎二进制作为 Tauri sidecar（externalBin）随安装包分发，与服务端是同一个二进制（决策 D-13）〔审阅修正〕
- [ ] `DSK-04` 桌面壳生成会话令牌：经 stdin 交给引擎子进程（不放命令行参数），经 IPC 交给前端〔审阅修正〕
- [ ] `DSK-05` 原生拖拽文件/目录 → 注册图层
- [ ] `DSK-06` 原生文件 / 目录选择对话框
- [ ] `DSK-07` 系统托盘（启停服务、打开窗口、复制服务地址、退出）
- [ ] `DSK-08` 关闭到托盘；开机自启（可选）
- [ ] `DSK-09` 多数据目录配置档切换
- [ ] `DSK-10` 远程实例凭据存入系统钥匙串（Windows 凭据管理器、macOS Keychain、Linux Secret Service）
- [ ] `DSK-11` 局域网共享开关（绑定 0.0.0.0 时强制认证，可选 TLS）
- [ ] `DSK-12` 单实例锁
- [ ] `DSK-13` 深链接（可选）
- [ ] `DSK-14` 窗口状态记忆
- [ ] `DSK-15` 原生菜单
- [ ] `DSK-16` 崩溃日志本地保存
- [ ] `DSK-17` 自动更新：在线源 + 导入离线签名更新包〔审阅修正〕
- [ ] `DSK-18` Windows WebView2 离线安装模式（offlineInstaller 或 fixedRuntime）〔审阅修正〕
- [ ] `DSK-19` Linux AppImage / deb / rpm 的 WebKitGTK 依赖处理〔审阅修正〕
- [ ] `DSK-20` macOS 签名与公证
- [ ] `DSK-21` Windows 代码签名
- [ ] `DSK-22` 与外部 GIS 软件联动（复制 QGIS 连接；生成 `.qgs` 项目，可选）
- [ ] `DSK-23` 端口握手：引擎自选空闲端口，就绪后在 stdout 输出一行 JSON（端口、版本、PID）
- [ ] `DSK-24` 就绪等待与启动超时提示
- [ ] `DSK-25` 父进程退出时引擎随之退出：Windows Job Object、Linux `PR_SET_PDEATHSIG`、macOS 轮询父进程
- [ ] `DSK-26` “退出界面后保持本地服务运行”选项：引擎脱离父进程独立运行，下次打开界面时附着
- [ ] `DSK-27` 数据目录锁文件：同一数据目录只允许一个引擎，界面检测到已运行引擎时直接附着
- [ ] `DSK-28` 桌面壳与引擎版本兼容检查，不兼容时提示
- [ ] `DSK-29` 捕获引擎 stdout/stderr 并滚动保存
- [ ] `DSK-30` 引擎崩溃托盘提示，收集退出码与最近日志
- [ ] `DSK-31` 连续崩溃熔断，提供安全模式启动（禁用可选组件、目录只读）
- [ ] `DSK-32` 引擎重启后前端自动重连（更新地址与令牌、恢复 SSE、刷新查询缓存）
- [ ] `DSK-33` 可选：把本地引擎安装为系统服务，桌面端只做管控

## 55. 服务端 CLI 与部署 `SRV`
- [ ] `SRV-01` CLI 子命令：serve、service install/start/stop/uninstall/status、config validate/export/import、migrate-geoserver、db migrate/check/backup、user reset-admin、cache seed/truncate、crs lookup、version
- [ ] `SRV-02` Windows 服务支持
- [ ] `SRV-03` systemd 单元生成（含沙箱加固选项）
- [ ] `SRV-04` 优雅停机（SIGTERM、Ctrl-C、服务停止）
- [ ] `SRV-05` PID / 锁文件
- [ ] `SRV-06` 环境变量完整清单
- [ ] `SRV-07` 多阶段 Dockerfile（distroless / static）
- [ ] `SRV-08` amd64 / arm64 多架构镜像
- [ ] `SRV-09` 镜像变体：默认版 / gdal-ext 版
- [ ] `SRV-10` 非 root 运行，支持只读根文件系统
- [ ] `SRV-11` docker-compose 示例：单机 SQLite；PG + PostGIS + MinIO 集群
- [ ] `SRV-12` Helm Chart（Deployment、Service、Ingress、HPA、PDB、ConfigMap、Secret、PVC）
- [ ] `SRV-13` K8s 探针配置
- [ ] `SRV-14` 离线镜像导出说明
- [ ] `SRV-15` 反向代理配置示例（Nginx、Caddy、IIS）
- [ ] `SRV-16` 子进程运行模式 `serve --child`：从 stdin 读取会话令牌、stdout 输出就绪 JSON、检测父进程退出

## 56. 离线资产 `OFF`
- [ ] `OFF-01` 前端产物嵌入二进制，预压缩（br / gzip）并带 ETag
- [ ] `OFF-02` Monaco worker 本地化
- [ ] `OFF-03` MapLibre 及其 worker 本地化
- [ ] `OFF-04` 内置拉丁字形 glyphs PBF〔审阅修正〕
- [ ] `OFF-05` CJK 字形策略（localIdeographFontFamily / 按需生成）〔审阅修正〕
- [ ] `OFF-06` 服务端渲染回退字体（拉丁 + CJK 子集）
- [ ] `OFF-07` 默认 SVG 图标集
- [ ] `OFF-08` 离线轮廓底图（PMTiles）与默认底图样式
- [ ] `OFF-09` EPSG 注册表嵌入
- [ ] `OFF-10` OpenAPI 文档页离线
- [ ] `OFF-11` 构建期外链扫描，禁止 http(s) 外部引用〔审阅修正〕
- [ ] `OFF-12` 内置资产可被数据目录中的同名资源覆盖（字体、底图、图标）

## 57. 打包分发 `PKG`
- [ ] `PKG-01` 服务端：Windows zip / MSI，Linux tar.gz（gnu / musl）、deb、rpm
- [ ] `PKG-02` 桌面：Windows NSIS / MSI、macOS dmg、Linux AppImage / deb / rpm
- [ ] `PKG-03` 校验和与签名
- [ ] `PKG-04` 安装包附带 SBOM
- [ ] `PKG-05` 发布流水线（打 tag 触发、矩阵构建、上传产物）
- [ ] `PKG-06` 离线完整发布包（二进制 + 镜像 + 文档 + 示例数据）
- [ ] `PKG-07` 示例数据目录（对应原版 data/release）

## 58. 国际化 `I18N`
- [ ] `I18N-01` 前端中英文资源
- [ ] `I18N-02` 后端错误信息与 OGC 异常消息本地化
- [ ] `I18N-03` Capabilities 多语言（AcceptLanguages / Language 参数）
- [ ] `I18N-04` 日期与数字本地化格式
- [ ] `I18N-05` 翻译流程与缺失键检查

## 59. 文档 `DOC`
- [ ] `DOC-01` 用户手册（安装、桌面端、服务端、数据源、样式、服务、安全、缓存、集群）
- [ ] `DOC-02` 管理员手册（部署、备份、升级、调优、排障）
- [ ] `DOC-03` API 参考（由 OpenAPI 生成）
- [ ] `DOC-04` 从原版 GeoServer 迁移指南（概念对照、REST 映射、不支持项）
- [ ] `DOC-05` 样式支持矩阵（SLD 与 MapLibre 逐元素）
- [ ] `DOC-06` 协议支持矩阵（精确到参数）
- [ ] `DOC-07` 开发者文档（架构、各 crate 说明、如何扩展数据源/进程/输出格式）
- [ ] `DOC-08` 安全加固指南
- [ ] `DOC-09` 离线部署指南
- [ ] `DOC-10` 文档站点，可离线打包
- [ ] `DOC-11` FAQ 与故障排除

## 60. 测试与质量 `QA`
- [ ] `QA-01` 各 crate 单元测试
- [ ] `QA-02` 属性测试（CQL2、StyleIR 往返、WKB、CRS）
- [ ] `QA-03` 数据源一致性测试套件
- [ ] `QA-04` 像素快照回归（SSIM 阈值）
- [ ] `QA-05` 协议集成测试（每个操作的参数矩阵）
- [ ] `QA-06` OGC CITE（TeamEngine Docker）：wms11、wms13、wfs11、wfs20、wmts10、wcs20、ogcapi-features10、ogcapi-tiles10、gpkg、geotiff
- [ ] `QA-07` CITE 测试数据集加载器〔审阅修正〕
- [ ] `QA-08` 与原版 GeoServer 对照测试（同数据同请求，输出差异报告）
- [ ] `QA-09` 跨协议 ACL 一致性测试
- [ ] `QA-10` 集群多节点测试
- [ ] `QA-11` 迁移工具测试（多个原版版本的 data_dir 样本）
- [ ] `QA-12` 桌面端 E2E（Tauri WebDriver）
- [ ] `QA-13` 浏览器 E2E
- [ ] `QA-14` 长时间稳定性测试（内存、句柄泄漏）
- [ ] `QA-15` 客户端断连 / 取消测试〔审阅修正〕
- [ ] `QA-16` 故障注入（数据库断开、对象存储超时）
- [ ] `QA-17` 代码覆盖率统计
- [ ] `QA-18` Windows / Linux / macOS 测试矩阵
- [ ] `QA-19` 桌面子进程测试：崩溃自动重启、连续崩溃熔断、退出界面后附着、父进程被强杀后引擎退出

## 61. 性能基准 `PERF`
- [ ] `PERF-01` 微基准：CQL2 求值、WKB 解码、简化、MVT 编码、PNG/JPEG 编码、标注
- [ ] `PERF-02` 端到端压测：WMS GetMap、瓦片命中/未命中、WFS 导出、WCS
- [ ] `PERF-03` 与原版 GeoServer 同硬件对比报告
- [ ] `PERF-04` 冷启动、空载内存，以及万级 / 十万级图层下的启动时间与内存（验证规范中的目标值）〔审阅修正〕
- [ ] `PERF-05` 1 万图层批量 REST 导入耗时〔审阅修正〕
- [ ] `PERF-06` CI 持续基准回归（存档结果、阈值告警）
- [ ] `PERF-07` 性能调优指南
