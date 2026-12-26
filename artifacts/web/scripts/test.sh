#!/usr/bin/env bash
# Sobe PostgreSQL e Redis descartáveis em /tmp, roda TODOS os testes e apaga tudo ao sair.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp="$(mktemp -d /tmp/casa-test.XXXXXX)"
pg_port="${TEST_PG_PORT:-55432}"; redis_port="${TEST_REDIS_PORT:-6391}"
cleanup() {
  pg_ctl -D "$tmp/pg" -m immediate stop >/dev/null 2>&1 || true
  redis-cli -p "$redis_port" shutdown nosave >/dev/null 2>&1 || true
  rm -rf "$tmp"
}
trap cleanup EXIT
initdb -D "$tmp/pg" -U casa --auth=trust -E UTF8 --no-locale >/dev/null
pg_ctl -D "$tmp/pg" -l "$tmp/pg.log" -o "-p $pg_port -k $tmp -c listen_addresses=127.0.0.1 -c max_connections=200" -w start >/dev/null
redis-server --port "$redis_port" --bind 127.0.0.1 --save '' --daemonize yes --loglevel warning >/dev/null
export TEST_DATABASE_URL="postgres://casa@127.0.0.1:$pg_port/postgres"
export TEST_REDIS_URL="redis://127.0.0.1:$redis_port/0"
# Servidor de banco disponível também para o teste de navegador e de restauração.
if [ "$#" -gt 0 ]; then "$@"; exit; fi
extra=()
if [ ! -x .local-data/bin/whisper-cli ] || [ ! -f .local-data/models/ggml-base.bin ]; then
  echo "AVISO: transcrição real PULADA (rode bash scripts/setup-whisper.sh)."
  extra=(--skip real_whisper)
fi
cargo test --locked -- --include-ignored "${extra[@]}"
