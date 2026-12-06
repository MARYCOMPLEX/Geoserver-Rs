# Painel Inicial Guiado e Importação Direta de Dados

O GeoServer-RS Studio simplifica radicalmente a curva de aprendizado para quem opera um servidor geoespacial pela primeira vez: em vez de menus profundos e formulários complexos típicos de interfaces GIS legadas, a tela inicial apresenta um fluxo estruturado em três etapas: **Importar Dados → Explorar e Estilizar → Publicar Serviços Padrão**.

---

## 1. Painel Inicial (Temas Escuro e Claro)

### Captura no tema escuro

![Painel inicial do GeoServer-RS Studio no tema escuro](/images/pt/01-dashboard-dark.webp)

### Captura no tema claro

![Painel inicial do GeoServer-RS Studio no tema claro](/images/pt/02-dashboard-light.webp)

### Organização das áreas da interface

1. **Navegação lateral agrupada (largura fixa de 236 px)**:
   - **Área de Trabalho**: Painel Inicial, Importar e Publicar Dados, Estúdio de Mapas, Estúdio de Estilos
   - **Dados Espaciais**: Espaços de Trabalho, Fontes de Dados, Camadas, Grupos de Camadas, Ícones e Fontes
   - **Serviços e Operações**: Cache de Tiles, Tarefas em Segundo Plano, Sincronização de Cluster, Migração Legada, Instantâneos de Configuração, Bancada de Protocolos
   - **Governança do Sistema**: Controle de Acesso Espacial, Usuários e Chaves, Serviços e Configurações, Monitoramento e Sobre
2. **Cartões superiores de início rápido em 3 passos**:
   - **Passo 1 (Importar dados geográficos locais)**: acesso direto ao assistente de importação por arrastar e soltar ou registro sem cópia; soltar arquivos diretamente sobre o cartão inicia o fluxo automaticamente.
   - **Passo 2 (Explorar mapas e estilizar camadas)**: acesso imediato ao Estúdio de Mapas interativo ou ao Estúdio de Estilos.
   - **Passo 3 (Publicar e distribuir serviços)**: atalho direto para a Bancada de Testes OGC e para a Sincronização de Cluster.
3. **Indicadores operacionais (quatro cartões simétricos de KPI)**: consolidam em tempo real a contagem de espaços de trabalho e fontes de dados, camadas publicadas e revisão do catálogo (`rev`), total de estilos cartográficos, além da taxa de acerto e ocupação do cache de tiles integrado.
4. **Minhas Camadas Espaciais e Endereços de Serviços Padrão (duas colunas 50/50)**:
   - A coluna esquerda lista as camadas ativas recentes com abertura direta no Estúdio de Mapas.
   - A coluna direita disponibiliza os endpoints padrão **WMS 1.3.0 / WFS 2.0.0 / WMTS 1.0.0 / OGC API Features** com botões de cópia rápida para colar diretamente no QGIS, OpenLayers, MapLibre ou Leaflet.

---

## 2. Importação Unificada e Registro Local sem Cópia (`/import`)

![Captura de tela do assistente de importação direta de dados](/images/pt/03-import-wizard.webp)

### Formatos suportados (Rust puro por padrão, sem GDAL)

| Categoria | Formatos Suportados | Observações Técnicas |
| :--- | :--- | :--- |
| **Arquivos vetoriais** | Shapefile (`.shp`/`.zip`), GeoPackage (`.gpkg`), GeoJSON (`.geojson`), FlatGeobuf (`.fgb`), GeoParquet (`.parquet`) | Detecção automática de esquema de atributos, tipo geométrico e sistema de referência espacial (incluindo leitura de codificação `.prj` e `.cpg`) |
| **Imagens raster** | GeoTIFF / COG (`.tif`/`.tiff`), diretórios ImageMosaic | Suporte a RGB multibanda, MDE de elevação monobanda, pirâmides de visualização (overviews) e canal transparente NoData |
| **Pacotes pré-gerados de tiles** | PMTiles (`.pmtiles`), MBTiles (`.mbtiles`) | Entrega direta de tiles vetoriais ou raster sem nova renderização |
| **Banco de dados espacial** | PostgreSQL / PostGIS | Conexão direta configurável na página de Fontes de Dados, com consultas em streaming sobre tabelas extensas e gravação transacional WFS-T |

### Mecanismo dual de importação: Desktop vs. Navegador Web

- **Estação Desktop (`gs-desktop`) — Registro local sem cópia**: ao arrastar ou selecionar arquivos GeoTIFF ou GeoPackage locais de múltiplos gigabytes, o caminho é encaminhado nativamente via Tauri e registrado in-loco, **sem duplicar arquivos nem dobrar o consumo de disco**, publicando a camada em segundos.
- **Navegador Web — Upload fragmentado retomável**: baseado em `/api/v1/import/uploads` com envio em partes e verificação de integridade SHA-256, descompactação automática de pacotes ZIP de Shapefile e criação da fonte de dados, cálculo de caixa delimitadora e publicação da camada em uma única operação.
