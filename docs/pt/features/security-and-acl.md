# Central de Segurança e Controle de Acesso Espacial (Spatial ACL)

Em plataformas geoespaciais corporativas e governamentais, controlar apenas se um usuário pode ou não acessar uma camada é insuficiente — frequentemente é obrigatório garantir que **"um operador regional visualize apenas as feições contidas no polígono de sua jurisdição, mantendo colunas sensíveis ocultas"**. O GeoServer-RS incorpora a autenticação **RBAC** e o motor de **controle de acesso espacial em streaming (`gs-security`)** diretamente no núcleo do servidor, interceptando e propagando as restrições de forma uniforme por todos os protocolos OGC.

---

## 1. Matriz de Controle de Acesso Espacial e Simulador de Regras (`/acl`)

![Captura de tela da matriz de controle de acesso espacial (Spatial ACL)](/images/pt/19-acl-studio.webp)

### Controle de acesso espacial refinado em quatro dimensões

1. **Correspondência de sujeito e recurso**: defina regras ordenadas por prioridade combinando perfil (`Role`), espaço de trabalho (`Workspace`), camada específica (`Layer`), protocolo (WMS, WFS, WMTS, WCS ou OGC API) e operação (`Read`, `Write` ou `Admin`), com reordenação direta por arrastar e soltar.
2. **Filtro CQL2 em nível de linha**: anexe expressões CQL2 padrão a cada regra (por exemplo, `region_code = '3301' AND status = 'PUBLIC'`), injetadas obrigatoriamente pelo motor ao consultar bancos de dados ou varrer arquivos em fluxo contínuo.
3. **Lista de permissão de atributos (`Column Allowlist`)**: selecione explicitamente quais campos podem ser expostos; atributos sensíveis (como documentos pessoais ou identificadores internos) são removidos integralmente nas etapas de `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo` e codificação de tiles MVT.
4. **Recorte por polígono de cerca espacial (`Spatial Fence Clipping`)**: delimite a área geográfica autorizada via WKT ou GeoJSON; feições vetoriais que cruzam a fronteira da cerca são recortadas automaticamente pelo `i_overlay` em Rust puro antes da serialização, enquanto mapas e dados raster renderizam exclusivamente o interior da área permitida.
5. **Simulador de regras integrado (`ACL Test Simulator`)**: informe perfil de usuário, camada alvo, operação de protocolo e coordenada de teste para avaliar instantaneamente qual regra foi acionada, o veredito final (`ALLOW` ou `DENY`), o filtro CQL2 efetivo e o conjunto de campos visíveis, prevenindo erros de configuração em produção.

---

## 2. Central de Segurança: Usuários, Perfis, Chaves de API e Auditoria (`/security`)

![Captura de tela da central de segurança](/images/pt/20-security.webp)

- **Gestão de usuários e perfis**: todas as senhas de contas locais são armazenadas com hash **Argon2id** resistente a ataques de força bruta por GPU, com suporte a herança de perfis e atribuição granular de permissões.
- **Cadeia de autenticação multiprotocolo**: suporta simultaneamente **JWT Bearer Token**, **HTTP Basic**, **Chaves de API com escopo (`Scoped API Key`)** (com escopo restrito, prazo de expiração e revogação instantânea) e integração externa de login único **OIDC / OAuth2**.
- **Trilha completa de auditoria de segurança**: todas as alterações no plano de controle e operações sensíveis registram autor, endereço IP de origem, `request_id`, recurso afetado e carimbo de data/hora, com consulta filtrada e exportação via `/api/v1/audit/export`.
- **Defesa em profundidade ativa por padrão**: proteção SSRF para requisições de saída (bloqueando sondagens de redes internas reservadas via SLD remoto ou serviços em cascata), validação de `Host`/`Origin` e proibição estrita de tokens em parâmetros de query da URL (impondo autenticação exclusiva por cabeçalhos HTTP). Consulte detalhes adicionais no [Guia de Endurecimento de Segurança (EN)](/SECURITY_HARDENING).
