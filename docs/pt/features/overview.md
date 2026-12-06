# Visão Geral dos Recursos em Operação

Esta seção documenta todos os 22 módulos principais do **GeoServer-RS Studio** por meio de **25 capturas de tela reais em alta definição obtidas contra uma instância em execução do motor geoespacial `gs-server` em Rust puro** (nos temas escuro e claro). Todos os espaços de trabalho, fontes de dados, 24 camadas vetoriais e raster, 4 grupos de camadas compostos, 27 estilos SLD e 13 regras de controle de acesso espacial (ACL) exibidos nas imagens são servidos diretamente pelo `gs-server`, com **zero dados simulados e zero requisições a CDNs externos**.

---

## Mapa de Navegação dos Módulos

| Categoria | Telas Principais | Destaques Funcionais | Guia Detalhado |
| :--- | :--- | :--- | :--- |
| **Área de Trabalho** | Painel Inicial, Importação de Dados | Fluxo guiado em 3 etapas, registro local sem cópia por arrastar e soltar, cópia direta de endpoints OGC, temas claro e escuro | [Painel e Importação](/pt/features/dashboard-and-import) |
| **Mapas e Estilos** | Estúdio de Mapas, Estúdio de Estilos | Sobreposição multicamadas em tempo real, comparação em cortina, inspeção de feições por pixel, conversão bidirecional SLD e MapLibre, assistente de classificação temática | [Estúdio de Mapas](/pt/features/map-studio) · [Estúdio de Estilos](/pt/features/style-studio) |
| **Catálogo Espacial** | Espaços de Trabalho, Fontes de Dados, Camadas, Grupos de Camadas, Ícones e Fontes | Gestão unificada de fontes vetoriais, raster e de tiles, detecção automática de CRS, cálculo de extensão, grupos de camadas compostos e símbolos/fontes offline | [Gestão do Catálogo](/pt/features/catalog-management) |
| **Cache e Operações** | Cache de Tiles, Tarefas em Segundo Plano | Cache multinível L1/L2, metatiles 3×3, gestão de GridSets, tarefas de pré-aquecimento (Seed) e limpeza (Truncate) com logs de progresso em tempo real | [Cache de Tiles e Tarefas](/pt/features/tile-cache-and-tasks) |
| **Sincronização e Migração** | Sincronização de Cluster, Migração Legada, Instantâneos de Configuração | Sincronização incremental Diff/Apply do desktop para clusters remotos, migração automatizada do `data_dir` Java, instantâneos YAML para GitOps | [Sincronização e Instantâneos](/pt/features/cluster-sync-and-snapshots) |
| **Depuração de Protocolos** | Bancada de Testes OGC | Construtor interativo de requisições WMS, WFS, WCS, WMTS e OGC APIs com pré-visualização inline de mapas e respostas GeoJSON/XML | [Protocolos OGC](/pt/features/ogc-protocols) |
| **Governança de Segurança** | Controle de Acesso Espacial (ACL), Central de Segurança | RBAC de usuários, perfis e chaves de API, cerca espacial por polígono e filtros CQL2 por linha, simulador de regras e logs de auditoria | [Segurança e ACL Espacial](/pt/features/security-and-acl) |
| **Monitoramento e Configurações** | Serviços, Configurações, Observabilidade, Sobre, Autenticação | Ativação, limites e cotas por protocolo, métricas Prometheus, ajuste dinâmico de nível de log sem reinício e login em modo dual | [Observabilidade e Configurações](/pt/features/observability-and-settings) |

---

## Sistema de Design com Temas Claro e Escuro

O GeoServer-RS Studio integra duas paletas completas de tokens de design — **Obsidian Dark (`#080C12`)** e **WCAG AA Daylight (`#F3F5F8`)** — combinadas com fontes variáveis open-source empacotadas offline (`Inter Variable`, `Noto Sans SC Variable` e `JetBrains Mono Variable`), permitindo alternância instantânea e sem cintilação pela barra superior:

<div class="gs-shot-grid">
  <div class="gs-shot-card">
    <img src="/images/pt/01-dashboard-dark.webp" alt="Painel inicial do GeoServer-RS Studio no tema escuro" />
    <div class="gs-shot-caption">Tema Obsidian Dark (conforto visual para longas sessões de cartografia)</div>
  </div>
  <div class="gs-shot-card">
    <img src="/images/pt/02-dashboard-light.webp" alt="Painel inicial do GeoServer-RS Studio no tema claro" />
    <div class="gs-shot-caption">Tema claro WCAG AA (alta legibilidade em ambientes corporativos iluminados)</div>
  </div>
</div>

---

## Recursos Globais de Produtividade

- **Paleta de Comandos Global (`Ctrl + K` / `Cmd + K`)**: em qualquer tela, pressione o atalho para pesquisar de forma aproximada todas as camadas, estilos, espaços de trabalho e páginas administrativas, navegando diretamente ao destino.
- **Seletor de Instâncias no Cabeçalho**: no aplicativo desktop, alterne instantaneamente entre o **motor local embarcado** e múltiplas **instâncias remotas `gs-server` de homologação ou produção**.
- **Barra de Status em Tempo Real**: exibe permanentemente o estado de conexão com o motor, o número de revisão do catálogo (`rev`), o CRS ativo, as coordenadas do cursor, o nível de zoom e o **console de diagnóstico ao vivo** expansível em um clique.
