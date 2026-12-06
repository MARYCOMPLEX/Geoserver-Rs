# Recorrido funcional completo en ejecución real

Esta sección muestra los 22 módulos funcionales de GeoServer-RS Studio mediante **25 capturas de pantalla en alta definición tomadas directamente frente a una instancia real del motor geoespacial `gs-server` en Rust puro** (en temas claro y oscuro). Todos los espacios de trabajo, almacenes de datos, 24 capas vectoriales y ráster, 4 grupos de capas compuestos, 27 estilos SLD y 13 reglas de control de acceso espacial que aparecen en las capturas proceden de un servidor `gs-server` en ejecución real, **sin datos simulados ni peticiones a CDN externas**.

---

## Mapa de navegación de módulos

| Categoría | Vistas principales | Capacidades destacadas | Guía ilustrada |
| :--- | :--- | :--- | :--- |
| **Mesa de trabajo** | Panel de inicio, Importación de datos | Asistente inicial en 3 pasos, registro local sin copia por arrastre, copia rápida de URL OGC, temas claro y oscuro | [Ver detalles →](/es/features/dashboard-and-import) |
| **Cartografía y estilos** | Estudio de Mapas, Estudio de Estilos | Superposición multicapa en tiempo real, comparación por cortina, inspección a nivel de píxel, conversión bidireccional SLD ↔ MapLibre, asistente graduado | [Estudio de Mapas →](/es/features/map-studio) · [Estudio de Estilos →](/es/features/style-studio) |
| **Catálogo espacial** | Espacios de trabajo, Almacenes de datos, Capas, Grupos de capas, Iconos y fuentes | Gestión unificada de fuentes vectoriales/ráster/teselas, detección automática de CRS, cálculo de extensión, grupos compuestos y tipografía sin conexión | [Ver detalles →](/es/features/catalog-management) |
| **Teselas y operación** | Caché de teselas, Tareas en segundo plano | Caché multinivel L1/L2, metateselas 3×3, gestión de GridSets, precarga `Seed` / vaciado `Truncate` y registros de progreso en vivo | [Ver detalles →](/es/features/tile-cache-and-tasks) |
| **Sincronización y migración** | Sincronización de clúster, Migración heredada, Instantáneas de configuración | Sincronización incremental `Diff`/`Apply` desde escritorio a clúster remoto, migración directa de `data_dir` Java e instantáneas YAML GitOps | [Ver detalles →](/es/features/cluster-sync-and-snapshots) |
| **Depuración de protocolos** | Consola interactiva OGC | Generación interactiva de peticiones WMS / WFS / WCS / WMTS / OGC API con vista previa de mapas y respuestas GeoJSON/XML | [Ver detalles →](/es/features/ogc-protocols) |
| **Gobernanza de seguridad** | Control de acceso espacial ACL, Centro de seguridad | Usuarios/roles/API Keys RBAC, recorte por cercado poligonal y CQL2 por fila, simulador de reglas y registros de auditoría | [Ver detalles →](/es/features/security-and-acl) |
| **Monitorización y ajustes** | Servicios, Configuración del sistema, Observabilidad, Acerca de, Acceso | Activación y cuotas por protocolo, métricas Prometheus, ajuste en caliente del nivel de logs e inicio de sesión dual | [Ver detalles →](/es/features/observability-and-settings) |

---

## Diseño de doble tema claro y oscuro

GeoServer-RS Studio incorpora dos sistemas completos de tokens de diseño —**Obsidian Dark (`#080C12`)** y **Daylight de alto contraste WCAG AA (`#F3F5F8`)**— junto con fuentes variables de código abierto empaquetadas localmente (`Inter Variable`, `Noto Sans SC Variable` y `JetBrains Mono Variable`), con conmutación instantánea y sin parpadeos desde la barra superior:

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/es/01-dashboard-dark.webp" alt="Panel de inicio en tema oscuro" />
    <div class="gs-shot-caption">Tema Obsidian Dark (diseñado para sesiones prolongadas de edición cartográfica)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/es/02-dashboard-light.webp" alt="Panel de inicio en tema claro" />
    <div class="gs-shot-caption">Tema claro WCAG AA (alta legibilidad en entornos de oficina iluminados)</div>
  </div>
</div>

---

## Atajos globales de productividad

- **Paleta de comandos global (`Ctrl + K` / `Cmd + K`)**: accesible desde cualquier vista para buscar de forma difusa capas, estilos, espacios de trabajo y módulos y saltar directamente al recurso deseado.
- **Selector superior de instancias**: en la estación de escritorio permite alternar en un clic entre el **motor local integrado** y cualquier cantidad de **instancias remotas `gs-server` de pruebas o producción**.
- **Barra de estado en tiempo real**: muestra permanentemente el estado de conexión con el motor, la revisión actual del catálogo (`rev`), el CRS activo, las coordenadas del cursor, el nivel de zoom y un acceso rápido a la **consola de diagnóstico en vivo**.
