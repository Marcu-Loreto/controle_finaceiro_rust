# Relatório da release 1.2.0-rc.1 (ASR híbrido)

Candidata. **Não está homologada nem pronta para produção**: nada foi testado com a Groq real, com áudios
humanos ou no ThinkPad.

## Resumo executivo
**Implementado:** modos `local`, `groq`, `hybrid` e `http`; Groq opcional com reserva no Whisper local; envio do
OGG/Opus sem conversão; limites, teto total de tempo e pausa após falhas; texto reconhecido e aviso opcionais;
registro por transcrição sem chave, texto ou áudio.

**Benefícios esperados (não medidos):** respostas a áudio mais rápidas com a Groq, sem depender dela no modo híbrido.
Sem `ASR_MODE`, o comportamento é o da 1.1.0-rc.2 e nada vai à nuvem.

**Limitações**
- O worker processa uma mensagem por vez: uma reserva local lenta atrasa as demais, inclusive de outras pessoas.
  O requisito de não bloquear outros usuários (§12) **não está atendido** nesse caso.
- OGG enviado direto à Groq não passa pela detecção de silêncio.
- A pausa da Groq fica na memória e zera quando o worker reinicia.
- `WHISPER_THREADS` (2) e `ASR_SHOW_TRANSCRIPT` (`false`) mantêm os padrões antigos; o exemplo de implantação
  usa 1 e `true`.

**Riscos remanescentes:** diferença entre a Groq real e a simulada; exatidão dos valores com voz humana e com o
modelo `tiny-q5_1`; tempo, memória e temperatura da reserva local no ThinkPad; o áudio passa a sair de casa
quando a nuvem é habilitada.

## Arquivos modificados
Caminhos relativos a `artifacts/web`, salvo os de documentação.

| Caminho | Objetivo e justificativa |
|---|---|
| `src/integrations/asr.rs` → `src/integrations/asr/{mod,settings,groq,ogg,breaker}.rs` | roteamento, configuração, Groq, validação de OGG e pausa, separados por responsabilidade |
| `src/config.rs` | campo `asr`, validado na inicialização |
| `src/jobs.rs` | respostas de silêncio e falha, texto reconhecido, aviso único, correlação |
| `src/bin/worker.rs` | recusa iniciar com configuração inviável |
| `src/chat/parse.rs` | somente teste de regressão com variações de transcrição |
| `compose.yaml`, `.env.example` | variáveis só no worker, sem segredos |
| `scripts/asr-benchmark.sh` | comparação entre provedores na homologação |
| `tests/asr.rs`, `tests/asr_logs.rs`, `tests/fake_asr/mod.rs`, `tests/common/mod.rs` | Groq e Whisper simulados |
| `Cargo.toml`, `Cargo.lock` | versão 1.2.0-rc.1 e recurso de teste |
| `CHANGELOG.md`, `README.md`, `docs/ASR_*.md`, `docs/asr-frases.csv`, `docs/DEPLOY_HOME_SERVER.md`, este relatório | documentação |

Dockerfile, migrações, telas e PWA não mudaram.

## Dependências
- **Adicionadas em produção:** nenhuma.
- **Somente em testes:** recurso `multipart` do `axum` (para a Groq simulada ler o envio), que acrescenta `multer`
  e dependências indiretas ao `Cargo.lock`.
- **Removidas:** nenhuma.

## Testes
| Conjunto | Executados | Aprovados | Reprovados |
|---|---|---|---|
| Rust, ambiente de desenvolvimento, incluindo ignorados | 50 | 50 | 0 |
| Cenários de navegador (`scripts/e2e.sh`) | 20 | 20 | 0 |

Os 2 testes de transcrição real usam voz sintética e o modelo `ggml-base`. O GitHub Actions roda os testes Rust
sem o Whisper, portanto pula esses 2, e não roda os de navegador.

**NÃO EXECUTADO**
| Teste | Motivo |
|---|---|
| Chamada à Groq real | não há chave neste ambiente; o CI não deve depender da Groq |
| 30 áudios humanos (§17.5) | áudios não disponíveis |
| Benchmark com contêiner real | sem Docker no ambiente; o script foi só ensaiado com comandos falsos |
| Latência p95 (Groq e ponta a ponta) | depende da Groq real e do ThinkPad |
| Execução no ThinkPad, memória e CPU | sem acesso ao servidor |
| WhatsApp e Evolution API reais | não autorizado nesta etapa |
| Modelo `tiny-q5_1` | os testes reais usam `ggml-base` |

Sem teste específico, garantidos apenas pela construção do código: remoção dos temporários (`TempDir` e
`kill_on_drop`), chave fora do navegador (só o worker a recebe no compose) e valor exato do `Retry-After`.

## Quality gates
| Gate | Resultado |
|---|---|
| `cargo fmt --all -- --check` | aprovado |
| `cargo clippy --locked --all-targets --all-features -- -D warnings` | aprovado |
| `cargo test --locked --all-targets --all-features -- --include-ignored` (via `scripts/test.sh`) | 50/50 |
| `cargo build --release --locked` | aprovado |
| Docker build `linux/amd64`, com trava contra AVX | aprovado no [GitHub Actions](https://github.com/Marcu-Loreto/controle_finaceiro_rust/actions/runs/52141419885), commit `da72534` |

Os commits posteriores a `da72534` só acrescentam documentação.

## Compatibilidade
| Item | Situação |
|---|---|
| Web e PWA | sem mudança de código; testes Rust e de navegador aprovados |
| WhatsApp | mesmo webhook e contrato; validado só com Evolution simulada |
| PostgreSQL | sem migração |
| Redis | sem mudança de uso |
| CPU sem AVX | imagem construída com a trava; execução no ThinkPad NÃO EXECUTADA |
| Whisper local | preservado |
| HTTP ASR legado | preservado, com a mesma precedência quando `ASR_MODE` está ausente |

## Implantação
Configuração, comandos de construção e implantação, exemplo de Portainer e os dois níveis de retorno estão em
[DEPLOY_HOME_SERVER.md](DEPLOY_HOME_SERVER.md). Variáveis e Groq: [ASR_CONFIGURATION.md](ASR_CONFIGURATION.md).
Homologação: [ASR_TEST_PLAN.md](ASR_TEST_PLAN.md).

- **Retorno funcional:** `ASR_MODE=local` e `ASR_CLOUD_ENABLED=false`; recriar só o worker.
- **Retorno de versão:** imagem `casa-em-dia:1.1.0-rc.2`, mantendo os volumes. Nunca `down -v`.

## Rastreabilidade
"Simulado" significa aprovado em teste automatizado com serviços falsos.

| AC | Implementação | Evidência | Situação |
|---|---|---|---|
| 01 compilação | projeto Cargo | build release | Aprovado |
| 02 testes existentes | — | 50/50 | Aprovado |
| 03 Groq | `asr/groq.rs` | `groq_gets_the_original_ogg_and_only_the_model_parameters` | Simulado; **Groq real NÃO EXECUTADO** |
| 04 local | `asr/mod.rs` | `local_legacy_and_disabled_cloud_never_call_groq`, `real_whisper_*` | Aprovado |
| 05 híbrido | `asr/mod.rs` | `every_eligible_failure_falls_back_in_hybrid_and_not_in_groq_mode` | Simulado |
| 06 reserva | `asr/mod.rs`, `breaker.rs` | o anterior, `timeout_and_connection_errors_fall_back`, `total_timeout_retries_and_cooldown_are_bounded` | Simulado |
| 07 HTTP legado | `asr/mod.rs` | `http_server_mode_and_legacy_precedence_are_kept` | Simulado |
| 08 confirmação | fluxo inalterado | `required_conversation_examples`, `whatsapp_audio_shows_transcript_and_never_duplicates_money` | Simulado |
| 09 sem duplicidade | idempotência existente | o anterior, `webhook_rejects_untrusted_and_deduplicates` | Simulado |
| 10 chave protegida | `Secret`, compose | `logs_have_metrics_but_no_key_transcript_or_error_body` | Aprovado nos registros testados |
| 11 Web/PWA | sem mudança | `tests/pwa.rs`, 20 cenários | Aprovado; aparelho real NÃO EXECUTADO |
| 12 sem AVX | Dockerfile | Docker build no CI | Construção aprovada; **ThinkPad NÃO EXECUTADO** |
| 13 sem contêiner novo | `compose.yaml` | revisão do arquivo | Aprovado por revisão |
| 14 limites | `asr/mod.rs`, `ogg.rs` | `invalid_long_or_silent_audio_is_not_sent_or_retried`, `measures_valid_opus_and_rejects_damaged_files` | Aprovado |
| 15 desligar nuvem | `settings.rs` | `local_legacy_and_disabled_cloud_never_call_groq` | Aprovado |
| 16 observabilidade | `asr/mod.rs` | `logs_have_metrics_but_no_key_transcript_or_error_body` | Simulado |
| 17 exibir transcrição | `jobs.rs` | `whatsapp_audio_shows_transcript_and_never_duplicates_money` | Simulado |
| 18 latência | — | — | **NÃO EXECUTADO** |
| 19 documentação | `docs/`, CHANGELOG, README | este conjunto | Aprovado por revisão |
| 20 retorno | `DEPLOY_HOME_SERVER.md` | documentado | Documentado; execução NÃO EXECUTADA |
