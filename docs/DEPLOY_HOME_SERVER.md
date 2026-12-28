# Implantação no ThinkPad — 1.2.0-rc.1

Não publique sem homologar. A stack do Portainer e o túnel não estão no repositório: altere **somente o necessário**.

## 1. Construir (em outra máquina)
```bash
git clone --branch v1.2.0-rc.1 https://github.com/Marcu-Loreto/controle_finaceiro_rust.git casa-1.2
cd casa-1.2/artifacts/web
docker build --platform linux/amd64 -t casa-em-dia:1.2.0-rc.1 .
docker save casa-em-dia:1.2.0-rc.1 | gzip > casa-1.2.0-rc.1.tar.gz
```
A construção falha se o Whisper contiver AVX.

## 2. Implantar
1. Garanta a imagem atual com nome próprio: `docker tag <imagem-atual> casa-em-dia:1.1.0-rc.2`.
2. Backup: `docker exec <contêiner-postgres> pg_dump -U casa -Fc casa > casa-antes-1.2.dump` (confira o tamanho).
3. `gunzip -c casa-1.2.0-rc.1.tar.gz | docker load`.
4. Na stack, troque a imagem de `app` e `worker` para `casa-em-dia:1.2.0-rc.1`.
5. **Primeiro sem as variáveis de ASR** e confira que texto e áudio funcionam como antes.
6. Só então acrescente, **apenas no serviço `worker`**:

```yaml
    environment:
      ASR_MODE: "hybrid"
      ASR_CLOUD_ENABLED: "true"
      GROQ_API_KEY: "${GROQ_API_KEY}"
      GROQ_ASR_MODEL: "whisper-large-v3-turbo"
      GROQ_ASR_TIMEOUT_SECS: "10"
      GROQ_ASR_CONNECT_TIMEOUT_SECS: "3"
      GROQ_ASR_MAX_RETRIES: "0"
      ASR_FALLBACK_ENABLED: "true"
      ASR_FALLBACK_TIMEOUT_SECS: "120"
      ASR_TOTAL_TIMEOUT_SECS: "135"
      ASR_LANGUAGE: "pt"
      WHISPER_BIN: "/usr/local/bin/whisper-cli"
      WHISPER_MODEL: "/models/ggml-tiny-q5_1.bin"
      WHISPER_THREADS: "1"
      ASR_TIMEOUT_SECS: "120"
      AUDIO_MAX_BYTES: "5242880"
      AUDIO_MAX_SECS: "120"
      FFMPEG_BIN: "ffmpeg"
      ASR_SHOW_TRANSCRIPT: "true"
      ASR_PROCESSING_NOTICE: "false"
      ASR_LOG_METRICS: "true"
      ASR_LOG_TRANSCRIPT: "false"
    mem_limit: 1g
    cpus: 1.0
```

`GROQ_API_KEY` vai nas variáveis da stack no Portainer. Mantenha as demais variáveis, redes e volumes.
O modelo `ggml-tiny-q5_1.bin` precisa já estar no volume de modelos (o `compose.yaml` do repositório só baixa o
`ggml-base.bin`). Com o `compose.yaml` do repositório, use as mesmas variáveis no `.env`, mais `CASA_IMAGE`,
`WORKER_MEM_LIMIT=1g` e `WORKER_CPUS=1.0`.

O worker precisa de saída para a internet (rede não marcada como `internal`).

## 3. Voltar atrás
- **Desligar a nuvem:** `ASR_MODE=local` e `ASR_CLOUD_ENABLED=false`; recrie só o `worker`.
- **Voltar a versão:** recoloque `casa-em-dia:1.1.0-rc.2` em `app` e `worker`. Não há migração.

Nunca use `down -v` nem remova volumes.

## Atualização para 1.2.1-rc.1
Veja [RELEASE_REPORT_v1.2.1-rc.1.md](RELEASE_REPORT_v1.2.1-rc.1.md#procedimento-de-implantação).
