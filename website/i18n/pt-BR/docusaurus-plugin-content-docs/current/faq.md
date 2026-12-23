---
id: faq
title: "FAQ do OpenScreen: licença, privacidade e links"
sidebar_label: Perguntas frequentes
description: "Licença do OpenScreen, uso offline, sistemas compatíveis, serviços opcionais e solução de problemas."
keywords:
  - OpenScreen perguntas frequentes
  - grátis para uso comercial
  - licença MIT
  - sem marca d'água
  - gravador de tela offline
  - projeto original do OpenScreen
---

# Perguntas frequentes sobre o OpenScreen

## O OpenScreen é gratuito para uso comercial? {#is-openscreen-free-for-commercial-use}

**Sim.** O OpenScreen é distribuído sob a [licença MIT](https://github.com/getopenscreen/openscreen/blob/main/LICENSE).

- Você pode usá-lo, copiá-lo, modificá-lo, distribuí-lo e vendê-lo. A única condição é manter o aviso de copyright e de permissão junto com as cópias do software.
- O texto da licença trata do software. Ele não diz nada sobre os vídeos que você faz com ele.
- Não há conta, plano pago nem recurso premium.

## O OpenScreen adiciona marca d'água? {#does-openscreen-add-a-watermark}

**Não.** As exportações em MP4 e GIF não têm marca d'água, e não existe versão paga para removê-la. Os formatos estão em [Exportação](./export.md).

## O OpenScreen funciona offline? {#does-openscreen-work-offline}

Grave, edite e exporte localmente, sem conta. Depois de baixar o modelo, o Whisper transcreve no seu computador. Os serviços online opcionais de chat, tradução, voz e sincronização labial podem ter custos.

## Quais dados saem do meu computador? {#data-sharing}

A geração opcional de voz pode enviar ao fal o roteiro e, para clonagem, uma amostra de voz. A sincronização labial envia o áudio e um trecho de vídeo. Esses serviços podem ser pagos. Se usar um agente, confira os pedidos com `reviewNarration` antes de autorizar a geração paga com `generateNarration`. Veja o [guia de demonstração com agente](./guides/agent-demo.md).

[Voz e avatar](./voice-and-avatar.md#review) · [Política de privacidade](/privacy/)

## Por que a transcrição está vazia? {#empty-transcript}

Em gravações com faixas separadas, o Whisper transcreve apenas o microfone. O áudio do sistema e a música adicionada não geram texto. Em um vídeo importado, confira o áudio do arquivo original. Ao mover uma gravação, mantenha `-voice.wav` e `-system.wav` junto ao vídeo.

[Transcrição](./captions.md#transcribing)

## Como conferir o custo antes de gerar a voz? {#check-generation-cost}

Abra **Gerar…** e confira quais trechos precisam de uma solicitação e quais podem usar resultados locais. Consulte os preços do provedor antes de confirmar. Com um agente, peça primeiro o resultado de `reviewNarration`.

[Voz e avatar](./voice-and-avatar.md) · [Demonstração com agente](./guides/agent-demo.md)

## Em quais sistemas o OpenScreen roda? {#which-systems-does-openscreen-run-on}

- **Windows x64** · Instalador `.exe` ou arquivo portátil `.zip`
- **macOS com chip da Apple** · `.dmg` ou aplicativo em `.zip`
- **Linux x86-64** · AppImage, `.deb` ou `.tar.gz`

A [Instalação](./installation.md) traz os passos para cada plataforma.

## Este é o projeto OpenScreen original? {#is-this-the-original-openscreen-project}

**É a continuação dele.**

- Siddharth Vaddem criou o OpenScreen e arquivou o [repositório original](https://github.com/siddharthvaddem/openscreen).
- O desenvolvimento passou para [getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) com a aprovação dele, com o mesmo nome e a mesma licença MIT.
- O README arquivado agora aponta para este repositório. Quem o mantém é Etienne Lescot, um dos principais colaboradores do projeto original.
- O repositório arquivado não recebe atualizações. [Picking up OpenScreen (em inglês)](/blog/2026/06/15/picking-up-openscreen/) explica a transição.

## O OpenScreen tem relação com openscreen.io ou openscreen.net? {#is-openscreen-related-to-openscreenio-or-openscreennet}

- **openscreen.io:** não. É outro produto, o Open Screen, que o próprio site apresenta como um gravador de tela para macOS. O OpenScreen não tem vínculo com ele.
- **openscreen.net:** não é um site oficial do OpenScreen.

## Quais são os links oficiais do OpenScreen? {#what-are-the-official-openscreen-links}

| O quê | Link |
|---|---|
| Site | [getopenscreen.com](https://getopenscreen.com/) |
| Código-fonte, versões e issues | [github.com/getopenscreen/openscreen](https://github.com/getopenscreen/openscreen) |
| Discord | [getopenscreen.com/discord](https://getopenscreen.com/discord/) |
| Projeto original, arquivado e somente leitura | [github.com/siddharthvaddem/openscreen](https://github.com/siddharthvaddem/openscreen) |

Os relatos de bugs e os pedidos de recursos vão para as [issues do GitHub](https://github.com/getopenscreen/openscreen/issues).

## O que o OpenScreen não faz? {#what-doesnt-openscreen-do}

- **Compartilhamento hospedado.** Sem links de compartilhamento, armazenamento em nuvem, espaços de equipe ou comentários. Seus arquivos ficam no seu disco. Veja [OpenScreen como alternativa ao Loom](/alternatives/loom/).
- **Transmissão ao vivo.** Veja [OpenScreen vs OBS Studio](/compare/openscreen-vs-obs/).
- **Celular.** Não há app para celular nem captura no iOS ou no Android.

## Como começar? {#how-do-i-get-started}

1. Baixe o instalador para o seu sistema na [página de download](/download/).
2. Siga a [Instalação](./installation.md) para a sua plataforma.
3. Grave, recorte e exporte um primeiro vídeo com o [Início rápido](./quick-start.md).
