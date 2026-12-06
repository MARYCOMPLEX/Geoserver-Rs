# Arquitetura em Rust Puro e Camadas de Crates

O GeoServer-RS adota uma **arquitetura em camadas baseada em Cargo Workspace multicrate**, com alta coesão e baixo acoplamento, composta por 16 crates de biblioteca principais e 2 aplicações executáveis. A compilação padrão **não depende de nenhuma JVM nem de bibliotecas dinâmicas C/C++ GIS externas**, permitindo habilitar extensões opcionais como `gdal-ext` sob demanda via *feature flags*.

---

## Visão Macro da Arquitetura do Sistema

```text
┌────────────────────────────────────────────────────────────────────────────┐
│          Camada de Clientes (Clientes OGC e GeoServer-RS Studio)           │
│  QGIS · OpenLayers · MapLibre · Leaflet · Cesium · GeoServer-RS Studio UI  │
└───────────────┬──────────────────────────────────────────┬─────────────────┘
                │ /geoserver/{wms,wfs,wcs,wmts,ogc/*}      │ /api/v1/* (OpenAPI 3.1)
                ▼                                          ▼
┌────────────────────────────────────────────────────────────────────────────┐
│              apps/gs-server (Axum + Tokio + rustls + rust-embed)           │
│         VirtualServiceMiddleware · Auth Chain · QoS · Metrics · SSE        │
├───────────────────────────┬──────────────────────────┬─────────────────────┤
│        crates/gs-ows      │     crates/gs-ogcapi     │  crates/gs-admin-api│
│  WMS · WFS/T · WMTS · WCS │ Features/Tiles/Maps/Proc │ CRUD · Sync · Upload│
├───────────────────────────┴──────────────────────────┴─────────────────────┤
│  crates/gs-security (RBAC / Spatial ACL / SSRF)  ·  crates/gs-tilecache    │
│  crates/gs-render (tiny-skia / cosmic-text / MVT)·  crates/gs-style (IR)   │
│  crates/gs-catalog (ArcSwap<Snapshot> / SQLite WAL / PostgreSQL)           │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-store-api ──> crates/gs-stores (PostGIS/GPKG/SHP/COG/PMTiles)   │
│                      └── crates/gs-store-gdal (feature gdal-ext opcional)  │
├────────────────────────────────────────────────────────────────────────────┤
│  crates/gs-geo (geo/i_overlay/rstar) · crates/gs-crs (proj4rs/EPSG)        │
│  crates/gs-cql2 (Filter AST/SQL)     · crates/gs-migrator (data_dir)       │
│  crates/gs-kernel (RequestContext / GsError / AES-256-GCM / MemoryBudget)  │
└────────────────────────────────────────────────────────────────────────────┘
```

---

## Responsabilidades dos Crates Principais

| Crate / App | Camada | Responsabilidades Principais |
| :--- | :--- | :--- |
| `crates/gs-kernel` | Infraestrutura | `RequestContext`, `RuntimeMode`, `VirtualServiceScope`, `DropGuard` de cancelamento, erro unificado `GsError` (HTTP/OGC/RFC 7807), UUID v7, encapsulamento de chaves AES-256-GCM, `MemoryBudget` e `BackgroundTaskRegistry` |
| `crates/gs-geo` | Base Espacial | Modelo geométrico unificado, codificação/decodificação WKB/EWKB/WKT/GeoJSON/GML, recorte de polígonos e operações booleanas via `i_overlay`, simplificação geométrica, buffers e índice espacial R-Tree |
| `crates/gs-crs` | Referência Espacial | Registro offline EPSG embutido (incluindo toda a série CGCS2000 `4490–4554`), parser WKT1/WKT2, transformação de coordenadas com `proj4rs`, conformidade de ordem de eixos OGC e reprojeção de caixas delimitadoras |
| `crates/gs-cql2` | Expressões de Filtro | AST unificada de filtros com parsing de CQL, ECQL, CQL2-Text, CQL2-JSON e OGC Filter XML, avaliação em memória e compilação parametrizada para pushdown SQL |
| `crates/gs-catalog` | Catálogo e Persistência | Modelo de domínio `Workspace`, `Store`, `Resource`, `Layer`, `LayerGroup` e `Style`, instantâneos sem bloqueio com `ArcSwap<CatalogSnapshot>`, repositórios SQLite WAL e PostgreSQL e instantâneos YAML |
| `crates/gs-security` | Segurança e Cerca Espacial | Cadeia de autenticação JWT, API Key, Basic, OIDC e sessão Desktop, RBAC, controle de acesso espacial em streaming (CQL2 por linha, lista de permissão de colunas e recorte por polígono), proteção SSRF e validação de Host/Origin |
| `crates/gs-store-api` | Abstração de Fontes | Traits centrais `VectorStore`, `VectorTransactionalStore`, `CoverageReader`, `TileSource`, `VectorQuery` e `FeatureBatch` |
| `crates/gs-stores` | Fontes em Rust Puro | Implementações nativas para PostGIS, GeoPackage, Shapefile, GeoJSON, FlatGeobuf, GeoParquet, COG/GeoTIFF, PMTiles, MBTiles, ImageMosaic e Cascading OWS |
| `crates/gs-store-gdal` | Extensão Opcional | Integração opcional com drivers GDAL/OGR via `--features gdal-ext` para formatos legados ou especializados de sensoriamento remoto e vetores |
| `crates/gs-style` | Compilação de Estilos | Núcleo unificado `StyleIR`, compilador bidirecional SLD 1.0/SE 1.1 e MapLibre v8 JSON, relatório diagnóstico estruturado e conversão entre escala OGC e Zoom |
| `crates/gs-render` | Motor de Renderização | `VectorRenderPipeline` (`tiny-skia` + `cosmic-text` + resolução de colisão `rstar`), `DirectRasterPipeline`, rotulagem ao longo de linhas, codificadores MVT/PNG/JPEG/WebP/SVG/PDF e renderização de legendas |
| `crates/gs-tilecache` | Cache de Tiles Integrado | Cálculo de grades GridSet, metatiles 3×3 com Singleflight, cache L1 `moka` em memória e L2 em disco/MBTiles/S3, invalidação após WFS-T e motor de pré-aquecimento (Seed) |
| `crates/gs-ows` | Protocolos OGC Clássicos | Despachante OWS unificado, roteamento por escopo de serviço virtual, WMS 1.1.1/1.3.0, WFS 1.1/2.0 (incluindo WFS-T), WMTS 1.0/XYZ/TMS e WCS 2.0.1 |
| `crates/gs-ogcapi` | OGC APIs Modernas | OGC API Features, Tiles, Maps, Styles, Coverages e Processes com OpenAPI 3.1 e visualização HTML offline |
| `crates/gs-admin-api` | Plano de Controle | API REST fortemente tipada `/api/v1/*`, registro local sem cópia, upload fragmentado retomável, protocolo de sincronização incremental de cluster e fluxo de eventos SSE |
| `crates/gs-migrator` | Motor de Migração | Parser em sala limpa de `data_dir` do Java GeoServer (XML, SLD, JCEKS e regras de segurança) com geração de relatório de migração |
| `apps/gs-server` | Aplicação Servidor | CLI e servidor HTTP/HTTPS em binário único (com ativos offline `ui/dist` embutidos) |
| `apps/gs-desktop` | Estação Desktop | Invólucro nativo Tauri v2 que supervisiona `gs-server` como processo filho independente, com bandeja do sistema, arrastar e soltar sem cópia, Keyring do SO e exportação QGIS |

---

## Leitura Aprofundada

Para detalhes internos sobre orçamento de memória, bloqueios Singleflight, esquema relacional do catálogo e modelo de concorrência, consulte o documento arquitetural completo em inglês: [Especificação de Arquitetura (ARCHITECTURE.md)](/ARCHITECTURE).
