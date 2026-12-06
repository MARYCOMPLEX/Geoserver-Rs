# Despliegue en producción y entornos sin conexión

GeoServer-RS está concebido de forma nativa para tres escenarios operativos principales: **intranets gubernamentales y corporativas sin conexión (air-gapped), servidores físicos o virtuales Linux/Windows y clústeres Kubernetes nativos de la nube**.

---

## 1. Despliegue sin conexión en nodo único Linux (`systemd`)

1. Copie el binario único `gs-server` y el archivo de ejemplo `geoserver.example.toml` al servidor aislado (no es necesario instalar JDK, GDAL, PROJ ni OpenSSL):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Genere una clave maestra AES-256-GCM de 32 bytes para cifrar las credenciales de los almacenes de datos (consérvela en copia segura y nunca la suba al repositorio):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Valide la configuración e instale el servicio del sistema:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Despliegue en contenedores Docker y clústeres Kubernetes

El directorio `deploy/` del repositorio proporciona los activos listos para producción:

- **Docker / Compose**: en `deploy/docker/`, con compilación multietapa que produce imágenes minimalistas aptas para importación en registros internos sin acceso a Internet.
- **Helm Chart**: en `deploy/helm/`, preconfigurado con sondas `/healthz` (*Liveness*), `/readyz` (*Readiness*), `/metrics` (*Prometheus ServiceMonitor*) y autoescalado horizontal de réplicas (HPA).
- **Plantillas de proxy inverso**: en `deploy/proxy/`, incluye configuraciones endurecidas para Nginx, Caddy y `systemd` que reenvían correctamente `X-Forwarded-Proto`, `X-Forwarded-Host` y flujos SSE (con el almacenamiento en búfer desactivado).

### Arquitectura recomendada para clústeres sin estado con múltiples réplicas

Al desplegar 2 o más réplicas de `gs-server`:
1. **Base de datos de catálogo**: utilice `PostgreSQL` en lugar de SQLite local (puede migrar un nodo SQLite existente con un solo comando mediante `gs-server db migrate-to-postgres`). Los cambios de catálogo se propagan mediante PostgreSQL `LISTEN/NOTIFY` para refrescar `ArcSwap<CatalogSnapshot>` en todo el clúster en cuestión de milisegundos.
2. **Caché de teselas L2**: configure un almacenamiento de objetos compartido compatible con S3 / MinIO (`object_store`) o un volumen compartido de alto rendimiento para evitar renderizados duplicados entre réplicas.
3. **Clave maestra unificada**: todas las réplicas del clúster deben compartir el mismo valor de `GS_MASTER_KEY` para descifrar de forma coherente las credenciales almacenadas en el catálogo.

---

## 3. Compilación desde el código fuente en entornos completamente aislados (air-gapped)

Si el entorno de seguridad impide cualquier acceso saliente a Internet, prepare previamente las dependencias sin conexión en un equipo puente conectado:

```bash
# Empaquetar dependencias Rust y frontend sin conexión en un equipo con red
cargo vendor vendor/
pnpm --dir ui fetch

# Transferir el repositorio junto con vendor/ y pnpm-store/ al entorno aislado y compilar
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

Para detalles sobre certificados de intranet, aislamiento en sandbox y verificación de paquetes sin conexión, consulte [Especificación de despliegue sin conexión e intranet (EN)](/OFFLINE_DEPLOYMENT).
