# Gestión del catálogo espacial (espacios de trabajo, almacenes, capas, grupos y recursos)

GeoServer-RS adopta el modelo consolidado de catálogo geoespacial en cuatro niveles —**Workspace → Store → Layer → LayerGroup**— y persiste sus metadatos de forma transaccional en **SQLite WAL** (instalaciones individuales y escritorio) o **PostgreSQL** (clústeres de alta disponibilidad). En la ruta de lectura utiliza `ArcSwap<CatalogSnapshot>` para ofrecer **lecturas concurrentes de instantáneas en nanosegundos completamente libres de bloqueos**.

---

## 1. Gestión de espacios de trabajo (`/workspaces`)

![Captura real de gestión de espacios de trabajo](/images/es/08-workspaces.webp)

- **Vinculación estricta de espacios de nombres**: cada espacio de trabajo se asocia a un `namespace_uri` único y expone automáticamente sus propios puntos de acceso virtuales (como `/geoserver/{workspace}/wms` y `/geoserver/{workspace}/wfs`).
- **Espacio de trabajo predeterminado y aislamiento (`isolated`)**: el espacio de trabajo predeterminado permite omitir el prefijo en las solicitudes OGC; el modo aislado restringe la visibilidad de sus recursos exclusivamente a su endpoint virtual dedicado, facilitando entornos multiinquilino.

---

## 2. Gestión de almacenes de datos (`/stores`)

![Captura real de gestión de almacenes de datos](/images/es/09-stores.webp)

- **Abstracción multimodal unificada**: gestiona desde una sola vista fuentes vectoriales, ráster, mosaicos de imágenes, archivos preteselados y servicios OGC remotos en cascada (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles y Cascading WMS/WMTS/WFS).
- **Prueba de conectividad e inspección nativa**: verifica conexiones en un clic, enumera automáticamente las tablas o coberturas disponibles en el origen y ejecuta la publicación masiva por lotes (`batch-publish`).
- **Protección cifrada de credenciales**: todas las contraseñas de bases de datos y claves de servicios externos se cifran con **AES-256-GCM** en almacenamiento y se enmascaran estrictamente en las respuestas API sin devolverse jamás en texto claro al frontend.

---

## 3. Gestión de capas (`/layers`)

![Captura real de gestión de capas](/images/es/10-layers.webp)

- **Búsqueda integral y filtrado multidimensional**: filtra al instante por espacio de trabajo, almacén de datos, tipo de capa (vectorial, ráster o teselas) y estado de habilitación, mostrando el nombre cualificado (`ws:layer`), el `CRS`, el estilo predeterminado y el estado de la extensión espacial.
- **Configuración avanzada de publicación**: la vista de detalle permite definir políticas de reproyección de CRS, recalcular los cuadros delimitadores nativos y geográficos (`compute-bounds`), habilitar dimensiones temporales o altimétricas (`TIME`/`ELEVATION`), restringir atributos expuestos y validar mediante expresiones regulares los parámetros de vistas SQL (`SQL View`).
- **Accesos directos integrados**: cada fila incluye enlaces inmediatos para abrir la capa en el **Estudio de Mapas** o editar su simbología en el **Estudio de Estilos**.

---

## 4. Gestión de grupos de capas (`/layer-groups`)

![Captura real de gestión de grupos de capas](/images/es/11-layer-groups.webp)

- **Composición de mapas base**: agrupa múltiples capas vectoriales, capas ráster o subgrupos en un orden de renderizado explícito para publicarlos como una única capa lógica.
- **Compatibilidad total con los 5 modos OGC LayerGroup**: admite `SINGLE` (capa compuesta única), `OPAQUE` (contenedor opaco), `NAMED` (árbol expandible), `CONTAINER` (contenedor jerárquico puro) y `EO` (observación de la Tierra), con vista previa compuesta en tiempo real y generación unificada de leyendas.

---

## 5. Biblioteca de iconos, símbolos y fuentes sin conexión (`/resources`)

![Captura real de biblioteca de iconos y fuentes sin conexión](/images/es/12-resources.webp)

- **Gestión centralizada de recursos cartográficos sin conexión**: aloja iconos puntuales SVG/PNG, fuentes tipográficas personalizadas `.ttf`/`.otf` y plantillas MiniJinja para respuestas `GetFeatureInfo`.
- **Garantía de renderizado sin glifos faltantes**: el motor combina automáticamente las fuentes gestionadas con las fuentes de respaldo de código abierto incrustadas dentro del motor tipográfico `cosmic-text`, y sirve localmente `/fonts/{fontstack}/{range}.pbf` y `/sprites/{style}` sin conexión externa.
