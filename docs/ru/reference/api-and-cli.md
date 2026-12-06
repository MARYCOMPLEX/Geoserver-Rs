# Справочник CLI и интерфейса `/api/v1`

Единый исполняемый файл `gs-server` включает полноценный набор консольных команд для запуска сервера, регистрации системных служб ОС, управления снимками конфигурации, миграции с классического Java GeoServer, обслуживания БД, сброса пароля администратора, прогрева тайлового кеша и автономного поиска в справочнике EPSG.

---

## 1. Подкоманды CLI

| Команда | Назначение | Пример использования |
| :--- | :--- | :--- |
| `serve` | Запуск HTTP/HTTPS геопространственного сервера и встроенного веб-интерфейса Studio | `gs-server serve --data-dir ./data --bind 0.0.0.0:8080` |
| `service` | Установка, запуск, остановка и удаление службы Windows Service или Linux systemd | `gs-server service install --name geoserver-rs --data-dir /var/lib/geoserver` |
| `config` | Проверка `geoserver.toml`, экспорт и импорт декларативных снимков каталога YAML/JSON | `gs-server config validate --config /etc/geoserver/geoserver.toml` |
| `migrate-geoserver` | Автоматическая миграция каталога `data_dir` классического Java GeoServer | `gs-server migrate-geoserver --from /old/data_dir --data-dir ./new_data --dry-run` |
| `db` | Миграции схемы БД, проверка целостности, горячее резервное копирование и перенос SQLite в PostgreSQL | `gs-server db check --data-dir ./data` / `gs-server db backup --output backup.db` |
| `user` | Создание или сброс пароля локальной учётной записи администратора (хеш Argon2id) | `gs-server user reset-admin --data-dir ./data --username admin` |
| `cache` | Запуск прогрева пирамиды тайлов (Seed) или очистки (Truncate) из командной строки | `gs-server cache seed --data-dir ./data --layer topp:states` |
| `crs` | Запрос определений систем координат из встроенной автономной базы EPSG (WKT / PROJ / JSON) | `gs-server crs info EPSG:4490` |
| `version` | Вывод версии, метаданных сборки, активных флагов Cargo и реестра модулей | `gs-server version` |

### Основные параметры команды `serve` и переменные окружения

| Флаг CLI | Переменная окружения | Назначение и значения по умолчанию |
| :--- | :--- | :--- |
| `--config <PATH>` | `GEOSERVER_RS_CONFIG` | Путь к файлу конфигурации `geoserver.toml` (глобальный параметр) |
| `--data-dir <PATH>` | `GEOSERVER_RS_DATA_DIR` | Корневой каталог пространственного каталога, SQLite, логов и кеша |
| `--bind <ADDR>` | `GEOSERVER_RS_BIND` | Адрес прослушивания (например, `127.0.0.1:8080`, `0.0.0.0:8080`) |
| `--port <PORT>` | `GEOSERVER_RS_PORT` | Переопределение порта прослушивания |
| `--tls-cert` / `--tls-key` | `GEOSERVER_RS_TLS_CERT` / `KEY` | Пути к сертификату и приватному ключу для встроенного HTTPS (`rustls`, горячая перезагрузка) |
| `--safe-mode` | — | Запуск в безопасном режиме только для чтения с отключением опциональных расширений для диагностики |
| `--log-level` / `--log-format` | `GEOSERVER_RS_LOG_LEVEL` / `FORMAT` | Уровень логирования и формат вывода (`text` или `json`) |

---

## 2. Обзор REST API плоскости управления `/api/v1/*`

Все конечные точки управления подчиняются единому контракту:
- **Обязательная аутентификация**: поддерживаются заголовки `Authorization: Bearer <JWT>`, `X-API-Key: <key>` или HTTP Basic (передача токенов в параметрах URL строго запрещена).
- **Строгая спецификация OpenAPI 3.1**: после запуска схема доступна по адресу `/api/v1/openapi.json`, а автономная интерактивная документация Scalar — по адресу `/api/v1/docs`.
- **Стандартизированные ошибки и контроль конкурентности**: ошибки возвращаются в формате RFC 7807 (`application/problem+json`) с идентификатором `request_id`; операции записи поддерживают оптимистическую блокировку через `ETag` / `If-Match` и ключи идемпотентности `Idempotency-Key`.

### Основные группы конечных точек

| Группа | Типовые маршруты | Функциональность |
| :--- | :--- | :--- |
| **Аутентификация и сессии** | `POST /api/v1/auth/login` · `GET /api/v1/auth/me` · `POST /api/v1/auth/refresh` | Вход и выдача JWT, получение сведений о текущем субъекте и ролях |
| **Система и мониторинг** | `GET /api/v1/system/status` · `/metrics` · `PUT /api/v1/system/log-level` · `POST /reload` | Статус работоспособности, метрики, смена уровня логирования без перезапуска, перезагрузка каталога |
| **Пространственный каталог** | `/api/v1/workspaces` · `/stores` · `/layers` · `/layer-groups` | Полный CRUD, тестирование подключений, сканирование нативных слоёв, пакетная публикация, расчёт охватов |
| **Движок стилей** | `/api/v1/styles` · `POST /validate` · `POST /convert` · `POST /preview` · `POST /{id}/rollback` | Валидация SLD/MapLibre, отчёт конвертации, серверный предпросмотр и откат версий |
| **Импорт данных** | `POST /api/v1/import/local-register` · `POST /api/v1/import/uploads` | Локальная регистрация без копирования (настольный режим) и чанковая загрузка с докачкой (веб) |
| **Тайловый кеш и задачи** | `/api/v1/tile-cache/{stats,layers,gridsets,tasks}` · `/api/v1/tasks` | Статистика кеша, сетки GridSet, запуск Seed/Truncate и отмена фоновых задач |
| **Синхронизация и снимки** | `POST /api/v1/sync/{diff,commit}` · `/api/v1/snapshots` · `/api/v1/migration` | Вычисление различий и инкрементальная публикация в кластер, снимки YAML, мастер миграции |
| **Безопасность и ACL** | `/api/v1/security/{users,roles,api-keys,providers,acl}` · `POST /acl/test` · `/api/v1/audit` | Управление RBAC, правила пространственного ACL, симулятор проверки доступа, журнал аудита |
| **События в реальном времени** | `GET /api/v1/events/catalog` | Поток SSE с уведомлениями об изменении ревизии каталога и прогрессе фоновых задач |
