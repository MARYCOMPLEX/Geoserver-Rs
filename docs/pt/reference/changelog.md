# Registro de Alterações (Changelog)

Esta página documenta as principais evoluções funcionais, melhorias arquiteturais e correções de segurança de cada versão oficial do GeoServer-RS (seguindo o formato [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)).

---

## `v0.1.0` — 2026-12-06 (Primeira Prévia Completa Open-Source)

### Motor Geoespacial Principal (`gs-server` e 16 Crates)
- **Núcleo espacial em Rust puro**: implementação integral dos crates `gs-kernel`, `gs-geo`, `gs-crs`, `gs-cql2`, `gs-catalog`, `gs-security`, `gs-store-api`, `gs-stores`, `gs-style`, `gs-render`, `gs-tilecache`, `gs-ows`, `gs-ogcapi`, `gs-admin-api` e `gs-migrator`, sem JVM nem bibliotecas dinâmicas externas por padrão.
- **Pilha completa de protocolos OGC**: suporte a WMS 1.1.1/1.3.0, WFS 1.1/2.0 (incluindo edição transacional WFS-T), WMTS 1.0/XYZ/TMS/TileJSON, WCS 2.0.1 e OGC APIs modernas (Features, Tiles, Maps, Styles, Coverages e Processes).
- **Cache de tiles integrado e proteção sob alta concorrência**: implementação de `gs-tilecache` (L1 `moka` + L2 em disco/MBTiles/S3, metatiles 3×3 com Singleflight e invalidação automática após WFS-T) e leitura de catálogo sem bloqueios via `ArcSwap<CatalogSnapshot>`.
- **Segurança e controle de acesso espacial (Spatial ACL)**: senhas com Argon2id, cadeia de autenticação JWT / API Key / Basic / OIDC, controle de acesso espacial em streaming (CQL2 em nível de linha, lista de permissão de atributos e recorte por polígono) e trilha completa de auditoria.
- **Validação de migração legada**: testes práticos sobre o conjunto de dados clássico `data/release` do GeoServer original, validando compatibilidade de espaços de trabalho, fontes vetoriais e raster, grupos de camadas, estilos SLD e renderização OGC.

### Estação Desktop em Modo Dual e Studio 2.0 UI (`gs-desktop` e `ui/`)
- **Invólucro desktop nativo Tauri v2**: supervisão independente do processo filho `gs-server --child`, handshake seguro por token via `stdin`, registro local sem cópia de arquivos, permanência em bandeja do sistema, recuperação de foco de janela e compartilhamento seguro em rede local.
- **Interface moderna Studio 2.0**: 22 módulos operacionais redesenhados com temas **Obsidian Dark** e **WCAG AA Daylight**, painel inicial guiado em 3 etapas, barra lateral agrupada de 236 px, paleta de comandos global (`Ctrl+K`) e console inferior de diagnóstico.
- **Fontes variáveis open-source 100% offline**: empacotamento local de `Inter Variable` (com eixo óptico `opsz`), `Noto Sans SC Variable` e `JetBrains Mono Variable` (todas sob licença SIL OFL 1.1), validadas em CI contra qualquer link externo.
- **Resiliência e tratamento de erros na interface**: filtragem de páginas HTML brutas de erros de gateway e deduplicação de notificações Toast por categoria de erro, evitando acúmulo de alertas durante reinícios ou indisponibilidade temporária do backend.

### Documentação e Engenharia Open-Source
- Lançamento do portal oficial de documentação estática baseado em **VitePress** (`docs/`) com fluxo automatizado de publicação no **GitHub Pages** (`.github/workflows/docs.yml`), acompanhado por 25 capturas de tela reais em alta definição e documentação multilíngue open-source.
