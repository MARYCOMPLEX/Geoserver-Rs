# Perguntas Frequentes e Solução de Problemas (FAQ)

## Instalação e Inicialização

### P1: É necessário instalar Java, GDAL ou PROJ previamente para executar o GeoServer-RS?
**Não.** A compilação padrão gera um binário único estaticamente vinculado em Rust puro, incorporando `geo`, `i_overlay`, `proj4rs` (com registro offline EPSG/CGCS2000), `tiny-skia`, `cosmic-text` e SQLite. Apenas quando houver necessidade de ler formatos legados ou proprietários muito específicos de sensoriamento remoto ou CAD é que se recomenda habilitar o adaptador opcional GDAL com `--features gdal-ext`.

### P2: Esqueci de anotar a senha aleatória gerada na primeira inicialização do `gs-server`. Como recuperá-la?
Execute o comando CLI abaixo para gerar novamente ou redefinir com segurança a senha da conta `admin` (armazenada com hash Argon2id):

```bash
gs-server user reset-admin --data-dir ./data_dir --username admin
```

### P3: Ao abrir `gs-desktop.exe` no Windows, nenhuma janela nova aparece. O que ocorreu?
O GeoServer-RS Desktop utiliza um bloqueio de instância única para proteger a integridade do banco de catálogo. Se a janela foi fechada anteriormente com a opção de permanecer residente na bandeja do sistema ativada, um novo clique duplo em `gs-desktop.exe` reabre e traz a janela existente para primeiro plano; você também pode clicar com o botão direito no ícone da bandeja do sistema e selecionar **Abrir Estúdio** ou **Sair**.

---

## Renderização de Mapas e Estilos

### P4: Por que uma requisição WMS 1.3.0 usando `EPSG:4326` retorna o mapa deslocado ou em branco?
Conforme a especificação oficial OGC WMS 1.3.0, o parâmetro `BBOX` para `EPSG:4326` segue rigorosamente a ordem **latitude-primeiro (`ymin,xmin,ymax,xmax`)**, enquanto o WMS 1.1.1 e o `CRS:84` adotam **longitude-primeiro (`xmin,ymin,xmax,ymax`)**. O GeoServer-RS cumpre estritamente o padrão OGC; se o cliente utilizar longitude-primeiro, passe `CRS=CRS:84` ou `VERSION=1.1.1`.

### P5: Rótulos com caracteres especiais ou CJK em contêineres Linux offline podem aparecer como quadrados vazios ("tofu")?
**Não.** O motor já incorpora uma fonte compacta de fallback e varre automaticamente tanto as fontes do sistema operacional quanto o diretório gerenciado `<data_dir>/fonts/`. Além disso, é possível enviar fontes personalizadas `.ttf` ou `.otf` diretamente pela página **Ícones e Fontes** do Studio com aplicação imediata.

### P6: É normal existir pequenas diferenças no posicionamento de rótulos entre a tela do MapLibre e a imagem WMS do servidor?
**Sim, trata-se do comportamento esperado.** No navegador, o MapLibre GL JS utiliza renderização rápida aproximada via WebGL SDF, enquanto o motor servidor `gs-render` aplica `tiny-skia`, `cosmic-text` e detecção precisa de colisões com `rstar` (renderização autoritativa). Utilize sempre a **pré-visualização autoritativa do servidor** ou a **comparação em cortina** no Estúdio de Mapas ou no Estúdio de Estilos para validar o resultado final de produção.

---

## Segurança e Migração

### P7: Como compartilhar mapas da estação desktop com colegas na rede local com segurança?
Ao ativar o **Compartilhamento em Rede Local** nas **Configurações do Sistema** ou pelo menu da bandeja, o `gs-server` passa a escutar em `0.0.0.0` e **habilita obrigatoriamente a autenticação em todas as interfaces**, bloqueando acessos anônimos não autorizados. Em seguida, acesse **Usuários e Chaves** para emitir chaves de API com escopo mínimo e prazo de validade para os colegas.

### P8: Após migrar do Java GeoServer original, será necessário reescrever aplicações QGIS ou OpenLayers?
Os endpoints de serviços OGC (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` e serviços virtuais por espaço de trabalho) permanecem compatíveis, permitindo migrar clientes cartográficos praticamente sem modificações. Apenas scripts de automação administrativa precisam ser atualizados da antiga API XML `/geoserver/rest/*` para a nova API JSON fortemente tipada `/api/v1/*`.
