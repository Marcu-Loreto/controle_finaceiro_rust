#!/usr/bin/env bash
# Compara Groq (turbo e large-v3) com o Whisper do contêiner worker, nos mesmos áudios .ogg.
# Uso: GROQ_API_KEY=... bash asr-benchmark.sh PASTA_DE_AUDIOS [CONTEINER_WORKER] [MODELO_NO_CONTEINER]
# Sem GROQ_API_KEY mede só o local; sem contêiner, só a Groq. ENVIA OS ÁUDIOS À GROQ: use áudios fictícios.
set -euo pipefail
dir="${1:?informe a pasta com os áudios .ogg}"
worker="${2:-}"
model="${3:-/models/ggml-base.bin}"
command -v jq >/dev/null || { echo "instale o jq" >&2; exit 1; }
out="asr-benchmark-$(date +%Y%m%d-%H%M%S).csv"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# A chave vai por arquivo de cabeçalho, para não aparecer na lista de processos.
[ -n "${GROQ_API_KEY:-}" ] && (umask 077; printf 'Authorization: Bearer %s\n' "$GROQ_API_KEY" >"$tmp/auth")
echo "arquivo;provedor;status;milissegundos;texto" >"$out"
now() { date +%s%3N; }
line() { printf '%s;%s;%s;%s;"%s"\n' "$1" "$2" "$3" "$4" "$(printf '%s' "$5" | tr '\n"' "  ")" >>"$out"; }
for file in "$dir"/*.ogg; do
  name="$(basename "$file")"
  if [ -f "$tmp/auth" ]; then
    for m in whisper-large-v3-turbo whisper-large-v3; do
      t=$(now)
      code=$(curl -sS -o "$tmp/reply" -w '%{http_code}' --max-time 30 -H "@$tmp/auth" \
        -F "file=@$file" -F "model=$m" -F language=pt -F response_format=json -F temperature=0 \
        https://api.groq.com/openai/v1/audio/transcriptions) || code=erro
      text=""
      if [ "$code" = 200 ]; then text=$(jq -r .text "$tmp/reply" || true); fi
      line "$name" "$m" "$code" "$(($(now) - t))" "$text"
      sleep 3 # respeita o limite de requisições por minuto
    done
  fi
  if [ -n "$worker" ]; then
    t=$(now)
    if text=$(docker exec -i "$worker" sh -c 'd=$(mktemp -d); trap "rm -rf $d" EXIT
        cat >"$d/a.ogg" && ffmpeg -nostdin -loglevel error -i "$d/a.ogg" -ac 1 -ar 16000 -c:a pcm_s16le "$d/a.wav" &&
        whisper-cli -m "$1" -l pt -nt -np -t 1 -f "$d/a.wav"' sh "$model" <"$file" 2>/dev/null); then status=ok; else status=erro; fi
    line "$name" local "$status" "$(($(now) - t))" "$text"
  fi
  echo "$name"
done
echo "Relatório: $out"
