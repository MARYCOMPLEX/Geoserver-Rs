# CLI and `/api/v1` API Reference

The `gs-server` single binary includes a full administrative CLI covering server execution, OS service registration, configuration snapshots, legacy migration, database maintenance, administrator password recovery, tile seeding, and offline EPSG lookups.

---

## 1. CLI Subcommands

| Subcommand | Description | Example |
| :--- | :--- | :--- |
| `serve` | Start the HTTP/HTTPS spatial server and embedded Web Studio | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Install, start, stop, or uninstall a Windows Service or Linux systemd unit | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Validate `geoserver.toml` or import/export YAML/JSON catalog snapshots | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Import a legacy Java GeoServer `data_dir` | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Run migrations, integrity checks, online backups, or SQLite-to-PostgreSQL migration | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Reset or create a local administrator account (Argon2id hashed) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Execute tile pyramid seeding (`seed`) or eviction (`truncate`) from the CLI | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Query the embedded offline EPSG registry (WKT, PROJ, or JSON) | `gs-server crs info EPSG:4490` |
| `version` | Print version, build metadata, enabled Cargo features, and loaded module status | `gs-server version` |

### Common `serve` Flags and Environment Variables

| CLI Flag | Environment Variable | Description |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Path to `geoserver.toml` configuration file (global flag) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Root directory for catalog storage, SQLite database, logs, and local cache |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Listen socket address (for example `127.0.0.1:8080` or `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Override listen port |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Embedded `rustls` TLS certificate and private key paths (supports hot reload) |
| `--safe-mode` | — | Start in read-only safe mode with optional extensions disabled for troubleshooting |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Configure `tracing` log level filter and `text` or `json` log formatting |

---

## 2. Management Control Plane (`/api/v1/*`)

All administrative endpoints enforce a consistent HTTP contract:
- **Mandatory authentication**: Accepts `Authorization: Bearer <JWT>`, `X-API-Key: <key>`, or HTTP Basic credentials. Passing tokens in URL query parameters is strictly disallowed.
- **Strongly typed OpenAPI 3.1**: Retrieve the machine-readable schema at `/api/v1/openapi.json` or browse the bundled offline Scalar interface at `/api/v1/docs`.
- **Standard errors and optimistic concurrency**: Error responses follow RFC 7807 (`application/problem+json`) with a correlation `request_id`. Mutating endpoints support `ETag` / `If-Match` optimistic locking and `Idempotency-Key` headers.

### Core Endpoint Groups

| Group | Representative Routes | Capabilities |
| :--- | :--- | :--- |
| **Authentication** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Issue JWTs, inspect current principal and assigned roles |
| **System & Telemetry** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Health diagnostics, Prometheus metrics, dynamic log-level updates, catalog reload |
| **Spatial Catalog** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | Full CRUD, connection testing, native table discovery, batch publish, bounds calculation |
| **Style Engine** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | SLD/MapLibre validation, conversion diagnostics, live preview, revision rollback |
| **Data Import** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Desktop zero-copy registration and Web chunked resumable uploads |
| **Tile Cache & Tasks** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Cache statistics, GridSet management, Seed/Truncate submission, cooperative cancellation |
| **Sync & Snapshots** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Remote cluster diff/apply, YAML snapshot import/export, legacy `data_dir` migration |
| **Security & ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | RBAC management, Spatial ACL authoring and simulation, security audit logs |
| **Real-Time Events** | `GET /api/v1/events/catalog` | SSE stream broadcasting catalog revision updates and background task progress |
