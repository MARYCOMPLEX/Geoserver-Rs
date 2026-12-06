# Arquitetura Dual: Estação Desktop vs. Servidor

Um dos principais diferenciais de engenharia do GeoServer-RS é o princípio **"um único motor geoespacial em Rust puro, dois modos complementares de operação"**. Tanto na composição cartográfica local em um notebook quanto na operação de clusters de alta disponibilidade em data centers, o código subjacente de geometria, compilação de estilos, renderização, controle de acesso espacial (ACL) e interpretação de protocolos OGC é **100% idêntico**, eliminando a clássica divergência entre o mapa validado localmente e o serviço publicado em produção.

---

## Comparação da Arquitetura em Modo Dual

```text
┌─────────────────────────────────────────────────────────────────────────────┐
│                     GeoServer-RS Studio (React 19 UI)                       │
│    Interface única claro/escuro · Empacotamento 100% offline · Fontes       │
└───────────────────┬─────────────────────────────────────┬───────────────────┘
                    │ Tauri IPC + 127.0.0.1 Efêmero       │ HTTP/HTTPS Mesma Origem
                    ▼                                     ▼
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│ Modo A: Estação Desktop Nativa     │   │ Modo B: Servidor Headless/Cluster  │
│ gs-desktop (Tauri v2 Shell)        │   │ gs-server (Binário Único)          │
├────────────────────────────────────┤   ├────────────────────────────────────┤
│ • Supervisiona gs-server --child   │   │ • Executa em Linux / Windows / K8s │
│ • Token CSPRNG enviado via stdin   │   │ • Catálogo SQLite WAL / PostgreSQL │
│ • Registro local sem cópia         │   │ • Sincronização via LISTEN/NOTIFY  │
│ • Bandeja do sistema e rede local  │   │ • Serviço systemd / Windows nativo │
│ • Exportação QGIS (.qgs) direta    │   │ • HTTPS rustls e Prometheus        │
└───────────────────┬────────────────┘   └───────────────────▲────────────────┘
                    │                                        │
                    └─ Protocolo de sync (/api/v1/sync/*) ───┘
                         Comparação Diff · Conflitos · Push incremental
```

---

## Cenários de Uso e Critérios de Escolha

| Dimensão | Estação Desktop Nativa (`gs-desktop`) | Servidor / Cluster (`gs-server`) |
| :--- | :--- | :--- |
| **Perfis típicos** | Cartógrafos GIS, analistas de sensoriamento remoto, engenheiros de integração frontend/backend | Engenheiros de operação (SRE/DevOps), arquitetos de plataformas GIS, infraestrutura corporativa de mapas |
| **Inicialização** | Execução direta do aplicativo, que gerencia automaticamente o processo filho `gs-server` | CLI, `systemd`, Serviço do Windows, Docker ou Helm |
| **Importação de dados** | Seletor de arquivos nativo do sistema operacional e **registro local sem cópia** | Upload fragmentado retomável pelo navegador, montagem de diretórios no servidor e conexão direta PostGIS |
| **Política de segurança padrão** | Escuta em `127.0.0.1` em porta aleatória com token efêmero via `stdin`; habilita autenticação obrigatória ao ativar compartilhamento em rede local | Autenticação obrigatória por padrão (JWT, API Key, Basic ou OIDC), com recarga a quente de certificados TLS |
| **Proteção contra falhas e modo seguro** | Reinício automático com recuo exponencial, disjuntor (*circuit breaker*) e alternância direta para "Modo Seguro Somente Leitura" para diagnóstico | Isolamento por sandbox `systemd` e sondas nativas de Liveness/Readiness para Kubernetes |
| **Gestão multi-instância** | Seletor no cabeçalho alterna em segundos entre o **motor local** e múltiplos **clusters remotos de homologação ou produção** | Instância isolada ou cluster sem estado com múltiplas réplicas atrás de balanceador de carga |

---

## Fluxo de Trabalho Recomendado para Equipes: Autoria Local e Publicação em Cluster

1. **Iteração rápida local sem cópia**: em sua máquina de trabalho com o `gs-desktop`, registre diretamente arquivos volumosos de Shapefile, GeoPackage ou GeoTIFF locais, ajuste estilos SLD ou MapLibre em tempo real no **Estúdio de Estilos** e valide a renderização autoritativa do servidor com a ferramenta de comparação em cortina.
2. **Conexão com clusters remotos**: adicione o endereço e as credenciais das instâncias `gs-server` de homologação ou produção pelo menu superior de instâncias ou na tela **Sincronização de Cluster** (no desktop, as credenciais são armazenadas de forma criptografada no Keyring nativo do sistema operacional).
3. **Pré-visualização de diferenças e publicação incremental**: na página **Sincronização de Cluster**, execute a comparação `Diff` para inspecionar exatamente quais espaços de trabalho, camadas e estilos serão criados, atualizados ou removidos; após confirmar a ausência de conflitos, execute `Apply` para publicar de forma atômica no cluster de produção.
4. **Arquivamento de instantâneos e reversão rápida**: exporte instantâneos declarativos em YAML/JSON na tela **Instantâneos de Configuração** e versione-os em um repositório Git para auditoria GitOps e reversão em segundos.
