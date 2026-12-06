# Referencia rápida de CLI y API `/api/v1`

El binario único `gs-server` incorpora una interfaz completa de línea de comandos para ejecutar el servicio, registrar servicios del sistema operativo, gestionar instantáneas de configuración, ejecutar migraciones heredadas, operar la base de datos, restablecer credenciales administrativas, precargar teselas y consultar definiciones EPSG sin conexión.

---

## 1. Referencia rápida de subcomandos CLI

| Comando | Descripción | Ejemplo habitual |
| :--- | :--- | :--- |
| `serve` | Inicia el servidor geoespacial HTTP/HTTPS junto con Web Studio integrado | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Instala, inicia, detiene o desinstala el servicio en Windows Service o Linux systemd | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Valida `geoserver.toml` o importa/exporta instantáneas YAML/JSON del catálogo | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Migra automáticamente un directorio `data_dir` de Java GeoServer | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Ejecuta migraciones de esquema, comprobaciones de integridad, copias en caliente y migración SQLite → PostgreSQL | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Crea o restablece cuentas locales de administrador (resumen Argon2id) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Inicia desde CLI la precarga (`Seed`) o vaciado (`Truncate`) de pirámides de teselas | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Consulta definiciones integradas de sistemas de coordenadas EPSG sin conexión (WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | Muestra versión, metadatos de compilación, características Cargo activas e inventario de módulos | `gs-server version` |

### Parámetros y variables de entorno habituales de `serve`

| Parámetro CLI | Variable de entorno | Valor predeterminado / Descripción |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Ruta del archivo de configuración `geoserver.toml` (opción global) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Directorio raíz del catálogo espacial, SQLite, registros y caché |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Dirección de escucha (por ejemplo, `127.0.0.1:8080` o `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Sobrescribe el puerto de escucha |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Rutas del certificado y clave privada HTTPS para `rustls` (con recarga en caliente) |
| `--safe-mode` | — | Arranca en modo seguro de solo lectura, deshabilitando extensiones opcionales para diagnóstico |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Nivel de filtrado de registros y formato de salida (`text` o `json`) |

---

## 2. Resumen del plano de administración `/api/v1/*`

Todos los endpoints del plano de administración cumplen el siguiente contrato común:
- **Autenticación obligatoria**: admite `Authorization: Bearer <JWT>`, `X-API-Key: <key>` o HTTP Basic (se prohíbe estrictamente el envío de tokens en parámetros de consulta URL).
- **OpenAPI 3.1 fuertemente tipado**: con el servicio en marcha, la especificación se sirve en `/api/v1/openapi.json` y la consola interactiva Scalar sin conexión en `/api/v1/docs`.
- **Errores normalizados y concurrencia optimista**: las respuestas de error siguen RFC 7807 (`application/problem+json`) con identificador `request_id`; las operaciones de escritura admiten control optimista `ETag` / `If-Match` y claves de idempotencia `Idempotency-Key`.

### Grupos principales de endpoints

| Grupo | Rutas representativas | Funcionalidad |
| :--- | :--- | :--- |
| **Autenticación y sesión** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Inicio de sesión con emisión de JWT, consulta del sujeto activo y roles |
| **Sistema y observabilidad** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Estado de salud, métricas, cambio dinámico del nivel de log y recarga de catálogo |
| **Catálogo espacial** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | Operaciones CRUD completas, prueba de conexión, listado de tablas nativas, publicación masiva y cálculo de extensión |
| **Motor de estilos** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | Validación SLD/MapLibre, informes de conversión, vista previa inmediata y reversión de versión |
| **Importación de datos** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Registro local sin copia en escritorio y carga web fragmentada reanudable |
| **Teselas y tareas** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Estadísticas de caché, conjuntos de cuadrículas, envío de precargas/vaciados y cancelación de trabajos |
| **Clúster e instantáneas** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Comparación y envío incremental a clústeres remotos, importación/exportación YAML y migración heredada |
| **Seguridad y ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | Gestión RBAC, definición y simulación de reglas de control de acceso espacial y consulta de auditoría |
| **Eventos en tiempo real** | `GET /api/v1/events/catalog` | Flujo SSE para cambios de revisión del catálogo y progreso de tareas en segundo plano |
