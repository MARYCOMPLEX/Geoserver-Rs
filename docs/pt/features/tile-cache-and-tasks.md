# Cache de Tiles e Central de Tarefas em Segundo Plano

O GeoServer-RS incorpora o motor de cache de tiles de alto desempenho **`gs-tilecache`** escrito em Rust puro, eliminando a necessidade de implantar um GeoWebCache ou cluster Redis separado para obter aceleração cartográfica de alta vazão e governança de tarefas assíncronas.

---

## 1. Gestão do Cache de Tiles (`/tile-cache`)

![Captura de tela da gestão de cache de tiles](/images/pt/13-tile-cache.webp)

### Principais recursos

- **Arquitetura de cache em dois níveis (L1 + L2)**:
  - **Cache L1 em memória quente**: baseado em `moka` com política concorrente LRU/TinyLFU, respondendo em microssegundos às requisições de tiles mais acessados.
  - **Camada L2 persistente**: suporta diretório em disco local, arquivos MBTiles ou armazenamento de objetos compatível com S3/MinIO via `object_store`.
- **Composição de metatiles 3×3 + proteção Singleflight**:
  - No primeiro *cache miss*, o motor renderiza um super-tile 3×3 unificado e realiza o fatiamento posterior, eliminando cortes de rótulos nas bordas dos tiles e impedindo que rajadas concorrentes na mesma região saturem a CPU com renderizações duplicadas.
- **Grades espaciais integradas (GridSets)**:
  - Inclui nativamente `WebMercatorQuad` (`EPSG:3857`), `WorldCRS84Quad` (`EPSG:4326`) e `CGCS2000` (`EPSG:4490`), além de permitir a definição de GridSets personalizados.
- **Configuração por camada e pré-aquecimento / limpeza em um clique**:
  - Permite definir individualmente por camada os formatos em cache (PNG, JPEG, WebP ou tiles vetoriais MVT), intervalos de níveis de zoom e filtros de parâmetros, bem como disparar tarefas de **Seed (pré-aquecimento)** ou **Truncate (limpeza parcial por extensão ou integral)**.
  - Sempre que transações **WFS-T** inserem, atualizam ou excluem feições, o motor invalida automaticamente apenas os tiles afetados pela envoltória geométrica modificada.

---

## 2. Central de Tarefas em Segundo Plano (`/tasks`)

![Captura de tela da central de tarefas em segundo plano](/images/pt/14-tasks.webp)

- **Monitoramento unificado de operações assíncronas**: centraliza todas as tarefas de pré-aquecimento (`Seed`), limpeza de cache (`Truncate`), importação em lote, migração legada e restauração de instantâneos.
- **Progresso e logs em tempo real**: envia continuamente via SSE (*Server-Sent Events*) o percentual concluído, a contagem de tiles processados, o tempo decorrido e os logs estruturados de execução, com suporte a cancelamento cooperativo seguro de tarefas longas via `CancellationToken` sem vazamento de recursos.
