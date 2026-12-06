# Panel de inicio guiado e importación inmediata de datos

GeoServer-RS Studio rediseña por completo la curva de aprendizaje de un servidor geoespacial: prescinde de los menús heredados con formularios anidados y ofrece desde la entrada un **flujo guiado en tres pasos: «Importar datos → Explorar y estilizar → Publicar servicios estándar»**.

---

## 1. Panel de inicio (temas claro y oscuro)

### Captura real en tema oscuro

![Panel de inicio de GeoServer-RS Studio en tema oscuro](/images/es/01-dashboard-dark.webp)

### Captura real en tema claro

![Panel de inicio de GeoServer-RS Studio en tema claro](/images/es/02-dashboard-light.webp)

### Distribución funcional de la interfaz

1. **Navegación lateral agrupada (ancho fijo de 236 px)**:
   - **Mesa de trabajo**: Panel de inicio, Importar y publicar datos, Estudio de Mapas, Estudio de Estilos.
   - **Datos espaciales**: Espacios de trabajo, Almacenes de datos, Capas, Grupos de capas, Iconos y fuentes.
   - **Servicios y operación**: Caché de teselas, Tareas en segundo plano, Sincronización de clúster, Migración heredada, Instantáneas de configuración, Consola OGC.
   - **Gobernanza del sistema**: Control de acceso espacial, Usuarios y claves, Servicios y configuración, Monitorización y Acerca de.
2. **Tarjetas superiores de inicio rápido en 3 pasos**:
   - **Paso 1 (Importar datos cartográficos locales)**: acceso directo al asistente de arrastre y registro sin copia; permite soltar archivos directamente sobre la tarjeta para iniciar la publicación.
   - **Paso 2 (Explorar el mapa y perfeccionar estilos)**: acceso directo al Estudio de Mapas interactivo o al Estudio de Estilos.
   - **Paso 3 (Publicar y distribuir)**: acceso inmediato a la consola de depuración OGC y a la sincronización de clúster.
3. **Indicadores clave de estado operativo (cuatro tarjetas simétricas)**: resumen en tiempo real de espacios de trabajo y almacenes de datos, capas publicadas junto a la revisión de catálogo (`rev`), total de estilos disponibles y tasa de acierto y ocupación de la caché de teselas integrada.
4. **Mis capas espaciales y direcciones estándar de servicio (dos columnas 50/50)**:
   - A la izquierda se listan las capas recientes más activas para abrir su vista previa en el Estudio de Mapas en un clic.
   - A la derecha se ofrecen los endpoints estándar **WMS 1.3.0 / WFS 2.0.0 / WMTS 1.0.0 / OGC API Features** con botón de copia rápida para pegar directamente en QGIS, OpenLayers, MapLibre o Leaflet.

---

## 2. Importación inmediata y registro local sin copia (`/import`)

![Captura real del asistente de importación inmediata de datos](/images/es/03-import-wizard.webp)

### Formatos de datos admitidos (Rust puro por defecto, sin GDAL)

| Categoría | Formatos compatibles | Observaciones técnicas |
| :--- | :--- | :--- |
| **Archivos vectoriales** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Inferencia automática del esquema de atributos, tipo de geometría y referencia espacial (incluida la detección de codificación en `.prj` / `.cpg`) |
| **Imágenes ráster** | GeoTIFF / COG (`.tif`/`.tiff`), directorios ImageMosaic | Compatibilidad con RGB multibanda, elevación DEM monobanda, pirámides de vistas generales y transparencia NoData |
| **Paquetes preteselados** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Entrega directa de teselas vectoriales o ráster sin rerenderizado |
| **Bases de datos espaciales** | PostgreSQL / PostGIS | Conexión directa desde Almacenes de datos con lectura en flujo para tablas masivas y escritura transaccional WFS-T |

### Mecanismo dual de importación: escritorio vs. navegador web

- **Estación de trabajo de escritorio (`gs-desktop`) — Registro local sin copia**: al arrastrar o seleccionar archivos GeoTIFF o GeoPackage locales de varios gigabytes, Tauri remite directamente la ruta nativa del sistema para registrarla **sin duplicar el archivo ni consumir el doble de espacio en disco**, completando la publicación en segundos.
- **Navegador web — Carga fragmentada reanudable**: mediante `/api/v1/import/uploads` con carga por bloques y verificación SHA-256, descomprime automáticamente archivos ZIP de Shapefile y ejecuta en una sola operación la creación del almacén, el cálculo del cuadro delimitador y la publicación de la capa.
