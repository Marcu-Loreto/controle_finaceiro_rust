# API e webhooks

A interface é HTML renderizado no servidor. Sessão em cookie `HttpOnly` (`Secure` em produção; `SameSite=Lax`,
ou `None; Secure; Partitioned` apenas na prévia do Replit). Todo `POST` exige o campo `_csrf` (exceto o webhook).
Todas as rotas de dados usam somente a casa ativa da sessão.

## Rotas
| Método e caminho | Função |
|---|---|
| `GET /health` | `200 {"status":"ok"}`; `503` sem banco |
| `GET/POST /login`, `/register`; `POST /logout` | contas (Argon2id; limite de tentativas) |
| `GET/POST /account` | trocar a própria senha; encerra as demais sessões |
| `POST /account/sessions/{id}/end`, `/account/sessions/end-others` | desconectar um aparelho ou todos os outros (só da própria conta; a sessão atual usa `/logout`) |
| `GET /forgot`; `GET/POST /reset` | instruções (página fixa) e nova senha por link de uso único (código no fragmento `#`) |
| `GET/POST /households`; `POST /households/select`; `GET/POST /join` | casas e convites (código no fragmento `#`) |
| `GET /dashboard?month=AAAA-MM` | painel |
| `GET /transactions`, `/expenses`, `/income` | extrato; filtros abaixo |
| `GET /transactions/new`; `POST /transactions`; `GET/POST /transactions/{id}` | criar e corrigir |
| `GET /transactions/{id}/delete` | confirmação antes de excluir |
| `POST /transactions/{id}/{settle,partial,delete,restore}` | liquidar, baixar parte (`amount`, `on`, `version`), excluir (`version`; `reverse_payment=yes` se a compra tiver pagamento), desfazer |
| `GET/POST /budget`; `POST /recurrences`, `/recurrences/{id}/end` | limites e recorrências |
| `GET/POST /cards`; `GET /cards/suggest?card=&date=` (JSON); `POST /invoices/{id}/pay` (`amount` opcional, `open` = saldo visto, em centavos) | cartões |
| `GET/POST /goals`; `POST /goals/{id}/{contribute,delete}` | metas |
| `GET /reports`, `/reports/export.csv`, `/reports/export.xlsx` | relatórios |
| `GET /settings`; `POST /settings/{ação}` | membros, telefones, categorias, sinônimos, carteiras, faixas, avisos |
| `GET /live/version` | `{"version": n}`; o navegador consulta a cada 3 s |
| `POST /webhooks/evolution` | eventos da Evolution (rede privada) |
| `GET/POST /dev/simulator` | só existe com `SIMULATOR=true` fora de produção |
| `POST /dev/simulator/audio?phone=` | idem; corpo = arquivo de áudio, token no cabeçalho `X-CSRF-Token` |

Filtros: `month`, `from`, `to`, `basis=cash|consumption`, `kind`, `category`, `member` (`familia` ou id),
`payment`, `channel`, `status`, `wallet=cash|benefit`.

## Recuperação de senha
Nenhuma mensagem é enviada. O link vale 1 hora, uma única vez, e um novo link invalida o anterior.
- **Administrador da casa:** Configurações → Membros → “Link de nova senha” (`POST /settings/password-reset`).
  Só para quem participa apenas de casas que ele administra.
- **Quem opera o sistema** (ex.: administrador único): em `artifacts/web`, com `DATABASE_URL`, `SESSION_SECRET`
  e `APP_BASE_URL` do ambiente onde a conta existe: `cargo run --bin casa-web -- reset-password-link pessoa@exemplo.com`.
  Confira antes a identidade de quem pede.

## Critérios de cálculo
- **Caixa**: realizados pela data de liquidação; pendentes pelo vencimento. Atrasados anteriores só no mês corrente.
- **Consumo**: data da compra; inclui cartão (uma vez) e VR/VA discriminado; não inclui contas ainda não pagas.
- Compra **no dia do fechamento ou depois** entra na fatura seguinte.
- Categorias do painel: despesas **pagas** em dinheiro. Metas não alteram o caixa.
- CSV usa `;`, BOM e prefixo `'` contra fórmulas. No XLSX o valor é célula numérica (formato da planilha).

## Evolution API — versão fixada 2.3.8
Contratos conferidos no código da tag
<https://github.com/EvolutionAPI/evolution-api/tree/2.3.8>:
`src/api/routes/{sendMessage,chat,instance}.router.ts`, `src/api/integrations/event/webhook/`,
`whatsapp.baileys.service.ts` (formato de `messages.upsert`, `remoteJidAlt`, `getBase64FromMediaMessage`).
Autenticação das chamadas: cabeçalho `apikey`.

```http
POST /webhook/set/{instance}
{"webhook":{"enabled":true,"url":"http://app:8080/webhooks/evolution","headers":{"X-Webhook-Secret":"<segredo>"},
 "byEvents":false,"base64":false,"events":["MESSAGES_UPSERT"]}}

POST /message/sendText/{instance}
{"number":"5511999990000","text":"Salvo."}

POST /chat/getBase64FromMediaMessage/{instance}
{"message":{"key":{"id":"ID","remoteJid":"…","fromMe":false},"message":{"audioMessage":{…}}},"convertToMp4":false}
→ {"base64":"…", …}
```
Enviamos o próprio `audioMessage` para que a Evolution não precise armazenar mensagens.

### Webhook recebido (exemplo sintético)
```json
{"event":"messages.upsert","instance":"casa",
 "data":{"key":{"remoteJid":"5511999990000@s.whatsapp.net","fromMe":false,"id":"3EB0EXEMPLO"},
         "message":{"conversation":"saldo"}}}
```
Autenticação: cabeçalho `X-Webhook-Secret` (comparação em tempo constante). Sem `WEBHOOK_SECRET` a rota responde 404.
Respostas: `200 {"accepted":bool}`, `400` esquema inválido, `401` segredo errado, `503` falha ao gravar.
Ignorados: grupos, status, mensagens próprias, outros eventos/instâncias, `@lid` sem número real e desconhecidos.
Deduplicação por (instância, conversa, id). Texto e mídia são apagados após o processamento.

Entrega (outbox): até 5 tentativas com espera crescente; é **ao menos uma vez** (uma queda entre o envio e a
gravação pode repetir a mensagem, nunca o lançamento). Falhas definitivas ficam com `status='failed'`
em `inbound_events` e `outbox`.
