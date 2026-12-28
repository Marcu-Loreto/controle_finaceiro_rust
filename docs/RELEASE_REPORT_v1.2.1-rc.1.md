# Relatório da release 1.2.1-rc.1 (valores e lançamentos)

Candidata, a homologar no servidor doméstico. Nada foi testado em celular real, no ThinkPad ou com dados de produção.

## Base
`main` (831efa3, PWA 1.1.0-rc.2) somada à `v1.2.0-rc.1` (ASR híbrido). A `main` ainda não tinha o ASR, que a
produção usa; partir só dela retiraria a Groq. O PR para `main` inclui, portanto, também o conteúdo do PR #2.
O hotfix não altera ASR, webhooks, agente, autenticação, compose nem Dockerfile.

## Causa raiz
| Bug | Causa |
|---|---|
| R$ 125,32 virou R$ 12.532,00 | Os campos eram de texto livre lido em reais (`inputmode="decimal"`). Em teclado sem vírgula, `12532` é um valor válido de doze mil reais e era aceito sem aviso. Análise do código; o teclado do aparelho afetado não foi examinado. |
| Sem editar | A correção existia em `/transactions/{id}`, mas as parcelas da fatura eram texto sem link, e valor, data e cartão de compra no crédito eram bloqueados. |
| Sem excluir | A exclusão lógica existia só dentro da tela do lançamento. Ela também estornava compra já paga sem avisar. |

## Solução
- **Máscara** (`static/app.js`, atributo `data-money`): dígitos digitados são centavos; só texto e inteiros. O
  servidor continua recebendo reais (`R$ 125,32`) e convertendo uma única vez, em `money::parse`.
- **Valores colados** são sempre reais: `150` = R$ 150,00; `1.250` = R$ 1.250,00; `125.32` = R$ 125,32; formatos
  ambíguos como `1,250.90` são recusados.
- Sem JavaScript, o campo mantém o teclado decimal e o comportamento anterior.
- Vazio continua valendo "pagar a fatura toda" e "remover o limite".
- **Ações** "Editar" e "Excluir" nas listas, no painel e nas parcelas; exclusão só pela tela de confirmação.
- **Compra no cartão sem pagamento:** corrige a compra inteira em uma transação, reaproveitando as linhas.
  Parcelas que deixam de existir recebem exclusão lógica.
- **Compra com pagamento total ou parcial:** valor, data, cartão e parcelas bloqueados. Excluir exige marcar a
  autorização de estorno; o histórico fica na auditoria e dá para desfazer.

## Arquivos modificados
Em `artifacts/web`:
| Arquivo | Alteração |
|---|---|
| `static/app.js`, `static/app.css` | máscara; estilo das ações |
| `templates/{_items,cards,transaction,delete}.html` | ações, edição da compra, confirmação |
| `templates/{budget,goals,settings}.html` | máscara; "Retirar" e "Saldo negativo" (o teclado numérico não tem sinal de menos) |
| `src/ledger.rs` | correção da compra, proteção de pagamentos |
| `src/money.rs` | limite máximo nomeado |
| `src/web/{mod,transactions,planning,settings}.rs` | rota de confirmação e formulários |
| `tests/money_edit.rs`, `tests/finance_flows.rs`, `e2e/run.mjs` | testes |
| `Cargo.toml`, `Cargo.lock` | versão |
| `docs/API.md` | rotas |

Também: `CHANGELOG.md`, `docs/DEPLOY_HOME_SERVER.md` e este relatório. Nenhuma dependência nova.

## Testes e resultados
| Verificação | Resultado |
|---|---|
| `cargo fmt --all -- --check` | aprovado |
| `cargo clippy --locked --all-targets --all-features -- -D warnings` | aprovado |
| `cargo test --locked --all-targets --all-features -- --include-ignored` (via `scripts/test.sh`) | 55/55 |
| `cargo build --release --locked` | aprovado |
| Navegador, Chromium (`scripts/e2e.sh`) | 23/23, valores conferidos no PostgreSQL |
| Acessibilidade automática (`e2e/audit.mjs`) | 0 violações |
| Docker build com trava contra AVX | aprovado no [GitHub Actions](https://github.com/Marcu-Loreto/controle_finaceiro_rust/actions/runs/52286535086), commit `5607f16`, junto com os testes Rust do CI; o commit marcado pela tag só muda este relatório |

O caso relatado (R$ 12.657,32; editar para R$ 250,64; excluir para R$ 125,32) está em
`reported_case_edit_or_delete_updates_totals` e no cenário de navegador.

Mudanças em testes antigos: o navegador passou a informar `7000,00` onde escrevia `7000`, e excluir uma compra
paga passou a exigir `reverse_payment`.

**NÃO EXECUTADO:** Android, Samsung Internet, iOS e PWA instalada em aparelho; teclado virtual e sugestão de colar
reais; ThinkPad; banco de produção; atualização de uma PWA já instalada a partir da 1.2.0 (o mecanismo de versão
nova foi testado no Chromium).

## Limitações
- **Mudança de hábito:** digitar `150` agora significa R$ 1,50, inclusive no computador. O campo mostra o valor
  enquanto se digita.
- Não há "alterar só esta parcela": o modelo trata a compra inteira.
- Não se converte lançamento comum em compra no cartão, nem o inverso: exclua e registre de novo.
- Não há como desfazer apenas um pagamento de fatura.
- Mover uma compra para uma fatura já paga reabre essa fatura com o novo saldo, como já ocorre numa compra
  retroativa.
- Valores errados já gravados **não** são alterados automaticamente.

## Banco de dados e compatibilidade
Sem migração. PWA: o service worker gera versão nova a partir dos arquivos e mostra "Atualizar"; não é preciso
reinstalar. WhatsApp e áudio não mudam.

## Procedimento de implantação
1. Em outra máquina:
   ```bash
   git clone --branch v1.2.1-rc.1 https://github.com/Marcu-Loreto/controle_finaceiro_rust.git casa-1.2.1
   cd casa-1.2.1/artifacts/web
   docker build --platform linux/amd64 -t casa-em-dia:1.2.1-rc.1 .
   docker save casa-em-dia:1.2.1-rc.1 | gzip > casa-1.2.1-rc.1.tar.gz
   ```
2. No servidor: anote a imagem atual, dê a ela um nome próprio com `docker tag` e faça o backup
   (`pg_dump -Fc`, conferindo o tamanho).
3. `gunzip -c casa-1.2.1-rc.1.tar.gz | docker load`; na stack, troque a imagem de `app` e `worker`. Não mude
   variáveis, redes, volumes ou portas.
4. No celular, abra o app, toque em **Atualizar** e digite `12532` em um lançamento novo: deve aparecer
   R$ 125,32. Depois corrija o lançamento errado em **Cartões → Ver parcelas → Editar**.

## Retorno
Recoloque a imagem anterior em `app` e `worker`. Não há migração. Nunca use `down -v`.
Depois de voltar, não use "Desfazer exclusão" em parcelas removidas por uma redução de parcelamento: a versão
antiga não as reconhece e duplicaria o valor.
