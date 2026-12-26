#!/usr/bin/env bash
# Backup lógico (VPS). Uso: DATABASE_URL=... scripts/backup.sh [arquivo]
set -euo pipefail
out="${1:-backup-casa-$(date +%Y%m%d-%H%M%S).dump}"
umask 077
pg_dump --format=custom --no-owner --file="$out" "${DATABASE_URL:?}"
echo "Backup gravado em $out"
