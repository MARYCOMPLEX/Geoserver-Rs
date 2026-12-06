# Centro de seguridad y control de acceso espacial (Spatial ACL)

En plataformas geoespaciales gubernamentales y corporativas no basta con autorizar o denegar el acceso global a una capa; con frecuencia es imprescindible restringir que **«un técnico territorial únicamente visualice las entidades situadas dentro del polígono de su demarcación y sin acceso a columnas sensibles»**. GeoServer-RS incorpora de forma nativa en su núcleo la autenticación **RBAC** y el motor en flujo continuo de **control de acceso espacial (`gs-security`)**, aplicándolo de forma uniforme y descendente sobre todos los protocolos OGC.

---

## 1. Matriz de control de acceso espacial y simulador de reglas (`/acl`)

![Captura real de la matriz de control de acceso espacial ACL](/images/es/19-acl-studio.webp)

### Control espacial granular en cuatro dimensiones

1. **Coincidencia de sujetos y recursos**: define reglas ordenadas por prioridad según rol (`Role`), espacio de trabajo (`Workspace`), capa concreta (`Layer`), protocolo (WMS, WFS, WMTS, WCS, OGC API) y acción (`Read`, `Write`, `Admin`), con reordenación directa mediante arrastrar y soltar.
2. **Filtrado CQL2 a nivel de fila**: asocia expresiones estándar CQL2 a cada regla (por ejemplo, `region_code = '3301' AND status = 'PUBLIC'`), que el motor inyecta obligatoriamente al consultar bases de datos o recorrer archivos en flujo.
3. **Lista blanca de atributos (`Column Allowlist`)**: selecciona exactamente qué columnas pueden exponerse; los campos restringidos (como identificadores personales o códigos internos) se suprimen en `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo` y la codificación de teselas MVT.
4. **Recorte por cercado espacial poligonal (`Spatial Fence Clipping`)**: delimita el área autorizada mediante un polígono WKT o GeoJSON; las geometrías vectoriales que cruzan el límite se recortan automáticamente antes de su emisión mediante `i_overlay` en Rust puro, y los mapas o coberturas ráster se renderizan exclusivamente dentro del perímetro autorizado.
5. **Simulador integrado de reglas (`ACL Test Simulator`)**: dado un rol, una capa de destino, una operación de protocolo y un punto de coordenadas de prueba, calcula al instante qué regla coincide, el veredicto final (`ALLOW` / `DENY`), el filtro CQL2 efectivo y el conjunto de campos visibles, evitando errores de configuración antes de activar políticas.

---

## 2. Centro de seguridad: usuarios, roles, API Keys y auditoría (`/security`)

![Captura real del centro de seguridad](/images/es/20-security.webp)

- **Gestión de usuarios y roles**: todas las contraseñas locales se almacenan mediante resúmenes **Argon2id** resistentes a ataques por fuerza bruta en GPU, con soporte para herencia de roles y asignación granular de permisos.
- **Cadena de autenticación multiprotocolo**: admite **JWT Bearer Token**, **HTTP Basic**, **API Keys con ámbito restringido** (con caducidad configurable y revocación inmediata) e integración externa de inicio de sesión único **OIDC / OAuth2**.
- **Registro integral de auditoría de seguridad**: todas las modificaciones del plano de administración y operaciones sensibles registran actor, dirección IP de origen, `request_id`, objeto afectado y marca temporal, con consulta filtrada y exportación directa (`/api/v1/audit/export`).
- **Defensa en profundidad activada por defecto**: incluye protección SSRF en URL salientes (bloquea el sondeo de rangos privados internos desde SLD remotos o servicios en cascada), validación `Host`/`Origin` y prohibición de tokens en parámetros de consulta URL (autenticación estricta mediante cabeceras HTTP). Más detalles en [Guía de endurecimiento de seguridad (EN)](/SECURITY_HARDENING).
