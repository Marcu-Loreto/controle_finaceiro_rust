# ASR híbrido — configuração

Variáveis **somente do serviço `worker`**.

| Variável | Padrão | Observação |
|---|---|---|
| `ASR_MODE` | ausente | `local`, `groq`, `hybrid`, `http` |
| `ASR_CLOUD_ENABLED` | `false` | obrigatório `true` para usar a Groq |
| `GROQ_API_KEY` | — | exigida no modo `groq` |
| `GROQ_ASR_MODEL` | `whisper-large-v3-turbo` | ou `whisper-large-v3` |
| `GROQ_ASR_TIMEOUT_SECS` | 10 | por tentativa |
| `GROQ_ASR_CONNECT_TIMEOUT_SECS` | 3 | |
| `GROQ_ASR_MAX_RETRIES` | 0 | 0 a 2 |
| `ASR_FALLBACK_ENABLED` | `true` | |
| `ASR_FALLBACK_TIMEOUT_SECS` | `ASR_TIMEOUT_SECS` | |
| `ASR_TOTAL_TIMEOUT_SECS` | 135 em `groq`/`hybrid`; sem teto nos demais | |
| `ASR_LANGUAGE` | `pt` | Groq, local e HTTP |
| `WHISPER_THREADS` | **2** | mantém a versão anterior; no ThinkPad use 1 |
| `ASR_SHOW_TRANSCRIPT` | **`false`** | mantém a versão anterior |
| `ASR_PROCESSING_NOTICE` | `false` | um aviso por áudio |
| `ASR_LOG_METRICS` | `true` | |
| `ASR_LOG_TRANSCRIPT` | `false` | ignorado em produção |
| `WHISPER_BIN`, `WHISPER_MODEL`, `ASR_HTTP_URL`, `ASR_TIMEOUT_SECS` (90; 120 no compose), `AUDIO_MAX_BYTES`, `AUDIO_MAX_SECS`, `FFMPEG_BIN` | como antes | |

**Precedência dos tempos:** cada etapa usa o seu limite (`GROQ_ASR_TIMEOUT_SECS`; `ASR_TIMEOUT_SECS` para FFmpeg,
local e HTTP; `ASR_FALLBACK_TIMEOUT_SECS` no lugar dele quando o local é reserva) e `ASR_TOTAL_TIMEOUT_SECS`
encerra tudo, o que vier primeiro. Com os padrões, a reserva tem cerca de 125 s depois de um timeout da Groq.

Valor inválido nas variáveis novas impede o worker de iniciar; a mensagem não repete o valor. `groq` sem
autorização ou chave e `http` sem URL também.

## Configurar a Groq
1. Crie a conta em https://console.groq.com e gere uma chave em **API Keys**.
2. Antes de habilitar, leia https://console.groq.com/docs/your-data (tratamento e retenção) e, se disponível na
   sua conta, ative o **Zero Data Retention** em *Data Controls*.
3. Confira os limites em https://console.groq.com/docs/rate-limits.
4. Grave a chave só nas variáveis da stack no servidor. Nunca no GitHub.

A Groq é um serviço externo: o áudio, que contém informações financeiras da família, sai da sua casa. Não presuma
que o uso é gratuito, privado ou ilimitado.
