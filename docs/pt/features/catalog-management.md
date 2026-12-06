# Gestão do Catálogo Espacial (Espaços de Trabalho, Fontes de Dados, Camadas, Grupos e Recursos)

O GeoServer-RS adota o modelo consolidado em quatro níveis do ecossistema GIS — **Workspace → Store → Layer → LayerGroup** — persistindo todos os metadados de forma unificada em **SQLite WAL** (modo autônomo ou desktop) ou **PostgreSQL** (clusters de alta disponibilidade), enquanto o caminho de leitura utiliza `ArcSwap<CatalogSnapshot>` para entregar **leituras concorrentes de instantâneos completamente livres de bloqueios em nanossegundos**.

---

## 1. Espaços de Trabalho (`/workspaces`)

![Captura de tela da gestão de espaços de trabalho](/images/pt/08-workspaces.webp)

- **Vinculação de namespace único**: cada espaço de trabalho é associado estritamente a um `namespace_uri` exclusivo e expõe automaticamente endpoints de serviço virtual dedicados (como `/geoserver/{workspace}/wms` e `/geoserver/{workspace}/wfs`).
- **Espaço de trabalho padrão e modo isolado (`isolated`)**: o espaço de trabalho padrão permite omitir o prefixo nas requisições OGC; ao ativar o modo isolado, seus recursos ficam visíveis somente por meio dos endpoints virtuais dedicados, viabilizando isolamento multilocatário.

---

## 2. Fontes de Dados (`/stores`)

![Captura de tela da gestão de fontes de dados](/images/pt/09-stores.webp)

- **Abstração unificada multimodal**: gerencie em uma única listagem fontes vetoriais, raster, mosaicos de imagens, pacotes de tiles e serviços OGC em cascata (PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, GeoTIFF/COG, ImageMosaic, PMTiles, MBTiles e Cascading WMS/WMTS/WFS).
- **Teste de conectividade e varredura in-loco**: valide conexões com um clique, enumere automaticamente tabelas e camadas nativas disponíveis na fonte e execute publicação em lote (`batch-publish`).
- **Proteção criptográfica de credenciais**: todas as senhas de banco de dados e chaves de serviços externos são armazenadas criptografadas com **AES-256-GCM** e mascaradas rigorosamente nas respostas da API, jamais retornando em texto claro ao frontend.

---

## 3. Camadas (`/layers`)

![Captura de tela da gestão de camadas](/images/pt/10-layers.webp)

- **Busca integral no catálogo e filtragem multidimensional**: filtre rapidamente por espaço de trabalho, fonte de dados, tipo de camada (vetorial, raster ou tile) e estado de ativação, visualizando de imediato o nome qualificado (`ws:layer`), o sistema de referência (`CRS`), o estilo padrão e o estado da caixa delimitadora.
- **Configuração granular de publicação**: na tela de detalhes, ajuste políticas de reprojeção de CRS, recalcule caixas delimitadoras nativas e geográficas (`compute-bounds`), habilite dimensões de tempo e elevação (`TIME`/`ELEVATION`), restrinja atributos expostos e defina validação por expressão regular para parâmetros de *SQL Views*.
- **Atalhos diretos de inspeção**: cada linha oferece abertura imediata no **Estúdio de Mapas** e no **Estúdio de Estilos**.

---

## 4. Grupos de Camadas (`/layer-groups`)

![Captura de tela da gestão de grupos de camadas](/images/pt/11-layer-groups.webp)

- **Composição de mapas-base multicamadas**: combine múltiplas camadas vetoriais, raster ou subgrupos em uma ordem explícita de renderização para publicá-los como uma única camada lógica.
- **Suporte completo aos 5 modos OGC de `LayerGroup`**: `SINGLE` (camada única mesclada), `OPAQUE` (contêiner opaco), `NAMED` (árvore expansível), `CONTAINER` (contêiner estrutural de catálogo) e `EO` (observação da Terra), com pré-visualização composta ao vivo e geração automática de legenda combinada.

---

## 5. Ícones, Símbolos e Biblioteca de Fontes Offline (`/resources`)

![Captura de tela da biblioteca de ícones, símbolos e fontes offline](/images/pt/12-resources.webp)

- **Repositório centralizado de ativos cartográficos offline**: gerencie ícones pontuais em SVG/PNG, arquivos de fontes personalizados `.ttf`/`.otf` e modelos MiniJinja para respostas `GetFeatureInfo`.
- **Renderização tipográfica offline garantida**: o motor combina automaticamente fontes gerenciadas e fontes open-source de fallback embutidas no compositor `cosmic-text`, além de expor localmente os endpoints offline `/fonts/{fontstack}/{range}.pbf` e `/sprites/{style}`.
