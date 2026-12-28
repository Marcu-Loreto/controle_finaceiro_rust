# ASR híbrido — arquitetura

```
WhatsApp → Evolution API → webhook → fila → worker
  → vínculo do telefone conferido → download → validação
  → ASR (Groq | Whisper local | servidor HTTP) → texto
  → interpretador determinístico → rascunho → confirmação → PostgreSQL
```

O ASR (`artifacts/web/src/integrations/asr/`) devolve texto ou um erro classificado. Não lê nem grava dados
financeiros. Interpretador, máquina de estados, confirmação, banco e contrato da Evolution não mudaram.

| Arquivo | Papel |
|---|---|
| `mod.rs` | roteamento, limites, conversão, Whisper local e HTTP, registro |
| `groq.rs` | chamada à Groq e classificação de erros |
| `ogg.rs` | valida OGG/Opus e mede a duração sem recodificar |
| `breaker.rs` | pausa a Groq após falhas |
| `settings.rs` | variáveis de ambiente e validação |

São módulos e uma enumeração, sem camada de "provedores" abstrata: há um só ponto de decisão.

## Roteamento
| Modo | Primeira opção | Reserva |
|---|---|---|
| `ASR_MODE` ausente | `ASR_HTTP_URL`, se houver; senão Whisper local | nenhuma |
| `local` | Whisper local | nenhuma |
| `http` | `ASR_HTTP_URL` | nenhuma |
| `groq` | Groq | nenhuma |
| `hybrid` | Groq | Whisper local (se `ASR_FALLBACK_ENABLED`) |

Sem autorização de nuvem ou sem chave, `hybrid` usa só o local e registra um aviso.

## Erros
| Situação | No modo híbrido |
|---|---|
| Timeout, conexão, 429, 5xx, JSON inválido, texto vazio | usa o local |
| 400, 401, 403 | registra a classe do erro e usa o local |
| Áudio inválido, grande ou longo demais | rejeita, sem reserva |
| Silêncio digital (amostras abaixo de ~-48 dBFS) | pede nova gravação, sem rodar o modelo |
| Tudo falhou | pede a mensagem por texto |

- Pausa da Groq: 429 usa `Retry-After` (30 s se ausente, máximo 300 s); 401/403, 300 s; três falhas seguidas de
  rede, tempo ou 5xx, 60 s. O estado fica na memória do worker.
- Novas tentativas: zero por padrão, no máximo duas.
- `ASR_TOTAL_TIMEOUT_SECS` cancela a tarefa inteira e apaga os temporários.

## Limitações
- O silêncio só é confirmado quando o áudio é convertido. OGG/Opus enviado direto à Groq não passa por essa
  checagem (só na reserva); a Groq pode "ouvir" palavras em silêncio. A confirmação impede lançamento automático.
- O worker processa uma mensagem por vez: uma reserva local lenta atrasa as mensagens seguintes.
- O identificador nos registros é o número do evento na fila.
