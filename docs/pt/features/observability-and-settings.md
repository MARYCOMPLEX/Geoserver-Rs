# Configuração de Serviços, Observabilidade e Autenticação

Além da catalogação de dados espaciais e da produção cartográfica, o GeoServer-RS Studio fornece um painel operacional pronto para produção que reúne governança por protocolo, observabilidade em tempo de execução, autodiagnóstico offline e autenticação para múltiplas instâncias.

---

## 1. Controle Global e Parâmetros de Serviços OGC (`/services`)

![Captura de tela da configuração global dos serviços OGC](/images/pt/21-services.webp)

- **Governança individual por protocolo**: habilite ou desabilite separadamente **WMS, WFS, WMTS, WCS e OGC API** (ao desativar um protocolo, seus endpoints passam imediatamente a retornar `404 / ServiceDisabled`, reduzindo a superfície de ataque).
- **Cotas operacionais e metadados de serviço**: configure título público, resumo, dimensões máximas de imagem por requisição, limite máximo de feições por página WFS, nível padrão de antialiasing e políticas de cache, com suporte a sobrescrita específica por espaço de trabalho.

---

## 2. Configurações Globais do Sistema (`/settings`)

![Captura de tela das configurações globais do sistema](/images/pt/22-settings.webp)

- **Parâmetros globais de operação**: centralize a URL base de proxy reverso (`proxy_base_url`), conjunto de caracteres, precisão numérica, dados de contato e cotas padrão de concorrência (QoS).
- **Recursos exclusivos da estação desktop**: no modo `gs-desktop`, gerencie múltiplos perfis locais de diretório `data_dir`, ative a opção de manter a execução em segundo plano na bandeja do sistema ao fechar a janela e habilite com segurança o **compartilhamento em rede local** protegido por autenticação obrigatória.

---

## 3. Monitoramento e Observabilidade (`/observability`)

![Captura de tela do painel de monitoramento e diagnóstico](/images/pt/23-observability.webp)

- **Painel de métricas em tempo real**: coleta e exibe graficamente QPS de requisições, latências P50/P95/P99, concorrência ativa, nível de orçamento de memória, número de revisão do catálogo (`rev`) e integridade do pool de conexões com o banco de dados.
- **Endpoint Prometheus nativo**: `/metrics` expõe métricas em formato padrão Prometheus prontas para integração com dashboards Grafana; `/healthz` e `/readyz` atendem nativamente às sondas do Kubernetes.
- **Ajuste dinâmico de nível de log sem reinício**: altere em tempo real a expressão de filtro `tracing` diretamente na interface (por exemplo, passando temporariamente de `info` para `gs_render=debug,info`) para diagnosticar problemas complexos de renderização ou SQL sem reiniciar o serviço.

---

## 4. Sobre e Inventário de Módulos (`/about`)

![Captura de tela da página Sobre o GeoServer-RS](/images/pt/24-about.webp)

- Apresenta de forma direta a versão do motor, os sinalizadores de compilação (*feature flags*), o estado do registro de módulos em Rust puro carregados (saudável, degradado ou desabilitado), o aviso de licença dupla open-source (`Apache-2.0 OR MIT`) e a declaração de implementação independente em sala limpa.

---

## 5. Autenticação em Modo Dual (`/login`)

![Captura de tela da página de login e autenticação](/images/pt/25-login.webp)

- Para acesso a servidores headless e clusters remotos, suporta autenticação por **usuário e senha (Argon2id + JWT)** ou por **Chave de API (`API Key`)**; ao acessar o motor local embarcado pela estação desktop, o invólucro Tauri conclui o handshake automaticamente sem senha utilizando o token de sessão seguro transmitido via `stdin`.
