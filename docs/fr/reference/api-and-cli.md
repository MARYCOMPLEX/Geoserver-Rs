# Aide-mémoire CLI et API `/api/v1`

Le binaire unique `gs-server` intègre une interface en ligne de commande complète couvrant l'exécution du serveur, l'enregistrement en service système, la gestion des instantanés de configuration, la migration depuis GeoServer Java, la maintenance de la base de catalogue, la réinitialisation de compte administrateur, la pré-génération de tuiles et l'interrogation hors ligne du registre EPSG.

---

## 1. Sous-commandes CLI principales

| Commande | Description | Exemples courants |
| :--- | :--- | :--- |
| `serve` | Démarre le serveur géospatial HTTP/HTTPS et le Web Studio intégré | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Installe, démarre, arrête ou désinstalle un service Windows ou Linux systemd | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Valide `geoserver.toml` ou importe/exporte un instantané de catalogue YAML/JSON | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Migre automatiquement un répertoire `data_dir` de GeoServer Java | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Migrations de schéma, vérification d'intégrité, sauvegarde à chaud et migration SQLite vers PostgreSQL | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Réinitialise ou crée un compte administrateur local (hachage Argon2id) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Lance la pré-génération (*Seed*) ou la purge (*Truncate*) d'une pyramide de tuiles | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Interroge le registre EPSG hors ligne intégré (sortie WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | Affiche la version, les métadonnées de compilation, les fonctionnalités Cargo et la liste des modules | `gs-server version` |

### Options et variables d'environnement courantes de `serve`

| Option CLI | Variable d'environnement | Valeur par défaut / Description |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Chemin du fichier de configuration `geoserver.toml` (paramètre global) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Répertoire racine du catalogue, de la base SQLite, des journaux et du cache |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Adresse d'écoute réseau (ex. `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Surcharge du port d'écoute |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Chemins du certificat et de la clé privée HTTPS `rustls` (rechargement à chaud supporté) |
| `--safe-mode` | — | Démarre en mode sans échec lecture seule sans extensions optionnelles pour le dépannage |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Niveau de filtrage des journaux et format de sortie (`text` ou `json`) |

---

## 2. Vue d'ensemble de l'API du plan de contrôle `/api/v1/*`

Toutes les routes d'administration respectent un contrat uniforme :
- **Authentification obligatoire** : accepte `Authorization: Bearer <JWT>`, `X-API-Key: <key>` ou HTTP Basic (la transmission de jetons dans les paramètres d'URL est strictement interdite).
- **Spécification OpenAPI 3.1 fortement typée** : accédez à `/api/v1/openapi.json` pour le schéma complet ou à `/api/v1/docs` pour la documentation interactive hors ligne Scalar.
- **Erreurs normalisées et contrôle de concurrence** : les erreurs suivent RFC 7807 (`application/problem+json`) avec `request_id` ; les opérations d'écriture prennent en charge `ETag` / `If-Match` pour le contrôle de concurrence optimiste et `Idempotency-Key` pour l'idempotence.

### Groupes de points d'entrée principaux

| Domaine | Routes types | Fonctions principales |
| :--- | :--- | :--- |
| **Authentification** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Connexion et émission de JWT, consultation du principal et des rôles actifs |
| **Système et observabilité** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | État de santé, métriques, niveau de journalisation dynamique, rechargement du catalogue |
| **Catalogue géospatial** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | Opérations CRUD complètes, test de connexion, énumération des couches natives, publication par lots, calcul d'emprises |
| **Moteur de styles** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | Validation SLD/MapLibre, rapport de conversion, aperçu instantané et retour arrière par version |
| **Importation de données** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Enregistrement local zéro copie (poste de travail) et téléversement Web fragmenté avec reprise |
| **Cache de tuiles et tâches** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Statistiques du cache, jeux de grilles, soumission Seed/Truncate et annulation de tâches |
| **Cluster et instantanés** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Comparaison et synchronisation incrémentale distante, import/export YAML, migration Java |
| **Sécurité et ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | Gestion RBAC, règles ACL spatiales et simulateur de test, journaux d'audit |
| **Événements temps réel** | `GET /api/v1/events/catalog` | Flux SSE notifiant les mises à jour de révision du catalogue et l'avancement des tâches |
