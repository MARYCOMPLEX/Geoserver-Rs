# Промышленная эксплуатация и автономное развёртывание

GeoServer-RS изначально спроектирован для трёх ключевых сценариев развёртывания: **изолированные сети без доступа в интернет (air-gapped), физические или виртуальные серверы Linux/Windows и облачные кластеры Kubernetes**.

---

## 1. Автономное развёртывание на одном сервере Linux (`systemd`)

1. Перенесите скомпилированный единый бинарник `gs-server` и шаблон конфигурации `geoserver.example.toml` на целевой изолированный узел (установка JDK, GDAL, PROJ и OpenSSL не требуется):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Сгенерируйте 32-байтный мастер-ключ AES-256-GCM для шифрования паролей источников данных (обеспечьте надёжное резервное копирование и никогда не помещайте ключ в репозиторий кода):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Проверьте конфигурацию и зарегистрируйте системную службу:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Развёртывание в Docker и кластере Kubernetes

В каталоге `deploy/` репозитория содержатся готовые шаблоны контейнеризации и оркестрации:

- **Docker / Compose**: каталог `deploy/docker/` содержит многоэтапный `Dockerfile`, формирующий минимальный образ, готовый к экспорту и импорту в изолированных контурах.
- **Helm Chart**: каталог `deploy/helm/` включает готовую конфигурацию проб `/healthz` (Liveness), `/readyz` (Readiness), сбор метрик `/metrics` (Prometheus ServiceMonitor) и горизонтальное автомасштабирование (HPA).
- **Шаблоны обратного прокси**: каталог `deploy/proxy/` содержит защищённые конфигурации для Nginx, Caddy и `systemd` с корректной передачей заголовков `X-Forwarded-Proto`, `X-Forwarded-Host` и отключением буферизации для потоков SSE.

### Рекомендуемая архитектура кластера без сохранения состояния

При развёртывании двух и более реплик `gs-server`:
1. **База данных каталога**: используйте `PostgreSQL` вместо локального SQLite (перенос существующей базы выполняется командой `gs-server db migrate-to-postgres`). Изменения каталога распространяются на все узлы за миллисекунды через механизм PostgreSQL `LISTEN/NOTIFY`, обновляя `ArcSwap<CatalogSnapshot>`.
2. **Общий тайловый кеш L2**: подключите общее объектное хранилище S3 / MinIO (`object_store`) или разделяемый высокопроизводительный том, чтобы избежать дублирования рендеринга между репликами.
3. **Единый мастер-ключ**: все узлы кластера должны использовать один и тот же `GS_MASTER_KEY` для расшифровки учётных данных источников данных из БД.

---

## 3. Полностью автономная (Air-Gapped) сборка из исходников

Если в защищённом контуре отсутствует доступ к внешним сетям, подготовьте кеш зависимостей заранее на промежуточной машине с интернетом:

```bash
# На машине с доступом в сеть: загрузка зависимостей Rust и фронтенда
cargo vendor vendor/
pnpm --dir ui fetch

# После переноса репозитория, vendor/ и pnpm-store/ в изолированный контур:
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

Дополнительные инструкции по настройке внутренних центров сертификации, песочниц безопасности и проверке целостности офлайн-пакетов приведены в спецификации [Руководство по автономному развёртыванию (EN)](/OFFLINE_DEPLOYMENT).
