# Registro de cambios

Esta página documenta la evolución funcional principal, las mejoras de arquitectura y las correcciones de seguridad de cada versión oficial de GeoServer-RS (siguiendo el formato [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/)).

---

## `v0.1.0` — 2026-12-06 (Primera versión preliminar completa de código abierto)

### Motor geoespacial principal (`gs-server` y 16 crates)
- **Núcleo geoespacial en Rust puro**: implementación completa de `gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api` y `gs-migrator`, sin JVM ni bibliotecas dinámicas externas por defecto.
- **Pila completa de protocolos OGC**: compatibilidad con WMS 1.1.1/1.3.0, WFS 1.1/2.0 (incluida escritura transaccional WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 y OGC API modernas (Features, Tiles, Maps, Styles, Coverages y Processes).
- **Caché de teselas integrada y protección de alta concurrencia**: incorporación de `gs-tilecache` (caché L1 `moka` + L2 en disco/MBTiles/S3, metateselas 3×3 con `Singleflight`, invalidación automática tras WFS-T) y lecturas de catálogo sin bloqueos mediante `ArcSwap<CatalogSnapshot>`.
- **Seguridad y control de acceso espacial ACL**: contraseñas con Argon2id, cadena de autenticación JWT / API Key / Basic / OIDC, control de acceso espacial en flujo (CQL2 por fila, lista blanca de columnas y recorte por cercado poligonal) y registro integral de auditoría.
- **Verificación de migración heredada**: validado con el conjunto clásico `data/release` de Java GeoServer, comprobando compatibilidad en espacios de trabajo, almacenes vectoriales y ráster, grupos de capas, estilos SLD y renderizado OGC.

### Estación de escritorio de doble modalidad e interfaz Studio 2.0 (`gs-desktop` y `ui/`)
- **Aplicación nativa Tauri v2**: supervisión de `gs-server --child` como subproceso independiente con intercambio seguro de token por `stdin`, registro local sin copia de archivos, residencia en la bandeja del sistema, recuperación de foco de ventana y uso compartido seguro en red local.
- **Interfaz moderna Studio 2.0**: 22 vistas funcionales completamente diseñadas con temas **Obsidian Dark** y **WCAG AA claro**, panel de inicio guiado en 3 pasos, barra lateral agrupada de 236 px, paleta global de comandos (`Ctrl+K`) y consola inferior de diagnóstico.
- **Fuentes variables de código abierto 100 % sin conexión**: empaquetado local de `Inter Variable` (con eje de tamaño óptico `opsz`), `Noto Sans SC Variable` y `JetBrains Mono Variable` (todas bajo licencia SIL OFL 1.1), verificadas por auditoría CI de cero enlaces externos.
- **Gestión de errores y tolerancia a fallos**: filtrado de respuestas HTML crudas de pasarelas no JSON y deduplicación de notificaciones Toast por tipo de error, evitando tormentas de avisos ante desconexiones o reinicios del backend.

### Documentación e ingeniería de código abierto
- Incorporación del sitio oficial de documentación estática basado en **VitePress** (`docs/`) y flujo automatizado de despliegue en **GitHub Pages** (`.github/workflows/docs.yml`), acompañado de 25 capturas reales en alta definición y documentación multilingüe de código abierto.
