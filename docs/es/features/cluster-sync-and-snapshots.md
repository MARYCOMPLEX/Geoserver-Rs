# Sincronización de clúster, migración heredada e instantáneas de configuración

Para cubrir todo el ciclo de vida de los datos espaciales empresariales —**«migración heredada → edición cartográfica en escritorio → publicación en clúster de producción → respaldo y reversión GitOps»**—, GeoServer-RS incorpora de serie tres herramientas operativas de ingeniería.

---

## 1. Sincronización de clúster e instancias remotas (`/sync`)

![Captura real de sincronización de clúster e instancias remotas](/images/es/15-sync.webp)

- **Comparación declarativa (`Diff`)**: tras seleccionar una instancia remota `gs-server` desde el escritorio o un nodo controlador, el sistema calcula automáticamente las diferencias estructuradas (altas, modificaciones, bajas y conflictos) en espacios de trabajo, almacenes de datos, capas, grupos de capas, estilos y reglas ACL.
- **Protección optimista ante conflictos y envío atómico**: emplea números de revisión de catálogo y `ETag` para detectar cambios remotos concurrentes y evitar sobrescrituras accidentales en producción; tras revisar el plan de cambios, `Apply` publica la actualización incremental y registra el historial completo de sincronizaciones para auditoría y trazabilidad.

---

## 2. Asistente de migración desde Java GeoServer (`/migration`)

![Captura real del asistente de migración desde Java GeoServer](/images/es/16-migration.webp)

- **Análisis automático de `data_dir`**: interpreta en sala limpia espacios de trabajo, espacios de nombres, almacenes vectoriales y ráster, capas, grupos de capas, estilos SLD, reglas de seguridad y configuraciones GWC del directorio original.
- **Flujo seguro orientado a la preevaluación**:
  - Permite activar primero el **modo de preevaluación `Dry-Run`** para inspeccionar visualmente el inventario de entidades a importar, las reglas de reasignación de rutas (`PREFIJO_ANTIGUO=PREFIJO_NUEVO`) y el diagnóstico de cualquier conversión aproximada o elemento no compatible.
  - Una vez confirmado el informe, inicia la importación definitiva en un clic sin escribir scripts manuales.

---

## 3. Instantáneas de configuración y reversión GitOps (`/snapshots`)

![Captura real de instantáneas de configuración y reversión GitOps](/images/es/17-snapshots.webp)

- **Instantáneas declarativas legibles**: exporta con ordenación determinista todo el catálogo espacial actual (espacios de trabajo, definición de almacenes, capas, grupos de capas, estilos y ajustes de servicios) a un archivo **YAML / JSON**, apto para revisión de código y control de versiones en Git.
- **Saneamiento seguro de secretos y estrategias flexibles de importación**: la exportación omite por defecto los secretos en texto claro; al restaurar o clonar entre entornos puede elegirse entre `Skip` (omitir existentes), `Overwrite` (sobrescribir) o `Fail` (detener ante conflicto), reconstruyendo un catálogo completo en segundos ante desastres o despliegues en nuevos centros de datos.
