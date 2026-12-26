# Casa em Dia

Orçamento familiar em português: várias casas isoladas, lançamentos, cartões e parcelas, VR/VA, recorrências,
limites, metas, relatórios (CSV/XLSX), PWA e um assistente **determinístico** de WhatsApp (sem IA generativa).
Escrito em Rust. Código em [`artifacts/web`](artifacts/web).

Documentos: [STACK.md](STACK.md) · [PROGRESS.md](PROGRESS.md) · [API e webhooks](artifacts/web/docs/API.md)

## Run no Replit (sem Docker)
Clique em **Run** (ou reinicie o workflow `artifacts/web: web`). `artifacts/web/run.sh` compila, sobe um Redis local
se `REDIS_URL` não existir, inicia o web (aplica migrations) e o worker. Usa o `DATABASE_URL` do projeto.
Sem `EVOLUTION_URL`, o **simulador** fica ativo (somente desenvolvimento) em `/dev/simulator`.
Necessário: segredo `SESSION_SECRET` (16+ caracteres).

Áudio real (opcional): `bash artifacts/web/scripts/setup-whisper.sh` e reinicie. Depois, em `/dev/simulator`, use
**Enviar áudio** para mandar um arquivo gravado; o Whisper transcreve e a resposta vem em texto.

## Primeiro lançamento
1. Abra a prévia → **Criar conta** (senha de 10+ caracteres).
2. **Criar casa** com um nome.
3. Toque em **+**, digite `250,00`, escolha **gasolina**, mantenha **Pix** → **Salvar**.
4. O Início mostra o valor em “Despesas pagas”.

Pela conversa: Configurações → WhatsApp → informe seu telefone → **Vincular número** → abra o simulador,
envie o `VINCULAR 123456` exibido e depois `Gastei 250 reais de gasolina no Pix` e `1`.

Convidar alguém: Configurações → **Criar convite** → envie o link (uso único, 48 h).

## Pagar só uma parte
Abra o lançamento previsto → **Pagar só uma parte** → valor e data. O original fica com o saldo restante.
Em **Cartões**, preencha “Valor” para pagar parte da fatura (vazio = tudo).

## Testes
```bash
cd artifacts/web
cargo fmt --check && cargo clippy --all-targets -- -D warnings
bash scripts/test.sh           # PostgreSQL e Redis descartáveis em /tmp; todos os testes
bash scripts/e2e.sh            # navegador (Chromium): login, lançamento, filtros, exportação, celular
bash scripts/test-backup.sh    # backup e restauração em banco descartável
cargo build --release --locked
```
`cargo test` sozinho roda só os testes unitários; os de integração aparecem como *ignored* porque exigem o banco descartável.

## VPS com Docker Compose
Requisitos: Docker + Compose, domínio apontando para o servidor, portas 80/443. Recomendado ≥ 2 GB de RAM (+ swap).
```bash
cd artifacts/web
cp .env.example .env         # preencha; gere cada segredo com: openssl rand -hex 32
docker compose build --build-arg CARGO_BUILD_JOBS=1    # 1 vCPU: compile com um job
docker compose up -d
docker compose ps
```
O Caddy emite o HTTPS de `SITE_ADDRESS` e responde 404 para `/webhooks/*`. Banco e Redis não são expostos.

### Instância da Evolution API (2.3.8)
A Evolution fica disponível só em `127.0.0.1:8081`. Do seu computador: `ssh -L 8081:127.0.0.1:8081 usuario@servidor`.
Use um **número dedicado** e substitua `SUA_CHAVE` por `EVOLUTION_API_KEY`:
```bash
curl -X POST http://127.0.0.1:8081/instance/create -H 'apikey: SUA_CHAVE' -H 'content-type: application/json' \
  -d '{"instanceName":"casa","integration":"WHATSAPP-BAILEYS","qrcode":true}'
curl http://127.0.0.1:8081/instance/connect/casa -H 'apikey: SUA_CHAVE'   # QR code para parear
docker compose exec app casa-web set-webhook http://app:8080/webhooks/evolution
```
O nome da instância deve ser igual a `EVOLUTION_INSTANCE`.

### Vincular um WhatsApp
Administrador: Configurações → WhatsApp → membro + telefone com DDD → **Vincular número**. Do próprio telefone,
envie `VINCULAR <código>` ao número da casa (10 min, 5 tentativas). Revogação é imediata na mesma tela.
Quem participa de várias casas escolhe a casa pelo número; envie `trocar casa` para mudar.

### Transcrição
Padrão: o worker converte com FFmpeg e chama `whisper-cli` local (uma transcrição por vez, temporários apagados).
O serviço `transcription-model` baixa e confere o modelo Base. Outro modelo: ajuste `WHISPER_MODEL_FILE`,
`WHISPER_MODEL_SHA256` e `WHISPER_MODEL`. Alternativa HTTP (whisper-server):
`ASR_HTTP_URL=http://transcription:8090/inference docker compose --profile asr-http up -d`.
TranscreveZap não foi implementado porque seu contrato não foi fornecido. Sem transcrição, o assistente pede texto.

### Backup e restauração
```bash
docker compose exec -T postgres pg_dump -U casa -Fc --no-owner casa > casa.dump
# restaurar (SUBSTITUI os dados): pare app e worker antes
docker compose stop app worker
docker compose exec -T postgres pg_restore -U casa -d casa --clean --if-exists --no-owner --single-transaction --exit-on-error < casa.dump
docker compose start app worker
```
Fora do Compose: `scripts/backup.sh` e `CONFIRMAR=sim scripts/restore.sh arquivo`. Guarde cópias fora do servidor.
A sessão do WhatsApp fica nos volumes `evolution-*`; se perdida, basta parear novamente.

## Publicação no Replit
Não foi publicado. A publicação atual é *autoscale*, que desliga sem tráfego: o **worker** (WhatsApp, alertas,
recorrências em segundo plano) não é confiável nesse modo. Use uma VM reservada ou a VPS. No Replit o esquema do banco
de produção é criado pelo fluxo de publicação (`RUN_MIGRATIONS` fica desligado em produção).

## Economia: 1 vCPU (medido neste workspace, não é garantia)
| Item | Medida |
|---|---|
| `casa-web` / `casa-worker` (release, ociosos) | ≈ 12 MB / 10 MB de RSS |
| Redis | ≈ 8 MB |
| whisper.cpp Base, 1 núcleo | ≈ 32 s por áudio curto, pico ≈ 380 MB |
| `GET /health` local, 100 chamadas em série | p95 < 1 ms (não representa páginas nem carga) |

Enquanto transcreve, o worker não processa outras mensagens. Evolution, PostgreSQL em contêiner e o Compose completo
**não** foram medidos.
