# Inicio rápido en 5 minutos

Tanto si desea ejecutar una **estación de trabajo GIS de escritorio** en su equipo personal como si necesita desplegar un **servidor geoespacial sin interfaz gráfica** en Linux o Windows, puede completar la instalación y publicar su primer servicio cartográfico estándar OGC en menos de 5 minutos.

---

## Opción 1: ejecutar la estación de trabajo de escritorio nativa (`gs-desktop`)

Ideal para cartógrafos GIS, analistas espaciales y flujos de desarrollo o depuración local. Se inicia con doble clic y gestiona automáticamente el motor geoespacial `gs-server` integrado en Rust puro, **sin necesidad de configurar cuentas, contraseñas ni puertos**.

### Compilación y ejecución desde el código fuente

Requisitos previos:
- **Rust** `1.85+` (el repositorio ya incluye `.cargo/config.toml`)
- **Node.js** `20+` y **pnpm** `9+`

```bash
# 1. Clonar el repositorio
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. Compilar el frontend 100 % sin conexión y ejecutar la auditoría de cero enlaces externos
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Compilar el motor geoespacial en Rust puro
cargo build --release -p gs-server

# 4. Compilar la estación de trabajo nativa Tauri v2
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Empaquetado del motor Sidecar integrado
> Al compilar `gs-desktop`, Tauri comprueba la presencia de `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`. Durante el desarrollo local, copie el binario recién compilado de `gs-server` en esa ruta para incrustarlo automáticamente en la aplicación de escritorio.

Una vez iniciada la aplicación de escritorio, se abrirá directamente el **panel guiado de inicio**, que permite publicar datos locales en 3 pasos:

1. Haga clic en **«Importar datos ahora»** y arrastre archivos `.shp`, `.gpkg`, `.tif`, `.geojson` o `.fgb` (la versión de escritorio admite **registro local sin copia**, publicando imágenes de gran volumen en milisegundos).
2. Abra el **«Estudio de Mapas»** para inspeccionar el renderizado en tiempo real, ajustar el orden de capas, utilizar la comparación por cortina y consultar atributos de entidades al hacer clic.
3. Ajuste la simbología en el **«Estudio de Estilos»** o exporte archivos estándar SLD / MapLibre JSON, y copie desde el panel de inicio las direcciones **WMS / WFS / WMTS / OGC API** listas para conectar en QGIS, OpenLayers o MapLibre.

---

## Opción 2: ejecutar el servidor sin interfaz gráfica en binario único (`gs-server`)

Recomendado para servidores de producción, contenedores Docker, clústeres de intranet y canalizaciones CI/CD.

```bash
# Iniciar el motor completo con Web Studio integrado y servicios OGC
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

En el primer arranque, el motor inicializa automáticamente el directorio `data_dir` (base de catálogo SQLite WAL y clave maestra AES-256-GCM) y muestra por `stderr` una contraseña de administrador inicial aleatoria de un solo uso:

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <contraseña-aleatoria-fuerte-de-un-solo-uso>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Una vez iniciado el servidor, quedan disponibles los siguientes puntos de acceso:

| Dirección | Descripción |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Consola web integrada **GeoServer-RS Studio** 100 % sin conexión |
| `http://127.0.0.1:8080/api/v1/docs` | Documentación interactiva **OpenAPI 3.1 (Scalar)** sin conexión |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | Documento de capacidades OGC WMS |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | Punto de entrada moderno OGC API Features |
| `http://127.0.0.1:8080/healthz` y `/metrics` | Sonda de estado y métricas Prometheus |

---

## Opción 3: despliegue inmediato con Docker

El repositorio incluye un `Dockerfile` multietapa listo para producción y plantillas de Compose en `deploy/docker/`:

```bash
cd deploy/docker
docker compose up -d
```

Para entornos de producción, se recomienda emplear PostgreSQL como base de datos de catálogo para habilitar el escalado horizontal sin estado con múltiples réplicas, junto con el Helm Chart (`deploy/helm/`) en Kubernetes. Consulte [Despliegue en producción y sin conexión](/es/reference/deployment).

---

## Probar rápidamente con datos de ejemplo integrados

Los directorios `assets/sample_data/` y `assets/sample_styles/` del repositorio incorporan datos de muestra 100 % de código abierto y sala limpia para pruebas inmediatas:

- **Datos vectoriales**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Datos ráster**: `sample_dem.tif` (modelo digital de elevaciones monobanda DEM), `sample_rgb.tif` (imagen satelital RGB de tres bandas)
- **Estilos cartográficos**: varios archivos de ejemplo en formatos SLD 1.0, SE 1.1 y MapLibre v8 JSON

Arrastre cualquiera de estos archivos a la página **Importar y publicar datos** y visualizará el mapa renderizado en el Estudio de Mapas en menos de 10 segundos.
