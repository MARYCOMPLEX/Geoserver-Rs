# Estudio de Estilos cartográficos

El **Estudio de Estilos (Style Studio)** sustituye la edición manual de extensos documentos XML a ciegas por un entorno integrado que reúne **asistente visual de simbología graduada, editor profesional Monaco, conversión bidireccional SLD ↔ MapLibre con diagnóstico por regla, vista previa autoritativa del servidor en vivo y reversión de versiones**.

---

## Capturas reales de la interfaz (temas oscuro y claro)

### Tema oscuro

![Estudio de Estilos en tema oscuro](/images/es/06-style-studio-dark.webp)

### Tema claro

![Estudio de Estilos en tema claro](/images/es/07-style-studio-light.webp)

---

## Capacidades principales

1. **Núcleo unificado `StyleIR` y soporte nativo de dos formatos**:
   - Admite de forma nativa tanto **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** como **MapLibre Style Specification v8 (JSON)**.
   - Al editar y guardar se **preservan intactos el código fuente original y sus comentarios**, mientras el backend compila al instante el estilo hacia el modelo fuertemente tipado `StyleIR` para un renderizado de alta velocidad en `gs-render`.
2. **Conversión bidireccional SLD ↔ MapLibre con informe diagnóstico**:
   - Un botón en la barra de herramientas convierte en ambos sentidos entre SLD XML y MapLibre JSON.
   - Aplica la fórmula estándar OGC de 0,28 mm por píxel para la equivalencia exacta entre `ScaleDenominator` y niveles `Zoom`, y genera un **Conversion Report** estructurado que clasifica cada regla como `Exact` (conversión exacta), `Approximated` (equivalencia aproximada) o `Unsupported` (exclusiva del motor de servidor).
3. **Formularios visuales y asistente de simbología graduada**:
   - Permite configurar color de relleno, grosor de trazo, patrones discontinuos, tamaño de marcadores puntuales, tipografía y halo de etiquetas, y rampas de color (`ColorMap`) para modelos DEM ráster sin memorizar sintaxis XML.
   - Calcula automáticamente clasificaciones por intervalos iguales o cuantiles sobre atributos numéricos vectoriales (como población, superficie o altitud) para generar las reglas de color correspondientes.
4. **Editor de código Monaco integrado sin conexión**:
   - Incorpora Monaco Editor empaquetado 100 % sin conexión (con workers locales de XML, JSON y CQL2) y tipografía con ligaduras `JetBrains Mono Variable`, guardado rápido con `Ctrl+S`, resaltado de sintaxis y **subrayado de errores en línea** procedente del validador `gs-style`.
5. **Vista previa autoritativa en tiempo real y control de versiones**:
   - El panel derecho permite vincular cualquier capa real del catálogo para refrescar instantáneamente el mapa y la leyenda a través de `/api/v1/styles/preview` y `GetLegendGraphic`.
   - Cada guardado conserva una instantánea inmutable de la versión del estilo, habilitando la comparación de cambios y la reversión inmediata a cualquier estado anterior.
