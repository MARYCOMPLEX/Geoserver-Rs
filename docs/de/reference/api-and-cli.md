# CLI-Referenz und `/api/v1`-Schnittstellenübersicht

Die Einzelbinärdatei `gs-server` umfasst eine vollständige Kommandozeilenschnittstelle für Serverbetrieb, Systemdienst-Registrierung, Konfigurations-Snapshots, Altsystem-Migration, Datenbankwartung, Zurücksetzen von Administratorkonten, Kachel-Seeding sowie Offline-Abfragen der eingebetteten EPSG-Datenbank.

---

## 1. CLI-Unterbefehle im Überblick

| Befehl | Beschreibung | Typisches Beispiel |
| :--- | :--- | :--- |
| `serve` | Startet den HTTP-/HTTPS-Geodatenserver samt eingebettetem Web-Studio | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Installiert, startet, stoppt oder deinstalliert einen Windows Service bzw. Linux-systemd-Dienst | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Validiert `geoserver.toml` oder importiert/exportiert YAML-/JSON-Katalog-Snapshots | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Automatische Migration aus einem klassischen Java-GeoServer-`data_dir` | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Datenbankmigrationen, Integritätsprüfung, Online-Backup und Migration von SQLite nach PostgreSQL | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Setzt lokale Administratorkonten zurück oder legt sie neu an (Argon2id-Hash) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Startet Kachel-Seeding oder Kachel-Bereinigung (Truncate) über die Kommandozeile | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Fragt integrierte Offline-EPSG-Definitionen ab (WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | Gibt Version, Build-Metadaten, aktivierte Cargo-Features und Modulliste aus | `gs-server version` |

### Häufige Parameter und Umgebungsvariablen für `serve`

| CLI-Option | Umgebungsvariable | Standardwert / Bedeutung |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Pfad zur Konfigurationsdatei `geoserver.toml` (globale Option) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Wurzelverzeichnis für Geodatenkatalog, SQLite, Logs und Cache |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Bind-Adresse des Servers (z. B. `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Überschreibt den verwendeten Netzwerkport |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Pfade zu Zertifikat und privatem Schlüssel für `rustls`-HTTPS (Hot-Reload-fähig) |
| `--safe-mode` | — | Start im schreibgeschützten Sicherheitsmodus ohne optionale Erweiterungen zur Fehlerdiagnose |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Steuert den Log-Filter sowie das Ausgabeformat (`text` oder `json`) |

---

## 2. Administrations-API `/api/v1/*` im Überblick

Sämtliche Endpunkte der Steuerungsebene folgen einem konsistenten Schnittstellenvertrag:
- **Verpflichtende Authentifizierung**: Akzeptiert `Authorization: Bearer <JWT>`, `X-API-Key: <key>` oder HTTP Basic (die Übergabe von Tokens in URL-Query-Parametern ist strikt untersagt).
- **Strikt typisiertes OpenAPI 3.1**: Die Spezifikation ist im laufenden Betrieb direkt unter `/api/v1/openapi.json` abrufbar; unter `/api/v1/docs` steht die eingebettete interaktive Offline-Scalar-Dokumentation bereit.
- **Standardisierte Fehlerobjekte & Nebenläufigkeitsschutz**: Fehlerantworten entsprechen RFC 7807 (`application/problem+json`) inklusive `request_id`. Schreibende Endpunkte unterstützen optimistische Sperren über `ETag` / `If-Match` sowie Idempotenz über `Idempotency-Key`.

### Zentrale Endpunktgruppen

| Gruppe | Typische Pfade | Funktionsumfang |
| :--- | :--- | :--- |
| **Authentifizierung** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Anmeldung und JWT-Ausstellung, Abruf von aktuellem Benutzer und Rollen |
| **System & Monitoring** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Systemzustand, Metriken, dynamische Log-Level-Anpassung, Katalog-Neuladen |
| **Geodatenkatalog** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | Vollständiges CRUD, Verbindungstests, Auflistung nativer Layer, Stapelveröffentlichung, Begrenzungsrahmen-Berechnung |
| **Stil-Engine** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | SLD-/MapLibre-Validierung, Konvertierungsbericht, Sofortvorschau und Versions-Rollback |
| **Datenimport** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Lokale Desktop-Zero-Copy-Registrierung und fortsetzbarer Chunked-Web-Upload |
| **Kachel-Cache & Tasks** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Cache-Statistiken, GridSets, Einreichen von Seed-/Truncate-Aufträgen und Aufgabenabbruch |
| **Cluster & Snapshots** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Remote-Cluster-Diff und -Commit, YAML-Snapshot-Import/-Export, Altsystem-Migration |
| **Sicherheit & ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | RBAC-Verwaltung, räumliche ACL-Regelmatrix, Regelsimulator und Audit-Logs |
| **Echtzeit-Ereignisstrom** | `GET /api/v1/events/catalog` | SSE-Stream für Katalogrevisionsänderungen und Fortschritt von Hintergrundaufgaben |
