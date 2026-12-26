# Casa em Dia

Orçamento familiar em português com assistente determinístico de WhatsApp. Aplicação em **Rust** em `artifacts/web`.

## Run & Operate
- Run: workflow `artifacts/web: web` (`artifacts/web/run.sh`: web + worker + Redis local)
- Testes: `cd artifacts/web && bash scripts/test.sh` (banco descartável) e `bash scripts/e2e.sh`
- Qualidade: `cargo fmt --check && cargo clippy --all-targets -- -D warnings`
- Detalhes: `README.md`, `PROGRESS.md`, `STACK.md`, `artifacts/web/docs/API.md`

## Regras do produto (especificação em `attached_assets/`)
- Rust obrigatório; sem backend em Node; sem LLM/IA generativa no produto.
- Dinheiro sempre em centavos inteiros; toda leitura/escrita limitada à casa ativa.
- Não publicar, conectar números reais ou enviar mensagens externas sem autorização.
- Esquema em `artifacts/web/migrations` (SQLx). Não usar Drizzle push no banco da aplicação.

## User preferences
