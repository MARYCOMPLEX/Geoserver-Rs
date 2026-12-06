# Implantação em Produção e Ambientes Offline

O GeoServer-RS foi projetado nativamente para atender três cenários principais de implantação: **intranets corporativas ou governamentais desconectadas (air-gapped)**, **servidores Linux/Windows dedicados** e **clusters Kubernetes nativos em nuvem**.

---

## 1. Implantação Offline em Servidor Linux (`systemd`)

1. Copie o binário único compilado `gs-server` e o arquivo de exemplo `geoserver.example.toml` para o servidor offline de destino (sem necessidade de instalar JDK, GDAL, PROJ ou OpenSSL):

```bash
sudo install -m 0755 gs-server /usr/local/bin/gs-server
sudo mkdir -p /etc/geoserver /var/lib/geoserver /var/log/geoserver
sudo cp geoserver.example.toml /etc/geoserver/geoserver.toml
```

2. Gere uma chave mestra AES-256-GCM de 32 bytes para criptografar as senhas das fontes de dados (mantenha backup seguro e jamais versione este arquivo em repositórios):

```bash
openssl rand -base64 32 | sudo tee /etc/geoserver/master.key >/dev/null
sudo chmod 0600 /etc/geoserver/master.key
```

3. Valide a configuração e registre o serviço do sistema:

```bash
gs-server config validate --config /etc/geoserver/geoserver.toml
sudo gs-server service install \
  --name geoserver-rs \
  --data-dir /var/lib/geoserver
sudo systemctl enable --now geoserver-rs
```

---

## 2. Implantação com Docker e Kubernetes

O diretório `deploy/` do repositório disponibiliza ativos completos de contêineres e orquestração:

- **Docker / Compose**: localizado em `deploy/docker/`, utiliza compilação multiestágio para gerar imagens enxutas, prontas para exportação e execução em ambientes offline.
- **Helm Chart**: localizado em `deploy/helm/`, já configurado para sondas `/healthz` (Liveness), `/readyz` (Readiness), `/metrics` (Prometheus ServiceMonitor) e escalonamento horizontal automático (HPA).
- **Modelos de proxy reverso**: localizados em `deploy/proxy/`, incluem configurações endurecidas para Nginx, Caddy e systemd, encaminhando corretamente `X-Forwarded-Proto`, `X-Forwarded-Host` e fluxos SSE (com bufferização desabilitada).

### Arquitetura recomendada para clusters sem estado com múltiplas réplicas

Ao operar 2 ou mais réplicas do `gs-server`:
1. **Banco de dados do catálogo**: utilize `PostgreSQL` em vez do SQLite local (o comando `gs-server db migrate-to-postgres` migra um catálogo SQLite existente diretamente para o PostgreSQL). Alterações de catálogo disparam notificações via `LISTEN/NOTIFY` do PostgreSQL, atualizando `ArcSwap<CatalogSnapshot>` em todo o cluster em milissegundos.
2. **Cache de tiles L2**: aponte para armazenamento de objetos compartilhado compatível com S3/MinIO (`object_store`) ou volume compartilhado de alto desempenho para evitar renderizações redundantes entre nós.
3. **Chave mestra unificada**: todas as réplicas devem compartilhar a mesma variável `GS_MASTER_KEY` para descriptografar as credenciais das fontes de dados armazenadas no catálogo.

---

## 3. Compilação a partir do Código-Fonte em Ambiente Totalmente Desconectado (Air-Gapped)

Quando a rede de destino não possui qualquer conectividade externa, prepare os pacotes offline previamente em uma estação com acesso à internet:

```bash
# Em uma máquina conectada, coletar as dependências Rust e frontend para uso offline
cargo vendor vendor/
pnpm --dir ui fetch

# Após transferir o repositório + vendor/ + pnpm-store/ para a intranet, compilar offline
pnpm --dir ui install --offline
pnpm --dir ui run verify
cargo build --release --offline -p gs-server
```

Para diretrizes detalhadas sobre certificados internos, isolamento de processos e verificação de pacotes offline, consulte a [Especificação de Implantação Offline e em Intranet (EN)](/OFFLINE_DEPLOYMENT).
