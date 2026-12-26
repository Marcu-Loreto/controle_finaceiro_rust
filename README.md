# Casa em Dia

Orçamento familiar em português do Brasil. A família registra cada compra uma única vez, pelo celular, pelo
computador ou pelo WhatsApp, e vê quanto entrou, quanto foi gasto, quanto ainda vai vencer e quanto deve sobrar.

- [Guia rápido: Windows e WhatsApp](#guia-rápido-windows-com-docker-desktop-e-whatsapp)
- [Funcionalidades](#funcionalidades)
- [Como funciona](#como-funciona)
- [Como se cadastrar](#como-se-cadastrar)
- [Como adicionar informações](#como-adicionar-informações)
- [WhatsApp e áudio](#whatsapp-e-áudio)
- [Instalação](#instalação)
- [Backup, atualização e senha](#manutenção)
- [Para quem desenvolve](#para-quem-desenvolve)
- [Situação atual e limitações](#situação-atual-e-limitações)

## Guia rápido: Windows com Docker Desktop e WhatsApp

**Antes de começar**
- [Docker Desktop](https://www.docker.com/products/docker-desktop/) instalado, **aberto** e já iniciado.
- [Git](https://git-scm.com/download/win), ou use o download em ZIP.
- De preferência 8 GB de memória e uns 20 GB livres em disco.
- Dois números de WhatsApp: um **dedicado** ao assistente (não use o pessoal) e o seu, para conversar com ele.

### 1. Baixar o projeto
No PowerShell:

```powershell
git clone https://github.com/Marcu-Loreto/controle_finaceiro_rust.git
cd controle_finaceiro_rust
```

Sem Git: no GitHub, **Code → Download ZIP**, extraia e abra o PowerShell dentro da pasta extraída.

### 2. Instalar e iniciar
```powershell
powershell -ExecutionPolicy Bypass -File .\instalar.ps1
```

O script gera as senhas, constrói e inicia tudo. A primeira construção demora bastante. Ao terminar, abra
`http://localhost:8080`, toque em **Criar conta** e depois crie a casa.

### 3. Conectar o WhatsApp
```powershell
powershell -ExecutionPolicy Bypass -File .\instalar.ps1 whatsapp
```

1. Abra `http://127.0.0.1:8081/manager`.
2. Entre com o valor de `EVOLUTION_API_KEY`, que está no arquivo `artifacts\web\.env`.
3. Abra a instância `casa` e mostre o QR code.
4. No celular do número dedicado: **WhatsApp → Aparelhos conectados → Conectar um aparelho**.

### 4. Testar
1. No app, em **Configurações → WhatsApp**, escolha o membro, informe o seu telefone com DDD e toque em **Vincular número**.
2. Do seu celular, envie ao número dedicado o texto `VINCULAR` com o código exibido.
3. Envie `menu`. Depois `mercado 25`, responda `Pix` e confirme com `1`.
4. Confira no app se a despesa apareceu.
5. Envie um áudio curto, como "gastei dez reais de lanche no pix". A resposta vem em texto.

### Se algo falhar
Copie as últimas linhas do erro. Se o app abrir, mas o WhatsApp não responder:

```powershell
cd artifacts\web
docker compose -f compose.yaml -f compose.home.yaml ps
docker compose -f compose.yaml -f compose.home.yaml logs --tail 50 app worker
```

**Nunca compartilhe o arquivo `.env`**: ele contém as senhas.

### Uso no dia a dia
| Tarefa | Comando (na pasta do projeto) |
|---|---|
| Fazer backup | `powershell -ExecutionPolicy Bypass -File .\instalar.ps1 backup` |
| Link de nova senha | `powershell -ExecutionPolicy Bypass -File .\instalar.ps1 senha pessoa@exemplo.com` |
| Atualizar (faça backup antes) | `git pull` e depois `powershell -ExecutionPolicy Bypass -File .\instalar.ps1` |

Para ficar 24 horas no ar, desative a suspensão do Windows e marque o Docker Desktop para abrir com o sistema.

> Este roteiro ainda não foi executado num Windows com Docker real; pode ser necessário algum ajuste.

## Funcionalidades

| Área | O que faz |
|---|---|
| Casas | Várias casas isoladas; convites de uso único; administradores e membros |
| Lançamentos | Receitas, despesas e transferências; previstos e realizados; correção, lixeira e histórico |
| Pagamento parcial | Paga ou recebe parte de uma conta ou fatura; o restante continua pendente |
| Cartões | Fechamento e vencimento, parcelas com centavos exatos, pagamento de fatura sem duplicar gasto |
| Vale-refeição e alimentação | Carteiras separadas, que não se misturam com o dinheiro |
| Planejamento | Contas mensais recorrentes, limites por categoria e metas |
| Painel | Saldo projetado e realizado, comprometimento da renda, categorias e 12 meses |
| Relatórios | Filtros e exportação para CSV e Excel (XLSX) |
| Avisos | Limite, vencimento, atraso, falta de dinheiro e resumos, com horário de silêncio |
| WhatsApp | Lançar e consultar por texto ou áudio, sempre com confirmação antes de salvar |
| Celular | Pode ser adicionado à tela inicial; tema claro e escuro |

## Como funciona

```
Celular / computador ──► aplicação web ──► PostgreSQL (dados)
                                             ▲
WhatsApp ──► Evolution API ──► aplicação ──► fila ──► worker ──► resposta em texto
                                                        │
                                                        └─ áudio: FFmpeg + Whisper (no próprio computador)
```

- Escrito em **Rust**, com páginas geradas no servidor. Código em [`artifacts/web`](artifacts/web).
- O assistente segue **regras fixas**; não usa IA generativa. O Whisper serve apenas para transcrever.
- O **saldo projetado** é o saldo atual, mais o que ainda falta receber no mês, menos o que falta pagar e o que está atrasado.
- O dinheiro é guardado em centavos inteiros, sem erros de arredondamento.

## Como se cadastrar

1. Abra o endereço do aplicativo e toque em **Criar conta**: nome, e-mail e senha de 10 ou mais caracteres.
2. Em **Criar uma casa**, dê um nome. Quem cria é o administrador.
3. Para chamar outra pessoa: **Mais → Configurações e membros → Criar convite** e envie o link a ela
   (vale 48 horas, uma única vez). Ela cria a própria conta e aceita o convite.

O e-mail serve só como identificação; o aplicativo não envia e-mails.

## Como adicionar informações

**Para começar certo**, em **Configurações → Carteiras e saldo inicial**, informe quanto há hoje na conta.

| Quero… | Onde |
|---|---|
| Lançar despesa ou receita | Botão **+** → tipo, valor, categoria, pagamento → **Salvar** |
| Registrar uma conta que ainda vai vencer | No **+**, escolha a situação **Prevista** e informe o vencimento |
| Marcar como paga, pagar parte, corrigir ou excluir | **Lançamentos** → toque no item |
| Desfazer uma exclusão | **Mais → Lixeira** |
| Cadastrar cartão | **Mais → Cartões e faturas → Novo cartão** (apelido, nunca o número) |
| Comprar parcelado | No **+**, pagamento **Crédito**, escolha o cartão e o número de parcelas |
| Pagar a fatura | **Cartões**: deixe o valor vazio para pagar tudo |
| Conta que se repete todo mês | **Mais → Orçamento e recorrências → Nova recorrência** |
| Definir limite de uma categoria | **Orçamento → Limites por categoria** |
| Criar uma meta | **Mais → Metas → Nova meta** |
| Criar categorias ou ensinar palavras ao assistente | **Configurações → Categorias** e **Sinônimos da conversa** |
| Ligar avisos | **Configurações → Meus avisos** |
| Exportar para planilha | **Relatórios** → filtre → **Exportar CSV** ou **XLSX** |

**Exemplo:** toque em **+**, digite `250,00`, escolha **gasolina**, mantenha **Pix** e toque em **Salvar**.

## WhatsApp e áudio

Depois de conectar um **número dedicado** (veja a instalação):

1. O administrador abre **Configurações → WhatsApp**, escolhe o membro, informa o telefone com DDD e toca em **Vincular número**.
2. Do próprio telefone, essa pessoa envia ao número da casa o texto `VINCULAR 123456` exibido (10 minutos, 5 tentativas).

| Você envia | O assistente |
|---|---|
| `Gastei 250 reais de gasolina no Pix` | Monta a despesa e pede confirmação |
| `supermercado 380` | Pergunta como foi o pagamento |
| `Recebi 5 mil de salário` | Monta a receita |
| `Quanto gastamos no supermercado?` | Responde o total, com link |
| `saldo`, `contas a pagar`, `últimos gastos`, `gastos no cartão` | Consulta |
| `painel`, `relatório de gasolina deste mês` | Envia o link |
| `1` confirmar · `2` corrigir · `3` cancelar | Decide o rascunho |
| `menu` | Mostra a ajuda |
| `trocar casa` | Para quem participa de mais de uma casa |

**Áudio:** fale a mesma frase. O Whisper (gratuito) transcreve no próprio computador e a resposta vem **só em texto**.
O áudio não é guardado. Confira sempre o resumo antes de confirmar.

## Instalação

### O que é preciso
- PC com Linux (Ubuntu recomendado), processador x86 de 64 bits, ligado o tempo todo.
- **4 GB de memória no mínimo (8 GB ideal)**, 20 GB livres, de preferência em SSD, e internet (cabo é melhor).
- Para o WhatsApp: um número **que não seja o seu pessoal**.

### Passo a passo
Copie o arquivo [`instalar.sh`](instalar.sh) para o PC e rode:

```bash
sudo apt update && sudo apt install -y curl
bash instalar.sh
```

O arquivo sozinho basta: ele baixa o projeto para `~/casa-em-dia`, oferece instalar o Docker, gera todas as senhas,
constrói e inicia tudo. A primeira construção demora bastante. Depois abra `http://localhost:8080` no PC.

### Windows com Docker Desktop
Siga o [guia rápido do Windows](#guia-rápido-windows-com-docker-desktop-e-whatsapp).

### Acesso pelo celular (Tailscale, gratuito para uso pessoal)
1. Instale o [Tailscale](https://tailscale.com/download) no PC (`curl -fsSL https://tailscale.com/install.sh | sh` e
   `sudo tailscale up`) e nos celulares, todos na mesma conta.
2. Rode `bash instalar.sh` de novo e aceite publicar na rede Tailscale. Se o Tailscale pedir para ativar HTTPS, siga o link que ele mostrar.
3. Use o endereço `https://…ts.net` exibido. Os links enviados pelo WhatsApp passam a usar esse endereço.

Nenhuma porta do roteador precisa ser aberta. Abrir pelo IP da rede com `http://` **não funciona**: o login exige HTTPS.

### Conectar o WhatsApp
```bash
bash ~/casa-em-dia/instalar.sh whatsapp
```
Siga as instruções exibidas para ler o QR code. A Evolution API usa uma conexão **não oficial** com o WhatsApp,
e o número pode ser bloqueado.

### Servidor com domínio público (opcional)
Para uma VPS com domínio e portas 80/443: em `artifacts/web`, copie `.env.example` para `.env`, preencha e rode
`docker compose up -d --build`. O Caddy cria o HTTPS e bloqueia `/webhooks/*` para fora. A criação da instância da
Evolution é a mesma do `instalar.sh whatsapp` (veja [API e webhooks](artifacts/web/docs/API.md)).

## Manutenção

| Tarefa | Comando (em `~/casa-em-dia`) |
|---|---|
| Fazer backup (copie o arquivo para outro aparelho) | `bash instalar.sh backup` |
| Atualizar o programa (mantém dados e senhas; faça backup antes) | `bash instalar.sh atualizar` |
| Ver se está tudo no ar | `cd artifacts/web && docker compose -f compose.yaml -f compose.home.yaml ps` |
| Link de nova senha | `bash instalar.sh senha pessoa@exemplo.com` |

**Restaurar um backup (substitui os dados atuais):**
```bash
cd ~/casa-em-dia/artifacts/web
D="docker compose -f compose.yaml -f compose.home.yaml"
$D stop app worker
$D exec -T postgres pg_restore -U casa -d casa --clean --if-exists --no-owner --single-transaction --exit-on-error < ../../backups/ARQUIVO.dump
$D start app worker
```

**Aparelhos conectados:** em **Mais → Minha senha** você vê onde a conta está aberta e desconecta um aparelho perdido.

**Esqueceu a senha?** O administrador gera um link em **Configurações → Membros → Link de nova senha**.
Se for o único administrador, use o comando `senha` acima. Trocar a própria senha: **Mais → Minha senha**.

O arquivo `artifacts/web/.env` contém as senhas do sistema: guarde uma cópia segura e não o envie ao GitHub.

## Para quem desenvolve

No Replit, use **Run**: `artifacts/web/run.sh` sobe web, worker e um Redis local. Sem Evolution configurada, o
simulador fica em `/dev/simulator` (só em desenvolvimento). Para testar áudio real:
`bash artifacts/web/scripts/setup-whisper.sh` e reinicie.

```bash
cd artifacts/web
cargo fmt --check && cargo clippy --all-targets -- -D warnings
bash scripts/test.sh           # banco e Redis descartáveis
bash scripts/e2e.sh            # navegador (Chromium)
bash scripts/test-backup.sh
cargo build --release --locked
```

Documentos: [STACK.md](STACK.md) · [PROGRESS.md](PROGRESS.md) · [API e webhooks](artifacts/web/docs/API.md)

## Situação atual e limitações

- Testado em ambiente de desenvolvimento. **Ainda não testados em uso real:** a construção e execução com Docker, o
  `instalar.sh` e o `instalar.ps1` num PC de verdade, o Tailscale e o WhatsApp com a Evolution API (só com serviço simulado).
- A transcrição foi testada apenas com voz sintética, e errou parte da frase. Em um núcleo do servidor de testes,
  um áudio curto levou cerca de 32 segundos; num PC antigo pode demorar mais.
- Enquanto transcreve um áudio, o assistente não processa outras mensagens.
- Não há envio de e-mail.
- Publicação no Replit em modo *autoscale* não é indicada: o worker precisa ficar sempre ligado.
