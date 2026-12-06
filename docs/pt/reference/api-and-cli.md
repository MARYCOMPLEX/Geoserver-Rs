# Referência Rápida da CLI e da API `/api/v1`

O binário único `gs-server` reúne uma interface completa de linha de comando para execução do servidor, registro como serviço do sistema operacional, validação e instantâneos de configuração, migração legada, manutenção de banco de dados, redefinição de administrador, pré-aquecimento de cache de tiles e consulta ao registro EPSG offline.

---

## 1. Subcomandos da CLI

| Subcomando | Descrição | Exemplos Usuais |
| :--- | :--- | :--- |
| `serve` | Inicia o servidor geoespacial HTTP/HTTPS com Web Studio integrado | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Instala, inicia, para ou desinstala o serviço no Windows Service ou Linux systemd | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Valida `geoserver.toml` ou importa/exporta instantâneos de catálogo em YAML/JSON | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Migra automaticamente um `data_dir` do Java GeoServer original | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Migrações de esquema, verificação de integridade, backup a quente e migração SQLite → PostgreSQL | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Redefine ou cria conta de administrador local (hash Argon2id) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Executa pré-aquecimento (`seed`) ou limpeza (`truncate`) de pirâmides de tiles via CLI | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Consulta definições EPSG do registro offline embutido (WKT, PROJ ou JSON) | `gs-server crs info EPSG:4490` |
| `version` | Exibe versão, metadados de compilação, features Cargo ativas e lista de módulos | `gs-server version` |

### Parâmetros principais e variáveis de ambiente do `serve`

| Parâmetro CLI | Variável de Ambiente | Padrão / Descrição |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Caminho para o arquivo de configuração `geoserver.toml` (parâmetro global) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Diretório raiz para catálogo SQLite, logs, fontes e cache |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Endereço de escuta (ex.: `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Sobrescreve a porta de escuta |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Caminhos de certificado e chave privada HTTPS via `rustls` (com recarga a quente) |
| `--safe-mode` | — | Inicia em modo seguro somente leitura e desabilita extensões opcionais para diagnóstico |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Define nível de filtro de logs e formato de saída (`text` ou `json`) |

---

## 2. Visão Geral da API do Plano de Controle `/api/v1/*`

Todos os endpoints administrativos obedecem ao mesmo contrato técnico:
- **Autenticação obrigatória**: aceita `Authorization: Bearer <JWT>`, `X-API-Key: <key>` ou HTTP Basic (a passagem de tokens via parâmetros de query na URL é estritamente proibida).
- **OpenAPI 3.1 fortemente tipado**: com o servidor ativo, consulte `/api/v1/openapi.json` para obter o esquema formal ou abra `/api/v1/docs` para navegar na documentação interativa offline Scalar.
- **Erros padronizados e controle de concorrência**: falhas seguem o padrão RFC 7807 (`application/problem+json`) incluindo `request_id`; operações de escrita suportam bloqueio otimista via `ETag` / `If-Match` e chave de idempotência `Idempotency-Key`.

### Grupos principais de endpoints

| Grupo | Rotas Típicas | Funcionalidades |
| :--- | :--- | :--- |
| **Autenticação e Sessão** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Login com emissão de JWT, consulta de identidade e perfis ativos |
| **Sistema e Monitoramento** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Estado de saúde, métricas, alteração dinâmica do nível de log e recarga do catálogo |
| **Catálogo Espacial** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | CRUD completo, teste de conexão, listagem de camadas nativas, publicação em lote e cálculo de extensão |
| **Motor de Estilos** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | Validação SLD/MapLibre, relatório de conversão, pré-visualização imediata e reversão de versão |
| **Importação de Dados** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Registro local sem cópia no desktop e upload fragmentado retomável via Web |
| **Cache e Tarefas** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Estatísticas de cache, GridSets, submissão de Seed/Truncate e cancelamento de tarefas |
| **Cluster e Instantâneos** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Comparação e publicação incremental em clusters remotos, importação/exportação YAML e migração legada |
| **Segurança e ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | Gestão RBAC, definição e simulação de regras de controle de acesso espacial e trilha de auditoria |
| **Eventos em Tempo Real** | `GET /api/v1/events/catalog` | Fluxo SSE para notificações de revisão do catálogo e progresso de tarefas em segundo plano |
