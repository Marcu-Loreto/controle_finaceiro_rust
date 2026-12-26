#!/usr/bin/env bash
# Restaura SUBSTITUINDO os dados do banco indicado. Uso: CONFIRMAR=sim DATABASE_URL=... scripts/restore.sh arquivo.dump
set -euo pipefail
[ "${CONFIRMAR:-}" = sim ] || { echo "Isto substitui os dados. Repita com CONFIRMAR=sim." >&2; exit 1; }
pg_restore --clean --if-exists --no-owner --exit-on-error --single-transaction --dbname="${DATABASE_URL:?}" "${1:?arquivo}"
echo "Restauração concluída."
