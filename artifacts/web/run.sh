#!/usr/bin/env bash
# Replit (Run e prévia) sem Docker.  Uso: run.sh [dev|build|prod]
set -euo pipefail
cd "$(dirname "$0")"
mode="${1:-dev}"

if [ "$mode" = build ]; then exec cargo build --release --locked; fi

if [ "$mode" = prod ]; then
  export APP_ENV=production
  if [ -z "${APP_BASE_URL:-}" ] && [ -n "${REPLIT_DOMAINS:-}" ]; then export APP_BASE_URL="https://${REPLIT_DOMAINS%%,*}"; fi
  bin=target/release
else
  cargo build --locked
  bin=target/debug
  # Sem credenciais da Evolution: simulador somente em desenvolvimento.
  if [ -z "${EVOLUTION_URL:-}" ]; then export SIMULATOR="${SIMULATOR:-true}"; fi
  # Redis local descartável quando REDIS_URL não é informado.
  if [ -z "${REDIS_URL:-}" ] && command -v redis-server >/dev/null; then
    redis_port="${LOCAL_REDIS_PORT:-6390}"
    redis-server --port "$redis_port" --bind 127.0.0.1 --save '' --appendonly no --loglevel warning &
    export REDIS_URL="redis://127.0.0.1:${redis_port}/0"
    for _ in $(seq 1 50); do redis-cli -p "$redis_port" ping >/dev/null 2>&1 && break; sleep 0.1; done
  fi
  if [ -x .local-data/bin/whisper-cli ] && [ -f .local-data/models/ggml-base.bin ]; then
    export WHISPER_BIN="${WHISPER_BIN:-$PWD/.local-data/bin/whisper-cli}" WHISPER_MODEL="${WHISPER_MODEL:-$PWD/.local-data/models/ggml-base.bin}"
  fi
fi

trap 'kill $(jobs -p) 2>/dev/null || true' EXIT INT TERM
"$bin/casa-web" &
web=$!
# O worker começa depois que o web aplicou as migrations.
for _ in $(seq 1 60); do curl -fsS "http://127.0.0.1:${PORT:-8080}/health" >/dev/null 2>&1 && break; sleep 1; done
"$bin/casa-worker" &
worker=$!
# Se um dos processos cair, encerra tudo para o Replit reiniciar.
wait -n "$web" "$worker"
exit 1
