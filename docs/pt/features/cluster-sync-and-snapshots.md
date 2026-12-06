# Sincronização de Cluster, Migração Legada e Instantâneos de Configuração

Para cobrir todo o ciclo de vida operacional dos dados geoespaciais corporativos — **migração de sistemas legados → cartografia local no desktop → publicação em clusters de produção → recuperação e reversão via GitOps** — o GeoServer-RS integra nativamente três ferramentas especializadas de engenharia.

---

## 1. Sincronização de Cluster e Instâncias Remotas (`/sync`)

![Captura de tela da sincronização de cluster e instâncias remotas](/images/pt/15-sync.webp)

- **Comparação declarativa (`Diff`)**: ao selecionar uma instância remota `gs-server` a partir do aplicativo desktop ou de um nó controlador, o sistema calcula automaticamente as diferenças estruturadas entre o catálogo local e o remoto em espaços de trabalho, fontes de dados, camadas, grupos de camadas, estilos e regras de controle de acesso espacial (criações, alterações, remoções e conflitos).
- **Proteção contra conflitos por bloqueio otimista e publicação atômica**: utiliza o número de revisão do catálogo e cabeçalhos `ETag` para detectar alterações concorrentes no destino, prevenindo sobrescritas acidentais em produção; após validar a lista de diferenças, o comando `Apply` aplica a atualização incremental de forma atômica e registra todo o histórico de sincronização para auditoria e rastreabilidade.

---

## 2. Assistente de Migração do Java GeoServer Original (`/migration`)

![Captura de tela do assistente de migração do Java GeoServer original](/images/pt/16-migration.webp)

- **Análise automatizada do `data_dir`**: interpreta em sala limpa espaços de trabalho, namespaces, fontes vetoriais e raster, camadas, grupos de camadas, estilos SLD, regras de segurança e configurações do GWC presentes no diretório legado.
- **Fluxo orientado à segurança com verificação prévia**:
  - Permite habilitar o modo **Dry-Run** antes da execução efetiva, apresentando visualmente o inventário de entidades a importar, as regras de remapeamento de caminhos (`OLD_PREFIX=NEW_PREFIX`) e o diagnóstico de itens aproximados ou não suportados.
  - Concluída a conferência, dispara a importação oficial em um clique, sem necessidade de escrever scripts manuais de migração.

---

## 3. Instantâneos de Configuração e Reversão GitOps (`/snapshots`)

![Captura de tela dos instantâneos de configuração e reversão GitOps](/images/pt/17-snapshots.webp)

- **Instantâneos declarativos legíveis por humanos e máquinas**: exporta todo o catálogo espacial atual (espaços de trabalho, definições de fontes de dados, camadas, grupos de camadas, estilos e configurações de serviço) em um arquivo **YAML / JSON** com ordenação determinística, pronto para versionamento em Git, revisão de código (*Code Review*) e rastreamento de mudanças.
- **Sanitização de segredos e políticas flexíveis de restauração**: credenciais em texto claro são removidas por padrão na exportação; ao restaurar ou replicar entre ambientes, é possível escolher entre as estratégias `Skip` (ignorar existentes), `Overwrite` (sobrescrever atualizando) ou `Fail` (interromper em caso de conflito), reconstruindo um catálogo completo em segundos em cenários de recuperação de desastres ou clonagem de data center.
