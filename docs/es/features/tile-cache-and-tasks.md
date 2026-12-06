# Caché de teselas y centro de tareas en segundo plano

GeoServer-RS integra el motor de caché de teselas de alto rendimiento en Rust puro **`gs-tilecache`**, lo que proporciona aceleración cartográfica de alto caudal y gobernanza de trabajos asíncronos sin necesidad de desplegar instancias independientes de GeoWebCache ni clústeres Redis externos.

---

## 1. Gestión de caché de teselas (`/tile-cache`)

![Captura real de gestión de la caché de teselas](/images/es/13-tile-cache.webp)

### Características principales

- **Arquitectura de caché en dos niveles L1 + L2**:
  - **Caché L1 en memoria para teselas calientes**: basada en `moka` con política concurrente LRU/TinyLFU para respuestas en microsegundos ante peticiones frecuentes.
  - **Almacenamiento persistente L2**: compatible con directorios en disco local, archivos MBTiles o almacenamiento de objetos compatible con S3/MinIO a través de `object_store`.
- **Metateselas 3×3 y protección `Singleflight` contra estampidas**:
  - Ante un fallo inicial de caché, renderiza y recorta una metatesela unificada de 3×3, evitando tanto el corte de etiquetas en los bordes de tesela como la sobrecarga de CPU por renderizados redundantes en alta concurrencia.
- **Conjuntos de cuadrículas (`GridSets`) integrados**:
  - Incluye de forma nativa `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`) y el estándar `CGCS2000` (`EPSG:4490`), además de admitir definiciones personalizadas de cuadrículas espaciales.
- **Configuración por capa y operaciones inmediatas de precarga y vaciado**:
  - Permite definir por cada capa los formatos en caché (PNG, JPEG, WebP o teselas vectoriales MVT), los rangos de niveles de zoom y los filtros de parámetros, así como lanzar tareas de **precarga (`Seed`)** o **vaciado (`Truncate`)** parcial o total en un clic.
  - Cuando se producen inserciones, modificaciones o borrados mediante **WFS-T**, el motor invalida automáticamente las teselas correspondientes al cuadro delimitador de las geometrías afectadas.

---

## 2. Centro de tareas en segundo plano (`/tasks`)

![Captura real del centro de tareas en segundo plano](/images/es/14-tasks.webp)

- **Supervisión unificada de trabajos asíncronos**: centraliza el seguimiento de precargas (`Seed`), vaciados (`Truncate`), importaciones masivas de datos, migraciones heredadas y restauraciones de instantáneas.
- **Progreso y registros en tiempo real**: mediante SSE (*Server-Sent Events*) transmite en directo el porcentaje de avance, el recuento de teselas procesadas, el tiempo transcurrido y el registro estructurado de ejecución, permitiendo cancelar de forma segura tareas de larga duración mediante `CancellationToken` cooperativo sin fugas de recursos.
