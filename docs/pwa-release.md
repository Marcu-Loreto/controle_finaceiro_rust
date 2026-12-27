# Casa em Dia 1.1.0-rc.1 — PWA (R1)

Candidata para homologação. **Não foi publicada em produção.**

## Matriz de aceite
`e2e` = `artifacts/web/e2e/run.mjs` (Chromium); `pwa.rs` = `artifacts/web/tests/pwa.rs`.

| ID | Implementação | Evidência | Status |
|---|---|---|---|
| F01 | Layout responsivo, áreas seguras, alvos de 44 px | e2e 320, 360, 430 e 1440 px | Aprovado no Chromium; aparelhos reais pendentes |
| F02 | Manifesto com `id`, ícones `any` e `maskable`, ícone Apple, atalhos | `pwa.rs`; e2e: Chromium não aponta impedimento de instalação | **Instalação em Android e iOS reais pendente** |
| F03 | Cache só de `/static/`, versão pelo conteúdo, atualização sob pedido | `pwa.rs`; e2e de cache e atualização | Aprovado no Chromium |
| F04 | Funções existentes preservadas | testes financeiros e e2e | Aprovado |
| F05 | Entrada rápida (1 toque no **+**), proteção contra envio repetido | `pwa.rs`; e2e | Aprovado |
| F06 | Login, CSRF, `no-store`, separação por casa | `pwa.rs`, `password.rs`, `sessions.rs`, `finance_flows.rs`; e2e de logout | Aprovado; modo instalado pendente |
| F07 | Telas "sem conexão" e "envio não confirmado"; aviso de dados desatualizados | e2e (offline) | Aprovado; o aviso de servidor fora do ar não tem teste automático |
| N01, N02 | Mesma origem, sem CDN, CSP inalterada, nada privado em cache | `pwa.rs`; e2e | Aprovado |
| N03 | Autorização no servidor inalterada | testes de isolamento | Aprovado |
| N04 | Rótulos, foco, zoom livre, áreas seguras | parcial no e2e | **Auditoria WCAG não feita** |
| N05 | LCP, INP, CLS | — | **Não medido** |
| N06 | Whisper sem AVX; Rust sem `target-cpu` | desmontagem local com as mesmas opções; verificação no Dockerfile | **Construção Docker não executada**; no ThinkPad, pendente |
| N07 | Logs inalterados | — | Não reavaliado |
| N08 | Sem migração nova; `/health` e variáveis preservados | testes | Aprovado; backup antes do deploy continua obrigatório |

WhatsApp: os testes existentes de webhook, repetição, remetente não autorizado e áudio continuam passando
(com serviço simulado). A integração não foi alterada.

**Também pendente:** RAM, CPU e temperatura no ThinkPad; teste em dois aparelhos reais.

## Instalar no celular
No endereço `https`, entre na conta e abra **Mais → Instalar no celular**.
- **Android (Chrome):** menu ⋮ → **Instalar app**.
- **iPhone/iPad (Safari):** **Compartilhar → Adicionar à Tela de Início**.

## Construir (fora do ThinkPad)
```bash
git clone --branch v1.1.0-rc.1 https://github.com/Marcu-Loreto/controle_finaceiro_rust.git casa-1.1
cd casa-1.1/artifacts/web
docker build --platform linux/amd64 -t casa-em-dia:1.1.0-rc.1 .
docker save casa-em-dia:1.1.0-rc.1 | gzip > casa-1.1.0-rc.1.tar.gz
```

## Implantar (no ThinkPad)
1. Anote a imagem em uso e guarde-a com outro nome: `docker tag <imagem-atual> casa-em-dia:1.0.0`.
2. Faça o backup do banco e confira que o arquivo não está vazio:
   `docker exec <contêiner-postgres> pg_dump -U casa -Fc casa > casa-antes-1.1.dump`.
3. `gunzip -c casa-1.1.0-rc.1.tar.gz | docker load`.
4. Na stack do Portainer, troque **somente a imagem** dos serviços `app`, `worker` e `transcription-model`
   (no `compose.yaml` deste repositório, basta `CASA_IMAGE=casa-em-dia:1.1.0-rc.1`). Não mude volumes nem variáveis.
5. Confira `/health`, entre pelo celular, faça um lançamento de teste e apague-o, e envie um áudio.

## Voltar atrás
Recoloque `casa-em-dia:1.0.0` nos mesmos serviços e atualize a stack. Esta versão não tem migração, então o
banco não precisa ser restaurado. O service worker antigo volta ao abrir o app de novo.

## Decisões pendentes
- **Permanecer conectado no app instalado:** hoje o cookie dura enquanto o navegador mantiver a sessão.
  Dar validade ao cookie muda a autenticação e precisa da sua aprovação.

## Backlog (não implementado)
| Item | Desenho técnico | Depende de |
|---|---|---|
| R2 voz | `MediaRecorder` após toque; enviar ao mesmo conversor FFmpeg/Whisper; revisar o texto antes de salvar; alternativa por arquivo | medir tempo e temperatura no ThinkPad; política de retenção |
| R2 recibo | `<input capture>`; validar tipo pelo conteúdo, limite de 5 MiB; OCR local opcional, uma tarefa por vez; nunca lançar sozinho | escolha do OCR; política de retenção |
| R2 alertas | Web Push com VAPID; tabela de inscrições por usuário e aparelho; texto discreto; revogação | regras de alerta; chaves no servidor |
| R3 offline | Fila em IndexedDB com UUID por operação; o servidor já usa `origin_key` único por casa; conflito rejeitado, nunca sobrescrito; limpar no logout | aprovação de privacidade |
| R3 passkeys | WebAuthn com RP ID igual ao domínio de produção; senha continua como alternativa | aprovação |

## Verificação automática (opcional)
Copie `docs/ci-exemplo.yml` para `.github/workflows/pwa.yml` pelo site do GitHub: ele roda os testes e constrói a imagem.
A conexão usada no desenvolvimento não tem permissão para criar esse arquivo.
