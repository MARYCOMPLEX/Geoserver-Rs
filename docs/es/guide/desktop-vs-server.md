# Arquitectura de doble modalidad: estación de trabajo de escritorio vs. servidor

Uno de los pilares de ingeniería de GeoServer-RS es ofrecer **«un único motor geoespacial en Rust puro con dos modalidades de ejecución complementarias»**. Ya sea al diseñar simbología localmente en un equipo portátil o al operar un clúster de alta disponibilidad en un centro de datos, el código subyacente de geometría, compilación de estilos, renderizado cartográfico, control de acceso espacial y protocolos OGC se **reutiliza al 100 %**, eliminando por completo las discrepancias entre el entorno de diseño local y la salida en producción.

---

## Comparativa de la arquitectura de doble modalidad

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                     GeoServer-RS Studio (Interfaz React 19)                │
│     Misma interfaz claro/oscuro · 100 % sin conexión · Fuentes variables   │
└───────────────────┬────────────────────────────────────┬───────────────────┘
                    │ IPC de Tauri + 127.0.0.1 efímero   │ HTTP/HTTPS mismo origen
                    ▼                                    ▼
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│  Modalidad A: estación de trabajo  │   │  Modalidad B: servidor / clúster   │
│  gs-desktop (Tauri v2 Shell)       │   │  gs-server (binario único)         │
├────────────────────────────────────┤   ├────────────────────────────────────┤
│ • Supervisa gs-server --child      │   │ • Ejecución en Linux/Windows/K8s   │
│ • Token CSPRNG enviado por stdin   │   │ • Catálogo SQLite WAL o PostgreSQL │
│ • Registro local sin copia         │   │ • Sincronización LISTEN/NOTIFY     │
│ • Bandeja del sistema y red local  │   │ • Servicio systemd / Windows       │
│ • Exportación directa a QGIS (.qgs)│   │ • HTTPS rustls y Prometheus        │
└───────────────────┬────────────────┘   └───────────────────▲────────────────┘
                    │                                        │
                    └──── Sincronización (/api/v1/sync/*) ───┘
                    Comparación Diff · Conflictos · Push atómico
```

---

## Escenarios de uso y guía de selección

| Dimensión | Estación de trabajo nativa (`gs-desktop`) | Servidor / Clúster (`gs-server`) |
| :--- | :--- | :--- |
| **Perfil principal** | Cartógrafos GIS, analistas de teledetección y datos espaciales, desarrolladores full-stack | Ingenieros de operaciones, arquitectos de plataformas GIS, centros de servicios cartográficos corporativos |
| **Modo de inicio** | Doble clic en el ejecutable; supervisa automáticamente el subproceso `gs-server` | CLI / `systemd` / Servicio de Windows / Docker / Helm |
| **Importación de datos** | Selector de archivos nativo del sistema operativo y **registro directo sin copia de rutas locales** | Carga fragmentada con reanudación desde navegador, montaje de directorios en servidor y conexión directa a PostGIS |
| **Política de seguridad predeterminada** | Enlace en `127.0.0.1` en puerto aleatorio + token temporal por `stdin`; al activar el uso compartido en LAN se exige autenticación obligatoria | Autenticación obligatoria por defecto (JWT / API Key / Basic / OIDC) y recarga en caliente de certificados TLS |
| **Protección ante fallos y modo seguro** | Reinicio con retroceso exponencial y disyuntor integrado; cambio en un clic a «Modo seguro de solo lectura» para diagnóstico | Aislamiento en sandbox `systemd` y sondas Liveness/Readiness nativas de Kubernetes |
| **Gestión multiinstancia** | El selector superior permite alternar en segundos entre el **motor local** y múltiples **clústeres remotos de pruebas o producción** | Instancia individual o clúster sin estado con múltiples réplicas detrás de un balanceador de carga |

---

## Flujo de trabajo recomendado en equipo: diseño local → publicación en clúster

1. **Iteración rápida local sin copia**: abra `gs-desktop` en su equipo para montar directamente archivos Shapefile, GeoPackage o GeoTIFF de gran tamaño sin duplicarlos en disco, ajuste los estilos SLD / MapLibre en el **Estudio de Estilos** y valide el renderizado autoritativo del servidor con la comparación por cortina.
2. **Conexión con el clúster remoto**: registre la dirección y credenciales de la instancia `gs-server` de pruebas o producción desde el selector superior de instancias o la vista **Sincronización de clúster** (las credenciales de escritorio se cifran en el llavero nativo del sistema operativo).
3. **Vista previa de diferencias y envío incremental**: ejecute `Diff` en **Sincronización de clúster** para revisar exactamente qué espacios de trabajo, capas y estilos se añadirán, modificarán o eliminarán; una vez verificado que no hay conflictos, pulse `Apply` para publicar de forma atómica en producción.
4. **Respaldo declarativo y reversión rápida**: exporte una instantánea declarativa en YAML/JSON desde **Instantáneas de configuración** e incorpórela a Git para mantener auditoría GitOps y capacidad de reversión en segundos.
