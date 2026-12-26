# PROGRESS.md

Especificação principal: `attached_assets/Casa_em_Dia_Especificacao_v1.0_*.md` (complementa o prompt `Casa_em_Dia_Replit_*.md`).
Atualizado em 26/12/2026.

## Etapas
| # | Etapa | Estado |
|---|---|---|
| 1 | Prova do Rust, Run, migrations, login, casa, permissões | concluída |
| 2 | Receita/despesa, painel em duas sessões, extrato | concluída |
| 3 | Planejamento, cartões, benefícios, relatórios, exportações, PWA | concluída |
| 4 | Conversa, webhook, envio, áudio, alertas | concluída com serviços simulados; **homologação real pendente** |
| 5 | Empacotamento, testes, documentação | concluída, exceto **construir/rodar o Compose** (sem daemon Docker) |

## Resultados executados
| Comando (em `artifacts/web`) | Resultado |
|---|---|
| `cargo fmt --check` | sem diferenças |
| `cargo clippy --all-targets -- -D warnings` | sem avisos |
| `bash scripts/test.sh` | 14 unitários + 6 fluxos financeiros + 4 de conversa + 3 de jornada/parcial/alerta + 4 de senha + 2 ASR real = 33 aprovados |
| `bash scripts/e2e.sh` | 13 cenários de navegador aprovados (360 e 1440 px) |
| `bash scripts/test-backup.sh` | dado restaurado confere (banco descartável) |
| `cargo build --release --locked` | ok |
| `docker compose config` | ok (somente validação do arquivo) |

### Critérios de aceite → teste
| Critério | Teste |
|---|---|
| 15.000 / 7.000 / 3.500 → 8.000, 4.500, 46,67%, 70% | `acceptance_dashboard_reports_and_exports` |
| 100 em 3x, fatura sem duplicar, fechamento, fevereiro, dezembro | `card_installments_invoice_and_calendar`, `dates::tests` |
| Sem receita, déficit, transferência, VR, retroativo, atraso, job repetido | `no_income_deficit_benefits_transfers_overdue_and_recurrence` |
| Isolamento entre casas, papéis, atualização entre sessões | `households_are_isolated_and_roles_enforced`, e2e |
| Webhook 3x, confirmação simultânea, reinício do worker, cancelar/expirar, revogação | `chat_flows.rs` |
| Tabela de exemplos, grupo, própria, desconhecido, links | `required_conversation_examples`, `webhook_rejects_untrusted_and_deduplicates` |
| Áudio válido/inválido, falha de ASR | `audio_and_delivery_against_simulated_services` (**simulado**), `real_asr.rs` (**real**) |
| Troca de senha, link de uso único, sem revelar contas, isolamento entre casas | `password.rs` |
| Editar ocorrências futuras, resumos semanal/mensal, horário silencioso | `recurrence_future_edit_and_periodic_summaries`, `jobs::tests` |

### Real × simulado
- **Real**: PostgreSQL, Redis, HTTP, Chromium, FFmpeg, whisper.cpp Base.
- **Simulado**: Evolution API e whisper-server nos testes de adaptador; envio capturado; simulador de conversa.
- **ASR real**: amostra de voz sintética (espeak-ng) “Gastei cinquenta reais de gasolina no pix” foi transcrita como
  “Gastei cinquenta reais gigadoria ou pigs.” Valor correto, categoria e pagamento errados; o assistente então
  perguntaria o que falta. Precisa de avaliação com vozes humanas. O whisper-server foi pior nessa amostra.

## Matriz da Especificação v1.0
| ID | Situação | Evidência |
|---|---|---|
| RF-01 casa compartilhada | atendido | `households_are_isolated_and_roles_enforced`, `reference_journey`, e2e (≤ 5 s) |
| RF-02 editar/excluir/restaurar | atendido | testes financeiros; histórico no lançamento |
| RF-03 realizado e projetado | atendido | `acceptance_dashboard_reports_and_exports` |
| RF-04 cartões, parcelas, benefícios, recorrências | atendido | `card_installments_invoice_and_calendar`, `partial_payments_of_bills_and_invoices` |
| RF-05 orçamentos, metas, alertas | atendido | `limit_alert_reaches_only_subscribers_once` |
| RF-06 relatórios e exportação | atendido | `reference_journey` (CSV = consulta), e2e |
| RF-07 Evolution API | atendido com serviço **simulado**; homologação real pendente | `chat_flows.rs` |
| RF-08 texto e voz | mesmo interpretador; voz humana não avaliada | `equivalent_phrases_give_the_same_draft`, `real_asr.rs` |
| RF-09 consultas e links | atendido | `reference_journey` (link filtrado preservado após login) |
| RF-10 correção, cancelamento, expiração | atendido | `chat_flows.rs` |
| RNF-01 Rust | atendido | `STACK.md` |
| RNF-02 isolamento | atendido | testes de acesso cruzado |
| RNF-03 instalação portátil | **não comprovado**: Compose só validado, sem Docker aqui | `docker compose config` |
| RNF-04 responsivo | atendido | e2e em 360 e 1440 px |

Contrato de domínio: baixa parcial cria uma linha liquidada ligada ao compromisso (`split_of`), que fica com o saldo
pendente; vale para contas, receitas previstas e faturas. Rascunhos têm número de revisão. Jornada de homologação da
v1.0 automatizada em `tests/journey.rs` (WhatsApp por webhook sintético).

## Decisões
- Login próprio com Argon2id (e não login da plataforma), para funcionar também na VPS.
- Parcelas são lançamentos ligados a uma fatura; pagar a fatura liquida as parcelas.
- Excluir qualquer parte de um compromisso parcialmente pago exclui o conjunto. Para desfazer só um pagamento de conta
  (não de fatura), mude a situação da parte para “Previsto”.
- “CPFL/energia” mapeia para a categoria inicial **luz**.
- Rascunho durável no PostgreSQL; Redis guarda o contexto com TTL de 10 min (sem Redis vale o prazo do banco).
- Evento, resposta (outbox) e lançamento são gravados na mesma transação.
- Migrations SQLx: ligadas em dev e no Compose; desligadas na produção Replit. Por isso `pnpm --filter db push`
  foi retirado de `scripts/post-merge.sh` (ele compararia um esquema vazio com o banco da aplicação).

## Pendências
1. Homologar com Evolution e número dedicado: pareamento, webhook, `@lid`, envio e download de áudio.
2. `docker compose build && up` numa máquina com Docker; medir memória na VPS de 1 vCPU.
3. Avaliar transcrição com áudios humanos.
4. Publicação (não autorizada/não feita); ver restrição do *autoscale* no README.
5. Recuperação de senha depende do administrador da casa ou de quem opera o sistema (ver `artifacts/web/docs/API.md`).
6. Campos de data e mês seguem o idioma do navegador (valores exibidos são DD/MM/AAAA).
7. Editar "esta e as futuras" muda descrição, valor, categoria e responsável; para mudar o dia ou a forma de pagamento, encerre a série e crie outra.

## Instalação doméstica
`instalar.sh` + `artifacts/web/compose.home.yaml` (sem domínio; HTTPS pelo Tailscale). Verificado: sintaxe, ShellCheck,
`docker compose config`, ensaio com Docker simulado (senhas geradas e preservadas) e build de produção a partir do pacote.
**Não verificado:** execução real com Docker, Tailscale e `instalar.sh whatsapp`. O modo “arquivo sozinho” depende de o
GitHub estar atualizado com esta versão.
