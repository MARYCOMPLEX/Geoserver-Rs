# 样式配图工作室

**样式配图工作室（Style Studio）** 彻底告别了手写冗长 XML 且“盲改重启”的传统配图体验，将 **可视化分级设色向导、Monaco 专业代码编辑器、SLD ↔ MapLibre 双向无损/有损转换诊断、权威服务端实时渲染预览与版本历史回滚** 融合于同一工作区。

---

## 实机界面展示（深色 / 浅色双主题）

### 深色主题实机截图

![样式配图工作室深色主题](/images/06-style-studio-dark.png)

### 浅色主题实机截图

![样式配图工作室浅色主题](/images/07-style-studio-light.png)

---

## 核心功能亮点

1. **统一 `StyleIR` 内核与双格式原生支持**：
   - 同时支持 **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** 与 **MapLibre Style Specification v8 (JSON)**。
   - 编辑与保存时**完整保留原始源码文本与注释**，后端即时编译为强类型 `StyleIR` 供 `gs-render` 高速渲染。
2. **SLD ↔ MapLibre 一键互转与转换诊断报告**：
   - 点击工具栏转换按钮即可在 SLD XML 与 MapLibre JSON 间双向互转。
   - 自动遵循 OGC 0.28 mm 标准像素公式完成 `ScaleDenominator ↔ Zoom` 精确换算，并输出结构化 **Conversion Report**（清晰标明每一条规则属于 `Exact` 精确转换、`Approximated` 近似映射还是 `Unsupported` 仅服务端支持）。
3. **可视化表单与分级设色向导**：
   - 无需记住 XML 标签语法，即可通过可视化表单调整填充色、描边宽度、虚线样式、点符号大小、中文注记字体与光晕（Halo），以及栅格 DEM 色带拉伸（ColorMap）。
   - 支持针对矢量数值字段（如人口、面积、高程）自动计算等间距/分位数分级色带并生成对应样式规则。
4. **内置离线 Monaco 代码编辑器**：
   - 集成 100% 离线打包的 Monaco Editor（含本地 XML/JSON/CQL2 Worker）与 `JetBrains Mono Variable` 连字字体，支持 `Ctrl+S` 快捷键保存、语法高亮与来自 `gs-style` 校验器的**行内波浪线错误定位**。
5. **实时服务端预览与版本回滚**：
   - 右侧预览区支持绑定任意真实图层即时调用服务端 `/api/v1/styles/preview` 与 `GetLegendGraphic` 刷新出图与图例。
   - 每次保存自动留存不可变样式版本快照，支持随时对比差异并一键回滚到历史版本。
