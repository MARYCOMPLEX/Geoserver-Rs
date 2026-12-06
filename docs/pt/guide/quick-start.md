# Início Rápido em 5 Minutos

Seja executando a **estação de trabalho GIS desktop** em seu computador pessoal ou implantando o **motor geoespacial headless** em servidores Linux/Windows, é possível concluir a instalação e publicar o primeiro serviço cartográfico padrão OGC em menos de 5 minutos.

---

## Opção 1: Executar a Estação Desktop Nativa (`gs-desktop`)

Ideal para cartógrafos, analistas GIS e fluxos de desenvolvimento e depuração locais. Basta abrir o executável para inicializar automaticamente o motor geoespacial `gs-server` em Rust puro embarcado, **sem necessidade de configurar credenciais ou portas manualmente**.

### Compilação a partir do código-fonte

Pré-requisitos:
- **Rust** `1.85+` (as configurações do workspace já estão definidas em `.cargo/config.toml`)
- **Node.js** `20+` e **pnpm** `9+`

```bash
# 1. Clonar o repositório
git clone https://github.com/MARYCOMPLEX/Geoserver-Rs.git
cd Geoserver-Rs

# 2. Compilar os ativos frontend 100% offline e verificar ausência de links externos
pnpm --dir ui install
pnpm --dir ui run verify

# 3. Compilar o motor geoespacial em Rust puro
cargo build --release -p gs-server

# 4. Compilar a estação de trabalho desktop nativa Tauri v2
cargo build --release -p gs-desktop --features "tauri-app,tauri/custom-protocol"
```

> [!TIP] Empacotamento do binário Sidecar embutido
> Ao compilar `gs-desktop`, o Tauri procura o executável em `apps/gs-desktop/binaries/gs-server-<target-triple>[.exe]`. Em desenvolvimento local, copie o binário `gs-server` recém-compilado para esse caminho para embuti-lo automaticamente no pacote desktop.

Ao abrir o aplicativo desktop, a tela inicial exibe o **Painel de Início Guiado**, permitindo publicar dados locais em 3 passos:

1. Clique em **Importar Dados** e arraste arquivos `.shp`, `.gpkg`, `.tif`, `.geojson` ou `.fgb` (no modo desktop, o **registro local sem cópia** publica imagens e bases volumosas em milissegundos).
2. Abra o **Estúdio de Mapas** para inspecionar a renderização em tempo real, ajustar a ordem das camadas, usar a comparação em cortina e consultar atributos por clique.
3. Refine a simbologia no **Estúdio de Estilos** ou exporte SLD / MapLibre JSON padrão e copie, direto do painel inicial, os endereços **WMS / WFS / WMTS / OGC API** para uso no QGIS, OpenLayers ou MapLibre.

---

## Opção 2: Executar o Servidor Headless em Binário Único (`gs-server`)

Recomendado para servidores dedicados, máquinas virtuais, contêineres Docker, clusters em intranet e pipelines de CI/CD.

```bash
# Iniciar o motor completo com Web Studio integrado e serviços OGC
./gs-server serve \
  --data-dir ./data_dir \
  --bind 0.0.0.0:8080
```

Na primeira execução, o servidor inicializa o diretório `data_dir` (banco de catálogo SQLite WAL e chave mestra AES-256-GCM) e exibe no `stderr` uma senha inicial aleatória de uso único para o administrador:

```text
=========================================================================
 GeoServer-RS First-Boot Administrator Account Initialized
   Username : admin
   Password : <senha aleatória forte de uso único>
   Note     : Store this password securely; it is hashed with Argon2id
=========================================================================
```

Após a inicialização, os seguintes endpoints ficam disponíveis:

| Endereço de Acesso | Descrição |
| :--- | :--- |
| `http://127.0.0.1:8080/` | Console Web offline integrado **GeoServer-RS Studio** para gestão e cartografia |
| `http://127.0.0.1:8080/api/v1/docs` | Documentação interativa offline **OpenAPI 3.1 (Scalar)** |
| `http://127.0.0.1:8080/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities` | Documento de capacidades OGC WMS |
| `http://127.0.0.1:8080/geoserver/ogc/features/v1` | Ponto de entrada moderno OGC API Features |
| `http://127.0.0.1:8080/healthz` e `/metrics` | Sondas de saúde e métricas Prometheus |

---

## Opção 3: Implantação Rápida com Docker

O repositório fornece um Dockerfile multiestágio pronto para produção e manifestos Compose em `deploy/docker/`:

```bash
cd deploy/docker
docker compose up -d
```

Para ambientes de produção, recomenda-se utilizar PostgreSQL como banco de catálogo para escalonamento horizontal sem estado com múltiplas réplicas e implantar em Kubernetes por meio do Helm Chart (`deploy/helm/`). Veja detalhes em [Implantação em Produção e Ambientes Offline](/pt/reference/deployment).

---

## Experimente com os Conjuntos de Dados de Exemplo Integrados

Os diretórios `assets/sample_data/` e `assets/sample_styles/` incluem dados de exemplo 100% open-source e produzidos em sala limpa para testes imediatos:

- **Dados vetoriais**: `provinces.geojson`, `cities.geojson`, `roads.geojson`, `sample_geodata.gpkg`, `sample_cities.shp`, `sample_provinces.shp`
- **Dados raster**: `sample_dem.tif` (MDE de elevação em banda única), `sample_rgb.tif` (imagem de sensoriamento remoto em três bandas RGB)
- **Estilos cartográficos**: coleções de exemplo em SLD 1.0, SE 1.1 e MapLibre v8 JSON

Arraste qualquer um desses arquivos para a tela **Importar e Publicar Dados** para registrar a fonte de dados e visualizar a camada publicada no Estúdio de Mapas em poucos segundos.
