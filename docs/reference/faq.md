# 常见问题与排障 FAQ

## 安装与启动

### Q1：运行 GeoServer-RS 需要预先安装 Java、GDAL 或 PROJ 吗？
**不需要。** 默认构建为 100% 纯 Rust 静态链接单二进制，内置 `geo`、`i_overlay`、`proj4rs`（含离线 EPSG/CGCS2000 库）、`tiny-skia`、`cosmic-text` 及 SQLite。仅当你需要读取极少数冷门历史遥感/CAD 专有格式时，才需要通过 `--features gdal-ext` 可选开启 GDAL 适配器。

### Q2：首次启动无头服务端 `gs-server` 时忘记记下随机管理员密码怎么办？
执行以下 CLI 命令即可重新安全生成或通过环境变量重置 `admin` 密码（Argon2id 哈希落库）：

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### Q3：Windows 双击 `gs-desktop.exe` 没有弹出新窗口？
GeoServer-RS Desktop 采用单实例锁保护目录库安全。如果之前点击关闭窗口并开启了“托盘后台驻留”，双击 `gs-desktop.exe` 会自动唤醒并置顶原有窗口；你也可以在系统托盘右键图标选择 **「打开工作台」** 或 **「退出」**。

---

## 地图渲染与样式

### Q4：为什么 WMS 1.3.0 请求 `EPSG:4326` 时地图位置偏移或空白？
依据 OGC WMS 1.3.0 正式规范，`EPSG:4326` 的 `BBOX` 严格遵循 **纬度优先（`ymin,xmin,ymax,xmax`）**，而 WMS 1.1.1 与 `CRS:84` 为 **经度优先（`xmin,ymin,xmax,ymax`）**。GeoServer-RS 严格遵守 OGC 规范；如客户端习惯经度优先，请使用 `CRS=CRS:84` 或 `VERSION=1.1.1`。

### Q5：内网 Linux 容器渲染中文地图注记会出现“口口口”豆腐块吗？
**不会。** 引擎默认内嵌了紧凑回退字体并自动扫描宿主系统字体及 `<data_dir>/fonts/` 托管字体；同时你也可以在 Studio 的 **「图标与字体」** 页面上传思源黑体等自定义 `.ttf`/`.otf` 字体立即生效。

### Q6：样式预览中 MapLibre 画布与服务端 WMS 出图有细微文字位置差异正常吗？
**属于正常预期。** 浏览器端 MapLibre GL JS 采用 WebGL SDF 快速近似渲染，而服务端 `gs-render` 采用 `tiny-skia` + `cosmic-text` + `rstar` 精确碰撞避让（权威渲染）。请在 **地图工作台** 或 **样式配图** 中使用 **服务端权威预览 / 卷帘对比** 核验最终上线效果。

---

## 安全与迁移

### Q7：桌面端如何安全分享地图给局域网同事？
在 **系统设置** 或系统托盘中开启 **「局域网共享」** 后，`gs-server` 会将监听地址切换为 `0.0.0.0` 并**强制开启全接口鉴权**，防止未授权匿名访问；你可以前往 **「用户与密钥」** 页面为同事签发带最小权限作用域与过期时间的 API Key。

### Q8：从原版 Java GeoServer 迁移后，原有 QGIS / OpenLayers 代码需要改吗？
OGC 服务端点路径（`/geoserver/wms`、`/geoserver/wfs`、`/geoserver/wcs`、`/geoserver/gwc/service/wmts` 与工作区虚拟服务）保持兼容，地图客户端几乎零改动即可切换。仅原有的自动化管理脚本需从老旧 XML `/geoserver/rest/*` 迁移至强类型 JSON `/api/v1/*`。
