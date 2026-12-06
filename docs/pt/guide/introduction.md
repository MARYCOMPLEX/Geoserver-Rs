# Introdução ao Projeto e Principais Vantagens

O **GeoServer-RS** é um servidor geoespacial de código aberto de nova geração e estação de trabalho GIS dual, **implementado em sala limpa do zero em Rust puro**. Projetado tanto para clusters nativos em nuvem quanto para intranets corporativas e governamentais desconectadas, ele implementa de forma abrangente os principais protocolos clássicos OGC e as especificações modernas OGC API, acompanhados pela interface visual **GeoServer-RS Studio**, moderna, acessível e equipada com temas claro e escuro.

> [!NOTE] Declaração de Implementação em Sala Limpa e Licença Open-Source
> O GeoServer-RS é uma implementação independente em sala limpa (*clean-room*) escrita estritamente a partir das especificações públicas da OGC, **sem qualquer vínculo, derivação ou reutilização de código** do projeto oficial Java GeoServer da OSGeo (GPL-2.0). O projeto é distribuído sob licença dupla comercialmente amigável **Apache-2.0 OR MIT**. Para detalhes completos de conformidade, consulte a [Política de Desenvolvimento em Sala Limpa (EN)](/CLEAN_ROOM_POLICY).

---

## Por que escolher o GeoServer-RS?

Servidores GIS tradicionais baseados em Java enfrentam desafios recorrentes em consumo de memória, tempo de inicialização a frio, complexidade de implantação offline, consistência entre nós em cluster e experiência interativa em desktop. O GeoServer-RS reestrutura a arquitetura de base para solucionar esses gargalos de engenharia:

| Dimensão de Comparação | Servidor GIS Java Tradicional | GeoServer-RS (Rust Puro) |
| :--- | :--- | :--- |
| **Runtime e Dependências** | Requer JDK, Tomcat, JAI e bibliotecas dinâmicas externas | **Binário único compilado estaticamente**, sem JVM nem bibliotecas dinâmicas GDAL/PROJ por padrão (extensão opcional `gdal-ext`) |
| **Inicialização e Memória** | Inicialização a frio de 10 a 30 s; 1 a 2 GB de heap em repouso | **Inicialização a frio em milissegundos**, consumo em repouso na casa de dezenas de MB e zero pausas de GC |
| **Implantação em Intranet Offline** | Frequentemente exige plugins externos e fontes ou ativos via CDN | **Empacotamento 100% offline** (UI frontend, MapLibre, Monaco, fontes open-source, registro EPSG e mapa-base), auditado em CI para zero URLs externas |
| **Formato do Produto** | Apenas console administrativo Web | **Modo dual: estação desktop nativa (`gs-desktop`) + servidor headless (`gs-server`)**, com sincronização direta do ambiente local para clusters de produção |
| **Catálogo e Concorrência** | Arquivos XML dispersos em disco com bloqueio global de configuração | **SQLite WAL / PostgreSQL** + leituras atômicas sem bloqueio via `ArcSwap<CatalogSnapshot>` e sincronização em tempo real em cluster via `LISTEN/NOTIFY` |
| **Engenharia de Estilos** | Edição manual de SLD em formulários de texto simples | Núcleo unificado `StyleIR`, **assistente visual de classificação temática, conversão bidirecional SLD / MapLibre, relatório diagnóstico, pré-visualização autoritativa e reversão de versões** |
| **Governança de Segurança Espacial** | Exige instalação adicional do plugin GeoFence | **Controle de acesso espacial (Spatial ACL) nativo no núcleo**, com CQL2 em nível de linha, lista de permissão de atributos e recorte por polígono de cerca espacial aplicado de forma uniforme a WMS, WFS, WMTS, WCS e OGC APIs |
| **Licença Open-Source** | GPL-2.0 (copyleft forte) | **Licença dupla Apache-2.0 / MIT** (amigável para integração comercial e desenvolvimento derivado) |

---

## Visão Geral da Pilha Tecnológica

- **Serviços assíncronos e plano de controle**: `tokio`, `axum`, `tower`, `rustls` (com recarga a quente de certificados HTTPS), OpenAPI 3.1 e documentação interativa offline Scalar API.
- **Motor espacial em Rust puro**: `geo`, `i_overlay` (recorte de polígonos e operações booleanas de alto desempenho), `rstar` (índices espaciais R-Tree e resolução de colisões de rótulos) e `proj4rs` (reprojeção com registro EPSG / CGCS2000 embutido).
- **Renderização vetorial e raster**: `tiny-skia` (renderização vetorial com antialiasing), `cosmic-text` (composição tipográfica multilíngue e rotulagem ao longo de linhas) e leitores nativos para GeoTIFF/COG, Shapefile, GeoPackage, FlatGeobuf, GeoParquet, PostGIS, PMTiles e MBTiles.
- **Motor integrado de cache de tiles (`gs-tilecache`)**: composição de metatiles 3×3 com proteção *Singleflight* contra tempestades de requisições, cache L1 em memória via `moka` + camada L2 em disco local, MBTiles ou armazenamento de objetos S3 via `object_store`, e invalidação automática após transações WFS-T.
- **Camada desktop e Studio frontend**: invólucro desktop nativo Tauri v2 (supervisionando o processo filho `gs-server`), React 19, Tailwind CSS v4, MapLibre GL JS, Monaco Editor e fontes variáveis open-source em estilo editorial (`Inter Variable`, `Noto Sans SC Variable` e `JetBrains Mono Variable`).

---

## Próximos Passos

- Deseja colocar o servidor no ar e publicar sua primeira camada em 5 minutos? Consulte o [Início Rápido em 5 Minutos](/pt/guide/quick-start).
- Quer explorar os 22 módulos principais em operação real? Veja a [Visão Geral dos Recursos (25 Capturas)](/pt/features/overview).
- Precisa escolher entre a estação desktop e o servidor ou combinar ambos? Leia [Estação Desktop vs. Servidor em Modo Dual](/pt/guide/desktop-vs-server).
- Planeja migrar um ambiente existente do Java GeoServer original? Siga o guia [Migração do Java GeoServer Original](/pt/guide/migration).
