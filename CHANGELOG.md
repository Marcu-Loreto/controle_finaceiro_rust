# Changelog

## 1.2.1-rc.1 — 28/12/2026 (candidata, não publicada em produção)
- Correção: campos de valor com máscara de centavos (digitar `12532` mostra R$ 125,32), sem depender de vírgula no teclado.
- Editar e excluir em cada lançamento das listas e das parcelas da fatura, com tela de confirmação.
- Compra no cartão sem pagamento: corrigir valor total, data, cartão, parcelas e primeira fatura.
- Compra com pagamento: valor e parcelas bloqueados; excluir exige autorizar o estorno.
- Metas: opção "Retirar"; saldo inicial: opção "Saldo negativo".
- Sem migração de banco.

## 1.2.0-rc.1 — 27/12/2026 (candidata, não publicada em produção)
- ASR híbrido opcional: modos `local`, `groq`, `hybrid` e `http`; Groq como primeira opção com reserva local.
- Sem `ASR_MODE`, o comportamento é o anterior; nenhum áudio vai à nuvem sem `ASR_CLOUD_ENABLED=true`.
- OGG/Opus do WhatsApp validado e enviado sem conversão; pausa automática após falhas da Groq.
- Opções para mostrar o texto reconhecido e avisar que o áudio está sendo transcrito.
- Registro por transcrição sem chave, texto ou áudio.
- Sem migração de banco, container ou porta nova.

## 1.1.0-rc.2 — 27/12/2026 (candidata, não publicada)
- Registro de cada requisição com identificador, status e tempo, sem dados pessoais.
- Limites de memória e CPU ajustáveis por variável no `compose.yaml`.
- Auditoria automática de acessibilidade e medição de desempenho (`e2e/audit.mjs`).
- Testes de sessão expirada e de servidor fora do ar.

## 1.1.0-rc.1 — 27/12/2026 (candidata, não publicada)
- App instalável revisado: ícones, atalhos e instruções em **Mais → Instalar no celular**.
- Atualização do app só quando você toca em **Atualizar**.
- Telas claras para falta de conexão e envio não confirmado.
- Formulário reenviado com outros dados não responde mais "salvo".
- Ajustes para iPhone e telas de 320 a 430 px.
- **Correção:** a imagem Docker não usa mais AVX no Whisper.
- `CASA_IMAGE` permite escolher a imagem no `compose.yaml`.

## 1.0.0
- Versão do ramo `main` antes do PWA.
