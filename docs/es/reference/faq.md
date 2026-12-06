# Preguntas frecuentes y resolución de incidencias (FAQ)

## Instalación y arranque

### P1: ¿Es necesario instalar previamente Java, GDAL o PROJ para ejecutar GeoServer-RS?
**No.** La compilación predeterminada genera un binario único enlazado estáticamente 100 % en Rust puro, que ya incorpora `geo`, `i_overlay`, `proj4rs` (con la base EPSG/CGCS2000 sin conexión), `tiny-skia`, `cosmic-text` y SQLite. Solo si necesita leer formatos propietarios heredados muy poco frecuentes de teledetección o CAD deberá habilitar opcionalmente el adaptador GDAL con `--features gdal-ext`.

### P2: ¿Qué hago si olvidé guardar la contraseña inicial aleatoria de `admin` al arrancar `gs-server` por primera vez?
Ejecute el siguiente comando CLI para generar de forma segura una nueva contraseña o restablecerla mediante variable de entorno (almacenada con resumen Argon2id):

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### P3: Al hacer doble clic en `gs-desktop.exe` en Windows no se abre una nueva ventana, ¿por qué ocurre?
GeoServer-RS Desktop emplea un bloqueo de instancia única para proteger la integridad de la base de catálogo. Si anteriormente cerró la ventana con la opción «Mantener en segundo plano en la bandeja del sistema» activada, un nuevo doble clic en `gs-desktop.exe` restaura y trae al frente la ventana existente; también puede hacer clic derecho en el icono de la bandeja del sistema y elegir **«Abrir mesa de trabajo»** o **«Salir»**.

---

## Renderizado cartográfico y estilos

### P4: ¿Por qué una petición WMS 1.3.0 con `EPSG:4326` devuelve un mapa desplazado o en blanco?
De acuerdo con la especificación oficial OGC WMS 1.3.0, el parámetro `BBOX` para `EPSG:4326` sigue estrictamente el orden **latitud primero (`ymin,xmin,ymax,xmax`)**, mientras que WMS 1.1.1 y `CRS:84` utilizan **longitud primero (`xmin,ymin,xmax,ymax`)**. GeoServer-RS respeta de forma estricta el estándar OGC; si su cliente envía coordenadas con longitud primero, utilice `CRS=CRS:84` o `VERSION=1.1.1`.

### P5: ¿Aparecerán recuadros vacíos («tofu») al renderizar etiquetas con caracteres internacionales o CJK en contenedores Linux sin conexión?
**No.** El motor integra por defecto fuentes de respaldo compactas y explora automáticamente tanto las tipografías del sistema anfitrión como las fuentes gestionadas en `<data_dir>/fonts/`. Además, puede cargar fuentes personalizadas `.ttf` o `.otf` (como Noto Sans) desde la vista **«Iconos y fuentes»** en Studio con efecto inmediato.

### P6: ¿Es normal observar ligeras diferencias en la colocación de etiquetas entre el lienzo MapLibre y el renderizado WMS del servidor?
**Sí, es el comportamiento esperado.** En el navegador, MapLibre GL JS utiliza renderizado rápido aproximado mediante WebGL SDF, mientras que el motor de servidor `gs-render` ejecuta una composición autoritativa con `tiny-skia`, `cosmic-text` y evitación precisa de colisiones basada en `rstar`. Utilice la **vista previa autoritativa del servidor** o la **comparación por cortina** en el Estudio de Mapas o en el Estudio de Estilos para verificar el resultado definitivo de publicación.

---

## Seguridad y migración

### P7: ¿Cómo compartir mapas de forma segura desde la estación de escritorio con compañeros en la red local?
Al activar **«Uso compartido en LAN»** desde **Configuración del sistema** o desde la bandeja del sistema, `gs-server` cambia su escucha a `0.0.0.0` y **exige autenticación obligatoria en todos los endpoints**, impidiendo accesos anónimos no autorizados. Desde **«Usuarios y claves»** puede emitir API Keys con permisos mínimos y fecha de caducidad para cada colaborador.

### P8: Tras migrar desde Java GeoServer, ¿hay que reescribir las aplicaciones cliente en QGIS u OpenLayers?
Las rutas de servicios OGC (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` y los servicios virtuales por espacio de trabajo) se mantienen compatibles, por lo que los clientes cartográficos pueden conmutar prácticamente sin modificaciones. Únicamente los scripts de automatización administrativa que llamaban al antiguo `/geoserver/rest/*` en XML deberán adaptarse a la nueva API JSON fuertemente tipada `/api/v1/*`.
