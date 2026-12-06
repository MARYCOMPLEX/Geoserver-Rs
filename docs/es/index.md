---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Servidor geoespacial de código abierto en Rust puro · Estación de trabajo GIS de doble modalidad"
  tagline: "Sin JVM · Sin bibliotecas dinámicas externas · 100 % operativo sin conexión · Compatible con OGC WMS / WFS / WMTS / WCS y OGC API modernas · Studio integrado con temas claro y oscuro"
  image:
    src: /logo.svg
    alt: Logotipo de GeoServer-RS
  actions:
    - theme: brand
      text: Inicio rápido en 5 minutos →
      link: /es/guide/quick-start
    - theme: alt
      text: Recorrido funcional completo (25 capturas)
      link: /es/features/overview
    - theme: alt
      text: Arquitectura y matriz de protocolos
      link: /es/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Núcleo geoespacial de alto rendimiento en Rust puro
    details: Reconstruido de extremo a extremo sobre Tokio + Axum, tiny-skia, cosmic-text, geo, i_overlay y proj4rs. Arranque en frío en milisegundos, sin sobrecarga de memoria de la JVM ni pausas de recolección de basura; un solo proceso sostiene renderizado cartográfico y distribución de entidades en flujo de alta concurrencia.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: "Doble modalidad: estación de trabajo de escritorio y clúster de servidores"
    details: Un único motor impulsa tanto la estación de trabajo nativa de escritorio con Tauri v2 (publicación local sin copia, importación por arrastrar y soltar, motor Sidecar integrado) como el servidor sin interfaz gráfica en binario único y clústeres escalables horizontalmente en Kubernetes, con sincronización incremental hacia producción en un clic.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100 % preparado para intranets sin conexión
    details: La interfaz Studio, MapLibre GL, el editor Monaco, fuentes variables de código abierto sin conexión, la base de sistemas de coordenadas EPSG (incluido CGCS2000), la biblioteca básica de símbolos y los mapas base de referencia se incrustan en el binario único, verificados mediante auditoría CI sin enlaces externos para entornos gubernamentales, empresariales y redes aisladas.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Pila completa de protocolos OGC clásicos y modernos
    details: Cobertura integral de WMS 1.1.1/1.3.0, WFS 1.1/2.0 (incluida edición transaccional WFS-T), WMTS 1.0/XYZ/TMS/TileJSON y WCS 2.0.1, junto con las especificaciones modernas OGC API Features, Tiles, Maps, Styles, Coverages y Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Estudio de Estilos bidireccional SLD ↔ MapLibre
    details: Articulado en torno a un núcleo unificado StyleIR, permite la conversión bidireccional entre SLD 1.0 / SE 1.1 y MapLibre v8 JSON con informe diagnóstico por regla; incorpora asistente de simbología graduada, vista previa autoritativa del servidor en tiempo real, comparación por cortina y reversión de versiones en un clic.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Control de acceso espacial en el núcleo y seguridad de confianza cero
    details: Integra de forma nativa RBAC, autenticación JWT / API Key / OIDC y una matriz de control de acceso espacial en flujo continuo con filtrado CQL2 a nivel de fila, listas blancas de atributos y recorte por cercado espacial poligonal, aplicada de manera uniforme en todos los protocolos OGC con trazabilidad completa de auditoría.
---

<div class="gs-hero-showcase">
  <img src="/images/es/01-dashboard-dark.webp" alt="Captura real del panel de inicio de GeoServer-RS Studio en tema oscuro" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">Motor geoespacial modular en Rust puro</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Despliegue en binario único · 100 % sin conexión</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 módulos</div>
      <div class="gs-metric-label">Interfaz moderna Studio con temas claro y oscuro</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Doble licencia permisiva e implementación en sala limpia</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/es/04-map-studio-dark.webp" alt="Captura real del Estudio de Mapas interactivo" />
      <div class="gs-shot-caption">Estudio de Mapas interactivo: superposición de capas, visor HUD de escala, inspección en tiempo real y comparación por cortina</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/es/06-style-studio-dark.webp" alt="Captura real del Estudio de Estilos cartográficos" />
      <div class="gs-shot-caption">Estudio de Estilos: editor Monaco, conversión bidireccional SLD ↔ MapLibre y vista previa en vivo</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/es/02-dashboard-light.webp" alt="Captura real del tema claro diurno" />
      <div class="gs-shot-caption">Tema claro WCAG AA: cambio instantáneo entre modo claro y oscuro con tipografía variable sin conexión</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/es/19-acl-studio.webp" alt="Captura real de la matriz de control de acceso espacial ACL" />
      <div class="gs-shot-caption">Control de acceso espacial ACL: filtrado CQL2 por fila, lista blanca de campos y simulador de reglas</div>
    </div>
  </div>
</div>
