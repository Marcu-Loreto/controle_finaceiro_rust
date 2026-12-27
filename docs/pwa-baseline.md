# Baseline antes do PWA

Commit inicial: `9f159b69ba52a402823488e874fc6dbdfec7bc47` (`main`, etiqueta `v1.0.0`).
**Não confirmado:** qual commit ou imagem está de fato em produção. A produção não foi acessada.

## Inventário
| Item | Situação |
|---|---|
| Aplicação | `artifacts/web`: Rust (Axum, SQLx, Askama); binários `casa-web` e `casa-worker` |
| Telas | HTML no servidor (`templates/`), um CSS e um JS em `static/` |
| Rotas | `src/web/mod.rs`; `/health`; `/webhooks/evolution`; `/dev/*` só fora de produção |
| Autenticação | Argon2id; sessões no servidor; cookie `HttpOnly`, `Secure` em produção, `SameSite=Lax`; CSRF em todo POST |
| Banco | PostgreSQL, migrações `0001`–`0004` |
| WhatsApp | Evolution API 2.3.8; worker; Whisper.cpp 1.7.6 |
| Implantação | `Dockerfile`, `compose.yaml`; o túnel Cloudflare e a stack do Portainer **não estão no repositório** |
| PWA já existente | manifesto simples, service worker `casa-v1`, página offline, ícones 192/512 |

## Testes no baseline
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `bash scripts/test.sh` e
`bash scripts/e2e.sh` (13 cenários) passaram. Nenhuma falha preexistente nos testes.

## Lacunas e riscos encontrados
| Achado | Tratamento |
|---|---|
| **O Dockerfile gerava o Whisper com AVX/AVX2/FMA/BMI2** (confirmado por desmontagem), incompatível com o i5-520M | Corrigido; a construção agora falha se houver AVX |
| Formulário já salvo, reenviado com outro valor, respondia "salvo" sem gravar | Corrigido |
| Service worker trocava de versão sem avisar e o nome do cache era fixo | Versão pelo conteúdo e botão "Atualizar" |
| Offline afirmava "nada foi salvo" mesmo após uma queda no meio do envio | Tela própria de envio não confirmado |
| Campos com fonte menor que 16 px (ampliação automática no iPhone) | Corrigido |
| Cookie de sessão sem `Max-Age`: o app instalado pode pedir login de novo | **Decisão pendente** (mexe na autenticação) |
