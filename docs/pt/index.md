---
layout: home

hero:
  name: "GeoServer-RS"
  text: "Servidor Geoespacial em Rust Puro e Estação de Trabalho GIS Dual"
  tagline: "Zero JVM · Zero bibliotecas dinâmicas externas · 100% pronto para uso offline · Compatível com OGC WMS / WFS / WMTS / WCS e OGC APIs modernas · Studio integrado com temas claro e escuro"
  image:
    src: /logo.svg
    alt: Logotipo do GeoServer-RS
  actions:
    - theme: brand
      text: Início Rápido em 5 Minutos
      link: /pt/guide/quick-start
    - theme: alt
      text: Tour de Recursos (25 Capturas)
      link: /pt/features/overview
    - theme: alt
      text: Arquitetura e Matriz de Protocolos
      link: /pt/reference/architecture

features:
  - icon: { src: '/icons/engine.svg', width: 22, height: 22 }
    title: Motor Geoespacial de Alto Desempenho em Rust Puro
    details: Construído do zero sobre Tokio, Axum, tiny-skia, cosmic-text, geo, i_overlay e proj4rs. Inicialização a frio em milissegundos, sem consumo excessivo de memória da JVM nem pausas de coleta de lixo, sustentando renderização cartográfica concorrente e entrega contínua de feições em um único processo.
  - icon: { src: '/icons/topology.svg', width: 22, height: 22 }
    title: Estação Desktop e Servidor em Cluster em Modo Dual
    details: Um único motor impulsiona tanto a estação de trabalho desktop nativa em Tauri v2 (registro local sem cópia, importação por arrastar e soltar, motor sidecar supervisionado) quanto o servidor headless em binário único ou clusters Kubernetes escaláveis horizontalmente, com sincronização incremental do ambiente local para produção.
  - icon: { src: '/icons/offline.svg', width: 22, height: 22 }
    title: 100% Pronto para Intranets e Ambientes Offline
    details: O Studio frontend, MapLibre GL JS, Monaco Editor, fontes variáveis de código aberto, registro EPSG embutido (incluindo CGCS2000), biblioteca básica de símbolos e mapa-base de referência são compilados no binário único e auditados em CI com zero requisições externas, atendendo prontamente redes corporativas e governamentais isoladas.
  - icon: { src: '/icons/protocols.svg', width: 22, height: 22 }
    title: Pilha Completa de Protocolos OGC Clássicos e Modernos
    details: Cobertura integral de WMS 1.1.1/1.3.0, WFS 1.1/2.0 (incluindo edição transacional WFS-T), WMTS 1.0/XYZ/TMS/TileJSON e WCS 2.0.1, em conjunto com as especificações modernas OGC API Features, Tiles, Maps, Styles, Coverages e Processes.
  - icon: { src: '/icons/style.svg', width: 22, height: 22 }
    title: Estúdio de Estilos Bidirecional SLD e MapLibre
    details: Baseado no núcleo unificado StyleIR, oferece conversão bidirecional entre SLD 1.0 / SE 1.1 e MapLibre v8 JSON com relatório diagnóstico item a item, assistente visual de classificação temática, pré-visualização autoritativa no servidor, comparação em cortina e reversão de versões em um clique.
  - icon: { src: '/icons/security.svg', width: 22, height: 22 }
    title: Controle de Acesso Espacial no Núcleo e Segurança Zero-Trust
    details: Inclui RBAC nativo, autenticação JWT / API Key / OIDC e matriz de controle de acesso espacial em fluxo contínuo, com filtros CQL2 em nível de linha por perfil, lista de permissão de atributos e recorte por polígono de cerca espacial em todos os protocolos OGC, com trilha de auditoria completa.
---

<div class="gs-hero-showcase">
  <img src="/images/pt/01-dashboard-dark.webp" alt="Captura de tela real do painel inicial do GeoServer-RS Studio no tema escuro" />
</div>

<div class="gs-hero-showcase">
  <div class="gs-metric-strip">
    <div class="gs-metric-item">
      <div class="gs-metric-value">16+ Crates</div>
      <div class="gs-metric-label">Motor geoespacial modular em Rust puro</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">0 JVM / 0 CDN</div>
      <div class="gs-metric-label">Binário único · 100% pronto para intranet offline</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">22 Módulos</div>
      <div class="gs-metric-label">Studio moderno com temas claro e escuro</div>
    </div>
    <div class="gs-metric-item">
      <div class="gs-metric-value">Apache-2.0 / MIT</div>
      <div class="gs-metric-label">Licença dupla open-source em sala limpa</div>
    </div>
  </div>
</div>

<div class="gs-hero-showcase">
  <div class="gs-shot-grid">
    <div class="gs-shot-card">
      <img src="/images/pt/04-map-studio-dark.webp" alt="Captura de tela real do Estúdio de Mapas interativo" />
      <div class="gs-shot-caption">Estúdio de Mapas: sobreposição multicamadas, HUD de escala, inspeção instantânea e comparação em cortina</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/pt/06-style-studio-dark.webp" alt="Captura de tela real do Estúdio de Estilos cartográficos" />
      <div class="gs-shot-caption">Estúdio de Estilos: Monaco Editor offline, conversão bidirecional SLD e MapLibre e pré-visualização ao vivo</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/pt/02-dashboard-light.webp" alt="Captura de tela real do painel inicial no tema claro diurno" />
      <div class="gs-shot-caption">Tema claro WCAG AA: alternância instantânea entre modo claro e escuro com fontes variáveis open-source offline</div>
    </div>
    <div class="gs-shot-card">
      <img src="/images/pt/19-acl-studio.webp" alt="Captura de tela real da matriz de controle de acesso espacial (ACL)" />
      <div class="gs-shot-caption">Controle de acesso espacial (ACL): filtros CQL2 por linha, lista de permissão de campos e simulador de regras</div>
    </div>
  </div>
</div>
