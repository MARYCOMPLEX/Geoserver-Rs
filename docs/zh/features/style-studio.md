# 样式配图工作室

**样式配图工作室（Style Studio）** 替代传统手写冗长 XML 并反复重启核验的配图流程，将 **可视化分级设色向导、离线 Monaco 代码编辑器、SLD 与 MapLibre 双向转换及诊断报告、服务端权威实时预览与版本历史回滚** 整合于统一工作区。

---

## 实机界面展示（深色与浅色双主题）

### 深色主题实机截图

![样式配图工作室深色主题](/images/zh/06-style-studio-dark.webp)

### 浅色主题实机截图

![样式配图工作室浅色主题](/images/zh/07-style-studio-light.webp)

---

## 核心功能特性

1. **统一 `StyleIR` 内核与双格式原生支持**：
   - 同时原生支持 **OGC SLD 1.0 / Symbology Encoding 1.1（XML）** 与 **MapLibre Style Specification v8（JSON）**。
   - 编辑与保存时**完整保留原始样式源码文本与注释**，后端即时编译为强类型中间表示 `StyleIR` 供 `gs-render` 执行渲染。
2. **SLD 与 MapLibre 双向转换与诊断报告**：
   - 支持在 SLD XML 与 MapLibre JSON 之间执行一键双向互转。
   - 严格遵循 OGC 0.28 mm 标准像素尺寸公式完成 `ScaleDenominator` 与 `Zoom` 精确换算，并输出结构化 **Conversion Report**，逐条标明每项规则属于 `Exact`（精确转换）、`Approximated`（近似映射）还是 `Unsupported`（仅服务端支持）。
3. **可视化表单与分级设色向导**：
   - 通过可视化表单直接配置填充色、描边宽度、虚线模板、点符号尺寸、中文注记字体与光晕（Halo），以及栅格 DEM 色带拉伸（ColorMap）。
   - 支持针对矢量数值属性字段（如人口、面积、高程）自动计算等间距或分位数分级色带并生成对应符号化规则。
4. **内置离线 Monaco 代码编辑器**：
   - 集成全离线打包的 Monaco Editor（含本地 XML / JSON / CQL2 Worker）及 `JetBrains Mono Variable` 等宽字体，支持 `Ctrl + S` 快捷保存、语法高亮与来自 `gs-style` 校验器的**行内错误波浪线定位**。
5. **服务端权威预览与版本回滚**：
   - 右侧预览面板可绑定任意真实图层，即时调用 `/api/v1/styles/preview` 与 `GetLegendGraphic` 刷新出图与图例。
   - 每次保存均自动生成不可变样式版本快照，支持对比历史差异并随时回滚至指定版本。

> 样式元素的详细映射边界与兼容性矩阵，请参阅 [样式引擎兼容性规范（EN）](/STYLE_COMPATIBILITY)。
