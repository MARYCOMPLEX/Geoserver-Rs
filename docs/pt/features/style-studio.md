# Estúdio de Estilos Cartográficos

O **Estúdio de Estilos (Style Studio)** supera a rotina tradicional de editar longos documentos XML manualmente sem retorno visual imediato, reunindo em um só ambiente o **assistente visual de classificação temática, o editor de código profissional Monaco, a conversão bidirecional SLD / MapLibre com relatório diagnóstico, a pré-visualização autoritativa em tempo real no servidor e a reversão de histórico de versões**.

---

## Interface em Operação (Temas Escuro e Claro)

### Captura no tema escuro

![Estúdio de Estilos no tema escuro](/images/pt/06-style-studio-dark.webp)

### Captura no tema claro

![Estúdio de Estilos no tema claro](/images/pt/07-style-studio-light.webp)

---

## Principais Recursos

1. **Núcleo unificado `StyleIR` com suporte nativo a dois formatos**:
   - Suporte simultâneo a **OGC SLD 1.0 / Symbology Encoding 1.1 (XML)** e **MapLibre Style Specification v8 (JSON)**.
   - Ao editar e salvar, o **código-fonte original e seus comentários são preservados integralmente**, enquanto o backend compila o estilo instantaneamente em uma representação `StyleIR` fortemente tipada para renderização acelerada pelo `gs-render`.
2. **Conversão bidirecional SLD / MapLibre com relatório de diagnóstico**:
   - O botão de conversão na barra de ferramentas alterna de forma bidirecional entre SLD XML e MapLibre JSON.
   - Aplica rigorosamente a fórmula padrão OGC de pixel de 0,28 mm para converter `ScaleDenominator` e `Zoom` com precisão e gera um **Relatório de Conversão** estruturado, indicando para cada regra se o mapeamento é `Exact` (exato), `Approximated` (aproximado) ou `Unsupported` (suportado apenas na renderização do servidor).
3. **Formulário visual e assistente de classificação temática**:
   - Ajuste cores de preenchimento, espessura de contorno, padrões tracejados, tamanho de símbolos pontuais, fontes e halos de rótulos, bem como rampas de cores (`ColorMap`) para MDE raster, sem precisar memorizar tags XML.
   - Calcula automaticamente classes de intervalos iguais ou quantis sobre campos numéricos vetoriais (como população, área ou elevação) e gera as regras de estilo correspondentes.
4. **Monaco Editor integrado 100% offline**:
   - Incorpora o Monaco Editor empacotado localmente (incluindo workers offline para XML, JSON e CQL2) e a fonte com ligaduras `JetBrains Mono Variable`, com atalho `Ctrl+S` para salvamento, destaque sintático e **sublinhado de erros em linha** retornado pelo validador `gs-style`.
5. **Pré-visualização autoritativa no servidor e reversão de versões**:
   - O painel de pré-visualização à direita vincula qualquer camada real do catálogo para acionar `/api/v1/styles/preview` e `GetLegendGraphic`, atualizando mapa e legenda em tempo real.
   - Cada salvamento cria automaticamente um instantâneo imutável de versão, permitindo comparar alterações e reverter para qualquer revisão anterior em um clique.
