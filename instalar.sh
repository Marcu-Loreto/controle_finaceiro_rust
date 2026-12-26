#!/usr/bin/env bash
# Instalador do Casa em Dia para Linux (Ubuntu/Debian, 64 bits). Pode ser baixado sozinho.
#
#   bash instalar.sh              instala (rodar de novo não apaga dados nem senhas)
#   bash instalar.sh atualizar    baixa a versão nova e reconstrói
#   bash instalar.sh whatsapp     cria a instância na Evolution e liga o webhook
#   bash instalar.sh backup       salva uma cópia do banco em backups/
#   bash instalar.sh senha EMAIL  gera um link de nova senha
set -euo pipefail

REPO="${CASA_REPO:-Marcu-Loreto/controle_finaceiro_rust}"
BRANCH="${CASA_BRANCH:-main}"

say() { printf '\n== %s\n' "$*"; }
die() { printf 'ERRO: %s\n' "$*" >&2; exit 1; }
ask() { local r=""; read -r -p "$1 [s/N] " r </dev/tty || true; [[ "$r" =~ ^[sS] ]]; }

# Dentro do projeto usa os arquivos locais; baixado sozinho, instala em ~/casa-em-dia.
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -f "$here/artifacts/web/compose.yaml" ]; then root="$here"; standalone=0
else root="${CASA_DIR:-$HOME/casa-em-dia}"; standalone=1; fi
app="$root/artifacts/web"
env_file="$app/.env"

random() { od -An -N32 -tx1 /dev/urandom | tr -d ' \n'; }
env_get() { sed -n "s/^$1=//p" "$env_file" | tail -n1; }
env_set() {
  if grep -q "^$1=" "$env_file"; then sed -i "s|^$1=.*|$1=$2|" "$env_file"; else echo "$1=$2" >>"$env_file"; fi
}

DOCKER=(docker)
compose() { (cd "$app" && "${DOCKER[@]}" compose -f compose.yaml -f compose.home.yaml "$@"); }

need_docker() {
  if ! command -v docker >/dev/null; then
    ask "O Docker não está instalado. Instalar agora pelo script oficial (get.docker.com, usa sudo)?" \
      || die "instale o Docker e rode de novo."
    local script; script="$(mktemp)"
    curl -fsSL https://get.docker.com -o "$script"
    sudo sh "$script"
    rm -f "$script"
    sudo usermod -aG docker "$USER" || true
  fi
  docker info >/dev/null 2>&1 || DOCKER=(sudo docker)
  "${DOCKER[@]}" compose version >/dev/null 2>&1 || die "o Docker Compose não está disponível."
}

need_installed() {
  [ -f "$env_file" ] || die "o Casa em Dia ainda não foi instalado. Rode: bash instalar.sh"
  need_docker
}

install() {
  [ "$(uname -s)" = Linux ] || die "este instalador é para Linux."
  [ "$(uname -m)" = x86_64 ] || die "é preciso um processador x86 de 64 bits."
  command -v curl >/dev/null || die "instale o curl: sudo apt install curl"
  local ram_mb; ram_mb=$(awk '/MemTotal/{print int($2/1024)}' /proc/meminfo)
  local free_gb; free_gb=$(df -Pk "$HOME" | awk 'NR==2{print int($4/1048576)}')
  say "Memória: ${ram_mb} MB · Espaço livre: ${free_gb} GB"
  if [ "$ram_mb" -lt 3500 ] || [ "$free_gb" -lt 20 ]; then
    echo "Recomendado: pelo menos 4 GB de memória (ideal 8 GB) e 20 GB livres."
    ask "Continuar mesmo assim?" || exit 1
  fi
  need_docker

  if [ "$1" = atualizar ] && [ -d "$root/.git" ]; then
    say "Atualizando com git"
    git -C "$root" pull --ff-only
  elif [ "$standalone" = 1 ] || [ "$1" = atualizar ]; then
    say "Baixando o projeto para $root"
    local tmp; tmp="$(mktemp -d)"
    curl -fsSL "https://github.com/$REPO/archive/refs/heads/$BRANCH.tar.gz" -o "$tmp/projeto.tar.gz" \
      || die "não consegui baixar de github.com/$REPO."
    mkdir -p "$root"
    tar -xzf "$tmp/projeto.tar.gz" -C "$root" --strip-components=1
    rm -rf "$tmp"
  fi
  [ -f "$app/compose.home.yaml" ] || die "a versão baixada não tem a instalação doméstica (compose.home.yaml)."

  if [ ! -f "$env_file" ]; then
    say "Gerando senhas em $env_file (não compartilhe este arquivo)"
    (umask 077; cp "$app/.env.example" "$env_file")
    chmod 600 "$env_file"
    local k
    for k in SESSION_SECRET POSTGRES_PASSWORD EVOLUTION_DB_PASSWORD EVOLUTION_API_KEY WEBHOOK_SECRET; do
      env_set "$k" "$(random)"
    done
    env_set SITE_ADDRESS desativado
    env_set APP_BASE_URL http://localhost:8080
  fi

  # Com o Tailscale conectado, o app ganha um endereço HTTPS para os celulares.
  if command -v tailscale >/dev/null && tailscale status >/dev/null 2>&1; then
    local name
    name=$(tailscale status --json | tr -d '\n' | sed -n 's/.*"Self": *{[^}]*"DNSName": *"\([^"]*\)\.".*/\1/p')
    if [ -n "$name" ] && ask "Publicar o app na sua rede Tailscale em https://$name ?"; then
      sudo tailscale serve --bg 8080 && env_set APP_BASE_URL "https://$name"
    fi
  fi

  if [ "$ram_mb" -lt 7500 ]; then export CARGO_BUILD_JOBS=1; fi
  say "Construindo (na primeira vez demora bastante; não desligue)"
  compose build --build-arg "CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}" app
  say "Iniciando"
  compose up -d
  compose ps

  say "Pronto"
  echo "Abra neste PC:   http://localhost:8080"
  echo "Endereço do app: $(env_get APP_BASE_URL)"
  if [[ "$(env_get APP_BASE_URL)" == http://localhost* ]]; then
    echo "Para usar no celular, instale o Tailscale (https://tailscale.com/download) e rode este instalador de novo."
  fi
  echo "Próximo passo (número dedicado): bash $root/instalar.sh whatsapp"
}

whatsapp() {
  need_installed
  local key instance code=""
  key=$(env_get EVOLUTION_API_KEY); instance=$(env_get EVOLUTION_INSTANCE); instance=${instance:-casa}
  say "Criando a instância \"$instance\" na Evolution"
  for _ in $(seq 1 30); do
    curl -fsS -o /dev/null http://127.0.0.1:8081/ 2>/dev/null && break
    sleep 2
  done
  # A chave vai por um arquivo de cabeçalho, para não aparecer na lista de processos.
  code=$(curl -sS -o /dev/null -w '%{http_code}' -X POST http://127.0.0.1:8081/instance/create \
    -H @<(printf 'apikey: %s\n' "$key") -H 'content-type: application/json' \
    -d "{\"instanceName\":\"$instance\",\"integration\":\"WHATSAPP-BAILEYS\",\"qrcode\":true}") \
    || die "a Evolution não respondeu. Veja: docker compose ps"
  case "$code" in
    2*) echo "Instância criada." ;;
    403|409) echo "A instância provavelmente já existe (resposta $code); seguindo." ;;
    *) die "a Evolution respondeu $code." ;;
  esac
  compose exec -T app casa-web set-webhook http://app:8080/webhooks/evolution
  cat <<MSG

Falta ler o QR code:
  1. Neste PC, abra http://127.0.0.1:8081/manager
     (PC sem tela: no seu computador, rode  ssh -L 8081:127.0.0.1:8081 usuario@ip-do-pc )
  2. Entre com a chave EVOLUTION_API_KEY, que está em $env_file
  3. Abra a instância "$instance" e mostre o QR code.
  4. No celular do número dedicado: WhatsApp > Aparelhos conectados > Conectar um aparelho.
MSG
}

backup() {
  need_installed
  mkdir -p "$root/backups"
  local out; out="$root/backups/casa-$(date +%Y%m%d-%H%M%S).dump"
  (umask 077; compose exec -T postgres pg_dump -U casa -Fc --no-owner casa >"$out")
  echo "Backup gravado em $out. Copie também para outro aparelho."
}

case "${1:-instalar}" in
  instalar|atualizar) install "${1:-instalar}" ;;
  whatsapp) whatsapp ;;
  backup) backup ;;
  senha) need_installed; compose exec -T app casa-web reset-password-link "${2:?informe o e-mail}" ;;
  *) die "comando desconhecido. Use: instalar, atualizar, whatsapp, backup ou senha EMAIL." ;;
esac
