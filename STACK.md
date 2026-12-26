# STACK.md — linguagem efetiva: **Rust**

Python não foi usado: Rust compilou e executou no workspace.

## Evidência (26/12/2026)
| Verificação | Resultado |
|---|---|
| `rustc --version` / `cargo --version` inicialmente | ausentes (`command not found`) |
| Correção | módulo `rust-stable` do Replit (Nix) → rustc 1.88.0, cargo 1.88.0, rustfmt 1.8.0, clippy 0.1.88 |
| Aplicação mínima com Axum + `cargo test` (`health_returns_200`) | 1 aprovado |
| `GET /health` em `0.0.0.0:$PORT` | HTTP 200 local (`localhost:80/health`) e na URL de prévia |

O teste mínimo evoluiu para o produto: `/health` agora também consulta o PostgreSQL.

## Componentes
Axum 0.8, Tokio, Serde, SQLx 0.8 (consultas parametrizadas em tempo de execução: compila sem banco), Askama 0.14,
reqwest 0.12, redis 0.32, Argon2id, rust_xlsxwriter, csv. Versões fixadas em `artifacts/web/Cargo.lock`.
Externos: PostgreSQL 16, Redis 7, FFmpeg, whisper.cpp v1.7.6 (modelo `ggml-base`), Evolution API 2.3.8, Caddy 2.8.4.
Node.js aparece apenas na ferramenta de teste de navegador (Playwright). Não há backend em Node no produto
(o diretório `artifacts/api-server` é o modelo original do workspace e não é usado).

## Observação sobre whisper.cpp
O pacote `whisper-cpp` 1.7.5 do Nix encerrou com *segmentation fault* (exit 139, `backends = 0`: sem módulo de CPU).
Foi removido; `scripts/setup-whisper.sh` e o `Dockerfile` compilam a tag v1.7.6 de forma estática.
