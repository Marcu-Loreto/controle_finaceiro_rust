# ASR híbrido — homologação

## Automatizados (sem Groq real)
`cd artifacts/web && bash scripts/test.sh` — `tests/asr.rs`, `tests/asr_logs.rs`, `src/integrations/asr/ogg.rs`,
`src/chat/parse.rs`. **Nenhum teste chamou a Groq real.**

## No ThinkPad, com 30 ou mais áudios fictícios
Grave no WhatsApp as frases de `docs/asr-frases.csv` (mais de uma pessoa, algumas com ruído), salve os `.ogg` numa
pasta com o número da frase no nome (`01.ogg`) e rode o benchmark:

```bash
read -rs GROQ_API_KEY && export GROQ_API_KEY
bash artifacts/web/scripts/asr-benchmark.sh ~/audios casa-em-dia-worker-1 /models/ggml-tiny-q5_1.bin
```

O relatório CSV traz o texto e o tempo de cada provedor. Compare com a frase falada: valor, categoria, intenção e
pagamento. Meta: 100% de exatidão nos valores; qualquer divergência é falha.

## Pelo WhatsApp
| Passo | Esperado |
|---|---|
| Áudio "saldo" | responde o saldo, sem confirmação |
| Áudio com despesa | mostra o resumo; grava só após `1` |
| `2` e novo valor; `3` | corrige; cancela |
| Consulta com rascunho aberto | responde e mantém o rascunho |
| Silêncio | pede para gravar de novo, ou não grava nada |
| `GROQ_API_KEY` inválida (temporário) | responde pela reserva local |
| `ASR_MODE=local` | nenhum `provider="groq"` nos registros |

Latência: meta p95 da Groq < 2 s e ponta a ponta < 5 s. Veja `asr_completed` nos registros do worker.
Anote memória e temperatura durante a reserva local.
