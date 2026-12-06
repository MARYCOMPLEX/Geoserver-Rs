# Introducción y ventajas clave

**GeoServer-RS** es un servidor geoespacial de código abierto de nueva generación y una estación de trabajo GIS de escritorio de doble modalidad, desarrollado desde cero en **Rust puro mediante una implementación de sala limpia (Clean-Room)**. Diseñado tanto para clústeres modernos nativos de la nube como para intranets gubernamentales y empresariales sin conexión a Internet, implementa de forma integral los protocolos clásicos de servicios geoespaciales OGC junto con las nuevas especificaciones OGC API, e incluye **GeoServer-RS Studio**, un entorno visual moderno, accesible y con temas claro y oscuro.

> [!NOTE] Declaración de sala limpia y licencia de código abierto
> GeoServer-RS es una implementación independiente de sala limpia (*Clean-Room*) escrita estrictamente a partir de los estándares públicos de OGC, **sin ninguna afiliación, derivación ni reutilización de código** respecto al proyecto oficial Java GeoServer de OSGeo (GPL-2.0). Se distribuye bajo doble licencia permisiva **Apache-2.0 OR MIT**, apta para uso comercial. Consulte la política de cumplimiento en [Política de sala limpia](/CLEAN_ROOM_POLICY).

---

## ¿Por qué elegir GeoServer-RS?

Los servidores GIS tradicionales basados en Java arrastran limitaciones conocidas en consumo de memoria, tiempos de arranque en frío, complejidad de despliegue sin conexión, coherencia entre nodos y experiencia de usuario en escritorio. GeoServer-RS aborda estos retos de ingeniería rediseñando por completo la arquitectura base:

| Dimensión | Servidor GIS Java tradicional | GeoServer-RS (Rust puro) |
| :--- | :--- | :--- |
| **Entorno de ejecución y dependencias** | Requiere JDK / Tomcat / JAI y bibliotecas dinámicas externas | **Binario único compilado estáticamente**, sin JVM ni bibliotecas dinámicas externas GDAL/PROJ por defecto (extensión opcional `gdal-ext`) |
| **Arranque y consumo de memoria** | Arranque en frío de 10–30 segundos y 1–2 GB de memoria heap en reposo | **Arranque en frío en milisegundos**, consumo en reposo de apenas decenas de MB y sin pausas de GC |
| **Despliegue en intranets sin conexión** | Suele exigir complementos externos y recursos web o tipografías alojados fuera | **Empaquetado 100 % sin conexión** (interfaz Studio, MapLibre, Monaco, fuentes abiertas, base EPSG y mapas base), con verificación CI de cero URL externas |
| **Modalidades de producto** | Únicamente panel de administración web | **Estación de trabajo de escritorio nativa (`gs-desktop`) + servidor sin interfaz gráfica (`gs-server`)**, con sincronización en un clic desde escritorio a clústeres de producción |
| **Catálogo y bloqueo concurrente** | Archivos XML dispersos en disco y bloqueos globales de configuración | **SQLite WAL / PostgreSQL** + lecturas atómicas sin bloqueos mediante `ArcSwap<CatalogSnapshot>`, con sincronización en tiempo real vía `LISTEN/NOTIFY` |
| **Ingeniería de estilos** | Edición manual de SLD en formularios de texto plano | Núcleo unificado `StyleIR`, **asistente visual de simbología graduada + conversión bidireccional SLD ↔ MapLibre + informe diagnóstico + vista previa autoritativa + reversión de versiones** |
| **Gobernanza de seguridad espacial** | Requiere instalar complementos externos como GeoFence | **Control de acceso espacial (Spatial ACL) integrado en el núcleo**, con filtrado CQL2 por fila, lista blanca de campos y recorte por cercado poligonal en WMS/WFS/WMTS/WCS/OGC API |
| **Licencia de código abierto** | GPL-2.0 (copyleft fuerte) | **Doble licencia Apache-2.0 / MIT** (amigable para integración comercial y desarrollos derivados) |

---

## Resumen de la pila tecnológica

- **Servicio asíncrono y plano de control**: `tokio`, `axum`, `tower`, `rustls` (recarga en caliente de certificados HTTPS integrada), OpenAPI 3.1 y documentación interactiva Scalar sin conexión.
- **Motor geoespacial en Rust puro**: `geo`, `i_overlay` (recorte de polígonos y operaciones booleanas de alto rendimiento), `rstar` (indexación espacial R-Tree y evitación de colisiones de etiquetas) y `proj4rs` (reproyección integrada con EPSG / CGCS2000).
- **Renderizado vectorial y ráster**: `tiny-skia` (renderizado vectorial con suavizado de bordes), `cosmic-text` (composición tipográfica multilingüe y rotulación a lo largo de líneas) y lectores nativos para GeoTIFF/COG, Shapefile, GeoPackage, FlatGeobuf, GeoParquet, PostGIS, PMTiles y MBTiles.
- **Motor integrado de caché de teselas (`gs-tilecache`)**: agrupación en metateselas 3×3 con protección `Singleflight` contra estampidas, caché L1 en memoria con `moka` + caché L2 en disco local, MBTiles o almacenamiento de objetos S3 (`object_store`), e invalidación automática tras transacciones WFS-T.
- **Envoltorio de escritorio e interfaz Studio**: aplicación nativa Tauri v2 (que supervisa un subproceso independiente `gs-server`) + React 19 + Tailwind CSS v4 + MapLibre GL JS + Monaco Editor + tipografía variable de código abierto sin conexión (`Inter Variable`, `Noto Sans SC Variable` y `JetBrains Mono Variable`).

---

## Próximos pasos

- ¿Desea poner en marcha el servidor y publicar su primera capa en 5 minutos? Consulte [Inicio rápido en 5 minutos](/es/guide/quick-start).
- ¿Quiere recorrer las pantallas reales de los 22 módulos funcionales? Consulte [Recorrido funcional completo](/es/features/overview).
- ¿Necesita decidir entre la estación de escritorio y el servidor, o combinar ambos? Consulte [Escritorio vs. servidor: doble modalidad](/es/guide/desktop-vs-server).
- ¿Planea migrar servicios existentes desde Java GeoServer? Consulte [Migración desde Java GeoServer](/es/guide/migration).
