# Migración desde Java GeoServer

GeoServer-RS mantiene una alta coherencia con el modelo de dominio espacial clásico (**Workspace / Store / Layer / LayerGroup / Style**) y con las rutas de los puntos de acceso OGC (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` y servicios virtuales por espacio de trabajo). Como resultado, los clientes cartográficos existentes —**QGIS, OpenLayers, MapLibre, Leaflet, Cesium o ArcGIS**— suelen poder conmutar sin modificar su código fuente.

Además, GeoServer-RS incluye el motor de migración automatizada en sala limpia `gs-migrator`, disponible tanto por línea de comandos como a través del **asistente gráfico de migración** en Studio.

---

## Proceso de migración en cuatro pasos

### Paso 1: preevaluación de solo lectura (`--dry-run`)

Se recomienda encarecidamente ejecutar primero `--dry-run` para generar un informe diagnóstico estructurado que verifique la reasignación de rutas, las conversiones de estilos y las posibles advertencias, sin alterar ningún dato del catálogo de destino:

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### Paso 2: reasignación de rutas y migración segura de credenciales

- **Reescritura de rutas de archivos**: utilice `--remap-path "PREFIJO_ANTIGUO=PREFIJO_NUEVO"` (puede especificarse varias veces) para actualizar automáticamente las rutas absolutas procedentes de `datastore.xml` y `coveragestore.xml`.
- **Contraseñas cifradas de almacenes de datos**: si el `data_dir` original protege las credenciales de bases de datos (como PostGIS) mediante un almacén de claves JCEKS, indique la variable de entorno que contiene la contraseña maestra con `--master-password-env LEGACY_MASTER_PW` (evitando así exponer secretos en el historial del shell). El motor las descifrará y las volverá a cifrar de inmediato con la clave maestra **AES-256-GCM** de GeoServer-RS.
- **Actualización transparente de contraseñas de usuario**: los resúmenes criptográficos heredados se importan marcados como históricos y se actualizan de forma transparente a **Argon2id** en el primer inicio de sesión válido de cada usuario.

### Paso 3: ejecución de la migración definitiva (CLI o asistente visual en Studio)

Mediante línea de comandos:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

También puede acceder a la vista **«Migración heredada»** en la aplicación de escritorio o en Web Studio, seleccionar el directorio origen, definir las reglas de reasignación de rutas e iniciar la importación en un clic mientras supervisa el recuento detallado de espacios de trabajo, almacenes de datos, capas, grupos de capas y estilos importados (véase [Sincronización de clúster, instantáneas y migración](/es/features/cluster-sync-and-snapshots)).

### Paso 4: verificación cartográfica y corte de tráfico

1. Revise cada entrada `EXACT`, `APPROXIMATED` o `UNSUPPORTED` en `migration-report.json` (por ejemplo, detalles sobre la conversión de estilos CSS/YSLD o plantillas FreeMarker).
2. Verifique en el **Estudio de Mapas** las capas y grupos de capas críticos, comprobando el CRS, el cuadro delimitador, la rotulación y la simbología.
3. Una vez validado el renderizado, redirija el proxy inverso o el DNS hacia GeoServer-RS.

---

## Decisiones deliberadas de arquitectura (revíselas antes de migrar)

Para preservar una base de código compacta, fuertemente tipada y segura por diseño, GeoServer-RS evita conscientemente replicar dos elementos heredados:

1. **API REST del plano de administración**: en lugar de emular los antiguos endpoints XML `/geoserver/rest/*`, proporciona la nueva API JSON fuertemente tipada **`/api/v1/*` bajo OpenAPI 3.1**, con autenticación obligatoria, control de concurrencia optimista mediante `ETag` / `If-Match` y respuestas de error RFC 7807. Consulte la tabla completa de equivalencias en [Guía técnica de migración (EN)](/MIGRATION_GUIDE).
2. **Protocolos obsoletos retirados**: no implementa los estándares en desuso **CSW 2.0.2**, **XML WPS 1.0/2.0** ni **WCS 1.0/1.1**. En su lugar se recomienda adoptar sus sucesores modernos: **OGC API Processes** y **WCS 2.0.1 / OGC API Coverages**.
