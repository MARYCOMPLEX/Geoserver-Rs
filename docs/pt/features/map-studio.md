# Estúdio de Mapas Interativo

O **Estúdio de Mapas (Map Studio)** é uma tela interativa unificada voltada à conferência cartográfica diária, verificação de sobreposição multicamadas e inspeção de atributos de feições. Ele combina o **MapLibre GL JS** empacotado offline com **tiles WMS e MVT** renderizados em tempo real pelo motor `gs-render` em Rust puro, suportando tanto aceleração por GPU quanto fallback automático para renderização autoritativa no servidor em ambientes sem placa gráfica.

---

## Interface em Operação (Temas Escuro e Claro)

### Captura no tema escuro

![Estúdio de Mapas interativo no tema escuro](/images/pt/04-map-studio-dark.webp)

### Captura no tema claro

![Estúdio de Mapas interativo no tema claro](/images/pt/05-map-studio-light.webp)

---

## Principais Recursos

1. **Sobreposição multicamadas e controle de visibilidade em tempo real**:
   - A árvore de camadas à esquerda permite ativar qualquer camada vetorial, raster ou grupo de camadas publicado, reordenar o empilhamento dinamicamente, ajustar o controle deslizante de opacidade, trocar o estilo vinculado e centralizar o mapa na extensão da camada (*Zoom to Layer*) em um clique.
2. **Comparação em cortina: pré-visualização no cliente vs. renderização autoritativa do servidor (Swipe)**:
   - Ativa uma divisão deslizante sobre a tela para comparar lado a lado versões distintas de estilo da mesma camada ou tiles vetoriais WebGL frente à renderização raster autoritativa WMS gerada por `tiny-skia`, assegurando fidelidade pixel a pixel antes da publicação.
3. **Inspeção de atributos por pixel (`GetFeatureInfo`)**:
   - Clicar sobre qualquer feição no mapa dispara automaticamente uma requisição OGC WMS `GetFeatureInfo` (o servidor expande a tolerância de acerto conforme o tamanho do símbolo aplicado, atendendo tanto feições vetoriais quanto amostragem de valores de banda raster) e exibe os atributos estruturados em um painel lateral flutuante.
4. **Filtragem dinâmica em tempo real com CQL2**:
   - Sem alterar os dados de origem nem criar camadas auxiliares, insira expressões padrão `CQL2` diretamente na bancada (por exemplo, `PERSONS > 5000000` ou predicados espaciais como `S_INTERSECTS(...)`) para filtrar instantaneamente as feições exibidas.
5. **HUD geoespacial translúcido e compartilhamento rápido**:
   - Exibe em tempo real o sistema de referência de coordenadas ativo (como `EPSG:3857` ou `EPSG:4326`), coordenadas do cursor, denominador de escala padrão OGC e nível de zoom.
   - Permite copiar diretamente os links WMS, WMTS, XYZ ou TileJSON correspondentes à visualização atual ou exportar um projeto nativo **QGIS (`.qgs`)** pronto para abertura imediata no QGIS.
