# 常见问题与排障 FAQ

## 安装与启动

### Q1：运行 GeoServer-RS 是否需要预先安装 Java、GDAL 或 PROJ？

**不需要。** 默认发行构建为纯 Rust 静态链接单二进制文件，内置 `geo`、`i_overlay`、`proj4rs`（含离线 EPSG 与 CGCS2000 坐标系库）、`tiny-skia`、`cosmic-text` 及 SQLite 引擎。仅当业务需要读取少数冷门历史遥感或专有矢量格式时，才需通过 `--features gdal-ext` 按需启用 GDAL 扩展驱动。

### Q2：首次启动无头服务端 `gs-server` 时未保存随机管理员口令，如何恢复访问？

执行以下 CLI 子命令即可重新生成或通过环境变量安全重置 `admin` 账户口令（以 Argon2id 哈希落库）：

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### Q3：在 Windows 环境双击 `gs-desktop.exe` 后未弹出新窗口，如何处理？

GeoServer-RS Desktop 启用单实例进程锁以保障本地目录库一致性。若此前关闭窗口时启用了「托盘后台运行」，再次双击 `gs-desktop.exe` 会自动唤醒并置顶既有窗口；也可右键点击系统托盘图标选择 **「打开工作台」** 或 **「退出」**。

---

## 地图渲染与样式

### Q4：为何 WMS 1.3.0 请求 `EPSG:4326` 时出现地图偏移或空白？

依据 OGC WMS 1.3.0 正式规范，`EPSG:4326` 的 `BBOX` 坐标参数严格遵循**纬度优先（`ymin,xmin,ymax,xmax`）**，而 WMS 1.1.1 及 `CRS:84` 采用**经度优先（`xmin,ymin,xmax,ymax`）**。GeoServer-RS 严格遵循上述规范；若上游客户端默认按经度优先传参，请改用 `CRS=CRS:84` 或指定 `VERSION=1.1.1`。

### Q5：内网 Linux 容器渲染中文地图注记时是否会出现缺字方块？

**不会。** 引擎默认内嵌紧凑型多语言回退字体，并在启动时自动扫描宿主机系统字体及 `<data_dir>/fonts/` 托管字体目录；管理员亦可在 Studio 的 **「图标与字体」** 页面上传思源黑体等自定义 `.ttf` / `.otf` 字体文件并即时生效。

### Q6：样式预览中 MapLibre 画布与服务端 WMS 出图存在细微注记位置差异，是否属于异常？

**属于预期行为。** 浏览器侧 MapLibre GL JS 采用 WebGL SDF 实时近似排版，而服务端 `gs-render` 基于 `tiny-skia`、`cosmic-text` 与 `rstar` 执行精确碰撞避让与权威渲染。建议在 **地图工作台** 或 **样式配图** 中切换至 **服务端权威预览** 或使用 **卷帘对比** 核验最终生产出图效果。

---

## 安全与迁移

### Q7：桌面端如何安全地将本地地图服务共享给局域网协作成员？

在 **系统设置** 或系统托盘中开启 **「局域网共享」** 后，`gs-server` 会将监听地址切换为 `0.0.0.0` 并**强制启用全接口认证**，阻断未授权匿名访问。管理员可前往 **「用户与密钥」** 页面为协作成员签发具备最小权限作用域与明确有效期的 API Key。

### Q8：从原版 Java GeoServer 迁移后，既有的 QGIS / OpenLayers 客户端代码是否需要修改？

OGC 服务端点路径（`/geoserver/wms`、`/geoserver/wfs`、`/geoserver/wcs`、`/geoserver/gwc/service/wmts` 及工作区虚拟服务）保持兼容，地图业务前端通常无需修改即可直接切流。仅既有的自动化管理脚本需要从旧版 XML `/geoserver/rest/*` 迁移至强类型 JSON `/api/v1/*` 管理接口。
