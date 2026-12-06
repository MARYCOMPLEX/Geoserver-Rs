# Configuración de servicios, observabilidad y autenticación

Además de la gestión del catálogo y la producción cartográfica, GeoServer-RS Studio integra un panel operativo de grado de producción para gobernar parámetros por protocolo, supervisar la observabilidad en tiempo real, inspeccionar módulos cargados y gestionar el acceso multiinstancia.

---

## 1. Habilitación global y parámetros de servicios OGC (`/services`)

![Captura real de configuración de servicios OGC](/images/es/21-services.webp)

- **Gobernanza independiente por protocolo**: permite activar o desactivar por separado **WMS, WFS, WMTS, WCS y OGC API** (al deshabilitar un servicio, sus puntos de acceso devuelven inmediatamente `404 / ServiceDisabled`, reduciendo la superficie de exposición).
- **Cuotas y metadatos de servicio**: configura título, resumen, dimensiones máximas de píxeles por mapa, límite de entidades por página en WFS, políticas predeterminadas de suavizado y caché, con posibilidad de sobrescritura por espacio de trabajo.

---

## 2. Configuración global del sistema (`/settings`)

![Captura real de configuración global del sistema](/images/es/22-settings.webp)

- **Parámetros globales del sitio y operación**: centraliza la URL base de proxy externo (`proxy_base_url`), codificación de caracteres, precisión numérica, datos de contacto y cuotas predeterminadas de concurrencia y calidad de servicio (QoS).
- **Opciones exclusivas de la estación de escritorio**: en modo `gs-desktop`, permite gestionar múltiples perfiles locales de `data_dir`, habilitar la permanencia en segundo plano en la bandeja del sistema al cerrar la ventana y activar en un clic el **uso compartido seguro en red local (LAN)** protegido por autenticación obligatoria.

---

## 3. Monitorización operativa y observabilidad (`/observability`)

![Captura real del panel de observabilidad y diagnóstico](/images/es/23-observability.webp)

- **Panel de métricas en vivo**: recopila y grafica automáticamente peticiones por segundo (QPS), latencias P50/P95/P99, concurrencia activa, nivel de presupuesto de memoria, número de revisión del catálogo (`rev`) y estado del conjunto de conexiones de base de datos.
- **Endpoint nativo de Prometheus**: `/metrics` expone métricas estándar en formato de texto Prometheus listas para paneles Grafana; `/healthz` y `/readyz` se integran de forma nativa con sondas de Kubernetes.
- **Ajuste dinámico del nivel de registros sin reinicio**: permite modificar en caliente las directivas de filtrado de `tracing` desde la interfaz (por ejemplo, pasar temporalmente de `info` a `gs_render=debug,info`) para diagnosticar incidencias complejas de renderizado o SQL sin interrumpir el servicio.

---

## 4. Acerca de e inventario de módulos (`/about`)

![Captura real de la página Acerca de GeoServer-RS](/images/es/24-about.webp)

- Muestra de forma transparente la versión activa del motor, los indicadores de compilación habilitados, el estado del registro de módulos internos en Rust puro (saludable, degradado o desactivado), la declaración de doble licencia (`Apache-2.0 OR MIT`) y el aviso de implementación independiente de sala limpia.

---

## 5. Inicio de sesión con autenticación dual (`/login`)

![Captura real de la pantalla de inicio de sesión](/images/es/25-login.webp)

- Diseñada para servidores sin interfaz gráfica y clústeres remotos, admite acceso mediante **usuario y contraseña (Argon2id + JWT)** o mediante **API Key**. Al conectar desde la aplicación de escritorio al motor local integrado, el contenedor Tauri realiza el intercambio automático sin contraseña mediante un token de sesión transmitido de forma segura por `stdin`.
