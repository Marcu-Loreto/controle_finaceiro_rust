#!/usr/bin/env bash
# Prova de backup e restauração em banco descartável.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -z "${TEST_DATABASE_URL:-}" ]; then exec bash scripts/test.sh bash scripts/test-backup.sh; fi
base="${TEST_DATABASE_URL%/*}"; dump="$(mktemp /tmp/casa-dump.XXXXXX)"
trap 'rm -f "$dump"' EXIT
psql "$TEST_DATABASE_URL" -qc 'CREATE DATABASE origem' -c 'CREATE DATABASE destino'
for f in migrations/*.sql; do psql "$base/origem" -qv ON_ERROR_STOP=1 -f "$f" >/dev/null; done
psql "$base/origem" -qc "INSERT INTO households (id,name) VALUES (gen_random_uuid(),'Casa do backup')"
DATABASE_URL="$base/origem" bash scripts/backup.sh "$dump"
CONFIRMAR=sim DATABASE_URL="$base/destino" bash scripts/restore.sh "$dump"
test "$(psql "$base/destino" -Atc 'SELECT name FROM households')" = "Casa do backup"
echo "OK: dado restaurado confere."
