# Protocolos Padrão OGC e Bancada Interativa de Testes

O GeoServer-RS implementa simultaneamente os **OGC Web Services (OWS)** clássicos e a nova família **OGC API** baseada em REST/JSON, oferecendo ainda uma **Bancada de Testes OGC (OGC Demo Builder)** integrada que permite validar cada operação, imagem renderizada e resposta de dados diretamente no navegador, sem depender do Postman nem montar URLs manualmente.

---

## Bancada Interativa de Protocolos (`/demo`)

![Captura de tela da bancada interativa de protocolos OGC](/images/pt/18-ogc-demo.webp)

### Capacidades da bancada

- **Modelos prontos para todos os protocolos**: inclui construtores de requisições para WMS (`GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic`), WFS (`GetFeature` em GeoJSON, GML, CSV, FlatGeobuf e SHAPE-ZIP), WMTS (`GetTile`), WCS (`GetCoverage`) e OGC API (`Features`, `Tiles`, `Maps`, `Styles`, `Coverages` e `Processes`).
- **Preenchimento dinâmico vinculado ao catálogo**: ao selecionar qualquer camada publicada, a interface preenche automaticamente sua extensão real (`BBOX`), sistema de referência (`CRS`) e estilos disponíveis, tratando corretamente detalhes normativos como a **ordem de eixos latitude-primeiro do `EPSG:4326` no WMS 1.3.0**.
- **Visualização imediata em modo duplo**:
  - Respostas gráficas (PNG, JPEG, WebP e SVG) são exibidas inline juntamente com a medição em milissegundos do tempo de renderização e do tamanho do payload.
  - Respostas textuais e estruturadas (XML, GeoJSON e JSON) são renderizadas com realce de sintaxe no Monaco Editor embutido, com cópia rápida do comando `curl` ou da URL completa da requisição.

---

## Cobertura Completa de Protocolos OGC

| Família de Protocolo | Versões / Especificações | Endpoints Típicos | Principais Capacidades |
| :--- | :--- | :--- | :--- |
| **WMS** | `1.1.1` / `1.3.0` | `/geoserver/[ws/]wms` | `GetCapabilities`, `GetMap`, `GetFeatureInfo`, `GetLegendGraphic` e `DescribeLayer`; suporte a `CQL_FILTER`, `TIME`, `ELEVATION`, `ENV` e múltiplos formatos de saída (PNG, PNG8, JPEG, WebP, SVG e PDF) |
| **WFS e WFS-T** | `1.1.0` / `2.0.0` | `/geoserver/[ws/]wfs` | Consultas de feições em streaming ponta a ponta (sem bufferização integral em memória), paginação, *Stored Queries*, edição transacional atômica WFS-T (PostGIS e GeoPackage) e invalidação automática de cache |
| **WMTS / XYZ / TMS** | WMTS `1.0.0` / TMS `1.0.0` / TileJSON `3.0` | `/geoserver/gwc/service/wmts`, `/geoserver/tiles/{layer}/{z}/{x}/{y}.{ext}` | KVP e RESTful, metatiles 3×3, tiles vetoriais MVT, validação via ETag e `304 Not Modified` |
| **WCS** | `2.0.1` | `/geoserver/[ws/]wcs` | `GetCapabilities`, `DescribeCoverage` e `GetCoverage`; suporte a recorte espacial/temporal, reprojeção, reamostragem e subconjunto de bandas (`RANGESUBSET`) |
| **OGC API** | Features / Tiles / Maps / Styles / Coverages / Processes | `/geoserver/ogc/{api}/v1` | JSON, GeoJSON e OpenAPI 3.1 nativos com visualização HTML offline e suporte a filtragem CQL2 |

> Para a lista detalhada de suporte parâmetro a parâmetro e regras de roteamento de serviços virtuais, consulte a [Matriz de Suporte a Protocolos OGC (EN)](/PROTOCOL_MATRIX).
