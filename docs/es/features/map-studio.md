# Estudio de Mapas interactivo

El **Estudio de Mapas (Map Studio)** ofrece un lienzo unificado para la inspección cartográfica diaria, la verificación de superposición multicapa y la consulta de atributos de entidades. Combina **MapLibre GL JS** empaquetado localmente sin conexión con teselas **WMS / MVT** generadas en tiempo real por el motor `gs-render` en Rust puro, admitiendo tanto aceleración por hardware GPU como respaldo automático al renderizado autoritativo del servidor en entornos sin GPU.

---

## Capturas reales de la interfaz (temas oscuro y claro)

### Tema oscuro

![Estudio de Mapas interactivo en tema oscuro](/images/es/04-map-studio-dark.webp)

### Tema claro

![Estudio de Mapas interactivo en tema claro](/images/es/05-map-studio-light.webp)

---

## Capacidades principales

1. **Superposición multicapa y control de visibilidad en tiempo real**:
   - El árbol de capas izquierdo permite activar o desactivar cualquier capa vectorial, ráster o grupo de capas publicado, reordenar la pila de dibujo, ajustar la opacidad, cambiar el estilo vinculado y encuadrar la vista sobre la extensión de la capa (*Zoom to Layer*).
2. **Comparación por cortina (`Swipe`) entre vista cliente y renderizado autoritativo del servidor**:
   - Permite activar una cortina deslizante vertical para comparar lado a lado distintas versiones de estilo de una misma capa o contrastar teselas vectoriales WebGL frente al renderizado WMS autoritativo generado por `tiny-skia` en el servidor, garantizando fidelidad píxel a píxel antes de pasar a producción.
3. **Inspección de atributos a nivel de píxel (`GetFeatureInfo`)**:
   - Al hacer clic sobre cualquier entidad del lienzo, se emite automáticamente una petición OGC WMS `GetFeatureInfo` (el servidor amplía dinámicamente el radio de búsqueda según el tamaño de la simbología aplicada y admite tanto entidades vectoriales como muestreo de valores de banda ráster), mostrando una tabla estructurada en el panel flotante derecho.
4. **Filtrado dinámico en vivo con CQL2**:
   - Sin modificar los datos subyacentes ni crear capas duplicadas, es posible introducir expresiones estándar `CQL2` (como `PERSONS > 5000000` o predicados espaciales `S_INTERSECTS(...)`) para filtrar al instante las entidades visibles en el lienzo.
5. **Visor GIS HUD flotante y compartición rápida**:
   - Muestra en tiempo real el sistema de referencia de coordenadas activo (por ejemplo, `EPSG:3857` o `EPSG:4326`), las coordenadas del cursor, el denominador de escala OGC y el nivel de zoom.
   - Incluye copia en un clic de enlaces WMS / WMTS / XYZ / TileJSON correspondientes a la vista actual, así como exportación directa a proyectos nativos de **QGIS (`.qgs`)** listos para abrir en QGIS.
