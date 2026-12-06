# Migração do Java GeoServer Original

O GeoServer-RS preserva alta fidelidade nos **conceitos de domínio espacial** (`Workspace`, `Store`, `Layer`, `LayerGroup` e `Style`) e nos **caminhos de endpoints de serviços OGC** (`/geoserver/wms`, `/geoserver/wfs`, `/geoserver/wcs`, `/geoserver/gwc/service/wmts` e serviços virtuais por espaço de trabalho). Como resultado, clientes existentes em **QGIS, OpenLayers, MapLibre, Leaflet, Cesium e ArcGIS** costumam migrar com transparência, sem alterações no código das aplicações consumidoras.

Além disso, o GeoServer-RS inclui o motor de migração automatizado em sala limpa `gs-migrator`, acessível tanto por linha de comando para migrações em lote quanto pelo **Assistente de Migração Legada** na interface gráfica.

---

## Processo de Migração em Quatro Etapas

### Etapa 1: Verificação prévia somente leitura (`Dry-Run`)

Recomenda-se fortemente iniciar com `--dry-run` para gerar um relatório estruturado de diagnóstico, conferindo mapeamentos de caminhos, conversões de estilos e eventuais alertas sem modificar nenhum dado no diretório de destino:

```bash
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --dry-run
```

### Etapa 2: Remapeamento de caminhos e migração segura de credenciais

- **Reescrita de caminhos de arquivo**: utilize `--remap-path "PREFIXO_ANTIGO=PREFIXO_NOVO"` (pode ser repetido várias vezes) para corrigir automaticamente caminhos absolutos encontrados nos arquivos `datastore.xml` e `coveragestore.xml` legados.
- **Senhas criptografadas de fontes de dados**: caso o `data_dir` original utilize um repositório de chaves JCEKS para criptografar senhas de bancos como PostGIS, informe `--master-password-env LEGACY_MASTER_PW` apontando para a variável de ambiente que contém a senha mestra (evitando expor credenciais no histórico do shell). O motor de migração descriptografa e recriptografa imediatamente cada segredo usando a chave mestra **AES-256-GCM** do GeoServer-RS.
- **Atualização gradual de hashes de usuários**: hashes legados importados são marcados como históricos e atualizados automaticamente de maneira transparente para **Argon2id** no primeiro login bem-sucedido do usuário no GeoServer-RS.

### Etapa 3: Execução da migração definitiva (CLI ou Assistente no Studio)

Execução via linha de comando:

```bash
export LEGACY_MASTER_PW="<legacy-master-password>"
gs-server migrate-geoserver \
  --from /srv/legacy-geoserver/data_dir \
  --data-dir /var/lib/geoserver/data_dir \
  --remap-path "/old/gis=/srv/gis-data" \
  --master-password-env LEGACY_MASTER_PW
```

Como alternativa, acesse a tela **Migração Legada** no aplicativo desktop ou no Web Studio, selecione o diretório de origem, configure as regras de remapeamento de caminhos e acione a importação direta, acompanhando em tempo real a contagem detalhada de espaços de trabalho, fontes de dados, camadas, grupos de camadas e estilos migrados (veja [Sincronização de Cluster, Instantâneos e Migração](/pt/features/cluster-sync-and-snapshots)).

### Etapa 4: Validação cartográfica e virada de tráfego

1. Revise cada entrada `EXACT`, `APPROXIMATED` e `UNSUPPORTED` no arquivo `migration-report.json` (por exemplo, detalhes sobre estilos CSS/YSLD ou modelos FreeMarker).
2. Inspecione as principais camadas e grupos de camadas no **Estúdio de Mapas**, conferindo sistemas de referência de coordenadas, caixas delimitadoras, rótulos e simbologia.
3. Concluída a validação, redirecione o proxy reverso ou DNS para o GeoServer-RS.

---

## Decisões Arquiteturais Intencionais (Avalie Previamente)

Para manter uma base de código enxuta, fortemente tipada e de alta segurança, o GeoServer-RS não busca compatibilidade histórica 1:1 em dois pontos específicos:

1. **API REST do plano de controle administrativo**: os endpoints XML legados `/geoserver/rest/*` não são emulados; em seu lugar, o servidor fornece uma API moderna **JSON fortemente tipada OpenAPI 3.1 em `/api/v1/*`**, com autenticação obrigatória, controle de concorrência otimista via `ETag` / `If-Match` e respostas de erro padronizadas conforme RFC 7807. A tabela completa de equivalência consta no [Guia de Engenharia de Migração (EN)](/MIGRATION_GUIDE).
2. **Protocolos legados descontinuados**: não são implementados os protocolos em desuso **CSW 2.0.2**, **XML WPS 1.0/2.0** nem **WCS 1.0/1.1**. Recomenda-se adotar os padrões modernos equivalentes: **OGC API Processes** e **WCS 2.0.1 / OGC API Coverages**.
