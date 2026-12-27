#!/usr/bin/env bash
# Teste de navegador (Chromium) com aplicação e worker reais sobre banco descartável.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -z "${TEST_DATABASE_URL:-}" ]; then exec bash scripts/test.sh bash scripts/e2e.sh; fi
cargo build --locked
psql "$TEST_DATABASE_URL" -qc 'CREATE DATABASE e2e'
export DATABASE_URL="${TEST_DATABASE_URL%/*}/e2e" REDIS_URL="$TEST_REDIS_URL" PORT=18765 SIMULATOR=true COOKIE_CROSS_SITE=false
export APP_BASE_URL="http://localhost:$PORT" SESSION_SECRET="segredo-exclusivo-do-teste-de-navegador"
if [ -x .local-data/bin/whisper-cli ] && [ -f .local-data/models/ggml-base.bin ]; then
  export WHISPER_BIN="$PWD/.local-data/bin/whisper-cli" WHISPER_MODEL="$PWD/.local-data/models/ggml-base.bin"
fi
# Cópia dos estáticos: o teste de atualização altera um arquivo.
export STATIC_DIR="$(mktemp -d /tmp/casa-static.XXXXXX)"
cp -r static/. "$STATIC_DIR"
./target/debug/casa-web & web=$!
for _ in $(seq 1 60); do curl -fsS "$APP_BASE_URL/health" >/dev/null 2>&1 && break; sleep 0.5; done
./target/debug/casa-worker & worker=$!
trap 'kill $web $worker 2>/dev/null || true; rm -rf "$STATIC_DIR"' EXIT
BASE="$APP_BASE_URL" node "${E2E_SCRIPT:-e2e/run.mjs}"
